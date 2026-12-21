//! Present only broker-composed RGBA. No GPU handles or commands cross IPC.
//! Keep adapter startup, uploads and vsync off the window thread.
use super::Buffer;
use lode_gpu::{Compositor, GpuContext, Presented};
use lodestone::Frame;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use winit::{dpi::PhysicalSize, window::Window};

pub(super) enum Presenter {
    Cpu(Box<Buffer>),
    Gpu(Worker),
}

struct Work {
    frame: Frame,
    size: PhysicalSize<u32>,
}

// One frame in flight, one pending. Recycle the previous allocation instead
// of retaining a backlog when the display is slower than the renderer.
#[derive(Default)]
struct Slot {
    pending: Option<Work>,
    spare: Option<Frame>,
}

impl Slot {
    fn replace(&mut self, frame: &mut Frame, size: PhysicalSize<u32>) {
        let reuse = self
            .pending
            .take()
            .map(|w| w.frame)
            .or_else(|| self.spare.take())
            .unwrap_or_else(|| Frame {
                width: 0,
                height: 0,
                rgba: vec![],
            });
        self.pending = Some(Work {
            frame: std::mem::replace(frame, reuse),
            size,
        });
    }
}

pub(super) struct Worker {
    slot: Arc<Mutex<Slot>>,
    signal: Option<mpsc::SyncSender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn start(window: Arc<Window>, events: bool) -> std::io::Result<Self> {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let mailbox = slot.clone();
        let (signal, rx) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("lode-present".into())
            .spawn(move || {
                // Some backends panic during initialization or device loss.
                // Unwind the entire GPU state before handing the window to CPU.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    present(&window, events, &mailbox, &rx)
                }));
                let error = match result {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => e,
                    Err(_) => "GPU backend panicked".into(),
                };
                eprintln!("GPU unavailable ({error}), using isolated CPU display");
                drop(rx);
                window.request_redraw();
            })?;
        Ok(Self {
            slot,
            signal: Some(signal),
            thread: Some(thread),
        })
    }

    fn submit(&self, frame: &mut Frame, size: PhysicalSize<u32>) -> bool {
        // Signal under the lock so disconnect leaves the caller's frame
        // intact and a woken consumer sees the newly published frame.
        let mut slot = self.slot.lock().unwrap();
        match self.signal.as_ref().unwrap().try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => {
                slot.replace(frame, size);
                true
            }
            Err(mpsc::TrySendError::Disconnected(())) => false,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.signal.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn present(
    window: &Arc<Window>,
    events: bool,
    mailbox: &Mutex<Slot>,
    rx: &mpsc::Receiver<()>,
) -> Result<(), String> {
    let (device, mut surface) =
        GpuContext::for_window(Default::default(), window.clone()).map_err(|e| e.to_string())?;
    if events {
        eprintln!("isolated GPU: {:?}", device.adapter());
    }
    let mut compositor = Compositor::new(Arc::new(device)).map_err(|e| e.to_string())?;
    while rx.recv().is_ok() {
        let Some(Work { frame, size }) = mailbox.lock().unwrap().pending.take() else {
            continue;
        };
        if size.width.max(size.height) > compositor.gpu().max_texture_size() {
            return Err("window exceeds the device texture limit".into());
        }
        let vp = compositor
            .upload_bitmap(frame.width, frame.height, &frame.rgba)
            .map_err(|e| e.to_string())?;
        mailbox.lock().unwrap().spare = Some(frame);
        surface.resize(&compositor, size.width, size.height);
        let shown = surface
            .present(&mut compositor, vp)
            .map_err(|e| e.to_string())?;
        if retry(shown)? {
            // The swapchain can be temporarily unavailable while resizing.
            std::thread::sleep(std::time::Duration::from_millis(32));
            window.request_redraw();
        }
    }
    Ok(())
}

fn retry(result: Presented) -> Result<bool, String> {
    match result {
        Presented::Skipped => Ok(true),
        Presented::Shown(d) if d.stale || d.holes != 0 || !d.missing.is_empty() => {
            Err("incomplete GPU frame".into())
        }
        Presented::Shown(_) => Ok(false),
    }
}

impl Presenter {
    pub(super) fn new(win: Arc<Window>, gpu: bool, events: bool) -> Result<Self, String> {
        if gpu {
            match Worker::start(win.clone(), events) {
                Ok(worker) => return Ok(Self::Gpu(worker)),
                Err(e) => eprintln!("GPU worker unavailable ({e}), using isolated CPU display"),
            }
        }
        if events {
            eprintln!("isolated CPU display");
        }
        Self::cpu(win)
    }

    fn cpu(win: Arc<Window>) -> Result<Self, String> {
        let ctx = softbuffer::Context::new(win.clone()).map_err(|e| e.to_string())?;
        Ok(Self::Cpu(Box::new(
            softbuffer::Surface::new(&ctx, win).map_err(|e| e.to_string())?,
        )))
    }

    pub(super) fn draw(&mut self, win: &Arc<Window>, frame: &mut Frame) -> Result<(), String> {
        let size = win.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        if let Self::Gpu(worker) = self {
            if worker.submit(frame, size) {
                return Ok(());
            }
            // The worker has released its surface. Use the same composed
            // bitmap immediately, with no tab restart or replay of input.
            *self = Self::cpu(win.clone())?;
        }
        if let Self::Cpu(surface) = self {
            crate::window::blit(surface, size, frame);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(value: u8) -> Frame {
        Frame {
            width: 1,
            height: 1,
            rgba: vec![value; 4],
        }
    }
    #[test]
    fn newest_frame_and_resize_win_without_growing_the_queue() {
        let mut slot = Slot::default();
        for n in 1..=128u8 {
            slot.replace(&mut frame(n), PhysicalSize::new(n.into(), 2));
        }
        let work = slot.pending.unwrap();
        assert_eq!(work.frame.rgba, [128; 4]);
        assert_eq!(work.size.width, 128);
    }
    #[test]
    fn lost_worker_preserves_the_frame_for_software_display() {
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = Worker {
            slot: Default::default(),
            signal: Some(tx),
            thread: None,
        };
        let mut output = frame(5);
        assert!(worker.submit(&mut output, PhysicalSize::new(1, 1)));
        drop(rx);
        let mut current = frame(6);
        assert!(!worker.submit(&mut current, PhysicalSize::new(1, 1)));
        assert_eq!(current.rgba, [6; 4]);
    }
    #[test]
    fn only_transient_surface_loss_requests_a_retry() {
        let shown = |stale, holes| {
            Presented::Shown(lode_gpu::Drawn {
                missing: vec![],
                holes,
                stale,
            })
        };
        assert!(retry(Presented::Skipped).unwrap());
        assert!(!retry(shown(false, 0)).unwrap());
        assert!(retry(shown(false, 1)).is_err());
        assert!(retry(shown(true, 0)).is_err());
    }
}
