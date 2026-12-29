//! Timers and the frame loop (decision D16, "timers and the frame loop"): `setTimeout`,
//! `setInterval`, `queueMicrotask`, `requestAnimationFrame`, `performance.now()` and unhandled
//! promise rejections run from `View::pump` on the clock of the `now` the embedder passes. The
//! tests pass explicit `Instant`s and never sleep. Every test runs its body on a thread with a
//! 256 MiB stack (the JavaScript parser and VM recurse on the native stack).

use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, Engine, EngineConfig, Frame, PumpStatus, Url, View, ViewConfig, ViewEvent,
};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn view(scripting: bool) -> View {
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    )
}

fn url() -> Url {
    Url::parse("https://a.test/").unwrap()
}

/// A view that loaded `html` (events of the load are dropped).
fn load(html: &str) -> View {
    let mut v = view(true);
    v.load_html(html, url());
    v.drain_events();
    v
}

/// A 50 px red `#a` box, then `rest`.
fn page(rest: &str) -> String {
    format!(
        "<body style='margin:0'><div id=a style='height:50px;background:red'></div>{rest}</body>"
    )
}

const TO_BLUE: &str =
    "document.getElementById('a').setAttribute('style','height:50px;background:blue')";

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn is(f: &Frame, want: [u8; 4]) -> bool {
    px(f, 10, 10)
        .iter()
        .zip(want)
        .all(|(a, b)| a.abs_diff(b) <= 2)
}

fn console(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn errors(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ScriptError { message } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// Pumps at `now` and returns the status and the console messages and errors of that turn.
fn pump(v: &mut View, now: Instant) -> (PumpStatus, Vec<String>, Vec<String>) {
    let status = v.pump(now);
    let events = v.drain_events();
    (status, console(&events), errors(&events))
}

/// Like [`pump`], but pumps again at the same `now` while the engine reports work left over
/// from a cut-short pump (`next_wakeup == Some(now)`): a pump starts script tasks for at most
/// about 16 ms of wall-clock time, which a loaded machine can use up after the first task. The
/// messages and errors of all those pumps are returned in order. Not for pages with
/// `requestAnimationFrame` callbacks (their frames keep `next_wakeup` at `now`).
pub(super) fn pump_all(v: &mut View, now: Instant) -> (PumpStatus, Vec<String>, Vec<String>) {
    let (mut log, mut errs) = (Vec::new(), Vec::new());
    for _ in 0..1000 {
        let (status, l, e) = pump(v, now);
        log.extend(l);
        errs.extend(e);
        if status.next_wakeup != Some(now) {
            return (status, log, errs);
        }
    }
    panic!("still work due after 1000 pumps at the same time");
}

fn invalidated(events: &[ViewEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, ViewEvent::FrameInvalidated))
}

// ---- timers ----

#[test]
fn a_timer_runs_only_once_pump_reaches_its_time_and_its_change_is_painted() {
    big_stack(|| {
        let mut v = load(&page(&format!(
            "<script>setTimeout(function () {{ {TO_BLUE} }}, 100)</script>"
        )));
        let t0 = Instant::now();
        // The first pump is the page's time origin.
        let status = v.pump(t0);
        assert_eq!(status.next_wakeup, Some(t0 + ms(100)));
        v.drain_events();
        assert!(is(&v.render(), RED));
        v.pump(t0 + ms(99));
        v.drain_events();
        assert!(is(&v.render(), RED), "not yet due at +99 ms");
        let status = v.pump(t0 + ms(100));
        // The same pump restyled, laid out and painted what the timer changed.
        assert!(status.wants_frame);
        let events = v.drain_events();
        assert!(invalidated(&events), "{events:?}");
        let counters = v.debug_counters();
        assert!(is(&v.render(), BLUE));
        assert_eq!(
            v.debug_counters().display_list_builds,
            counters.display_list_builds,
            "render did not build another display list"
        );
        // A timeout fires once; nothing is left to wait for.
        let status = v.pump(t0 + ms(500));
        assert_eq!(status.next_wakeup, None);
    });
}

#[test]
fn next_wakeup_is_the_earliest_timer_and_follows_clears() {
    big_stack(|| {
        let mut v = load(
            "<script>var a = setTimeout(function () {}, 300); setTimeout(function () {}, 200);\
             var c = setTimeout(function () {}, 50); clearTimeout(c);</script>",
        );
        let t0 = Instant::now();
        assert_eq!(v.pump(t0).next_wakeup, Some(t0 + ms(200)));
        assert_eq!(v.pump(t0 + ms(200)).next_wakeup, Some(t0 + ms(300)));
        assert_eq!(v.pump(t0 + ms(300)).next_wakeup, None);
    });
}

#[test]
fn the_page_clock_starts_at_the_first_pump_and_never_goes_backwards() {
    big_stack(|| {
        let mut v = load("<script>setTimeout(function () { console.log('t') }, 100)</script>");
        let t0 = Instant::now() + ms(1000);
        v.pump(t0);
        // An earlier `now` counts as the origin: the timer is not early.
        let (_, log, _) = pump(&mut v, t0 - ms(500));
        assert!(log.is_empty());
        let (_, log, _) = pump(&mut v, t0 + ms(100));
        assert_eq!(log, ["t"]);
    });
}

#[test]
fn timers_microtasks_and_tasks_run_in_order() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            "<script>\
             setTimeout(function () { console.log('t10'); Promise.resolve().then(function () { console.log('t10-micro') }) }, 10);\
             setTimeout(function () { console.log('t0') }, 0);\
             setTimeout(function () { console.log('t5-first') }, 5);\
             setTimeout(function () { console.log('t5-second') }, 5);\
             setTimeout(function () { console.log('t4-arg:' + [].slice.call(arguments).join()) }, 4, 'x', 'y');\
             Promise.resolve().then(function () { console.log('promise') });\
             queueMicrotask(function () { console.log('microtask') });\
             console.log('sync');\
             </script>",
            url(),
        );
        let load_events = v.drain_events();
        assert_eq!(console(&load_events), ["sync", "promise", "microtask"]);
        let t0 = Instant::now();
        // The first pump is the origin: only the timer with delay 0 is due.
        assert_eq!(pump(&mut v, t0).1, ["t0"]);
        // All four are due at +50 ms, but may take more than one pump (see `pump_all`).
        let (_, log, errs) = pump_all(&mut v, t0 + ms(50));
        // Earliest first, equal times in creation order, and a timer's promise job runs before
        // the next timer.
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(
            log,
            ["t4-arg:x,y", "t5-first", "t5-second", "t10", "t10-micro"]
        );
    });
}

#[test]
fn a_timer_set_by_a_timer_runs_at_its_own_time() {
    big_stack(|| {
        let mut v = load(
            "<script>setTimeout(function () { console.log('outer');\
             setTimeout(function () { console.log('inner') }, 50) }, 100)</script>",
        );
        let t0 = Instant::now();
        v.pump(t0);
        let (status, log, _) = pump(&mut v, t0 + ms(100));
        assert_eq!(log, ["outer"]);
        assert_eq!(status.next_wakeup, Some(t0 + ms(150)));
        let (_, log, _) = pump(&mut v, t0 + ms(149));
        assert!(log.is_empty());
        let (_, log, _) = pump(&mut v, t0 + ms(150));
        assert_eq!(log, ["inner"]);
    });
}

#[test]
fn set_interval_repeats_until_it_is_cleared() {
    big_stack(|| {
        let mut v = load(
            "<script>var n = 0; var id = setInterval(function () { n++; console.log('tick ' + n);\
             if (n == 3) clearInterval(id); }, 10)</script>",
        );
        let t0 = Instant::now();
        let (status, log, _) = pump(&mut v, t0);
        assert!(log.is_empty());
        assert_eq!(status.next_wakeup, Some(t0 + ms(10)));
        let (status, log, _) = pump(&mut v, t0 + ms(10));
        assert_eq!(log, ["tick 1"]);
        assert_eq!(status.next_wakeup, Some(t0 + ms(20)));
        // A pump that is late runs one tick, not the ones it missed.
        let (status, log, _) = pump(&mut v, t0 + ms(100));
        assert_eq!(log, ["tick 2"]);
        assert_eq!(status.next_wakeup, Some(t0 + ms(110)));
        let (status, log, _) = pump(&mut v, t0 + ms(110));
        assert_eq!(log, ["tick 3"]);
        assert_eq!(
            status.next_wakeup, None,
            "the callback cleared the interval"
        );
        let (_, log, _) = pump(&mut v, t0 + ms(1000));
        assert!(log.is_empty());
    });
}

#[test]
fn clear_timeout_cancels_a_timer_before_it_fires() {
    big_stack(|| {
        let mut v = load(
            "<script>var t = setTimeout(function () { console.log('no') }, 10);\
             setTimeout(function () { clearTimeout(t); console.log('cleared') }, 5);\
             var u = setTimeout(function () { console.log('also no') }, 10); clearInterval(u);</script>",
        );
        let t0 = Instant::now();
        v.pump(t0);
        let (_, log, _) = pump(&mut v, t0 + ms(20));
        assert_eq!(log, ["cleared"]);
    });
}

#[test]
fn window_timer_functions_are_the_globals() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            "<script>console.log(String(window.setTimeout === setTimeout &&\
             window.setInterval === setInterval && window.clearTimeout === clearTimeout &&\
             window.requestAnimationFrame === requestAnimationFrame &&\
             window.cancelAnimationFrame === cancelAnimationFrame &&\
             window.queueMicrotask === queueMicrotask && window.performance === performance))</script>",
            url(),
        );
        assert_eq!(console(&v.drain_events()), ["true"]);
    });
}

#[test]
fn a_pump_runs_at_most_100_tasks_and_the_rest_waits_for_the_next_one() {
    big_stack(|| {
        let mut v = load(
            "<script>for (var i = 0; i < 250; i++) setTimeout(function () { console.log('t') }, 0)</script>",
        );
        let t0 = Instant::now();
        let (status, log, _) = pump(&mut v, t0);
        // At most 100 tasks, fewer when the 16 ms budget is up first (a debug build).
        assert!((1..=100).contains(&log.len()), "{}", log.len());
        assert_eq!(
            status.next_wakeup,
            Some(t0),
            "work is left: pump again at once"
        );
        let mut total = log.len();
        let mut pumps = 1;
        loop {
            let (status, log, _) = pump(&mut v, t0);
            assert!(log.len() <= 100);
            total += log.len();
            pumps += 1;
            if status.next_wakeup.is_none() {
                break;
            }
            assert_eq!(status.next_wakeup, Some(t0));
        }
        assert_eq!(total, 250);
        assert!(pumps >= 3, "{pumps} pumps");
    });
}

#[test]
fn a_pump_stops_starting_tasks_after_its_time_budget() {
    big_stack(|| {
        // Each timer burns 25 ms of wall-clock time, more than the 16 ms budget of a pump, so a
        // pump runs exactly one and leaves the rest.
        let mut v = load(
            "<script>for (var i = 0; i < 4; i++) setTimeout(function () {\
             var s = Date.now(); while (Date.now() - s < 25) {} console.log('burned') }, 0)</script>",
        );
        let t0 = Instant::now();
        for left in [3, 2, 1, 0] {
            let (status, log, errs) = pump(&mut v, t0);
            assert_eq!(log, ["burned"], "{errs:?}");
            assert_eq!(status.next_wakeup, (left > 0).then_some(t0));
        }
    });
}

#[test]
fn a_timer_that_mutates_the_dom_reaches_the_frame_of_the_same_pump() {
    big_stack(|| {
        let mut v = load(&page(&format!(
            "<script>setTimeout(function () {{ {TO_BLUE} }}, 0)</script>"
        )));
        let before = v.debug_counters();
        let t0 = Instant::now();
        let status = v.pump(t0);
        assert!(status.wants_frame);
        assert!(is(&v.render(), BLUE));
        let after = v.debug_counters();
        assert!(
            after.restyles + after.incremental_restyles + after.paint_only_updates
                > before.restyles + before.incremental_restyles + before.paint_only_updates
        );
    });
}

#[test]
fn stop_does_not_stop_timers() {
    big_stack(|| {
        let mut v =
            load("<script>setTimeout(function () { console.log('still runs') }, 10)</script>");
        let t0 = Instant::now();
        v.pump(t0);
        v.stop();
        v.drain_events();
        let (_, log, _) = pump(&mut v, t0 + ms(10));
        assert_eq!(log, ["still runs"]);
    });
}

#[test]
fn timers_of_a_page_stop_after_navigation() {
    big_stack(|| {
        let mut v = load(
            "<script>setInterval(function () { console.log('old') }, 5);\
             setTimeout(function () { console.log('old timeout') }, 50)</script>",
        );
        let t0 = Instant::now();
        let (_, log, _) = pump(&mut v, t0);
        assert!(log.is_empty());
        let (_, log, _) = pump(&mut v, t0 + ms(5));
        assert_eq!(log, ["old"]);
        v.load_html(
            "<script>setTimeout(function () { console.log('new') }, 10)</script>",
            Url::parse("https://b.test/").unwrap(),
        );
        v.drain_events();
        // The new page has its own origin: its timer is due 10 ms after its first pump.
        let t1 = t0 + ms(1000);
        let (status, log, _) = pump(&mut v, t1);
        assert!(log.is_empty());
        assert_eq!(status.next_wakeup, Some(t1 + ms(10)));
        let (status, log, _) = pump(&mut v, t1 + ms(10));
        assert_eq!(log, ["new"], "nothing of the old page ran");
        assert_eq!(status.next_wakeup, None);
        let (_, log, _) = pump(&mut v, t1 + ms(5000));
        assert!(log.is_empty());
    });
}

#[test]
fn navigating_to_a_page_without_scripts_drops_the_old_timers() {
    big_stack(|| {
        let mut v = load("<script>setInterval(function () { console.log('old') }, 5)</script>");
        let t0 = Instant::now();
        v.pump(t0);
        v.load_html("<p>no script</p>", url());
        v.drain_events();
        let (status, log, errs) = pump(&mut v, t0 + ms(100));
        assert!(log.is_empty() && errs.is_empty());
        assert_eq!(status.next_wakeup, None);
    });
}

#[test]
fn with_scripting_off_nothing_is_scheduled() {
    let mut v = view(false);
    v.load_html(
        "<script>setTimeout(function () { console.log('x') }, 0); requestAnimationFrame(function () {})</script>",
        url(),
    );
    v.drain_events();
    let t0 = Instant::now();
    let status = v.pump(t0);
    assert_eq!(status.next_wakeup, None);
    let events = v.drain_events();
    assert!(
        console(&events).is_empty() && errors(&events).is_empty(),
        "{events:?}"
    );
    assert_eq!(v.pump(t0 + ms(1000)).next_wakeup, None);
}

#[test]
fn a_scripted_page_without_timers_wants_no_wakeup() {
    big_stack(|| {
        let mut v = load("<script>var x = 1</script>");
        assert_eq!(v.pump(Instant::now()).next_wakeup, None);
    });
}

// ---- runaways and errors ----

#[test]
fn a_runaway_timer_ends_scripting_for_the_page() {
    big_stack(|| {
        let mut v = load(
            "<script>setTimeout(function () { console.log('before'); while (true) {} }, 10);\
             setTimeout(function () { console.log('must not run') }, 20);\
             setInterval(function () { console.log('must not run either') }, 30)</script>",
        );
        let t0 = Instant::now();
        v.pump(t0);
        let started = Instant::now();
        let (status, log, errs) = pump(&mut v, t0 + ms(10));
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        assert_eq!(log, ["before"]);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0].starts_with("script stopped:")
                && errs[0].ends_with("scripting is disabled for this page"),
            "{}",
            errs[0]
        );
        assert_eq!(status.next_wakeup, None);
        let (status, log, errs) = pump(&mut v, t0 + ms(100));
        assert!(log.is_empty() && errs.is_empty());
        assert_eq!(status.next_wakeup, None);
    });
}

#[test]
fn a_runaway_animation_frame_callback_ends_scripting_for_the_page() {
    big_stack(|| {
        let mut v = load(
            "<script>requestAnimationFrame(function () { while (true) {} });\
             setInterval(function () { console.log('must not run') }, 10)</script>",
        );
        let t0 = Instant::now();
        let (status, log, errs) = pump(&mut v, t0);
        assert!(log.is_empty());
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0].ends_with("scripting is disabled for this page"),
            "{}",
            errs[0]
        );
        assert_eq!(status.next_wakeup, None);
        assert!(pump(&mut v, t0 + ms(100)).1.is_empty());
    });
}

#[test]
fn a_runaway_promise_chain_in_a_timer_ends_scripting() {
    big_stack(|| {
        let mut v = load(
            "<script>function f() { Promise.resolve().then(f); } setTimeout(f, 1);\
             setTimeout(function () { console.log('must not run') }, 5)</script>",
        );
        let t0 = Instant::now();
        v.pump(t0);
        let (_, log, errs) = pump(&mut v, t0 + ms(1));
        assert!(log.is_empty());
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0].ends_with("scripting is disabled for this page"),
            "{}",
            errs[0]
        );
        assert!(pump(&mut v, t0 + ms(10)).1.is_empty());
    });
}

#[test]
fn an_error_in_a_timer_is_reported_and_other_timers_still_run() {
    big_stack(|| {
        let mut v = load(
            "<script>setTimeout(function () { throw new Error('boom') }, 1);\
             setTimeout(function () { null.x }, 2);\
             setTimeout(function () { console.log('fine') }, 3)</script>",
        );
        let t0 = Instant::now();
        v.pump(t0);
        // All three timers are due at +3 ms, but may take more than one pump (see `pump_all`).
        let (_, log, errs) = pump_all(&mut v, t0 + ms(3));
        assert_eq!(log, ["fine"]);
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(errs[0].contains("boom"), "{errs:?}");
        assert!(!errs[1].contains("disabled"), "{errs:?}");
    });
}

#[test]
fn errors_of_a_repeating_timer_are_capped() {
    big_stack(|| {
        let mut v = load("<script>setInterval(function () { throw 1 }, 10)</script>");
        let t0 = Instant::now();
        v.pump(t0);
        let mut all = Vec::new();
        for i in 1..=1100u64 {
            let (_, _, errs) = pump(&mut v, t0 + ms(i * 10));
            all.extend(errs);
        }
        assert_eq!(all.len(), 1001, "1000 errors and the note");
        assert_eq!(all[1000], "further script errors are dropped");
    });
}

// ---- microtasks and rejections ----

#[test]
fn queue_microtask_runs_after_the_script_in_order_with_promises() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            "<script>queueMicrotask(function () { console.log('q1') });\
             Promise.resolve().then(function () { console.log('p1') });\
             queueMicrotask(function () { console.log('q2') });\
             console.log('sync');\
             try { queueMicrotask(5) } catch (e) { console.log(e instanceof TypeError) }</script>",
            url(),
        );
        assert_eq!(
            console(&v.drain_events()),
            ["sync", "true", "q1", "p1", "q2"]
        );
    });
}

#[test]
fn an_unhandled_rejection_is_reported_and_a_handled_one_is_not() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            "<script>Promise.reject(new Error('lost'));\
             Promise.reject(new Error('handled')).catch(function () {});\
             var late = Promise.reject(new Error('late-handled'));\
             Promise.resolve().then(function () { late.catch(function () {}) });\
             (async function () { try { await Promise.reject(new Error('awaited')) } catch (e) {} })();\
             </script>",
            url(),
        );
        let errs = errors(&v.drain_events());
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].starts_with("Uncaught (in promise) "), "{}", errs[0]);
        assert!(errs[0].contains("lost"), "{}", errs[0]);
    });
}

#[test]
fn rejections_in_timers_and_frames_are_reported_when_the_task_ends() {
    big_stack(|| {
        let mut v = load(
            "<script>setTimeout(function () { Promise.reject(new Error('from timer')) }, 5);\
             setTimeout(function () { var p = Promise.reject(new Error('timer handled'));\
               queueMicrotask(function () { p.catch(function () {}) }) }, 6);\
             requestAnimationFrame(function () { Promise.reject('from frame') })</script>",
        );
        let t0 = Instant::now();
        let (_, _, errs) = pump(&mut v, t0);
        assert_eq!(errs, ["Uncaught (in promise) from frame"]);
        let (_, _, errs) = pump(&mut v, t0 + ms(10));
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].starts_with("Uncaught (in promise) ") && errs[0].contains("from timer"));
    });
}

#[test]
fn a_rejection_message_is_cut_like_other_messages() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html("<script>Promise.reject('x'.repeat(100000))</script>", url());
        let errs = errors(&v.drain_events());
        assert_eq!(errs.len(), 1);
        assert!(errs[0].len() <= 4096 + 4, "{}", errs[0].len());
    });
}

// ---- animation frames ----

#[test]
fn an_animation_frame_callback_runs_before_the_next_paint_once() {
    big_stack(|| {
        let mut v = load(&page(&format!(
            "<script>var n = 0; requestAnimationFrame(function (t) {{ n++; {TO_BLUE};\
             console.log(typeof t + ':' + n) }})</script>"
        )));
        let t0 = Instant::now();
        // `render` alone never runs a callback.
        assert!(is(&v.render(), RED));
        let (status, log, errs) = pump(&mut v, t0);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(log, ["number:1"]);
        assert!(status.wants_frame);
        // The frame callback ran before the display list was built: one pump, one paint.
        assert!(is(&v.render(), BLUE));
        assert_eq!(
            status.next_wakeup, None,
            "no callbacks left, no frame scheduled"
        );
        let (_, log, _) = pump(&mut v, t0 + ms(100));
        assert!(log.is_empty(), "a callback runs once");
    });
}

#[test]
fn a_nested_animation_frame_waits_for_the_following_frame() {
    big_stack(|| {
        let mut v = load(
            "<script>requestAnimationFrame(function () { console.log('outer');\
             requestAnimationFrame(function (t) { console.log('inner') }) })</script>",
        );
        let t0 = Instant::now();
        let (status, log, _) = pump(&mut v, t0);
        assert_eq!(log, ["outer"]);
        // 60 frames per second at most: the next frame may run 1/60 s later.
        let next = status.next_wakeup.expect("a frame is wanted");
        assert!(next > t0 && next <= t0 + ms(17), "{:?}", next - t0);
        let (_, log, _) = pump(&mut v, t0 + ms(5));
        assert!(log.is_empty(), "too early for another frame");
        let (status, log, _) = pump(&mut v, t0 + ms(17));
        assert_eq!(log, ["inner"]);
        assert_eq!(status.next_wakeup, None);
    });
}

#[test]
fn frames_are_paced_at_60_a_second_while_callbacks_are_queued() {
    big_stack(|| {
        let mut v = load(
            "<script>var frames = 0; var last = -1; var ok = true;\
             function f(t) { frames++; if (t < last) ok = false; last = t; requestAnimationFrame(f) }\
             requestAnimationFrame(f);\
             setTimeout(function () { console.log(frames + ':' + ok) }, 1000)</script>",
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        // The embedder pumps every millisecond.
        for i in 0..=1000u64 {
            log.extend(pump(&mut v, t0 + ms(i)).1);
        }
        assert_eq!(log.len(), 1);
        let (frames, ok) = log[0].split_once(':').unwrap();
        let frames: u32 = frames.parse().unwrap();
        assert!((58..=61).contains(&frames), "{frames} frames in one second");
        assert_eq!(ok, "true", "timestamps never decrease");
    });
}

#[test]
fn cancel_animation_frame_stops_the_callback_and_the_wakeup() {
    big_stack(|| {
        let mut v = load(
            "<script>var id = requestAnimationFrame(function () { console.log('no') });\
             cancelAnimationFrame(id); cancelAnimationFrame(12345);\
             console.log(String(id > 0))</script>",
        );
        let t0 = Instant::now();
        let (status, log, _) = pump(&mut v, t0);
        assert!(log.is_empty());
        assert_eq!(status.next_wakeup, None);
    });
}

#[test]
fn the_animation_frame_timestamp_is_the_page_clock() {
    big_stack(|| {
        let mut v = load(
            "<script>setTimeout(function () {\
             requestAnimationFrame(function (t) { console.log(String(t)) }) }, 100)</script>",
        );
        let t0 = Instant::now();
        v.pump(t0);
        let (_, log, _) = pump(&mut v, t0 + Duration::from_micros(250_049));
        // The timer ran, then the frame of the same pump; 250.049 ms coarsened to 0.1 ms.
        assert_eq!(log, ["250"]);
    });
}

// ---- performance ----

#[test]
fn performance_now_is_monotonic_and_coarsened_to_100_microseconds() {
    big_stack(|| {
        let mut v = load(
            "<script>setInterval(function () { console.log(String(performance.now())) }, 1)</script>",
        );
        let t0 = Instant::now();
        v.pump(t0);
        let cases = [
            (1_234_567u64, 1234.5),
            (2_000_049, 2000.0),
            (3_000_050, 3000.0),
            (9_000_001, 9000.0),
        ];
        for (us, want) in cases {
            let (_, log, _) = pump(&mut v, t0 + Duration::from_micros(us));
            assert_eq!(log.len(), 1, "{us}: {log:?}");
            assert_eq!(log[0].parse::<f64>().unwrap(), want, "{us}");
        }
        // An earlier `now` does not move the clock back: the timer is not due, and the time read
        // by the next task is not smaller.
        let (_, log, _) = pump(&mut v, t0 + ms(1));
        assert!(log.is_empty());
        let (_, log, _) = pump(&mut v, t0 + Duration::from_micros(9_100_000));
        assert_eq!(log, ["9100"]);
    });
}

#[test]
fn performance_time_origin_is_the_wall_clock_at_the_origin() {
    big_stack(|| {
        let mut v = load(
            "<script>console.log(String(performance.timeOrigin));\
             setTimeout(function () { console.log(String(performance.timeOrigin)) }, 0)</script>",
        );
        let load_log = {
            // The load's events were dropped by `load`: read the second value from the timer.
            let t0 = Instant::now();
            let wall = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs_f64()
                * 1000.0;
            let (_, log, _) = pump(&mut v, t0);
            (log, wall)
        };
        let origin: f64 = load_log.0[0].parse().unwrap();
        assert!(
            (origin - load_log.1).abs() < 60_000.0,
            "{origin} vs {}",
            load_log.1
        );
        let tenths = origin * 10.0;
        assert!(
            (tenths - tenths.round()).abs() < 0.01,
            "multiple of 0.1 ms: {origin}"
        );
    });
}

#[test]
fn timer_and_frame_callbacks_read_fresh_geometry_and_style() {
    // Timer and animation-frame callbacks run through the page lease: a geometry or style read
    // after a write sees the change (the forced flush), and none of them throws.
    big_stack(|| {
        let mut v = load(&page(
            "<script>setTimeout(() => {\
               const a = document.getElementById('a');\
               a.setAttribute('style', 'height:80px;background:blue');\
               console.log('timer', a.getBoundingClientRect().height,\
                 getComputedStyle(a).backgroundColor);\
               requestAnimationFrame(() => {\
                 a.setAttribute('style', 'height:30px;background:red');\
                 console.log('frame', a.getBoundingClientRect().height);\
               });\
             }, 10);</script>",
        ));
        let t0 = Instant::now();
        v.pump(t0);
        // The frame requested by the timer runs at the rendering update of the same pump (a
        // frame is due: none ran since the time origin).
        let (_, log, errs) = pump(&mut v, t0 + ms(10));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(log, ["timer 80 rgb(0, 0, 255)", "frame 30"]);
    });
}

#[test]
fn timer_and_animation_errors_are_reported_before_the_next_callback() {
    big_stack(|| {
        let mut v = load(
            r#"<script>
            window.onerror=(message,filename,line,column,error)=>{
                console.log(error.message,filename);return true;
            };
            setTimeout(()=>{throw new Error('timer')},0);
            requestAnimationFrame(()=>{throw new Error('frame')});
        </script>"#,
        );
        v.pump(Instant::now());
        let events = v.drain_events();
        assert_eq!(
            console(&events),
            ["timer https://a.test/", "frame https://a.test/"]
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ViewEvent::ScriptError { .. }))
        );
    });
}

#[test]
fn explicit_errors_and_late_promise_handlers_use_the_window() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            r#"<script>
        window.onerror=(message,url,line,column,error)=>{
            console.log("reported",error===problem);reportError("nested");return true
        };
        const problem=new Error("one");reportError(problem);
        onunhandledrejection=e=>{console.log("lost",e instanceof PromiseRejectionEvent,e.promise===late,e.reason);e.preventDefault()};
        onrejectionhandled=e=>console.log("handled",e.promise===late,e.reason);
        const late=Promise.reject("reason");
        setTimeout(()=>late.catch(()=>{}),0);
        </script>"#,url(),
        );
        v.pump(Instant::now());
        let events = v.drain_events();
        assert_eq!(
            console(&events),
            [
                "reported true",
                "lost true true reason",
                "handled true reason"
            ],
            "{events:?}"
        );
        assert!(!errors(&events).iter().any(|e| e.contains("reason")));
    })
}

#[test]
fn post_task_reorders_only_scheduler_jobs_and_honors_abort() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            r#"<script>
            const c=new TaskController({priority:'background'}),d=new AbortController();
            scheduler.postTask(()=>console.log('later'),{delay:12});
            scheduler.postTask(()=>console.log('low'),{priority:'background'});
            scheduler.postTask(()=>console.log('first'),{signal:c.signal});
            scheduler.postTask(()=>console.log('second'),{priority:'user-blocking'});
            scheduler.postTask(()=>console.log('never'),{signal:d.signal}).catch(e=>console.log(e));
            c.setPriority('user-blocking');d.abort('stop');
            scheduler.yield().then(()=>console.log('yield'));
        </script>"#,
            url(),
        );
        // Aborting rejects the promise at the loading script's microtask checkpoint.
        let events = v.drain_events();
        assert_eq!(console(&events), ["stop"]);
        assert!(errors(&events).is_empty(), "{events:?}");

        // The wall-clock budget can split the ready jobs across pumps at the same instant.
        let now = Instant::now();
        let (status, log, errs) = pump_all(&mut v, now);
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(log, ["first", "second", "yield", "low"]);
        assert_eq!(status.next_wakeup, Some(now + ms(12)));
        let (_, log, errs) = pump_all(&mut v, now + ms(12));
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(log, ["later"]);
    })
}

#[test]
fn rejection_delivery_survives_reparenting_and_preserves_cancellation_per_promise() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            r#"<script>
            let hits=0;
            const Base=PromiseRejectionEvent;
            Object.setPrototypeOf(Base,class extends Event{
                constructor(){super("wrong");hits++;throw Error("unexpected constructor")}
            });
            delete window.PromiseRejectionEvent;
            onunhandledrejection=e=>{
                console.log(e.type,e instanceof Base,e.promise===late,e.reason,e.cancelable,hits);
                if(e.promise===late)e.preventDefault();
            };
            onrejectionhandled=e=>console.log(e.type,e.promise===late,e.reason,e.cancelable,hits);
            const late=Promise.reject("silenced"), early=Promise.reject("visible");
            setTimeout(()=>late.catch(()=>{}),0);
        </script>"#,
            url(),
        );
        v.pump(Instant::now());
        let events = v.drain_events();
        assert_eq!(
            console(&events),
            [
                "unhandledrejection true true silenced true 0",
                "unhandledrejection true false visible true 0",
                "rejectionhandled true silenced false 0"
            ],
            "{events:?}"
        );
        assert!(errors(&events).iter().any(|e| e.contains("visible")));
        assert!(!errors(&events).iter().any(|e| e.contains("silenced")));
    })
}
