//! `<use href="file.svg#id">`: icons from a file of their own. The pixels are those of Chromium.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewServices};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const ORANGE: [u8; 4] = [255, 165, 0, 255];
const PURPLE: [u8; 4] = [128, 0, 128, 255];

const FILE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg"><style>.k{fill:orange}</style>
    <linearGradient id="g"><stop stop-color="purple"/></linearGradient>
    <symbol id="a" viewBox="0 0 10 10"><path class="k" d="M2 2h6v6H2z"/></symbol>
    <rect id="b" width="20" height="20"/>
    <g id="c"><rect width="20" height="20" fill="currentColor"/></g>
    <rect id="d" width="20" height="20" fill="url(#g)"/></svg>"##;

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i..i + 4].try_into().unwrap()
}

/// A page of `https://a.test/page` with an icon of 20 by 20 px for each of `icons` in a row.
fn load(fetcher: &Arc<MockFetcher>, head: &str, icons: &[&str]) -> View {
    let body: String = icons
        .iter()
        .map(|i| format!("<svg width=20 height=20>{i}</svg>"))
        .collect();
    let html = format!(
        "<!DOCTYPE html>{head}<style>body{{margin:0;display:flex}} .r{{fill:red}} .l{{color:lime}} \
         path{{fill:blue;stroke:blue;stroke-width:2}}</style>{body}"
    );
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 20,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher.clone()),
            policy: None,
        },
    );
    v.load_html(&html, Url::parse("https://a.test/page").unwrap());
    let end = Instant::now() + Duration::from_secs(5);
    while v.pending_subresources() > 0 && Instant::now() < end {
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(v.pending_subresources(), 0);
    v
}

fn serve(fetcher: &MockFetcher, url: &str) {
    let svg = [("Content-Type", "image/svg+xml")];
    fetcher.respond(url, 200, &svg, FILE.as_bytes());
}

#[test]
fn an_icon_comes_from_another_file() {
    let fetcher = Arc::new(MockFetcher::new());
    serve(&fetcher, "https://a.test/s.svg");
    let icons = [
        r#"<use href="/s.svg#a"/>"#,
        r#"<use class=r href="/s.svg#b"/>"#,
        r#"<g class=l><use xlink:href="s.svg#c"/></g>"#,
        r#"<use href="https://a.test/s.svg#d"/>"#,
        r#"<use href="/s.svg"/>"#,
        r#"<use href="/s.svg#missing"/>"#,
        r#"<use href="/page#here"/><g transform="scale(0)"><rect id=here width=20 height=20 fill=red /></g>"#,
    ];
    let mut v = load(&fetcher, "", &icons);
    let f = v.render();
    let middle: Vec<_> = (0..7).map(|i| px(&f, i * 20 + 10, 10)).collect();
    assert_eq!(middle, [ORANGE, RED, LIME, PURPLE, PURPLE, WHITE, RED]);
    // The symbol keeps its margin, and rules of the page do not reach into it.
    assert_eq!(px(&f, 3, 3), WHITE);
    assert_eq!(fetcher.calls().len(), 1, "one file is loaded once");
}

#[test]
fn only_files_of_the_same_origin_are_used() {
    let fetcher = Arc::new(MockFetcher::new());
    serve(&fetcher, "https://b.test/s.svg");
    serve(&fetcher, "https://a.test/s.svg");
    let to = |url| [("Location", url)];
    fetcher.respond(
        "https://a.test/out.svg",
        302,
        &to("https://b.test/s.svg"),
        b"",
    );
    fetcher.respond(
        "https://a.test/in.svg",
        302,
        &to("https://a.test/s.svg"),
        b"",
    );
    let icons = [
        r#"<use href="https://b.test/s.svg#b"/>"#,
        r#"<use href="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'><rect id='b' width='20' height='20'/></svg>#b"/>"#,
    ];
    let mut v = load(&fetcher, "", &icons);
    let f = v.render();
    assert_eq!([px(&f, 10, 10), px(&f, 30, 10)], [WHITE, WHITE]);
    assert!(fetcher.calls().is_empty(), "nothing is asked for");

    let icons = [r#"<use href="/out.svg#b"/>"#, r#"<use href="/in.svg#a"/>"#];
    let mut v = load(&fetcher, "", &icons);
    let f = v.render();
    assert_eq!([px(&f, 10, 10), px(&f, 30, 10)], [WHITE, ORANGE]);
}

#[test]
fn the_policy_for_images_covers_the_file() {
    let fetcher = Arc::new(MockFetcher::new());
    serve(&fetcher, "https://a.test/s.svg");
    let csp = "<meta http-equiv=Content-Security-Policy content=\"img-src 'none'\">";
    let mut v = load(&fetcher, csp, &[r#"<use href="/s.svg#b"/>"#]);
    assert_eq!(px(&v.render(), 10, 10), WHITE);
    assert!(fetcher.calls().is_empty());
}

/// Red, green over blue, orange: 4 by 2 px.
const FOUR: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAYAAAB/qH1jAAAAGklEQVR4nGP4z8DwH4QZGqAYyv//fykDGAMA+bYQPbjgOZoAAAAASUVORK5CYII=";

#[test]
fn an_image_element_shows_what_an_img_can() {
    let four = lode_net::data_url::forgiving_base64_decode(FOUR.as_bytes(), 1 << 16).unwrap();
    let fetcher = Arc::new(MockFetcher::new());
    let png = [("Content-Type", "image/png")];
    fetcher.respond("https://b.test/four.png", 200, &png, &four);
    serve(&fetcher, "https://a.test/s.svg");
    let data = format!(r#"<image href="data:image/png;base64,{FOUR}" width=20 height=20 />"#);
    let icons = [
        r#"<image href="https://b.test/four.png" width=20 height=20 />"#,
        &data,
        r#"<image xlink:href="https://b.test/four.png" width=20 height=20 preserveAspectRatio=none />"#,
        r#"<image href="/s.svg" width=20 height=20 />"#,
        r#"<image href="/missing.png" width=20 height=20 />"#,
        r##"<image href="#here" width=20 height=20 />"##,
    ];
    let mut v = load(&fetcher, "", &icons);
    let f = v.render();
    let top: Vec<_> = (0..6).map(|i| px(&f, i * 20 + 3, 7)).collect();
    // The file has no size of its own, so it gets that of the element.
    assert_eq!(top[..2], [RED, RED]);
    assert_eq!(top[3..], [PURPLE, WHITE, WHITE]);
    let above: Vec<_> = (0..4).map(|i| px(&f, i * 20 + 3, 2)).collect();
    assert_eq!(above, [WHITE, WHITE, RED, PURPLE]);
    let mut asked: Vec<_> = fetcher.calls().iter().map(|c| c.url.to_string()).collect();
    asked.sort();
    asked.dedup();
    assert_eq!(
        asked.len(),
        fetcher.calls().len(),
        "one file is loaded once"
    );
    assert_eq!(asked.len(), 3);

    let csp = "<meta http-equiv=Content-Security-Policy content=\"img-src https://a.test\">";
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("https://b.test/four.png", 200, &png, &four);
    let mut v = load(&fetcher, csp, &icons[..2]);
    let f = v.render();
    assert_eq!([px(&f, 3, 7), px(&f, 23, 7)], [WHITE, WHITE]);
    assert!(fetcher.calls().is_empty(), "the policy holds for both");
}
