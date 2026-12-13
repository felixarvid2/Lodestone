//! Exercise the page bindings with short, reproducible sequences of DOM operations.
//! Bytes select complete statements. No input text is evaluated as JavaScript.

use std::{cell::RefCell, collections::HashSet, fmt::Write, rc::Rc};

use lode_dom::Document;
use lode_js::{EventLoop, Limits, LoopLimits, Value};

const STEPS: usize = 24;
const SOURCE_BYTES: usize = 4096;

pub fn fuzz_script(data: &[u8]) {
    // The Boa parser and VM need a large native stack, including in the debug test suite.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(scope, || run(data))
            .expect("script thread")
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e));
    });
}

fn run(data: &[u8]) {
    let doc = Rc::new(RefCell::new(
        lode_html::parse_document("<!doctype html><body><main></main><input><input type=checkbox>")
            .document,
    ));
    let limits = LoopLimits {
        max_timers: STEPS,
        max_tasks: STEPS,
        max_microtasks: STEPS,
        max_microtasks_per_checkpoint: STEPS,
        max_tasks_per_run: STEPS,
        ..Default::default()
    };
    let mut page = EventLoop::new(
        Limits {
            max_source_bytes: SOURCE_BYTES,
            ..Default::default()
        },
        limits,
    );
    page.js_mut().attach_document(doc.clone()).unwrap();
    let mut src = String::from(
        r#"
        (function() {
            const box = document.querySelector("main");
            const field = box.nextSibling;
            const check = field.nextSibling;
            let count = 0;
            function tick() {
                check.checked = !check.checked;
                box.setAttribute("data-ticks", ++count);
            }
            box.addEventListener("tick", tick);
    "#,
    );
    let mut timers = 0;
    let mut ticks = 0;
    for &byte in data.iter().take(STEPS) {
        let n = byte >> 4;
        match byte & 15 {
            0 => write!(src, "box.innerHTML = '<i>{n}</i><b>two</b>';").unwrap(),
            1 => write!(src, "box.textContent = '{n}';").unwrap(),
            2 => src.push_str("box.appendChild(document.createElement('span'));"),
            3 => src.push_str("if (box.firstChild) box.removeChild(box.firstChild);"),
            4 => src.push_str("if (box.firstChild) box.appendChild(box.firstChild);"),
            5 => src.push_str("box.insertAdjacentHTML('afterbegin','<u>x</u>');"),
            6 => src.push_str("box.insertAdjacentText('beforeend','<&>');"),
            7 => src.push_str("box.innerHTML = box.innerHTML;"),
            8 => write!(src, "field.value = 'value{n}';").unwrap(),
            9 => src.push_str("field.defaultValue = box.textContent;"),
            10 => src.push_str("box.textContent = field.value;"),
            11 => {
                src.push_str("box.dispatchEvent(new Event('tick'));");
                ticks += 1;
            }
            12 => {
                write!(src, "setTimeout(tick,{n});").unwrap();
                timers += 1;
                ticks += 1;
            }
            13 => {
                src.push_str("queueMicrotask(tick);");
                ticks += 1;
            }
            14 => src.push_str("clearTimeout(setTimeout(tick, 1));"),
            _ => src.push_str("box.setAttribute('data-state', check.checked);"),
        }
    }
    src.push_str("box.removeEventListener('tick', tick); })();");
    assert!(src.len() <= SOURCE_BYTES);
    page.run_script_now(&src).unwrap().result.unwrap();
    assert_eq!(page.timer_count(), timers);
    assert!(page.timer_count() <= limits.max_timers);
    assert_eq!(page.queued_microtasks(), 0);
    let reports = page.run_until(32);
    assert_eq!(reports.len(), timers);
    for report in reports {
        report.result.unwrap();
    }
    assert_eq!(page.timer_count(), 0);
    assert_eq!(page.queued_tasks(), 0);
    assert_eq!(page.js().tracked_listeners(), 0);
    assert_eq!(
        page.js_mut()
            .eval("document.querySelector('[type=checkbox]').checked"),
        Ok(Value::Bool(ticks % 2 == 1))
    );

    assert_eq!(
        page.js_mut()
            .eval("Number(document.querySelector('main').getAttribute('data-ticks'))"),
        Ok(Value::Number(f64::from(ticks)))
    );
    page.js_mut().collect_garbage();
    let mut doc = doc.borrow_mut();
    doc.collect();
    assert_eq!(page.js().tracked_wrappers(), 1);
    assert!(doc.is_pinned(doc.root()));
    check_tree(&doc);
}

// After the IIFE and the last timer, only document is pinned. All live nodes
// must be reachable exactly once and the child and sibling links must agree.
fn check_tree(doc: &Document) {
    assert!(doc.live_count() <= 8 + 4 * STEPS);
    let mut seen = HashSet::new();
    let mut stack = vec![doc.root()];
    while let Some(parent) = stack.pop() {
        assert!(seen.insert(parent));
        assert_eq!(doc.is_pinned(parent), parent == doc.root());
        let mut previous = None;
        for (i, child) in doc.children(parent).enumerate() {
            assert!(i < doc.live_count());
            let n = doc.node(child);
            assert_eq!(n.parent(), Some(parent));
            assert_eq!(n.prev_sibling(), previous);
            previous = Some(child);
            stack.push(child);
        }
        assert_eq!(doc.node(parent).last_child(), previous);
    }
    assert_eq!(seen.len(), doc.live_count());
}

#[test]
fn script_sequences_finish_with_a_consistent_document() {
    fuzz_script(&[]);
    fuzz_script(&(0..16).collect::<Vec<_>>());
    fuzz_script(&[12; STEPS]);
    fuzz_script(&[13; STEPS]);
    fuzz_script(&[11; STEPS + 1]);
    fuzz_script(&[5, 6, 7, 4, 3, 11, 12, 14, 8, 10, 9]);
}
