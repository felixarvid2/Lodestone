//! A pipe pair with a single outstanding request. Keep the child handle
//! outside the blocking I/O thread so a partial read or write can time out.
use lode_ipc::{Message, receive, send};
use std::io::{self, ErrorKind};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

type Packet = (Message, Vec<u8>);
pub(super) struct Process {
    child: Child,
    commands: Option<SyncSender<Packet>>,
    replies: Receiver<io::Result<Packet>>,
    pub landlock: bool,
}
/// A child with an empty environment and private pipes. [`Process::spawn`] sets one variable.
pub(super) fn command(executable: &std::path::Path, args: &[&str]) -> Command {
    let mut command = Command::new(executable);
    command
        .args(args)
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}
impl Process {
    pub fn id(&self) -> u32 {
        self.child.id()
    }
    pub fn spawn(executable: &std::path::Path, args: &[&str]) -> io::Result<Self> {
        // glibc gives threads that allocate at the same time an arena each and reserves 64 MiB
        // for it, up to eight per processor. A page with many images would use up the address
        // space that the sandbox leaves the renderer, and the next allocation end it.
        let mut child = command(executable, args)
            .env("MALLOC_ARENA_MAX", "4")
            .spawn()?;
        let mut input = child.stdout.take().unwrap();
        let mut output = child.stdin.take().unwrap();
        let (commands, rx) = mpsc::sync_channel::<Packet>(1);
        let (tx, replies) = mpsc::sync_channel(1);
        let mut proc = Self {
            child,
            commands: Some(commands),
            replies,
            landlock: false,
        };
        std::thread::Builder::new()
            .name("lode-child-io".into())
            .spawn(move || {
                if tx.send(receive(&mut input)).is_err() {
                    return;
                }
                while let Ok((cmd, body)) = rx.recv() {
                    let reply = send(&mut output, &cmd, &body).and_then(|_| receive(&mut input));
                    let failed = reply.is_err();
                    if tx.send(reply).is_err() || failed {
                        break;
                    }
                }
            })?;
        proc.landlock = match proc.read(Instant::now() + Duration::from_secs(10))?.0 {
            Message::Ready { landlock } => landlock,
            Message::Failure(reason) => return Err(io::Error::other(super::clean(&reason))),
            _ => return Err(io::Error::other("child handshake failed")),
        };
        Ok(proc)
    }
    fn read(&mut self, deadline: Instant) -> io::Result<Packet> {
        let reply = match self
            .replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(v) => v,
            Err(RecvTimeoutError::Disconnected) => Err(ErrorKind::BrokenPipe.into()),
            Err(RecvTimeoutError::Timeout) => Err(ErrorKind::TimedOut.into()),
        };
        if reply.is_err() {
            // No request IDs on this pipe. Once a reply is lost the next
            // exchange must never consume a late reply from the old session.
            self.commands = None;
            let _ = self.child.kill();
        }
        reply
    }
    pub fn exchange(&mut self, packet: Packet, deadline: Instant) -> io::Result<Packet> {
        let sender = self.commands.as_ref().ok_or(ErrorKind::BrokenPipe)?;
        if Instant::now() >= deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        sender
            .try_send(packet)
            .map_err(|_| io::Error::from(ErrorKind::BrokenPipe))?;
        self.read(deadline)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_retires_the_channel_and_discards_late_replies() {
        let (commands, requests) = mpsc::sync_channel(1);
        let (tx, replies) = mpsc::sync_channel(1);
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--list"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut process = Process {
            child,
            commands: Some(commands),
            replies,
            landlock: false,
        };
        let packet = || (Message::Ready { landlock: false }, Vec::new());
        assert_eq!(
            process
                .exchange(packet(), Instant::now())
                .err()
                .unwrap()
                .kind(),
            ErrorKind::TimedOut
        );
        assert!(requests.try_recv().is_err());
        assert_eq!(
            process.read(Instant::now()).err().unwrap().kind(),
            ErrorKind::TimedOut
        );
        tx.send(Ok(packet())).unwrap();
        assert_eq!(
            process
                .exchange(packet(), Instant::now() + Duration::from_secs(5))
                .err()
                .unwrap()
                .kind(),
            ErrorKind::BrokenPipe
        );
        assert!(requests.try_recv().is_err());
    }
}
