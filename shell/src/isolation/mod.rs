//! Opt-in multiprocess shell. One fresh renderer per top-level navigation
//! across origins. The broker owns all navigation, paths and process handles.
mod broker;
mod fonts;
mod mcp;
mod network;
mod renderer;
mod service;
mod tip;
mod window;
use crate::cli::{self, Options};
use broker::{Session, Settings, Source};
use lode_ipc::{MAX_BODY, Message, Size};
use lode_net::AddressSpace;
use lodestone::Url;
use std::io::{self, Read};
use std::time::{Duration, Instant};

pub(super) fn child(args: &[String]) -> Option<io::Result<()>> {
    match args {
        [op] if op == "--renderer-process" => Some(renderer::serve()),
        [op, allow, origin] if op == "--network-service" && allow == "--allow-network" => {
            Some(service::serve(origin, None))
        }
        [op, allow, origin, space] if op == "--network-service" && allow == "--allow-network" => {
            let space = match space.as_str() {
                "--public" => AddressSpace::Public,
                "--private" => AddressSpace::Private,
                _ => return None,
            };
            Some(service::serve(origin, Some(space)))
        }
        [op, allow, origin] if op == "--foreign-service" && allow == "--allow-network" => {
            Some(service::serve_foreign(origin, false))
        }
        [op, allow, origin] if op == "--kin-service" && allow == "--allow-network" => {
            Some(service::serve_foreign(origin, true))
        }
        _ => None,
    }
}
impl Source {
    fn resolve(options: &Options) -> io::Result<Self> {
        if options.mcp && options.target.is_empty() {
            return Ok(window::start_page());
        }
        let url = cli::resolve_target(&options.target).map_err(io::Error::other)?;
        if url.scheme() == "file" {
            let path = url
                .to_file_path()
                .map_err(|_| io::Error::other("invalid local file"))?;
            let file = std::fs::File::open(path)?;
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("expected regular HTML file"));
            }
            let mut data = Vec::new();
            file.take(MAX_BODY as u64 + 1).read_to_end(&mut data)?;
            if data.len() > MAX_BODY {
                return Err(io::Error::other("local HTML exceeds 16 MiB"));
            }
            // No directory capability and no disclosure of the host path.
            return Ok(Self {
                url: Url::parse("file:///document.html").unwrap(),
                local: Some(data),
                foreign: false,
                within: None,
                referrer: None,
                post: None,
            });
        }
        Self::remote(url, options.allow_network)
    }
}
impl Settings {
    fn from_options(o: &Options) -> io::Result<Self> {
        Ok(Self {
            downloads: o.download_dir.is_some(),
            fonts: if o.system_fonts {
                let files = fonts::snapshot();
                if files.is_empty() {
                    eprintln!("No public system fonts available, using bundled fonts");
                } else if o.events {
                    let bytes = files.iter().map(Vec::len).sum::<usize>();
                    eprintln!(
                        "isolated font snapshot: {} files, {bytes} bytes",
                        files.len()
                    );
                }
                files.into()
            } else {
                Default::default()
            },
            remote: o.remote_frames,
            executable: std::env::current_exe()?,
            size: Size {
                width: o.width,
                height: o.height,
                scale: o.scale,
            },
            scripts: o.enable_javascript,
            events: o.events,
            full: o.full_page,
            window: o.png.is_none(),
            wake: {
                let waiting = std::thread::current();
                std::sync::Arc::new(move || waiting.unpark())
            },
            network: o.allow_network,
            cookies: if o.allow_network {
                let jar = lode_net::CookieJar::new();
                if let Some(path) = &o.cookie_file {
                    crate::cookie_file::open(&jar, path).map_err(io::Error::other)?;
                }
                Some(jar)
            } else {
                None
            },
        })
    }
}
pub(super) fn run(options: &Options) -> Result<(), String> {
    let source = Source::resolve(options).map_err(|e| e.to_string())?;
    let settings = Settings::from_options(options).map_err(|e| e.to_string())?;
    if let Some(path) = &options.png {
        let started = Instant::now();
        let mut first = None;
        let mut sampled = None;
        let mut s = Session::new(source, settings).map_err(|e| e.to_string())?;
        // The first Update can precede asynchronous image decoding. Wait
        // for resources, not perpetual timers. Explicit --wait still wins.
        let deadline =
            Instant::now() + Duration::from_millis(options.wait_ms.unwrap_or(5000).into());
        while (options.wait_ms.is_some() || s.pending)
            && Instant::now() < deadline
            && let Some(delay) = s.next
        {
            // The ordinary PNG path takes only a final frame. During an
            // opt-in measurement, also sample while resources are pending.
            // Never make more than one extra request per display interval.
            if options.measure_paint
                && first.is_none()
                && !s.quiet
                && sampled.is_none_or(|at: Instant| at.elapsed() >= Duration::from_micros(16_667))
            {
                sampled = Some(Instant::now());
                drop(s.frame().map_err(|e| e.to_string())?);
                let elapsed = started.elapsed();
                if s.contentful_paint().map_err(|e| e.to_string())? {
                    first = Some(elapsed);
                }
            }
            std::thread::park_timeout(
                delay.min(deadline.saturating_duration_since(Instant::now())),
            );
            s.step(Message::Tick).map_err(|e| e.to_string())?;
        }
        if options.readable {
            s.step(Message::FitReading).map_err(|e| e.to_string())?;
            let limit = Instant::now() + Duration::from_secs(5);
            while s.pending
                && Instant::now() < limit
                && let Some(delay) = s.next
            {
                std::thread::park_timeout(
                    delay.min(limit.saturating_duration_since(Instant::now())),
                );
                s.step(Message::Tick).map_err(|e| e.to_string())?;
            }
        }
        crate::find::capture(options, |action| {
            s.step(Message::Find(action)).map_err(|e| e.to_string())?;
            Ok(s.find)
        })?;
        // Only a checked raw frame crosses IPC. Encoding and choosing the
        // output file are exclusively the broker's operations.
        let mut frame = s.frame().map_err(|e| e.to_string())?;
        if options.measure_paint {
            let elapsed = started.elapsed();
            if s.contentful_paint().map_err(|e| e.to_string())? {
                first.get_or_insert(elapsed);
            }
            let status = s
                .document_status()
                .map_or_else(|| "null".to_string(), |code| code.to_string());
            let us = first.map_or_else(|| "null".to_string(), |t| t.as_micros().to_string());
            println!(
                r#"{{"first_contentful_paint_us":{us},"http_status":{status},"pending":{}}}"#,
                s.pending
            );
        }
        if options.gpu {
            use lode_gpu::{Compositor, GpuContext, GpuOptions};
            let gpu = GpuContext::new(GpuOptions::default()).map_err(|e| e.to_string())?;
            if options.events {
                eprintln!("isolated GPU: {:?}", gpu.adapter());
            }
            let mut compositor =
                Compositor::new(std::sync::Arc::new(gpu)).map_err(|e| e.to_string())?;
            let vp = compositor
                .upload_bitmap(frame.width, frame.height, &frame.rgba)
                .map_err(|e| e.to_string())?;
            let output = compositor.composite(vp).map_err(|e| e.to_string())?;
            if output.stale || !output.missing.is_empty() {
                return Err("incomplete GPU frame".into());
            }
            frame.rgba = output.frame.rgba;
        }
        std::fs::write(path, frame.to_png()).map_err(|e| e.to_string())
    } else {
        window::run(
            source,
            settings,
            options.gpu,
            options.download_dir.as_deref(),
            options.mcp,
        )
    }
}
