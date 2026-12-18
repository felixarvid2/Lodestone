//! A frame document collects its author sheets again when its scripts change them: an inserted,
//! edited or removed `<style>`, an inserted `<link rel=stylesheet>` (loaded as at the build), a
//! CSSOM edit of a `<style>` sheet, adopted sheets and a changed `<base>`, under the frame's own
//! CSP (the build-time policy for inline `<style>`, the policy in force for links).

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{AllowAll, Engine, EngineConfig, View, ViewConfig, ViewEvent, ViewServices};

const PAGE: &str = "https://a.test/page";
const FRAME: &str = "https://a.test/frame";
const HTML: (&str, &str) = ("Content-Type", "text/html");
const CSS: (&str, &str) = ("Content-Type", "text/css");

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn messages(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
            _ => None,
        })
        .collect()
}

/// A page with one 100x100 frame at the top left whose document is `frame` (served with the
/// extra `headers`). The frame's `#a` and `#b` boxes are red unless its scripts say otherwise.
fn view(mock: &Arc<MockFetcher>, headers: &[(&str, &str)], frame: &str) -> View {
    let mut frame_headers = vec![HTML];
    frame_headers.extend_from_slice(headers);
    mock.respond(FRAME, 200, &frame_headers, frame.as_bytes());
    mock.respond(
        PAGE,
        200,
        &[HTML],
        format!(
            "<style>body{{margin:0}}iframe{{border:0;width:100px;height:100px;display:block}}\
             </style><iframe src={FRAME}></iframe>"
        )
        .as_bytes(),
    );
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.load_url(PAGE);
    messages(&mut v);
    v
}

/// The frame's base styles: no margin, two red 50x50 boxes (`#a` at y 0, `#b` at y 50).
const BOXES: &str = "body{margin:0}div{width:50px;height:50px;background:rgb(255,0,0)}";

/// Pumps until the frame logged `done` (or a few seconds passed), then a little longer.
fn wait_done(v: &mut View) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut out = messages(v);
    while !out.iter().any(|m| m == "done") && Instant::now() < deadline {
        v.pump(Instant::now());
        out.extend(messages(v));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(out.iter().any(|m| m == "done"), "{out:?}");
    for _ in 0..20 {
        v.pump(Instant::now());
        messages(v);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 4] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    f.rgba[i..i + 4].try_into().unwrap()
}

/// The colours of `#a` and `#b`.
fn boxes(v: &mut View) -> ([u8; 4], [u8; 4]) {
    (pixel(v, 10, 10), pixel(v, 10, 60))
}

fn fetched(mock: &MockFetcher, url: &str) -> bool {
    mock.calls().iter().any(|r| r.url.as_str() == url)
}

/// A frame document whose script (run after its `load`) is `script`, then logs `done`.
fn frame(head: &str, script: &str) -> String {
    format!(
        "<head><style nonce=n>{BOXES}</style>{head}</head><body><div id=a></div><div id=b></div>\
         <script nonce=n>onload=()=>{{{script};console.log('done')}};</script></body>"
    )
}

#[test]
fn an_inserted_style_applies() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "",
                "const s=document.createElement('style');\
                 s.textContent='#a{background:rgb(0,0,255)}';document.head.appendChild(s)",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (BLUE, RED));
    });
}

#[test]
fn an_edited_style_applies_its_new_text() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<style id=s>#a{background:rgb(0,0,255)}</style>",
                "document.getElementById('s').firstChild.data='#a{background:rgb(0,255,0)}'",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (GREEN, RED));
    });
}

#[test]
fn a_removed_style_stops_applying() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<style id=s>#a{background:rgb(0,0,255)}</style>",
                "document.getElementById('s').remove()",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (RED, RED));
    });
}

#[test]
fn an_inserted_link_loads_and_applies() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,0,255)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "",
                "const l=document.createElement('link');l.rel='stylesheet';l.href='/blue.css';\
                 document.head.appendChild(l)",
            ),
        );
        wait_done(&mut v);
        assert!(fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(boxes(&mut v), (RED, BLUE));
    });
}

#[test]
fn a_link_whose_disabled_attribute_changes_stops_and_starts_applying() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        )
        .respond(
            "https://a.test/green.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,255,0)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<link id=on rel=stylesheet href=/blue.css>\
                 <link id=off rel=stylesheet href=/green.css disabled>",
                "document.getElementById('on').disabled=true;\
                 document.getElementById('off').disabled=false",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (RED, GREEN));
        // Collecting the sheets again reads the frame's sheet cache: nothing is fetched twice.
        let calls = mock.calls();
        for url in ["https://a.test/blue.css", "https://a.test/green.css"] {
            assert_eq!(calls.iter().filter(|r| r.url.as_str() == url).count(), 1);
        }
    });
}

#[test]
fn an_inserted_style_without_the_nonce_is_not_applied() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[("Content-Security-Policy", "style-src 'self' 'nonce-n'")],
            &frame(
                "",
                "const s=document.createElement('style');\
                 s.textContent='#a{background:rgb(0,255,0)}';document.head.appendChild(s);\
                 const t=document.createElement('style');t.setAttribute('nonce','n');\
                 t.textContent='#b{background:rgb(0,0,255)}';document.head.appendChild(t)",
            ),
        );
        wait_done(&mut v);
        // The nonce'd one applies, so the sheets were collected again.
        assert_eq!(boxes(&mut v), (RED, BLUE));
    });
}

#[test]
fn an_inserted_link_the_csp_blocks_is_not_fetched() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,0,255)}",
        )
        .respond(
            "https://b.test/green.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,255,0)}",
        );
        let mut v = view(
            &mock,
            &[("Content-Security-Policy", "style-src 'self' 'nonce-n'")],
            &frame(
                "",
                "for(const h of ['https://b.test/green.css','/blue.css']){\
                 const l=document.createElement('link');l.rel='stylesheet';l.href=h;\
                 document.head.appendChild(l)}",
            ),
        );
        wait_done(&mut v);
        assert!(!fetched(&mock, "https://b.test/green.css"));
        assert!(fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(boxes(&mut v), (RED, BLUE));
    });
}

#[test]
fn a_late_meta_policy_blocks_a_link_inserted_after_it() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "",
                "const m=document.createElement('meta');\
                 m.setAttribute('http-equiv','Content-Security-Policy');\
                 m.setAttribute('content',\"style-src 'unsafe-inline'\");\
                 document.head.appendChild(m);\
                 const l=document.createElement('link');l.rel='stylesheet';l.href='/blue.css';\
                 document.head.appendChild(l);\
                 const s=document.createElement('style');\
                 s.textContent='#b{background:rgb(0,255,0)}';document.head.appendChild(s)",
            ),
        );
        wait_done(&mut v);
        assert!(!fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(boxes(&mut v), (RED, GREEN));
    });
}

#[test]
fn cssom_edits_of_a_style_sheet_and_adopted_sheets_apply() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<style id=s></style>",
                "document.getElementById('s').sheet.insertRule('#a{background:rgb(0,0,255)}',0);\
                 const c=new CSSStyleSheet();c.replaceSync('#b{background:rgb(0,255,0)}');\
                 document.adoptedStyleSheets=[c]",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (BLUE, GREEN));
    });
}

#[test]
fn a_changed_base_resolves_links_against_it() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/one/x.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        )
        .respond(
            "https://a.test/two/x.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,255,0)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<base id=base href=/one/><link rel=stylesheet href=x.css>",
                "document.getElementById('base').setAttribute('href','/two/')",
            ),
        );
        wait_done(&mut v);
        assert!(fetched(&mock, "https://a.test/two/x.css"));
        assert_eq!(boxes(&mut v), (RED, GREEN));
    });
}
