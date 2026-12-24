//! A page is shown as far as it is parsed while its parser waits for a script, or when its scripts
//! take long (see the `script_parse` module), and comes out the same as when it waits.

use std::time::{Duration, Instant};

use lode_net::ReferrerPolicy;
use lodestone::View;

use crate::deferred_scripts::{
    GREEN, RED, RED_BOX, color, finished, load_page, load_page_paced, pump_for, pump_until, title,
};

const BOX: &str = "<body style='margin:0'><div id=box style='height:40px;background:green'></div>x";

fn string(view: &mut View, code: &str) -> String {
    view.evaluate_script_string(code).unwrap()
}

const HAS_LATE: &str = "String(document.getElementById('late'))";

#[test]
fn what_is_parsed_is_shown_while_a_script_is_fetched() {
    let (mut view, net) = load_page(
        "<script defer src=d.js></script>",
        &format!(
            "{BOX}<script src=a.js></script><b id=late></b>
             <script>note(typeof a + document.readyState + !!document.getElementById('late'))</script>
             <script src=b.js></script><i>"
        ),
    );
    net.answer("d.js", Some("note('d')"));
    net.answer("b.js", Some("note('b')"));
    assert!(view.pump(Instant::now()).wants_frame);
    assert_eq!(color(&mut view), GREEN);
    pump_for(&mut view, Duration::from_millis(40));
    assert_eq!(string(&mut view, HAS_LATE), "null");
    assert_eq!(string(&mut view, "document.readyState"), "loading");
    assert!(!finished(&mut view), "the load waits for the parse");
    assert!(view.pending_subresources() > 0);
    net.answer(
        "a.js",
        Some(&format!(
            "var a = 1; note('a:' + document.readyState + !!document.getElementById('late') +
             document.currentScript.getAttribute('src')); {RED_BOX}"
        )),
    );
    pump_until(
        &mut view,
        "- a:loadingfalsea.js numberloadingtrue b d dcl:interactive load",
    );
    assert_eq!(color(&mut view), RED);
    assert_eq!(
        string(&mut view, "document.body.lastElementChild.localName"),
        "i"
    );
    pump_for(&mut view, Duration::from_millis(5));
    assert!(finished(&mut view));
    assert_eq!(view.pending_subresources(), 0);
}

#[test]
fn scripts_that_take_long_let_the_page_be_shown() {
    // Before the body there is nothing to show, so even a slow machine
    // cannot pause before 'a'. The first opportunity after the long script
    // is the green box, just before 'b' turns it red.
    let (mut view, _net) = load_page(
        "<script>for (const end = Date.now() + 100; Date.now() < end;); note('a')</script>",
        &format!("{BOX}<b id=late></b><script>note('b'); {RED_BOX}</script>"),
    );
    assert_eq!(title(&view), "- a");
    assert!(view.loading());
    assert!(view.pump(Instant::now()).wants_frame);
    assert_eq!(color(&mut view), GREEN);
    pump_until(&mut view, "- a b dcl:interactive load");
    assert_eq!(color(&mut view), RED);
    pump_for(&mut view, Duration::from_millis(5));
    assert!(finished(&mut view) && !view.loading());
}

#[test]
fn a_script_that_arrives_wakes_the_embedder() {
    let (mut view, net) = load_page("", &format!("{BOX}<script src=a.js></script>"));
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    view.set_waker(std::sync::Arc::new(move || {
        let _ = tx.lock().unwrap().send(());
    }));
    pump_for(&mut view, Duration::from_millis(20));
    while rx.try_recv().is_ok() {}
    assert!(view.awaits_wake());
    net.answer("a.js", Some("note('a')"));
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(view.awaits_wake(), "it came after the last pump");
    pump_until(&mut view, "- a dcl:interactive load");
    // The thread that fetched ends its job a moment after it has woken.
    let end = Instant::now() + Duration::from_secs(5);
    while view.awaits_wake() && Instant::now() < end {
        view.pump(Instant::now());
    }
    assert!(!view.awaits_wake());
}

#[test]
fn a_script_that_fails_lets_the_parser_go_on() {
    let (mut view, net) = load_page(
        "",
        &format!("{BOX}<script src=a.js onerror=\"note('error')\"></script><b id=late>"),
    );
    pump_for(&mut view, Duration::from_millis(20));
    assert_eq!(title(&view), "-");
    net.answer("a.js", None);
    pump_until(&mut view, "- error dcl:interactive load");
    assert_eq!(string(&mut view, HAS_LATE), "[object HTMLElement]");
}

#[test]
fn what_the_script_writes_comes_before_the_rest() {
    let (mut view, net) = load_page(
        "",
        &format!("{BOX}<p id=p>1<script src=a.js></script>4<script>note(p.textContent)</script>"),
    );
    pump_for(&mut view, Duration::from_millis(20));
    net.answer(
        "a.js",
        Some("document.write('2<script src=b.js><\\/script>3')"),
    );
    pump_for(&mut view, Duration::from_millis(40));
    assert_eq!(string(&mut view, "p.textContent"), "12");
    net.answer("b.js", Some("document.write('b')"));
    pump_until(&mut view, "- 12b34note(p.textContent) dcl:interactive load");
}

#[test]
fn scripts_wait_for_a_sheet_that_the_parser_met_later() {
    let (mut view, net) = load_page(
        "",
        &format!(
            "{BOX}<script src=a.js></script><link rel=stylesheet href=s.css>
             <script>note(getComputedStyle(box).backgroundColor)</script>"
        ),
    );
    pump_for(&mut view, Duration::from_millis(20));
    assert_eq!(color(&mut view), GREEN);
    net.answer("a.js", Some("note('a')"));
    pump_for(&mut view, Duration::from_millis(60));
    assert_eq!(title(&view), "- a");
    assert_eq!(color(&mut view), GREEN, "what was shown stays");
    net.answer("s.css", Some("#box { background: red !important }"));
    pump_until(&mut view, "- a rgb(255, 0, 0) dcl:interactive load");
    assert_eq!(color(&mut view), RED);
}

#[test]
fn a_stopped_load_ends_the_parse() {
    let (mut view, _net) = load_page(
        "",
        &format!("{BOX}<script src=a.js></script><b id=late></b>"),
    );
    pump_for(&mut view, Duration::from_millis(20));
    view.stop();
    pump_until(&mut view, "- dcl:interactive load");
    assert!(!view.loading());
    assert_eq!(string(&mut view, HAS_LATE), "null");
    assert!(finished(&mut view));
    assert_eq!(view.pending_subresources(), 0);
}

#[test]
fn the_page_can_change_under_the_parser() {
    let (mut view, net) = load_page(
        "",
        &format!(
            "{BOX}<div id=outer><p id=p>1<script>
               setTimeout(() => {{ window.kept = outer; outer.remove(); document.body.append('T') }})
             </script><script src=a.js></script>2<p>3</div>4"
        ),
    );
    pump_for(&mut view, Duration::from_millis(40));
    assert_eq!(
        string(&mut view, "String(document.getElementById('outer'))"),
        "null"
    );
    net.answer("a.js", Some("note('a')"));
    pump_until(&mut view, "- a dcl:interactive load");
    // The parser goes on in the element that it has open, wherever that is.
    let outer = "kept.querySelectorAll('script').forEach(s => s.remove());
                 kept.innerHTML.replace(/\\s+/g, '')";
    assert_eq!(string(&mut view, outer), "<pid=\"p\">12</p><p>3</p>");
    let body = "document.body.lastChild.data";
    assert_eq!(string(&mut view, body), "T4");
}

#[test]
fn a_late_style_and_base_count() {
    let (mut view, net) = load_page(
        "",
        &format!(
            "{BOX}<script src=a.js></script>
             <style>#box {{ background: red !important }}</style>
             <base href=/other/><a id=a href=x>x</a>"
        ),
    );
    pump_for(&mut view, Duration::from_millis(20));
    net.answer("a.js", Some(""));
    pump_until(&mut view, "- dcl:interactive load");
    assert_eq!(color(&mut view), RED);
    assert_eq!(string(&mut view, "a.href"), "http://example.test/other/x");
}

/// Trusted Types take a script for the parser's own as it was when the parser made it, also when
/// the parser does not run it at once.
#[test]
fn a_script_changed_while_the_parser_waits_is_not_the_parsers() {
    let policy = "<meta http-equiv=Content-Security-Policy
                   content=\"require-trusted-types-for 'script'\">";
    for change in ["g.append(\"note('bad')\")", "g.src = 'x.js'", ""] {
        let (mut view, net) = load_page(
            policy,
            &format!(
                "{BOX}<script>
                   const change = setInterval(() => {{
                     const g = document.getElementById('g');
                     if (g) {{ clearInterval(change); note('found'); try {{ {change} }} catch {{}} }}
                   }}, 1)
                 </script><script src=a.js></script><link rel=stylesheet href=s.css>
                 <script id=g>note('parsed');</script>"
            ),
        );
        pump_for(&mut view, Duration::from_millis(20));
        net.answer("a.js", Some(""));
        net.answer("x.js", Some("note('bad')"));
        pump_until(&mut view, "- found");
        net.answer("s.css", Some(""));
        // `src` is a sink itself: that change does not come about.
        let ran = if change.contains("append") {
            ""
        } else {
            "parsed "
        };
        pump_until(&mut view, &format!("- found {ran}dcl:interactive load"));
    }
}

#[test]
fn a_stopped_load_does_not_navigate_for_a_refresh() {
    let (mut view, net) = load_page(
        "<meta http-equiv=refresh content='1;url=/next'>",
        &format!("{BOX}<script src=a.js></script>"),
    );
    net.answer("next", Some("next"));
    pump_for(&mut view, Duration::from_millis(20));
    view.stop();
    for s in 0..3 {
        view.pump(Instant::now() + Duration::from_secs(s));
    }
    pump_for(&mut view, Duration::from_millis(20));
    assert_eq!(string(&mut view, "location.pathname"), "/");
}

#[test]
fn deferred_scripts_wait_for_a_sheet_at_the_end() {
    let (mut view, net) = load_page(
        "<script defer src=d.js></script>",
        &format!("{BOX}<script src=a.js></script><link rel=stylesheet href=s.css>"),
    );
    net.answer("d.js", Some("note(getComputedStyle(box).width)"));
    pump_for(&mut view, Duration::from_millis(20));
    net.answer("a.js", Some("note('a')"));
    pump_for(&mut view, Duration::from_millis(60));
    assert_eq!(title(&view), "- a");
    net.answer("s.css", Some("#box { width: 7px }"));
    pump_until(&mut view, "- a 7px dcl:interactive load");
}

#[test]
fn a_late_referrer_policy_counts() {
    let (mut view, net) = load_page(
        "",
        &format!(
            "{BOX}<script src=a.js></script><meta name=referrer content=no-referrer>
             <link rel=stylesheet href=s.css><img src=i.svg>
             <style>@font-face {{ font-family: f; src: url(f.woff) }} body {{ font: 9px f }}</style>"
        ),
    );
    for name in ["s.css", "i.svg", "f.woff"] {
        net.answer(name, None);
    }
    pump_for(&mut view, Duration::from_millis(20));
    net.answer("a.js", Some(""));
    pump_until(&mut view, "- dcl:interactive load");
    for name in ["s.css", "i.svg", "f.woff"] {
        assert_eq!(net.policy(name), Some(ReferrerPolicy::NoReferrer), "{name}");
    }
}

/// Every order in which the files of a page can come gives the same document.
#[test]
fn the_document_is_the_same_whenever_the_scripts_come() {
    let body = format!(
        "{BOX}<table><tr><td>1<script src=a.js></script>2<b>3<p>4<script src=b.js></script>
         </b>5</p><select><option>o<script src=c.js></script></select></table>
         <svg><title>t</title></svg><div><script src=d.js></script></div><script src=e.js></script>
         <details name=n open>1</details><details name=n open>2</details>"
    );
    let files = [
        ("a.js", "document.write('<td>A<i>')"),
        ("b.js", "document.querySelector('td').append('B')"),
        ("c.js", "document.body.prepend(document.querySelector('b'))"),
        ("d.js", "document.write('<p>D')"),
        ("e.js", "document.querySelector('table').remove()"),
    ];
    let mut seen: Option<String> = None;
    for order in 0..12u32 {
        let (mut view, net) = load_page("", &body);
        for i in 0..files.len() as u32 {
            let at = ((i * (1 + order % 4) + order) % 5) as usize;
            let (name, text) = files[at];
            net.answer(name, Some(text));
            pump_for(&mut view, Duration::from_millis(u64::from(order % 3) * 6));
        }
        pump_until(&mut view, "- dcl:interactive load");
        let html = string(&mut view, "document.documentElement.outerHTML");
        assert!(html.contains("<p>D"), "{html}");
        match &seen {
            Some(first) => assert_eq!(&html, first, "{order}"),
            None => seen = Some(html),
        }
    }
}

#[test]
fn a_page_is_loading_until_its_load_event() {
    // A timer that keeps changing the page puts off the rendering update that the event follows.
    let body = "<script>setInterval(() => box.style.height = Math.random() + 'px')</script>";
    let (mut view, net) = load_page_paced(
        "<script defer src=a.js></script>",
        &format!("{BOX}{body}"),
        true,
    );
    pump_for(&mut view, Duration::from_millis(20));
    // Long after the last update the timer brings one, and the script comes just after that: the
    // next update is a frame away for as long as the time that the page is given stands still.
    let mut now = Instant::now() + Duration::from_millis(200);
    view.pump(now);
    net.answer("a.js", Some("note('a')"));
    let end = Instant::now() + Duration::from_secs(10);
    while view.pending_subresources() > 0 {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
        view.pump(now);
    }
    assert!(!finished(&mut view), "the event waits for the update");
    assert!(view.loading(), "nothing on its way and no event yet");
    while !finished(&mut view) {
        assert!(view.loading() && Instant::now() < end);
        now += Duration::from_millis(1);
        view.pump(now);
    }
    assert_eq!(title(&view), "- a dcl:interactive load");
}
