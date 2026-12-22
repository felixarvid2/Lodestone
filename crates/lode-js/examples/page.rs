//! Runs the inline scripts of an HTML file with the bindings but no layout, `N` times, and
//! prints the median time of each part in milliseconds: `page FILE.html [N]`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use lode_js::dom::navigation::{Navigation, Position};
use lode_js::{EventLoop, Limits, LoopLimits};

fn scripts(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<script>") {
        let body = &rest[start + 8..];
        let end = body.find("</script>").expect("a closed script");
        found.push(body[..end].to_owned());
        rest = &body[end..];
    }
    found
}

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("a file");
    let runs: usize = args.next().map_or(1, |n| n.parse().expect("a count"));
    let html = std::fs::read_to_string(&file).expect("the file");
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let sources = scripts(&html);
            let shell: String = sources.iter().fold(html.clone(), |html, source| {
                html.replace(source.as_str(), "")
            });
            let mut times = Vec::new();
            for run in 0..runs {
                let doc = lode_html::parse_document(&shell).document;
                let limits = Limits {
                    deadline: Some(Duration::from_secs(600)),
                    ..Limits::default()
                };
                let start = Instant::now();
                let mut page = EventLoop::new(limits, LoopLimits::default());
                page.js_mut()
                    .attach_document(Rc::new(RefCell::new(doc)))
                    .expect("the bindings");
                let position = Position {
                    index: 0,
                    length: 1,
                    state: None,
                    manual: false,
                };
                let nav = Navigation::new(
                    url::Url::parse("https://a.test/").expect("a URL"),
                    position,
                    |_, u| u.clone(),
                    |_, _| true,
                    |_, _, _| {},
                );
                page.js_mut()
                    .attach_navigation(Rc::new(RefCell::new(nav)))
                    .expect("a window");
                let started = start.elapsed();
                for source in &sources {
                    if let Err(error) = page.js_mut().eval(source)
                        && run == 0
                    {
                        println!("{error:?}");
                    }
                }
                let ran = start.elapsed();
                if run == 0 {
                    println!("title {:?}", page.js_mut().eval("document.title"));
                }
                times.push((ran, started));
            }
            times.sort();
            let (ran, started) = times[times.len() / 2];
            println!(
                "{file}: start {:.1} scripts {:.1}",
                started.as_secs_f64() * 1e3,
                (ran - started).as_secs_f64() * 1e3
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
