//! `queueMicrotask`, `requestAnimationFrame`, `performance` and unhandled rejections on the
//! event loop (the host paces frames and sets the clock; nothing here sleeps).

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use lode_js::{
    EventLoop, JsError, LimitKind, Limits, LoopLimits, TaskReport, TaskSource, Value,
    event_loop::PERFORMANCE_RESOLUTION_US,
};

fn new_loop() -> EventLoop {
    EventLoop::new(Limits::default(), LoopLimits::default())
}

fn run(l: &mut EventLoop, src: &str) -> TaskReport {
    l.queue_script(src).unwrap();
    l.run_next_task().expect("a task was queued")
}

fn num(l: &mut EventLoop, src: &str) -> f64 {
    match l.js_mut().eval(src) {
        Ok(Value::Number(n)) => n,
        other => panic!("{src}: {other:?}"),
    }
}

fn text(l: &mut EventLoop, src: &str) -> String {
    match l.js_mut().eval(src) {
        Ok(Value::String(s)) => s,
        other => panic!("{src}: {other:?}"),
    }
}

// ---- queueMicrotask ----

#[test]
fn queue_microtask_runs_after_the_script_and_in_order_with_promises() {
    let mut l = new_loop();
    let r = run(
        &mut l,
        "var log = []; \
         queueMicrotask(() => log.push('q1')); \
         Promise.resolve().then(() => log.push('p1')); \
         queueMicrotask(() => log.push('q2')); \
         log.push('sync');",
    );
    assert!(r.result.is_ok());
    assert_eq!(text(&mut l, "log.join()"), "sync,q1,p1,q2");
}

#[test]
fn queue_microtask_rejects_non_callables_with_a_type_error() {
    let mut l = new_loop();
    for arg in ["", "undefined", "null", "1", "'f'", "({})", "[]"] {
        let r = run(
            &mut l,
            &format!(
                "try {{ queueMicrotask({arg}); 'no' }} catch (e) {{ e instanceof TypeError ? 'type' : 'other' }}"
            ),
        );
        assert_eq!(r.result, Ok(Value::String("type".into())), "{arg}");
    }
    assert_eq!(l.queued_microtasks(), 0);
}

#[test]
fn queue_microtask_from_a_microtask_runs_in_the_same_checkpoint() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; queueMicrotask(() => { log.push('a'); queueMicrotask(() => log.push('b')); });",
    );
    assert_eq!(text(&mut l, "log.join()"), "a,b");
}

#[test]
fn a_throwing_microtask_is_an_error_of_the_task_and_later_ones_still_run() {
    let mut l = new_loop();
    let r = run(
        &mut l,
        "var log = []; queueMicrotask(() => { throw new Error('boom'); }); \
         queueMicrotask(() => log.push('after'));",
    );
    assert!(matches!(r.result, Err(JsError::Thrown(m)) if m.contains("boom")));
    assert_eq!(text(&mut l, "log.join()"), "after");
    assert!(l.take_unhandled_rejections().is_empty());
}

#[test]
fn queue_microtask_chains_are_bounded() {
    // Exercise the count limit without racing the separate wall-clock deadline on busy hosts.
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_microtasks_per_checkpoint: 64,
            ..LoopLimits::default()
        },
    );
    let r = run(
        &mut l,
        "function f() { queueMicrotask(f); } queueMicrotask(f);",
    );
    assert_eq!(
        r.result,
        Err(JsError::LimitExceeded(LimitKind::MicrotaskCount))
    );
    assert!(l.is_poisoned());
}

#[test]
fn a_looping_microtask_is_stopped() {
    let mut l = EventLoop::new(
        Limits {
            loop_iteration_limit: 10_000,
            ..Limits::default()
        },
        LoopLimits::default(),
    );
    let r = run(&mut l, "queueMicrotask(() => { while (true) {} });");
    assert!(r.result.is_err(), "{r:?}");
}

// ---- requestAnimationFrame ----

#[test]
fn animation_frame_callbacks_wait_for_a_frame_and_run_once() {
    let mut l = new_loop();
    let r = run(
        &mut l,
        "var log = []; var id = requestAnimationFrame(t => log.push(typeof t)); id",
    );
    assert_eq!(r.result, Ok(Value::Number(1.0)));
    assert!(l.has_animation_callbacks());
    assert_eq!(
        l.run_until_idle().len(),
        0,
        "a frame is not a task or a timer"
    );
    assert_eq!(text(&mut l, "log.join()"), "");
    let reports = l.run_animation_frame();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].source, TaskSource::AnimationFrame { id: 1 });
    assert_eq!(text(&mut l, "log.join()"), "number");
    assert!(!l.has_animation_callbacks());
    assert!(l.run_animation_frame().is_empty());
}

#[test]
fn animation_frame_ids_are_positive_and_never_reused() {
    let mut l = new_loop();
    run(&mut l, "var ids = [];");
    run(&mut l, "ids.push(requestAnimationFrame(() => {}))");
    l.run_animation_frame();
    run(&mut l, "ids.push(requestAnimationFrame(() => {}))");
    run(
        &mut l,
        "var c = requestAnimationFrame(() => {}); cancelAnimationFrame(c); ids.push(c)",
    );
    run(&mut l, "ids.push(requestAnimationFrame(() => {}))");
    assert_eq!(text(&mut l, "ids.join()"), "1,2,3,4");
}

#[test]
fn a_callback_added_during_a_frame_runs_in_the_next_frame() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; requestAnimationFrame(() => { log.push('a'); \
         requestAnimationFrame(() => log.push('nested')); }); \
         requestAnimationFrame(() => log.push('b'));",
    );
    assert_eq!(l.run_animation_frame().len(), 2);
    assert_eq!(text(&mut l, "log.join()"), "a,b");
    assert!(l.has_animation_callbacks());
    assert_eq!(l.run_animation_frame().len(), 1);
    assert_eq!(text(&mut l, "log.join()"), "a,b,nested");
}

#[test]
fn cancel_animation_frame_also_works_during_the_frame() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; var b; \
         requestAnimationFrame(() => { log.push('a'); cancelAnimationFrame(b); }); \
         b = requestAnimationFrame(() => log.push('b')); \
         var c = requestAnimationFrame(() => log.push('c')); cancelAnimationFrame(c); \
         cancelAnimationFrame(999); cancelAnimationFrame(); cancelAnimationFrame(-1); \
         cancelAnimationFrame('x');",
    );
    l.run_animation_frame();
    assert_eq!(text(&mut l, "log.join()"), "a");
}

#[test]
fn animation_frame_callbacks_get_the_frame_timestamp_and_a_checkpoint_each() {
    let mut l = new_loop();
    l.set_time_micros(12_345);
    run(
        &mut l,
        "var log = []; var perf = []; \
         requestAnimationFrame(t => { log.push(t); perf.push(performance.now()); \
           Promise.resolve().then(() => log.push('micro')); }); \
         requestAnimationFrame(t => log.push(t));",
    );
    l.set_time_micros(20_050);
    l.run_animation_frame();
    // 20.05 ms rounded down to 100 microseconds is 20.0.
    assert_eq!(text(&mut l, "log.join()"), "20,micro,20");
    assert_eq!(num(&mut l, "perf[0]"), 20.0);
}

#[test]
fn animation_frame_rejects_non_callables_and_is_capped() {
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_animation_callbacks: 3,
            ..LoopLimits::default()
        },
    );
    let r = run(
        &mut l,
        "var e = []; for (var v of [undefined, 1, 'x', {}]) { try { requestAnimationFrame(v); } catch (x) { e.push(x instanceof TypeError); } } e.join()",
    );
    assert_eq!(r.result, Ok(Value::String("true,true,true,true".into())));
    let r = run(
        &mut l,
        "var n = 0, err; try { for (var i = 0; i < 10; i++) { requestAnimationFrame(() => {}); n++; } } catch (x) { err = x instanceof RangeError; } n + ':' + err",
    );
    assert_eq!(r.result, Ok(Value::String("3:true".into())));
    // A frame empties the queue, so callbacks can be queued again (ids keep counting).
    l.run_animation_frame();
    assert_eq!(
        run(&mut l, "requestAnimationFrame(() => {})").result,
        Ok(Value::Number(4.0))
    );
}

#[test]
fn a_throwing_frame_callback_does_not_stop_the_others() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; requestAnimationFrame(() => { throw new Error('x'); }); \
         requestAnimationFrame(() => log.push('ok'));",
    );
    let reports = l.run_animation_frame();
    assert_eq!(reports.len(), 2);
    assert!(reports[0].result.is_err());
    assert_eq!(reports[1].result, Ok(Value::Undefined));
    assert_eq!(text(&mut l, "log.join()"), "ok");
}

#[test]
fn a_runaway_frame_callback_poisons_the_loop() {
    let mut l = EventLoop::new(
        Limits {
            loop_iteration_limit: u64::MAX,
            deadline: Some(std::time::Duration::from_millis(50)),
            ..Limits::default()
        },
        LoopLimits::default(),
    );
    run(
        &mut l,
        "var log = []; requestAnimationFrame(() => { while (true) {} }); \
         requestAnimationFrame(() => log.push('never'));",
    );
    let reports = l.run_animation_frame();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].result, Err(JsError::DeadlineExceeded));
    assert!(l.is_poisoned());
    assert!(l.run_animation_frame().is_empty());
}

// ---- performance ----

#[test]
fn performance_now_follows_the_clock_coarsened_to_100_microseconds() {
    let mut l = new_loop();
    assert_eq!(PERFORMANCE_RESOLUTION_US, 100);
    assert_eq!(num(&mut l, "performance.now()"), 0.0);
    l.set_time_micros(1_234_567);
    assert_eq!(num(&mut l, "performance.now()"), 1234.5);
    l.set_time_micros(1_234_599);
    assert_eq!(num(&mut l, "performance.now()"), 1234.5);
    l.set_time(2000);
    assert_eq!(num(&mut l, "performance.now()"), 2000.0);
    // Never backwards.
    l.set_time_micros(10);
    l.set_time(1);
    assert_eq!(num(&mut l, "performance.now()"), 2000.0);
    assert_eq!(l.now(), 2000);
    // Every reading is a multiple of 0.1 ms, and readings never decrease.
    run(
        &mut l,
        "var r = []; for (var i = 0; i < 100; i++) r.push(performance.now());",
    );
    assert_eq!(
        num(
            &mut l,
            "r.every((v, i) => Math.abs(v * 10 - Math.round(v * 10)) < 1e-6 && (i == 0 || v >= r[i-1])) ? 1 : 0"
        ),
        1.0
    );
}

/// A loop that follows the real time shows it during a task, in whole milliseconds, and never
/// goes back. `Event.timeStamp` is on the same clock and no finer.
#[test]
fn a_clock_that_follows_the_real_time_moves_during_a_task() {
    let mut l = new_loop();
    l.js_mut()
        .attach_document(Rc::new(RefCell::new(lode_dom::Document::new())))
        .unwrap();
    l.follow_time(Instant::now());
    let steps = "
        const from = performance.now(), seen = [];
        while (performance.now() < from + 20) seen.push(performance.now(), new Event('x').timeStamp);
        seen.every((v, i) => Number.isInteger(v) && (i === 0 || v >= seen[i - 1])) ? 1 : 0";
    assert_eq!(num(&mut l, steps), 1.0);
    // The time that the host sets counts where it is ahead.
    l.set_time_micros(3_600_000_250);
    assert_eq!(num(&mut l, "performance.now()"), 3_600_000.2);
    assert_eq!(num(&mut l, "new Event('x').timeStamp"), 3_600_000.2);
}

/// Before the host's clock starts, the time that a script reads is the real one, and the clock
/// goes on from it. Timers of that time still wait in full from the start.
#[test]
fn the_clock_goes_on_from_what_was_read_before_it_started() {
    let mut l = new_loop();
    l.follow_time_early();
    let begin = Instant::now();
    run(
        &mut l,
        "var fired = 0; setTimeout(() => { fired = performance.now() }, 50);
         while (performance.now() < 20);",
    );
    let now = begin + Duration::from_secs(60);
    let zero = l.start_clock(now);
    assert!(zero <= begin);
    let start = u64::try_from((now - zero).as_micros()).unwrap();
    l.set_time_micros(start + 48_000);
    l.run_until_idle();
    assert_eq!(num(&mut l, "fired"), 0.0);
    l.set_time_micros(start + 51_000);
    l.run_until_idle();
    assert!(num(&mut l, "fired") >= 60_050.0);

    // Nobody looked: the first time of the host is zero.
    let mut l = new_loop();
    l.follow_time_early();
    assert_eq!(l.start_clock(now), now);
}

#[test]
fn performance_time_origin_is_set_by_the_host_and_coarsened() {
    let mut l = new_loop();
    assert_eq!(num(&mut l, "performance.timeOrigin"), 0.0);
    l.set_time_origin(1_700_000_000_123.456);
    assert!((num(&mut l, "performance.timeOrigin") - 1_700_000_000_123.4).abs() < 0.01);
    l.set_time_origin(f64::NAN);
    l.set_time_origin(f64::INFINITY);
    assert!((num(&mut l, "performance.timeOrigin") - 1_700_000_000_123.4).abs() < 0.01);
    // Read-only: assignment is ignored in sloppy mode.
    l.js_mut().eval("performance.timeOrigin = 5").unwrap();
    assert!((num(&mut l, "performance.timeOrigin") - 1_700_000_000_123.4).abs() < 0.01);
}

#[test]
fn performance_now_does_not_depend_on_its_receiver() {
    let mut l = new_loop();
    l.set_time(5);
    assert_eq!(num(&mut l, "var n = performance.now; n()"), 5.0);
}

#[test]
fn timer_functions_are_global_object_properties() {
    let mut l = new_loop();
    assert_eq!(
        run(
            &mut l,
            "globalThis.setTimeout === setTimeout && globalThis.requestAnimationFrame === requestAnimationFrame \
             && globalThis.queueMicrotask === queueMicrotask && globalThis.performance === performance"
        )
        .result,
        Ok(Value::Bool(true))
    );
}

// ---- unhandled rejections ----

#[test]
fn an_unhandled_rejection_is_reported_once_with_its_reason() {
    let mut l = new_loop();
    run(&mut l, "Promise.reject(new Error('nope'));");
    let m = l.take_unhandled_rejections();
    assert_eq!(m.len(), 1, "{m:?}");
    assert!(m[0].contains("nope"), "{m:?}");
    assert!(l.take_unhandled_rejections().is_empty());
    run(&mut l, "Promise.reject('just a string');");
    let m = l.take_unhandled_rejections();
    assert_eq!(m.len(), 1);
    assert!(m[0].contains("just a string"), "{m:?}");
    run(&mut l, "Promise.reject(42);");
    assert!(l.take_unhandled_rejections()[0].contains("42"));
}

#[test]
fn a_handler_added_in_the_same_task_suppresses_the_report() {
    let mut l = new_loop();
    run(
        &mut l,
        "var p = Promise.reject(new Error('a')); p.catch(() => {});",
    );
    assert!(l.take_unhandled_rejections().is_empty());
    // Added in a microtask of the same task.
    run(
        &mut l,
        "var q = Promise.reject(new Error('b')); Promise.resolve().then(() => q.catch(() => {}));",
    );
    assert!(l.take_unhandled_rejections().is_empty());
    // `await` in try/catch handles it too.
    run(
        &mut l,
        "(async () => { try { await Promise.reject(new Error('c')); } catch (e) {} })();",
    );
    assert!(l.take_unhandled_rejections().is_empty());
}

#[test]
fn a_handler_added_in_a_later_task_is_too_late() {
    let mut l = new_loop();
    run(&mut l, "var p = Promise.reject(new Error('late'));");
    assert_eq!(l.take_unhandled_rejections().len(), 1);
    run(&mut l, "p.catch(() => {});");
    assert!(l.take_unhandled_rejections().is_empty());
}

#[test]
fn rejections_of_derived_promises_and_async_functions_are_reported() {
    let mut l = new_loop();
    run(
        &mut l,
        "Promise.resolve().then(() => { throw new Error('in then'); });",
    );
    let m = l.take_unhandled_rejections();
    assert_eq!(m.len(), 1);
    assert!(m[0].contains("in then"));
    run(&mut l, "(async () => { throw new Error('in async'); })();");
    assert!(l.take_unhandled_rejections()[0].contains("in async"));
    // A fulfilled promise is silent.
    run(&mut l, "Promise.resolve(1).then(() => {});");
    assert!(l.take_unhandled_rejections().is_empty());
}

#[test]
fn rejections_are_collected_per_task_including_timers_and_frames() {
    let mut l = new_loop();
    run(
        &mut l,
        "setTimeout(() => Promise.reject(new Error('from-timer')), 10); \
         requestAnimationFrame(() => Promise.reject(new Error('from-frame')));",
    );
    l.run_animation_frame();
    assert!(l.take_unhandled_rejections()[0].contains("from-frame"));
    l.run_until(10);
    assert!(l.take_unhandled_rejections()[0].contains("from-timer"));
}

#[test]
fn unhandled_rejections_are_capped() {
    let mut l = new_loop();
    run(&mut l, "for (var i = 0; i < 1000; i++) Promise.reject(i);");
    assert_eq!(l.take_unhandled_rejections().len(), 128);
}

#[test]
fn a_frame_with_a_budget_leaves_the_rest_for_the_next_frame() {
    use std::time::Duration;
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; var spin = () => { var s = Date.now(); while (Date.now() - s < 20) {} };\
         requestAnimationFrame(() => { spin(); log.push('a') });\
         requestAnimationFrame(() => { spin(); log.push('b') });\
         requestAnimationFrame(() => log.push('c'));",
    );
    let reports = l.run_animation_frame_within(Some(Duration::from_millis(10)));
    assert_eq!(reports.len(), 1, "the first callback always runs");
    assert!(l.has_animation_callbacks(), "the others wait");
    run(&mut l, "requestAnimationFrame(() => log.push('d'))");
    // Left-over callbacks run first, then the ones queued since.
    let reports = l.run_animation_frame_within(Some(Duration::from_secs(10)));
    assert_eq!(reports.len(), 3);
    assert_eq!(text(&mut l, "log.join()"), "a,b,c,d");
    assert!(!l.has_animation_callbacks());
}
