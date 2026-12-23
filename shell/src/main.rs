//! Lodestone test host: renders a page to a PNG or shows it in a window.
//!
//! This is a local test tool, not a browser. It enables `file:` URLs
//! (`EngineConfig::allow_file_urls`) because loading local fixtures is its whole
//! purpose; an embedder that loads untrusted content must not do that.
//!
//! The shell makes no network access unless it is started with `--allow-network`: only then does
//! it give the view an `HttpFetcher` (lode-net, feature `http-client`, compiled into this binary
//! and unused otherwise). Without the flag an http(s) URL is refused with a message.

mod bench;
mod cli;
mod cookie_file;
mod find;
mod gpu;
mod isolation;
mod timings;
mod window;

use std::process::ExitCode;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, Engine, EngineConfig, LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

use cli::{Command, Options};

/// Stack of the thread that runs the view with `--enable-javascript` (reserved, not committed).
const SCRIPT_STACK_BYTES: usize = 256 << 20;

/// Maximum height of a `--full-page` render, in device pixels.
const MAX_FULL_PAGE_HEIGHT: u32 = 16384;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(result) = isolation::child(&args) {
        return if result.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let options = match cli::parse(&args) {
        Ok(Command::Run(options)) => *options,
        Ok(Command::Help) => {
            print!("{}", cli::HELP);
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("lode-shell {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("lode-shell: {message}\nTry 'lode-shell --help'.");
            return ExitCode::FAILURE;
        }
    };
    // The script engine recurses on the native stack: with `--enable-javascript` everything
    // (view, parsing, scripts) runs on a thread with a large one (`EngineConfig::scripting`).
    let outcome = if options.isolated {
        isolation::run(&options)
    } else if options.enable_javascript && options.png.is_some() {
        std::thread::Builder::new()
            .stack_size(SCRIPT_STACK_BYTES)
            .spawn(move || run(&options))
            .map_err(|e| format!("cannot start the script thread: {e}"))
            .and_then(|t| {
                t.join()
                    .unwrap_or_else(|_| Err("the script thread panicked".into()))
            })
    } else {
        run(&options)
    };
    // The persistent cookies go back to `--cookie-file` however the run ended.
    let outcome = match (outcome, cookie_file::save()) {
        (Ok(()), Err(e)) => Err(e),
        (outcome, _) => outcome,
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("lode-shell: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options) -> Result<(), String> {
    if let Some(elements) = options.bench {
        let report = bench::run(
            elements,
            options.bench_iterations,
            options.width,
            options.height,
        )?;
        print!("{report}");
        return Ok(());
    }
    if let Some(bytes) = options.timings {
        let html = if options.target.is_empty() {
            timings::generate(bytes)
        } else {
            let url = cli::resolve_target(&options.target)?;
            let path = url
                .to_file_path()
                .map_err(|()| format!("--timings needs a file, not {url}"))?;
            std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?
        };
        let report = timings::run(
            &html,
            options.timings_iterations,
            options.width,
            options.height,
            options.resize_width,
        )?;
        print!("{report}");
        return Ok(());
    }
    let Some(out) = &options.png else {
        return window::run(options);
    };
    let mut view = load_view(options)?;
    pump_snapshot(&mut view, options)?;
    if options.readable && view.fit_reading() {
        eprintln!("reading zoom: {}", view.zoom());
        pump_snapshot(&mut view, options)?;
    }
    find::capture(options, |action| {
        find::apply(&mut view, action);
        view.pump(Instant::now());
        report_events(view.drain_events(), options.events)?;
        Ok(find::count(&view))
    })?;
    render_png(&mut view, options, out)
}

/// A window creates its scripted View on a large-stack worker. The native
/// event loop stays on the main thread on every platform.
fn load_view(options: &Options) -> Result<View, String> {
    let url = cli::resolve_target(&options.target)?;
    if !options.allow_network && matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "cannot load {url}: network access is off; pass --allow-network to load http(s) URLs"
        ));
    }
    // Local test host: allow file: URLs (see module docs).
    let engine = Engine::new(EngineConfig {
        allow_file_urls: true,
        system_fonts: options.system_fonts,
        scripting: options.enable_javascript,
        // Overlay scrollbars in the window; a `--png` render stays the page as laid out.
        show_scrollbars: options.png.is_none(),
        frame_pacing: true,
        ..Default::default()
    });
    let config = ViewConfig {
        width: options.width,
        height: options.height,
        scale_factor: options.scale,
    };
    let mut services = ViewServices::new(Box::new(AllowAll));
    if options.allow_network {
        // The fetcher lives in the view's services, so one jar is shared by every navigation
        // of this view.
        let mut fetcher = lode_net::HttpFetcher::new();
        if options.cookies {
            let jar = lode_net::CookieJar::new();
            if let Some(path) = &options.cookie_file {
                cookie_file::open(&jar, path)?;
            }
            fetcher = fetcher.with_cookie_jar(jar);
        }
        // The HTTP memory cache (RFC 9111, private, in memory) wraps the fetcher; `--no-cache`
        // leaves it out. The cookie jar sits below it, which is fine for one user.
        services.fetcher = if options.no_cache {
            Some(Arc::new(fetcher))
        } else {
            Some(Arc::new(lode_net::CachingFetcher::new(fetcher)))
        };
    }
    let mut view = engine.create_view_with(config, services);
    // Window loads run in pump(). A snapshot loads synchronously before pumping timers.
    view.set_load_mode(if options.png.is_some() {
        LoadMode::Immediate
    } else {
        LoadMode::Deferred
    });
    view.load_url(url.as_str());
    Ok(view)
}

/// Drain due work even without --wait. A repeating zero-delay timer cannot
/// hold a snapshot forever. A worker wake interrupts a wait for a later timer.
fn pump_snapshot(view: &mut View, options: &Options) -> Result<(), String> {
    let (wake, ready) = mpsc::sync_channel(1);
    view.set_waker(Arc::new(move || {
        let _ = wake.try_send(());
    }));
    let start = Instant::now();
    let deadline = start + Duration::from_millis(u64::from(options.wait_ms.unwrap_or(100)));
    loop {
        let status = view.pump(Instant::now());
        report_events(view.drain_events(), options.events)?;
        let now = Instant::now();
        if !options.enable_javascript || now >= deadline {
            break;
        }
        if ready.try_recv().is_ok() {
            continue;
        }
        let next = match status.next_wakeup {
            Some(t) => t,
            // Fetch and XHR do not delay LoadFinished or count as pending
            // subresources. Their workers can still wake us until --wait expires.
            None if options.allow_network || view.pending_subresources() > 0 => deadline,
            None => break,
        };
        if next <= now {
            continue;
        }
        if options.wait_ms.is_none() {
            break;
        }
        let until = next.min(deadline);
        if ready
            .recv_timeout(until.saturating_duration_since(now))
            .is_err()
            && next > deadline
        {
            break;
        }
    }
    Ok(())
}

/// Report the events of a pump. A failed navigation is an error in PNG mode.
pub(crate) fn report_events(events: Vec<ViewEvent>, print_all: bool) -> Result<(), String> {
    let mut failure = None;
    for event in events {
        if print_all {
            eprintln!("event: {event:?}");
        }
        match event {
            ViewEvent::TitleChanged { title: Some(title) } if !print_all => {
                eprintln!("title: {title}");
            }
            ViewEvent::Diagnostics {
                html_errors,
                css_errors,
            } if !print_all => {
                eprintln!("diagnostics: {html_errors} HTML error(s), {css_errors} CSS error(s)");
            }
            ViewEvent::Console { level, message } if !print_all => {
                eprintln!("console.{}: {message}", format!("{level:?}").to_lowercase());
            }
            ViewEvent::ScriptError { message } if !print_all => {
                eprintln!("script error: {message}");
            }
            ViewEvent::LoadFailed { url, error, .. } => {
                failure = Some(format!("failed to load {url}: {error}"));
            }
            _ => {}
        }
    }
    failure.map_or(Ok(()), Err)
}

fn render_png(view: &mut View, options: &Options, out: &std::path::Path) -> Result<(), String> {
    if options.full_page {
        let scale = view.viewport().scale_factor;
        let device_height = (view.document_height() * scale).ceil() as u32;
        let height = device_height.clamp(options.height, MAX_FULL_PAGE_HEIGHT.max(options.height));
        view.resize(ViewConfig {
            width: options.width,
            height,
            scale_factor: scale,
        });
        view.drain_events();
    }
    let png = view.render().to_png();
    std::fs::write(out, png).map_err(|e| format!("cannot write {}: {e}", out.display()))
}
