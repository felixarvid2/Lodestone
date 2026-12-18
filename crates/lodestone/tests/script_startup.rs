//! What starting a script context costs: one page context, and a page with 16 `srcdoc` frames
//! (each its own context), every document with a trivial script. Ignored; run in release:
//!
//! ```text
//! cargo test --release -p lodestone --test integration script_startup:: -- --ignored --nocapture
//! ```
//!
//! Under callgrind, `--toggle-collect='*measured_startup*'` selects the measured loads (see
//! `docs/ENGINE_TESTING.md`).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// Loads `html` until `LoadFinished` and returns the console lines.
fn load(html: &str) -> Vec<String> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[("Content-Type", "text/html")], html.as_bytes());
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v: View = e.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    // Generous: under callgrind a debug build of the 16-frame load takes minutes.
    let deadline = Instant::now() + Duration::from_secs(1200);
    let mut lines = Vec::new();
    loop {
        v.pump(Instant::now());
        let events = v.drain_events();
        let done = events
            .iter()
            .any(|e| matches!(e, ViewEvent::LoadFinished { .. }));
        lines.extend(events.into_iter().filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        }));
        if done && v.pending_subresources() == 0 {
            return lines;
        }
        assert!(Instant::now() < deadline, "the page did not finish loading");
        std::thread::yield_now();
    }
}

#[inline(never)]
fn measured_startup_single() -> Vec<String> {
    load("<script>console.log(1)</script>")
}

#[inline(never)]
fn measured_startup_frames(frames: usize) -> Vec<String> {
    let frame = "<iframe srcdoc=\"<script>console.log(1)</script>\"></iframe>";
    load(&format!(
        "<script>console.log(0)</script>{}",
        frame.repeat(frames)
    ))
}

#[test]
#[ignore = "measurement; run in release with --ignored --nocapture"]
fn measure_script_context_startup() {
    big_stack(|| {
        // Warm up (font tables, lazily built statics) outside the timed loads.
        assert_eq!(measured_startup_single(), ["1"]);
        let runs = std::env::var("LODE_MEASURE_RUNS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(5usize);
        let mut single = Vec::new();
        let mut frames = Vec::new();
        for _ in 0..runs {
            let t = Instant::now();
            assert_eq!(measured_startup_single(), ["1"]);
            single.push(t.elapsed());
            let t = Instant::now();
            let lines = measured_startup_frames(16);
            frames.push(t.elapsed());
            assert_eq!(lines.len(), 17, "{lines:?}");
        }
        single.sort();
        frames.sort();
        eprintln!(
            "one page context: median {:?} (min {:?}); 16 srcdoc frames: median {:?} (min {:?})",
            single[runs / 2],
            single[0],
            frames[runs / 2],
            frames[0]
        );
    });
}
