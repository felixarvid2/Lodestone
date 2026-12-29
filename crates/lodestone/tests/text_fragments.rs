//! Links to text (`#:~:text=`, the `text_fragment` module). `MockFetcher`; no sockets.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{AllowAll, Engine, EngineConfig, View, ViewConfig, ViewServices};

const HEAD: &str = "<!DOCTYPE html><style>body{margin:0;font:20px/20px sans-serif}\
    p{margin:0}.s{height:1000px}</style>";
const BODY: &str = "<p>The cats sat.</p><div class=s></div><p id=el>Element</p><div class=s></div>\
    <p>An <b>impor</b>tant thing: alpha beta.</p><div class=s></div>\
    <details><summary>more</summary><p>hidden secret words</p></details><div class=s></div>";

/// A view of 300x200 at `url`, where every path of both hosts has the page.
fn open(url: &str, script: &str) -> View {
    open_body(url, script, BODY)
}

/// The same with a page body of its own.
fn open_body(url: &str, script: &str, body: &str) -> View {
    let mock = Arc::new(MockFetcher::new());
    let page = format!("{HEAD}{script}{body}");
    for host in ["a.test", "b.test"] {
        for path in ["doc", "other"] {
            mock.respond(
                &format!("https://{host}/{path}"),
                200,
                &[("Content-Type", "text/html")],
                page.as_bytes(),
            );
        }
    }
    let config = EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    };
    let mut v = Engine::new(config).create_view_with(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        ViewServices {
            fetcher: Some(mock),
            delegate: Box::new(AllowAll),
            policy: None,
        },
    );
    v.load_url(url);
    run(&mut v, 0);
    v
}

/// Runs `body` with the stack that script needs.
fn scripted(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn run(v: &mut View, ms: u64) {
    let now = Instant::now() + Duration::from_millis(ms);
    for _ in 0..8 {
        v.pump(now);
    }
}

/// How many of the painted pixels are the colour behind a passage.
fn marked(v: &mut View) -> usize {
    let frame = v.render();
    frame
        .rgba
        .chunks_exact(4)
        .filter(|p| p[..3] == [0xE9, 0xD2, 0xFD])
        .count()
}

#[test]
fn a_link_to_a_text_shows_it_in_the_middle() {
    let mut v = open("https://a.test/doc#:~:text=important%20thing", "");
    // The line is at 2040; the middle of the view is 100 below its top.
    assert_eq!(v.scroll_y(), 2040.0 + 10.0 - 100.0);
    assert!(marked(&mut v) > 500);
    assert_eq!(v.url().unwrap().as_str(), "https://a.test/doc");
    v.scroll_page_to(0.0);
    assert_eq!(marked(&mut v), 0);
}

/// A pixel count of one exact colour in the rendered frame.
fn pixels(v: &mut View, rgb: [u8; 3]) -> usize {
    v.render()
        .rgba
        .chunks_exact(4)
        .filter(|p| p[..3] == rgb)
        .count()
}

#[test]
fn target_text_rules_style_the_passage_and_inherit() {
    let mut v = open(
        "https://a.test/doc#:~:text=important%20thing",
        "<style>body::target-text { background-color: rgb(0, 0, 255) } \
         p::target-text { background-color: rgb(0, 128, 0); color: white; \
         text-decoration: underline rgb(255, 0, 0) }</style>",
    );
    assert!(pixels(&mut v, [0, 128, 0]) > 500);
    assert_eq!(pixels(&mut v, [0, 0, 255]), 0);
    assert_eq!(pixels(&mut v, [0xE9, 0xD2, 0xFD]), 0);
    assert!(pixels(&mut v, [255, 0, 0]) > 20);
    // In a page without rules the default colours are unchanged.
    let mut plain = open("https://a.test/doc#:~:text=important%20thing", "");
    assert!(marked(&mut plain) > 500);
    // A rule on the parent reaches a passage in its descendant, and the nearer rule wins.
    let mut indirect = open(
        "https://a.test/doc#:~:text=important%20thing",
        "<style>body::target-text { background-color: rgb(0, 128, 0) }</style>",
    );
    assert!(pixels(&mut indirect, [0, 128, 0]) > 500);
    assert_eq!(pixels(&mut indirect, [0xE9, 0xD2, 0xFD]), 0);
}

#[test]
fn target_text_rules_reach_form_field_values() {
    let mut v = open_body(
        "https://a.test/doc#:~:text=important",
        "<style>input::target-text { background-color: rgb(0, 128, 0) }</style>",
        "<p><input value=\"important thing\"></p>",
    );
    assert!(pixels(&mut v, [0, 128, 0]) > 50);
}

#[test]
fn without_the_text_the_fragment_before_it_counts() {
    let mut v = open("https://a.test/doc#el:~:text=nowhere", "");
    assert_eq!(v.scroll_y(), 1020.0);
    assert_eq!(v.url().unwrap().fragment(), Some("el"));
    assert_eq!(marked(&mut v), 0);
    assert_eq!(open("https://a.test/doc#:~:text=cat", "").scroll_y(), 0.0);
}

#[test]
fn a_closed_details_opens_for_its_text() {
    let mut v = open("https://a.test/doc#:~:text=secret%20words", "");
    assert!(v.scroll_y() > 2900.0, "{}", v.scroll_y());
    assert!(marked(&mut v) > 500);
}

#[test]
fn script_sees_an_address_without_the_text() {
    scripted(|| {
        let v = open(
            "https://a.test/doc#el:~:text=alpha",
            "<script>const seen=[location.href,document.URL,location.hash];\
         onload=()=>{location.hash=':~:text=alpha%20beta';seen.push(location.href);\
         history.pushState(1,'','#x:~:text=y');seen.push(location.href,history.length);\
         seen.push(String(document.fragmentDirective),typeof FragmentDirective);\
         document.title=seen.join(' ')}</script>",
        );
        assert_eq!(
            v.title().unwrap(),
            "https://a.test/doc#el https://a.test/doc#el #el https://a.test/doc \
         https://a.test/doc#x 2 [object FragmentDirective] function"
        );
    });
}

#[test]
fn a_link_in_the_page_goes_to_a_text_of_it() {
    scripted(|| {
        let mut v = open(
            "https://a.test/doc",
            "<script>onload=()=>{location.href='#:~:text=alpha'}</script>",
        );
        run(&mut v, 50);
        assert_eq!(v.scroll_y(), 1950.0);
        assert!(marked(&mut v) > 300);
    });
}

#[test]
fn text_that_comes_later_is_found_unless_the_user_went_on() {
    scripted(|| {
        let late = "<script>setTimeout(()=>{document.querySelector('.s').innerHTML=\
        '<p style=\"padding-top:600px\">brought later'},100)</script>";
        let mut v = open("https://a.test/doc#:~:text=brought%20later", late);
        assert_eq!(v.scroll_y(), 0.0);
        run(&mut v, 200);
        assert_eq!(v.scroll_y(), 620.0 + 10.0 - 100.0);
        let mut v = open("https://a.test/doc#:~:text=brought%20later", late);
        v.scroll_page_to(300.0);
        run(&mut v, 200);
        assert_eq!(v.scroll_y(), 300.0);
    });
}

#[test]
fn a_page_cannot_ask_another_origin_for_a_text() {
    scripted(|| {
        let go = |to: &str| {
            let mut v = open(
                "https://a.test/other",
                &format!(
                    "<script>if(location.pathname=='/other'&&location.host=='a.test')\
                 onload=()=>{{location.href='{to}#:~:text=alpha'}}</script>"
                ),
            );
            run(&mut v, 50);
            (v.url().unwrap().to_string(), v.scroll_y())
        };
        assert_eq!(go("/doc"), ("https://a.test/doc".into(), 1950.0));
        assert_eq!(go("https://b.test/doc"), ("https://b.test/doc".into(), 0.0));
    });
}
