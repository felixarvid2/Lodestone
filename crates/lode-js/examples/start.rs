//! What a page's script context costs before the page's own scripts, and what the first use of
//! some lazily installed bindings adds: medians in milliseconds.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use lode_js::{EventLoop, JsContext, Limits, LoopLimits};

const USES: &[(&str, &str)] = &[
    (
        "events",
        "document.addEventListener('x', function(){}); document.dispatchEvent(new Event('x'))",
    ),
    (
        "elements",
        "var d=document.createElement('div'); d.className='a'; d.id='b'; document.documentElement.appendChild(d); d.classList.add('c')",
    ),
    ("fetch", "new Request('https://a.test/'); new Headers()"),
    ("streams", "new ReadableStream()"),
    ("url", "new URL('https://a.test/x').href"),
    ("intl", "new Intl.DateTimeFormat('sv').format(0)"),
    (
        "custom",
        "customElements.define('x-a', class extends HTMLElement{})",
    ),
    ("forms", "document.createElement('input').value='a'"),
];

fn page() -> EventLoop {
    let doc = lode_html::parse_document("<!doctype html><body><p>a").document;
    let mut page = EventLoop::new(Limits::default(), LoopLimits::default());
    page.js_mut()
        .attach_document(Rc::new(RefCell::new(doc)))
        .expect("the bindings");
    page
}

fn median(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn main() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let runs = 31;
            let time = |use_: Option<&str>| {
                median(
                    (0..runs)
                        .map(|_| {
                            let start = Instant::now();
                            let mut page = page();
                            if let Some(source) = use_
                                && let Err(error) = page.js_mut().eval(source)
                            {
                                println!("{source}: {error:?}");
                            }
                            let took = start.elapsed().as_secs_f64() * 1e3;
                            drop(page);
                            took
                        })
                        .collect(),
                )
            };
            println!(
                "bare engine {:.3}",
                median(
                    (0..runs)
                        .map(|_| {
                            let start = Instant::now();
                            std::hint::black_box(JsContext::new(Limits::default()));
                            start.elapsed().as_secs_f64() * 1e3
                        })
                        .collect()
                )
            );
            let base = time(None);
            println!("page        {base:.3}");
            for (name, source) in USES {
                println!("{name:11} +{:.3}", time(Some(source)) - base);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
