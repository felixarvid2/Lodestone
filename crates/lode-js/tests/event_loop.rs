//! The event loop: tasks, microtasks, timers on a fake clock, caps and runaway tasks.

use std::time::Duration;

use lode_js::{
    EventLoop, JsError, LimitKind, Limits, LoopLimits, QueueError, TaskReport, TaskSource, Value,
};

fn new_loop() -> EventLoop {
    EventLoop::new(Limits::default(), LoopLimits::default())
}

fn run(l: &mut EventLoop, src: &str) -> TaskReport {
    l.queue_script(src).unwrap();
    l.run_next_task().expect("a task was queued")
}

fn log(l: &mut EventLoop) -> String {
    match l.js_mut().eval("log.join(',')") {
        Ok(Value::String(s)) => s,
        other => panic!("log: {other:?}"),
    }
}

#[test]
fn microtasks_run_before_the_next_task() {
    let mut l = new_loop();
    run(&mut l, "var log = [];");
    l.queue_script("log.push('A'); Promise.resolve().then(() => log.push('micro-A'));")
        .unwrap();
    l.queue_script("log.push('B');").unwrap();
    let reports = l.run_until_idle();
    assert_eq!(reports.len(), 2);
    assert_eq!(log(&mut l), "A,micro-A,B");
    assert_eq!(l.queued_microtasks(), 0);
}

#[test]
fn microtasks_chain_and_run_after_a_throwing_script() {
    let mut l = new_loop();
    run(&mut l, "var log = [];");
    let r = run(
        &mut l,
        "Promise.resolve().then(() => { log.push(1); return Promise.resolve(); })\
         .then(() => log.push(2)); throw new Error('x');",
    );
    assert!(matches!(r.result, Err(JsError::Thrown(_))));
    assert_eq!(log(&mut l), "1,2");
}

#[test]
fn timers_fire_in_due_order_then_creation_order() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = [];\
         setTimeout(() => log.push('c'), 30);\
         setTimeout(() => log.push('a'), 10);\
         setTimeout(() => log.push('b1'), 20);\
         setTimeout(() => log.push('b2'), 20);",
    );
    assert!(l.run_until_idle().is_empty(), "nothing is due at t = 0");
    assert_eq!(l.next_timer_due(), Some(10));
    let reports = l.run_until(25);
    assert_eq!(reports.len(), 3);
    assert_eq!(log(&mut l), "a,b1,b2");
    assert_eq!(l.now(), 25);
    l.run_until(1000);
    assert_eq!(log(&mut l), "a,b1,b2,c");
    assert_eq!(l.timer_count(), 0);
}

#[test]
fn timer_callback_gets_arguments_and_ids_are_positive_and_distinct() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; var ids = [setTimeout((x, y) => log.push(x + y), 0, 'p', 'q'), \
         setTimeout(() => {}, 0), setInterval(() => {}, 1000)];",
    );
    assert_eq!(
        l.js_mut().eval("ids.join(',')"),
        Ok(Value::String("1,2,3".into()))
    );
    l.run_until_idle();
    assert_eq!(log(&mut l), "pq");
}

// A static method given to setTimeout() keeps its state on `window` in every browser.
#[test]
fn a_timer_calls_its_callback_on_the_window_and_a_frame_on_nothing() {
    let mut l = new_loop();
    run(
        &mut l,
        "'use strict'; var log = [];\
         const f = name => function () { log.push(name, this === globalThis, this, arguments.length) };\
         log.push = function (n, w, t, c) { this[this.length] = [n, w, t === undefined, c].join('/') };\
         setTimeout(f('t'), 0); setTimeout(f('a'), 0, 1, 2);\
         const i = setInterval(function () { clearInterval(i); f('i').call(this) }, 0);\
         requestAnimationFrame(f('raf'));",
    );
    l.run_until(10);
    l.run_animation_frame();
    assert_eq!(
        log(&mut l),
        "t/true/false/0,a/true/false/2,i/true/false/0,raf/false/true/1"
    );
}

#[test]
fn timers_tasks_get_their_microtasks_before_the_next_timer() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = [];\
         setTimeout(() => { log.push('t1'); Promise.resolve().then(() => log.push('m1')); }, 5);\
         setTimeout(() => log.push('t2'), 5);",
    );
    l.run_until(5);
    assert_eq!(log(&mut l), "t1,m1,t2");
}

#[test]
fn clear_timeout_and_clear_interval() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = [];\
         var a = setTimeout(() => log.push('a'), 10);\
         var b = setInterval(() => log.push('b'), 10);\
         clearTimeout(a);\
         clearTimeout(12345); clearTimeout('x'); clearTimeout(); clearTimeout(null);",
    );
    assert_eq!(l.timer_count(), 1);
    l.run_until(35);
    assert_eq!(log(&mut l), "b,b,b");
    // Either clear function clears either kind of timer.
    run(&mut l, "clearTimeout(b);");
    assert_eq!(l.timer_count(), 0);
    l.run_until(500);
    assert_eq!(log(&mut l), "b,b,b");
}

#[test]
fn a_timer_cleared_after_it_became_due_does_not_run() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = [];\
         var t2;\
         setTimeout(() => { log.push('t1'); clearTimeout(t2); }, 5);\
         t2 = setTimeout(() => log.push('t2'), 5);",
    );
    let reports = l.run_until(5);
    assert_eq!(reports.len(), 1, "the cleared timer is skipped silently");
    assert_eq!(log(&mut l), "t1");
}

#[test]
fn an_interval_can_clear_itself() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; var n = 0; var id = setInterval(() => { log.push(++n); if (n == 3) clearInterval(id); }, 10);",
    );
    l.run_until(1000);
    assert_eq!(log(&mut l), "1,2,3");
    assert_eq!(l.timer_count(), 0);
}

/// Times (on the fake clock) at which a self-re-arming `setTimeout(f, 0)` chain fires.
#[test]
fn nested_timeouts_are_clamped_to_4ms_after_five_levels() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; var n = 0;\
         function f() { log.push(n++); if (n < 9) setTimeout(f, 0); }\
         setTimeout(f, 0);",
    );
    // Levels 1 to 5 are not clamped: all due at t = 0 and run in one idle pass.
    let at0 = l.run_until_idle();
    assert_eq!(at0.len(), 5, "levels 1..=5 fire without waiting");
    assert_eq!(l.next_timer_due(), Some(4), "level 6 waits 4 ms");
    l.set_time(3);
    assert!(l.run_until_idle().is_empty());
    l.set_time(4);
    assert_eq!(l.run_until_idle().len(), 1);
    assert_eq!(l.next_timer_due(), Some(8));
    l.run_until(100);
    assert_eq!(log(&mut l), "0,1,2,3,4,5,6,7,8");
}

#[test]
fn a_larger_delay_is_not_changed_by_the_clamp() {
    let mut l = new_loop();
    run(
        &mut l,
        "var n = 0; function f() { if (++n < 8) setTimeout(f, 10); } setTimeout(f, 10);",
    );
    // 10 ms is above the clamp at every level: due times are 10, 20, 30, ...
    for k in 1..=3 {
        assert_eq!(l.next_timer_due(), Some(10 * k));
        l.run_until(10 * k);
    }
}

#[test]
fn set_interval_nesting_raises_the_level_and_clamps() {
    let mut l = new_loop();
    run(&mut l, "var n = 0; setInterval(() => { n++; }, 0);");
    // Fires at level 1..=5 at t = 0, then every 4 ms.
    assert_eq!(l.run_until_idle().len(), 5);
    assert_eq!(l.next_timer_due(), Some(4));
    assert_eq!(l.run_until(12).len(), 3, "t = 4, 8 and 12");
    assert_eq!(l.js_mut().eval("n"), Ok(Value::Number(8.0)));
}

#[test]
fn delay_conversion() {
    let mut l = new_loop();
    run(
        &mut l,
        "setTimeout(() => {}, -5); setTimeout(() => {}, NaN); setTimeout(() => {}, '7');\
         setTimeout(() => {}, 1e12); setTimeout(() => {});",
    );
    let reports = l.run_until_idle();
    assert_eq!(reports.len(), 3, "negative, NaN and missing delays are 0");
    assert_eq!(l.next_timer_due(), Some(7));
    l.run_until(7);
    assert_eq!(
        l.next_timer_due(),
        Some(i32::MAX as u64),
        "huge delays are clamped"
    );
}

#[test]
fn bad_handlers_throw() {
    let mut l = new_loop();
    for src in [
        "setTimeout('code', 0)",
        "setTimeout()",
        "setInterval(null)",
        "setTimeout({}, 1)",
    ] {
        let r = run(&mut l, src);
        assert!(
            matches!(r.result, Err(JsError::Thrown(m)) if m.contains("TypeError")),
            "{src}"
        );
    }
    assert_eq!(l.timer_count(), 0);
}

#[test]
fn the_clock_never_goes_backwards() {
    let mut l = new_loop();
    l.set_time(50);
    l.set_time(10);
    assert_eq!(l.now(), 50);
    run(&mut l, "var t = 0; setTimeout(() => { t = 1; }, 5);");
    assert_eq!(
        l.next_timer_due(),
        Some(55),
        "relative to the clock when it was set"
    );
}

#[test]
fn a_throwing_callback_is_reported_and_the_loop_goes_on() {
    let mut l = new_loop();
    run(
        &mut l,
        "var log = []; setTimeout(() => { throw new Error('boom'); }, 1); setTimeout(() => log.push('ok'), 2);",
    );
    let reports = l.run_until(2);
    assert_eq!(reports.len(), 2);
    assert!(matches!(&reports[0].result, Err(JsError::Thrown(m)) if m.contains("boom")));
    assert_eq!(reports[0].source, TaskSource::Timer { id: 1 });
    assert_eq!(reports[1].result, Ok(Value::Undefined));
    assert_eq!(log(&mut l), "ok");
    assert!(!l.is_poisoned());
}

// ---- caps ----

#[test]
fn the_task_queue_is_capped() {
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_tasks: 3,
            ..LoopLimits::default()
        },
    );
    for _ in 0..3 {
        l.queue_script("1").unwrap();
    }
    assert_eq!(l.queue_script("1"), Err(QueueError::Full));
    assert_eq!(l.queued_tasks(), 3);
    assert!(l.run_next_task().is_some());
    l.queue_script("1").unwrap();
}

#[test]
fn the_timer_count_is_capped() {
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_timers: 4,
            ..LoopLimits::default()
        },
    );
    let r = run(
        &mut l,
        "var n = 0; try { for (var i = 0; i < 10; i++) { setTimeout(() => {}, 100); n++; } } catch (e) { var err = String(e); }",
    );
    assert!(r.result.is_ok());
    assert_eq!(l.js_mut().eval("n"), Ok(Value::Number(4.0)));
    assert_eq!(
        l.js_mut().eval("err"),
        Ok(Value::String("RangeError: too many timers".into()))
    );
    // A cleared timer frees a slot.
    run(&mut l, "clearTimeout(1); setTimeout(() => {}, 100);");
    assert_eq!(l.timer_count(), 4);
}

#[test]
fn timer_arguments_are_capped() {
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_timer_args: 2,
            ..LoopLimits::default()
        },
    );
    let r = run(&mut l, "setTimeout(() => {}, 0, 1, 2, 3)");
    assert!(matches!(r.result, Err(JsError::Thrown(m)) if m.contains("too many timer arguments")));
    assert!(run(&mut l, "setTimeout(() => {}, 0, 1, 2)").result.is_ok());
}

#[test]
fn run_until_idle_stops_at_the_per_run_cap() {
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_tasks_per_run: 3,
            ..LoopLimits::default()
        },
    );
    for _ in 0..5 {
        l.queue_script("1").unwrap();
    }
    assert_eq!(l.run_until_idle().len(), 3);
    assert_eq!(l.run_until_idle().len(), 2);
}

#[test]
fn dynamic_import_rejects_once_and_leaves_no_jobs_pending() {
    let mut l = new_loop();
    let report = run(
        &mut l,
        r#"
        var log = [];
        for (const spec of ["./module.js", "https://a.test/m.js", "bare"]) {
            import(spec).then(() => log.push('loaded'), e => log.push(e.name));
        }
        log.push('sync');
    "#,
    );
    assert!(report.result.is_ok());
    assert_eq!(log(&mut l), "sync,TypeError,TypeError,TypeError");
    assert_eq!(l.queued_microtasks(), 0);
    assert!(l.take_unhandled_rejections().is_empty());
}

#[test]
fn dynamic_import_jobs_share_the_microtask_queue_cap() {
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_microtasks: 4,
            ..LoopLimits::default()
        },
    );
    let r = run(
        &mut l,
        "for(let i=0;i<8;i++) import('./module.js').catch(() => {})",
    );
    assert_eq!(
        r.result,
        Err(JsError::LimitExceeded(LimitKind::MicrotaskQueue))
    );
    assert!(l.is_poisoned());
    assert_eq!(l.queued_microtasks(), 0);
}

#[test]
fn the_microtask_queue_is_capped_and_overflow_poisons() {
    let mut l = EventLoop::new(
        Limits::default(),
        LoopLimits {
            max_microtasks: 10,
            ..LoopLimits::default()
        },
    );
    let r = run(
        &mut l,
        "for (var i = 0; i < 100; i++) Promise.resolve().then(() => {});",
    );
    assert_eq!(
        r.result,
        Err(JsError::LimitExceeded(LimitKind::MicrotaskQueue))
    );
    assert!(l.is_poisoned());
    assert_eq!(l.queued_microtasks(), 0);
    assert_eq!(l.queue_script("1"), Err(QueueError::Poisoned));
    assert!(l.run_next_task().is_none());
}

#[test]
fn an_endless_promise_chain_is_stopped() {
    // The microtask cap must be what stops it: without a deadline, a heavily loaded machine
    // cannot make the 1 s default deadline of the task fire first (`DeadlineExceeded`).
    let mut l = EventLoop::new(
        Limits {
            deadline: None,
            ..Limits::default()
        },
        LoopLimits {
            max_microtasks_per_checkpoint: 1000,
            ..LoopLimits::default()
        },
    );
    let r = run(
        &mut l,
        "var n = 0; function f() { n++; Promise.resolve().then(f); } f();",
    );
    assert_eq!(
        r.result,
        Err(JsError::LimitExceeded(LimitKind::MicrotaskCount))
    );
    assert!(l.is_poisoned());
}

#[test]
fn a_long_but_finite_promise_chain_is_fine() {
    // 5000 promise jobs stay under the microtask caps, which is what this checks; on a heavily
    // loaded machine the debug build can take longer than the default 1 s deadline of the task
    // (`DeadlineExceeded`), so the task runs without one.
    let mut l = EventLoop::new(
        Limits {
            deadline: None,
            ..Limits::default()
        },
        LoopLimits::default(),
    );
    let r = run(
        &mut l,
        "var n = 0; function f() { if (++n < 5000) Promise.resolve().then(f); } f();",
    );
    assert_eq!(r.result, Ok(Value::Undefined));
    assert_eq!(l.js_mut().eval("n"), Ok(Value::Number(5000.0)));
}

// ---- runaway tasks ----

#[test]
fn a_runaway_script_task_is_stopped_and_the_loop_is_poisoned() {
    let mut l = EventLoop::new(
        Limits {
            loop_iteration_limit: u64::MAX,
            deadline: Some(Duration::from_millis(100)),
            ..Limits::default()
        },
        LoopLimits::default(),
    );
    l.queue_script("while (true) {}").unwrap();
    l.queue_script("1").unwrap();
    let r = l.run_next_task().unwrap();
    assert_eq!(r.source, TaskSource::Script);
    assert_eq!(r.result, Err(JsError::DeadlineExceeded));
    assert!(l.is_poisoned());
    assert!(
        l.run_next_task().is_none(),
        "no task runs on a poisoned context"
    );
}

#[test]
fn a_runaway_timer_callback_is_stopped_by_the_deadline() {
    let mut l = EventLoop::new(
        Limits {
            loop_iteration_limit: u64::MAX,
            deadline: Some(Duration::from_millis(100)),
            ..Limits::default()
        },
        LoopLimits::default(),
    );
    run(&mut l, "setTimeout(() => { while (true) {} }, 5);");
    let reports = l.run_until(5);
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].source, TaskSource::Timer { id: 1 });
    assert_eq!(reports[0].result, Err(JsError::DeadlineExceeded));
    assert!(l.is_poisoned());
}

#[test]
fn a_loop_limit_error_in_a_timer_does_not_poison() {
    let mut l = EventLoop::new(
        Limits {
            loop_iteration_limit: 1000,
            ..Limits::default()
        },
        LoopLimits::default(),
    );
    run(
        &mut l,
        "setTimeout(() => { for (;;) {} }, 1); setTimeout(() => { globalThis.ok = 1; }, 2);",
    );
    let reports = l.run_until(2);
    assert_eq!(reports.len(), 2);
    assert_eq!(
        reports[0].result,
        Err(JsError::LimitExceeded(LimitKind::LoopIteration))
    );
    assert_eq!(reports[1].result, Ok(Value::Undefined));
    assert!(!l.is_poisoned());
}

#[test]
fn a_slow_microtask_chain_is_stopped_by_the_deadline() {
    let mut l = EventLoop::new(
        Limits {
            deadline: Some(Duration::from_millis(50)),
            ..Limits::default()
        },
        LoopLimits {
            max_microtasks_per_checkpoint: usize::MAX,
            ..LoopLimits::default()
        },
    );
    // Every job is cheap, but the chain never ends; only the clock stops it.
    let r = run(&mut l, "function f() { Promise.resolve().then(f); } f();");
    assert_eq!(r.result, Err(JsError::DeadlineExceeded));
    assert!(l.is_poisoned());
}

#[test]
fn the_trampoline_does_nothing_for_page_script() {
    let mut l = new_loop();
    let r = run(
        &mut l,
        "var log = []; __lodeRunTimer(); __lodeRunTimer(); 1",
    );
    assert_eq!(r.result, Ok(Value::Number(1.0)));
    assert_eq!(l.timer_count(), 0);
}

/// Deep JS recursion inside a timer callback and inside a promise reaction stops at the recursion
/// limit. Boa recurses on the native stack here, so this runs on an explicit big stack like the
/// recursion tests of the gate.
#[test]
fn runaway_recursion_in_timers_and_microtasks_is_a_range_error() {
    const TOO_DEEP: &str = "RangeError: Maximum call stack size exceeded";
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            let mut l = new_loop();
            run(
                &mut l,
                "function r() { return r() + 1; }\
                 setTimeout(() => { r(); }, 1);\
                 setTimeout(() => { Promise.resolve().then(() => r()); }, 2);\
                 setTimeout(() => { globalThis.after = 1; }, 3);",
            );
            let reports = l.run_until(3);
            assert_eq!(reports.len(), 3);
            // The engine's `RangeError`, as in browsers: an exception the task reports, or the
            // reason the reaction's promise is rejected with.
            assert!(
                matches!(&reports[0].result, Err(JsError::Thrown(m)) if m.starts_with(TOO_DEEP))
            );
            assert_eq!(reports[1].result, Ok(Value::Undefined));
            let rejections = l.take_unhandled_rejections();
            assert_eq!(rejections.len(), 1);
            assert!(rejections[0].starts_with(TOO_DEEP));
            assert_eq!(reports[2].result, Ok(Value::Undefined));
            assert!(!l.is_poisoned());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_plain_context_has_no_timers() {
    let mut c = lode_js::JsContext::new(Limits::default());
    assert_eq!(
        c.eval("typeof setTimeout + typeof document"),
        Ok(Value::String("undefinedundefined".into()))
    );
}

#[test]
fn run_script_now_runs_outside_the_queue_and_promotes_no_timer() {
    let mut l = new_loop();
    let r = l
        .run_script_now(
            "var log = []; setTimeout(() => log.push('timer'), 0); \
             Promise.resolve().then(() => log.push('micro')); log.push('script');",
        )
        .unwrap();
    assert_eq!(r.source, TaskSource::Script);
    assert!(r.result.is_ok());
    // The microtask checkpoint ran; the timer (due at the unmoved clock) did not.
    assert_eq!(log(&mut l), "script,micro");
    assert_eq!(l.timer_count(), 1);
    assert_eq!(l.queued_tasks(), 0);
    // A second script still does not run the timer.
    l.run_script_now("log.push('second')").unwrap();
    assert_eq!(log(&mut l), "script,micro,second");
    // The queue promotes it.
    l.run_until_idle();
    assert_eq!(log(&mut l), "script,micro,second,timer");
}

#[test]
fn run_script_now_reports_errors_and_refuses_when_poisoned() {
    let mut l = new_loop();
    let r = l.run_script_now("throw new Error('x')").unwrap();
    assert!(matches!(r.result, Err(JsError::Thrown(_))));
    let limits = Limits {
        loop_iteration_limit: u64::MAX,
        deadline: Some(Duration::from_millis(50)),
        ..Limits::default()
    };
    let mut l = EventLoop::new(limits, LoopLimits::default());
    let r = l.run_script_now("while (true) {}").unwrap();
    assert_eq!(r.result, Err(JsError::DeadlineExceeded));
    assert!(l.is_poisoned());
    assert_eq!(l.run_script_now("1").map(|_| ()), Err(QueueError::Poisoned));
}

#[test]
fn user_timing_uses_the_loop_clock_and_bounded_snapshots() {
    let mut l = new_loop();
    l.set_time(13);
    run(&mut l, "var log=[];performance.mark('a');");
    l.set_time(27);
    run(
        &mut l,
        r#"
        const p=performance;
        log.push(p.measure('elapsed','a').duration);
        p.mark('a',{startTime:5});
        log.push(p.measure('other',{start:'a',duration:4}).startTime);
        log.push(p.getEntriesByName('a','mark').map(e=>e.startTime).join('/'));
        p.clearMarks('a');
        try {p.measure('missing','a')} catch(e) {log.push(e.name)}
        log.push(p.getEntriesByType('measure').length);
        p.clearMeasures();
        for(let i=0;i<4097;++i) {
            try {p.mark('m')} catch(e) {log.push(e.name)}
        }
        log.push(p.getEntries().length);
        p.clearMarks();
        log.push(p.getEntries().length);
    "#,
    );
    assert_eq!(
        log(&mut l),
        "14,5,5/13,SyntaxError,2,QuotaExceededError,4096,0"
    );
}

#[test]
fn scheduler_uses_the_loop_clock_and_keeps_signal_priorities_live() {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(|| {
            let mut l = new_loop();
            let d = lode_html::parse_document("<!doctype html>").document;
            l.js_mut()
                .attach_document(std::rc::Rc::new(std::cell::RefCell::new(d)))
                .unwrap();
            run(
                &mut l,
                r#"
        const log=[], c=new TaskController();
        c.signal.onprioritychange=e=>log.push(e.previousPriority);
        scheduler.postTask(()=>log.push("normal"));
        scheduler.postTask(()=>log.push("high"),{signal:c.signal});
        scheduler.postTask(()=>log.push("later"),{delay:10});
        c.setPriority("user-blocking");"#,
            )
            .result
            .unwrap();
            l.run_until_idle();
            assert_eq!(log(&mut l), "user-visible,high,normal");
            l.run_until(10);
            assert_eq!(log(&mut l), "user-visible,high,normal,later");
        })
        .unwrap()
        .join()
        .unwrap();
}

fn task_page(body: impl FnOnce(&mut EventLoop) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(|| {
            let mut l = new_loop();
            let d = lode_html::parse_document("<!doctype html>").document;
            l.js_mut()
                .attach_document(std::rc::Rc::new(std::cell::RefCell::new(d)))
                .unwrap();
            body(&mut l)
        })
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[test]
fn task_and_lock_abort_steps_cannot_be_stopped_by_a_page_listener() {
    task_page(|l| {
        run(
            l,
            r#"
            const log=[], control=new TaskController();
            const s=control.signal;
            s.addEventListener("abort", e=>e.stopImmediatePropagation());
            const a=AbortSignal.any([s,s]), b=AbortSignal.any([a,new AbortController().signal]);
            let freed;
            navigator.locks.request("r",()=>new Promise(ok=>{freed=ok}));
            navigator.locks.request("r",{signal:s},()=>log.push("ran lock"))
                .catch(e=>log.push(e.name));
            scheduler.postTask(()=>log.push("ran task"),{signal:s}).catch(e=>log.push(e));
            scheduler.postTask(()=>log.push("ran composed"),{signal:b}).catch(e=>log.push(e));
            b.dispatchEvent(new Event("abort"));
            log.push(b.aborted);
            control.abort("stopped");
            log.push(a.reason,b.reason);
        "#,
        )
        .result
        .unwrap();
        run(l, "freed()").result.unwrap();
        l.run_until_idle();
        assert_eq!(log(l), "false,stopped,stopped,AbortError,stopped,stopped");
        assert_eq!(l.next_timer_due(), None);
    });
}

#[test]
fn signals_changed_during_iteration_and_option_conversion_are_observed() {
    task_page(|l| {
        run(
            l,
            r#"
            const log=[],c=new AbortController(), other=new AbortController();
            function* inputs(){
                yield c.signal;
                c.abort("inside");
                yield other.signal;
            }
            const combined=AbortSignal.any(inputs());
            log.push(combined.reason);
            const d=new AbortController();
            scheduler.postTask(()=>log.push("unexpected"),{
                signal:d.signal,
                priority:{toString(){d.abort("changed");return "background"}}
            }).catch(e=>log.push(e));
        "#,
        )
        .result
        .unwrap();
        l.run_until_idle();
        assert_eq!(log(l), "inside,changed");
    });
}

#[test]
fn task_signal_and_lock_brands_survive_replaced_globals_and_parent_classes() {
    task_page(|l| {
        run(l,r#"
            const log=[], fail=()=>{throw new Error("replaced")};
            const Base=AbortController,Signal=AbortSignal;
            window.Promise=window.AbortController=window.AbortSignal=fail;
            Set.prototype.add=Set.prototype.delete=Set.prototype.forEach=fail;
            WeakMap.prototype.get=WeakMap.prototype.set=Reflect.construct=fail;
            window.WeakMap=fail;
            EventTarget.prototype.addEventListener=EventTarget.prototype.dispatchEvent=fail;
            const locks=navigator.locks;
            Object.setPrototypeOf(TaskController,fail);
            class Derived extends TaskController {}
            const c=new Derived({priority:"background"});
            log.push(c instanceof Derived,c.signal instanceof Signal,c.signal.priority);
            c.signal.onprioritychange=e=>log.push(e.previousPriority);
            scheduler.postTask(()=>log.push("job"),{signal:c.signal});
            c.setPriority("user-blocking");
            locks.request("entry",l=>{log.push(l.name,l.mode)});
            const brand=f=>{try{f();log.push("bad")}catch(e){log.push(e.name)}};
            brand(()=>TaskController.prototype.setPriority.call(new Base(),"background"));
            brand(()=>Object.getOwnPropertyDescriptor(TaskSignal.prototype,"priority").get.call(new Base().signal));
            brand(()=>LockManager.prototype.request.call({}, "x",()=>{}));
            brand(()=>new TaskSignal());
        "#).result.unwrap();
        l.run_until_idle();
        assert_eq!(
            log(l),
            "true,true,background,background,TypeError,TypeError,TypeError,TypeError,entry,exclusive,job"
        );
    });
}

#[test]
fn composite_signals_release_other_roots_and_preflight_capacity_atomically() {
    task_page(|l| {
        run(
            l,
            r#"
            const log=[], root=new AbortController(), full=new AbortController();
            for(let i=0;i<256;i++)AbortSignal.any([full.signal]);
            for(let i=0;i<260;i++) {
                try { AbortSignal.any([root.signal,full.signal]);log.push("bad") }
                catch(e) { if(e.name!=="QuotaExceededError")throw e }
            }
            const other=new AbortController();
            for(let i=0;i<256;i++)AbortSignal.any([root.signal,other.signal]);
            other.abort();
            const one=AbortSignal.any([root.signal]), two=AbortSignal.any([one,root.signal]);
            root.signal.onabort=()=>log.push(one.reason,two.reason);
            let count=0;two.onabort=()=>{count++};
            root.abort("end");
            log.push(count);
            const inputs=Array.from({length:128},()=>new AbortController().signal);
            const group=AbortSignal.any(inputs);
            try {AbortSignal.any([group,new AbortController().signal])}catch(e){log.push(e.name)}
        "#,
        )
        .result
        .unwrap();
        assert_eq!(log(l), "end,end,1,QuotaExceededError");
    });
}

#[test]
fn live_signal_budget_is_shared_by_jobs_and_waiting_locks_then_released() {
    task_page(|l| {
        run(
            l,
            r#"
            const log=[], c=new AbortController(), s=AbortSignal.any([c.signal]);
            let freed;
            navigator.locks.request("r",()=>new Promise(ok=>{freed=ok}));
            for(let i=0;i<256;i++)
                scheduler.postTask(()=>{}, {signal:i%2?s:c.signal});
            navigator.locks.request("r",{signal:s},()=>log.push("bad")).catch(e=>log.push(e.name));
        "#,
        )
        .result
        .unwrap();
        l.run_until_idle();
        run(
            l,
            r#"
            navigator.locks.request("r",{signal:s},()=>log.push("free"));
            freed();
        "#,
        )
        .result
        .unwrap();
        l.run_until_idle();
        assert_eq!(log(l), "QuotaExceededError,free");
        assert_eq!(l.timer_count(), 0);
    });
}

#[test]
fn user_timing_reads_dictionary_members_once_in_webidl_order() {
    let mut l = new_loop();
    l.set_time(25);
    run(
        &mut l,
        r#"
      var log=[];
      const p=performance, order=[];
      const mark=p.mark("a",{get startTime(){order.push("time");return 4},
          get detail(){order.push("detail");return {v:1}}});
      log.push(order.join("/"),mark.startTime,mark.detail.v);
      order.length=0;
      const m=p.measure("range",{
          get start(){order.push("start");return "a"},
          get end(){order.push("end");return 9},
          get detail(){order.push("detail");return null},
          get duration(){order.push("duration");return undefined}
      });
      log.push(order.join("/"),m.startTime,m.duration);
      p.mark("7",{startTime:2});p.mark("8",{startTime:15});
      log.push(p.measure("numeric names",7,8).duration);
      log.push(p.measure("empty",null).duration);
    "#,
    );
    assert_eq!(
        log(&mut l),
        "detail/time,4,1,detail/duration/end/start,4,5,13,25"
    );
}

#[test]
fn user_timing_absent_options_do_not_consult_the_page_and_failed_conversions_are_atomic() {
    let mut l = new_loop();
    l.set_time(41);
    run(
        &mut l,
        r#"
      var log=[];
      const p=performance;
      Object.defineProperty(Object.prototype,"startTime",{get(){return 7},configurable:true});
      Object.defineProperty(Object.prototype,"detail",{get(){return "surprise"},configurable:true});
      const a=p.mark("plain");
      delete Object.prototype.startTime;delete Object.prototype.detail;
      log.push(a.startTime,a.detail===null);
      const reject=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
      log.push([()=>p.mark(Symbol()),()=>p.mark("bad",false),()=>p.mark("bad",{startTime:1n}),
        ()=>p.measure(Symbol()),()=>p.measure("bad",{duration:1n,start:0}),
        ()=>p.getEntriesByName(),()=>p.getEntriesByType(),()=>p.clearMarks(Symbol()),
        ()=>p.getEntriesByName(Symbol()),()=>p.clearMeasures(Symbol())].every(reject));
      log.push(p.getEntries().length);
    "#,
    );
    assert_eq!(log(&mut l), "41,true,true,1");
}

#[test]
fn user_timing_limits_apply_before_detail_cloning_and_after_reentrant_getters() {
    let mut l = new_loop();
    run(
        &mut l,
        r#"
      var log=[];
      const p=performance, why=fn=>{try{fn();return "ok"}catch(e){return e.name}};
      let reads=0;
      // The clone codec rejects functions. Check admission before invoking it.
      const detail=()=>{};
      const large="x".repeat(1025);
      log.push(why(()=>p.mark(large,{detail})),reads);
      p.clearMarks();
      for(let i=0;i<4095;i++)p.mark("same");
      log.push(why(()=>p.mark("outer",{get detail(){reads++;p.mark("inside");return 1}})),p.getEntries().length);
      log.push(why(()=>p.measure("full",{start:0,detail})),reads);
    "#,
    );
    assert_eq!(
        log(&mut l),
        "QuotaExceededError,0,QuotaExceededError,4096,QuotaExceededError,1"
    );
}
