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
    commands: SyncSender<Packet>,
    replies: Receiver<io::Result<Packet>>,
    pub landlock: bool,
}
/// A child with an empty environment and private pipes.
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
        let mut child = command(executable, args).spawn()?;
        let mut input = child.stdout.take().unwrap();
        let mut output = child.stdin.take().unwrap();
        let (commands, rx) = mpsc::sync_channel::<Packet>(1);
        let (tx, replies) = mpsc::sync_channel(1);
        let mut proc = Self {
            child,
            commands,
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
        match self
            .replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(v) => v,
            Err(RecvTimeoutError::Disconnected) => Err(ErrorKind::BrokenPipe.into()),
            Err(RecvTimeoutError::Timeout) => {
                let _ = self.child.kill();
                Err(ErrorKind::TimedOut.into())
            }
        }
    }
    pub fn exchange(&mut self, packet: Packet, deadline: Instant) -> io::Result<Packet> {
        self.commands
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
