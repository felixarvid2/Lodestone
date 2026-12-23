//! Referrer Policy end to end through `View` with a `MockFetcher` that records the requests:
//! the `Referrer-Policy` header and `<meta name=referrer>` of the document, the `referrerpolicy`
//! attribute and `rel=noreferrer`, subresources (images, stylesheets, `@import`, fonts), link
//! clicks, form submissions, `Refresh` and redirects. No sockets.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, FetchRequest, InputEvent, Modifiers, NodeHandle, PointerButton,
    Url, View, ViewConfig, ViewServices,
};

const PAGE: &str = "https://a.test/dir/page?q=1#frag";
/// The page without its fragment: what the full referrer is.
const PAGE_FULL: &str = "https://a.test/dir/page?q=1";
const PAGE_ORIGIN: &str = "https://a.test/";

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 1, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[255, 0, 0, 255]).unwrap();
    }
    out
}

struct Setup {
    view: View,
    mock: Arc<MockFetcher>,
}

fn html(body: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><style>body{{margin:0}}</style></head><body>{body}</body></html>"
    )
}

/// A view that loaded `body` at [`PAGE`] with the response headers `headers`; the address bar
/// load itself is checked to carry no referrer.
fn setup(headers: &[(&str, &str)], body: &str) -> Setup {
    let mock = Arc::new(MockFetcher::new());
    let mut h = vec![("Content-Type", "text/html; charset=utf-8")];
    h.extend_from_slice(headers);
    mock.respond(PAGE, 200, &h, html(body).as_bytes());
    for url in [
        "https://a.test/same.png",
        "https://b.test/cross.png",
        "https://b.test/other.png",
    ] {
        mock.respond(url, 200, &[("Content-Type", "image/png")], &png());
    }
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    view.load_url(PAGE);
    let mut s = Setup { view, mock };
    settle(&mut s.view);
    let first = s.request(PAGE);
    assert_eq!(first.referrer, None, "the address bar sends no referrer");
    s
}

fn settle(v: &mut View) {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        v.pump(Instant::now());
        if v.pending_subresources() == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out");
}

impl Setup {
    /// The first recorded request for `url`.
    fn request(&self, url: &str) -> FetchRequest {
        self.mock
            .calls()
            .into_iter()
            .find(|c| c.url.as_str() == url)
            .unwrap_or_else(|| panic!("no request for {url}"))
    }

    /// The `Referer` of the first request for `url` (`None`: sent none).
    fn referrer(&self, url: &str) -> Option<String> {
        self.request(url).referrer.map(|r| r.to_string())
    }

    fn click(&mut self, id: &str) {
        let h: NodeHandle = self.view.mutate(|e| e.element_by_id(id)).unwrap().unwrap();
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0f32, 0f32);
        for y in 0..300 {
            for x in 0..400 {
                if self
                    .view
                    .hit_test(x as f32, y as f32)
                    .is_some_and(|r| r.node == h)
                {
                    x0 = x0.min(x as f32);
                    y0 = y0.min(y as f32);
                    x1 = x1.max(x as f32);
                    y1 = y1.max(y as f32);
                }
            }
        }
        assert!(x1 > 0.0, "{id} not hit anywhere");
        let (x, y) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
        self.view.send_input(InputEvent::PointerDown {
            x,
            y,
            button,
            modifiers,
        });
        self.view.send_input(InputEvent::PointerUp {
            x,
            y,
            button,
            modifiers,
        });
        settle(&mut self.view);
    }
}

fn next_page(s: &Setup, url: &str) {
    s.mock.respond(
        url,
        200,
        &[("Content-Type", "text/html")],
        b"<!DOCTYPE html><p>next",
    );
}

const IMGS: &str = "<img src=\"https://a.test/same.png\" width=5 height=5>\
                    <img src=\"https://b.test/cross.png\" width=5 height=5>";

#[test]
fn the_default_policy_is_strict_origin_when_cross_origin() {
    let s = setup(&[], IMGS);
    assert_eq!(
        s.referrer("https://a.test/same.png").as_deref(),
        Some(PAGE_FULL)
    );
    assert_eq!(
        s.referrer("https://b.test/cross.png").as_deref(),
        Some(PAGE_ORIGIN)
    );
}

#[test]
fn the_header_policy_applies_to_images_and_links() {
    let mut s = setup(
        &[("Referrer-Policy", "bogus, UNSAFE-URL")],
        &format!("{IMGS}<a id=l href=\"https://b.test/next\">link</a>"),
    );
    assert_eq!(
        s.referrer("https://a.test/same.png").as_deref(),
        Some(PAGE_FULL)
    );
    assert_eq!(
        s.referrer("https://b.test/cross.png").as_deref(),
        Some(PAGE_FULL)
    );
    next_page(&s, "https://b.test/next");
    s.click("l");
    assert_eq!(
        s.referrer("https://b.test/next").as_deref(),
        Some(PAGE_FULL)
    );

    let mut s = setup(
        &[("Referrer-Policy", "same-origin")],
        &format!("{IMGS}<a id=l href=\"https://b.test/next\">link</a>"),
    );
    assert_eq!(
        s.referrer("https://a.test/same.png").as_deref(),
        Some(PAGE_FULL)
    );
    assert_eq!(s.referrer("https://b.test/cross.png"), None);
    next_page(&s, "https://b.test/next");
    s.click("l");
    assert_eq!(s.referrer("https://b.test/next"), None);
}

#[test]
fn a_header_without_a_known_token_keeps_the_default() {
    let s = setup(&[("Referrer-Policy", "nonsense")], IMGS);
    assert_eq!(
        s.referrer("https://b.test/cross.png").as_deref(),
        Some(PAGE_ORIGIN)
    );
}

#[test]
fn the_meta_policy_applies_and_the_last_valid_meta_wins() {
    let s = setup(
        &[],
        &format!("<meta name=referrer content=no-referrer>{IMGS}"),
    );
    assert_eq!(s.referrer("https://a.test/same.png"), None);
    assert_eq!(s.referrer("https://b.test/cross.png"), None);

    // The last valid meta wins; an invalid one changes nothing; `name` is case-insensitive.
    let s = setup(
        &[],
        &format!(
            "<meta name=referrer content=never><meta name=REFERRER content=origin>\
             <meta name=referrer content=bogus>{IMGS}"
        ),
    );
    assert_eq!(
        s.referrer("https://a.test/same.png").as_deref(),
        Some(PAGE_ORIGIN)
    );
}

#[test]
fn legacy_meta_values_map_per_spec_and_meta_overrides_the_header() {
    let s = setup(&[], &format!("<meta name=referrer content=always>{IMGS}"));
    assert_eq!(
        s.referrer("https://b.test/cross.png").as_deref(),
        Some(PAGE_FULL)
    );
    let s = setup(
        &[],
        &format!("<meta name=referrer content=origin-when-crossorigin>{IMGS}"),
    );
    assert_eq!(
        s.referrer("https://a.test/same.png").as_deref(),
        Some(PAGE_FULL)
    );
    assert_eq!(
        s.referrer("https://b.test/cross.png").as_deref(),
        Some(PAGE_ORIGIN)
    );
    // `default` is the engine default, replacing the header's policy.
    let s = setup(
        &[("Referrer-Policy", "no-referrer")],
        &format!("<meta name=referrer content=default>{IMGS}"),
    );
    assert_eq!(
        s.referrer("https://b.test/cross.png").as_deref(),
        Some(PAGE_ORIGIN)
    );
    // The legacy values are not valid in the header.
    let s = setup(&[("Referrer-Policy", "never")], IMGS);
    assert_eq!(
        s.referrer("https://a.test/same.png").as_deref(),
        Some(PAGE_FULL)
    );
}

#[test]
fn the_attribute_overrides_the_document_policy_on_img_and_a() {
    let mut s = setup(
        &[("Referrer-Policy", "no-referrer")],
        "<img src=\"https://a.test/same.png\" referrerpolicy=unsafe-url width=5 height=5>\
         <img src=\"https://b.test/cross.png\" referrerpolicy=origin width=5 height=5>\
         <img src=\"https://b.test/other.png\" referrerpolicy=bogus width=5 height=5>\
         <a id=l href=\"https://b.test/next\" referrerpolicy=origin>link</a>",
    );
    assert_eq!(
        s.referrer("https://a.test/same.png").as_deref(),
        Some(PAGE_FULL)
    );
    assert_eq!(
        s.referrer("https://b.test/cross.png").as_deref(),
        Some(PAGE_ORIGIN)
    );
    // An unknown value is ignored: the document's no-referrer applies.
    assert_eq!(s.referrer("https://b.test/other.png"), None);
    next_page(&s, "https://b.test/next");
    s.click("l");
    assert_eq!(
        s.referrer("https://b.test/next").as_deref(),
        Some(PAGE_ORIGIN)
    );

    // The other way: the document sends, the element does not.
    let mut s = setup(
        &[("Referrer-Policy", "unsafe-url")],
        "<img src=\"https://b.test/cross.png\" referrerpolicy=no-referrer width=5 height=5>\
         <a id=l href=\"https://b.test/next\" referrerpolicy=no-referrer>link</a>",
    );
    assert_eq!(s.referrer("https://b.test/cross.png"), None);
    next_page(&s, "https://b.test/next");
    s.click("l");
    assert_eq!(s.referrer("https://b.test/next"), None);
}

#[test]
fn rel_noreferrer_sends_no_referrer_on_a_links() {
    let mut s = setup(
        &[("Referrer-Policy", "unsafe-url")],
        "<a id=l href=\"https://b.test/next\" rel=\"nofollow NoReferrer\" \
         referrerpolicy=unsafe-url>link</a>",
    );
    next_page(&s, "https://b.test/next");
    s.click("l");
    assert_eq!(s.referrer("https://b.test/next"), None);
    // A rel without the token does nothing.
    let mut s = setup(
        &[("Referrer-Policy", "unsafe-url")],
        "<a id=l href=\"https://b.test/next\" rel=nofollow>link</a>",
    );
    next_page(&s, "https://b.test/next");
    s.click("l");
    assert_eq!(
        s.referrer("https://b.test/next").as_deref(),
        Some(PAGE_FULL)
    );
}

#[test]
fn a_policy_holds_across_a_redirect() {
    let mut s = setup(&[], "");
    s.mock.respond(
        "https://a.test/r.png",
        302,
        &[("Location", "https://b.test/cross.png")],
        b"",
    );
    s.mock.respond(
        "https://a.test/dir/policy",
        200,
        &[
            ("Content-Type", "text/html"),
            ("Referrer-Policy", "same-origin"),
        ],
        html("<img src=\"https://a.test/r.png\" width=5 height=5>").as_bytes(),
    );
    s.view.load_url("https://a.test/dir/policy");
    settle(&mut s.view);
    // First hop: same origin, the full URL. Second hop (cross origin): none.
    let hops: Vec<_> = s
        .mock
        .calls()
        .iter()
        .filter(|c| {
            matches!(
                c.url.as_str(),
                "https://a.test/r.png" | "https://b.test/cross.png"
            )
        })
        .map(|c| c.referrer.as_ref().map(Url::to_string))
        .collect();
    assert_eq!(
        hops,
        vec![Some("https://a.test/dir/policy".to_string()), None]
    );
}

#[test]
fn unsafe_url_downgrades_but_strict_policies_strip_it() {
    for (policy, expect) in [
        ("unsafe-url", Some(PAGE_FULL)),
        ("strict-origin", None),
        ("strict-origin-when-cross-origin", None),
        ("no-referrer-when-downgrade", None),
        ("origin", Some(PAGE_ORIGIN)),
    ] {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html"), ("Referrer-Policy", policy)],
            html("<a id=l href=\"http://b.test/next\">link</a>").as_bytes(),
        );
        mock.respond(
            "http://b.test/next",
            200,
            &[("Content-Type", "text/html")],
            b"<!DOCTYPE html><p>next",
        );
        let engine = Engine::new(EngineConfig::default());
        let view = engine.create_view_with(
            ViewConfig {
                width: 400,
                height: 300,
                scale_factor: 1.0,
            },
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock.clone()),
                policy: None,
            },
        );
        let mut s = Setup { view, mock };
        s.view.load_url(PAGE);
        settle(&mut s.view);
        s.click("l");
        assert_eq!(
            s.referrer("http://b.test/next").as_deref(),
            expect,
            "{policy}"
        );
    }
}

#[test]
fn stylesheets_import_and_fonts_get_the_policy() {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        PAGE,
        200,
        &[
            ("Content-Type", "text/html"),
            ("Referrer-Policy", "origin-when-cross-origin"),
        ],
        html(
            "<link rel=stylesheet href=\"https://a.test/css/main.css\">\
             <link rel=stylesheet href=\"https://b.test/own.css\" referrerpolicy=unsafe-url>\
             <style>@import url(\"https://b.test/imp.css\");\
             @font-face{font-family:F;src:url(\"https://b.test/f.woff2\")} p{font-family:F}</style>\
             <p>text</p>",
        )
        .as_bytes(),
    );
    mock.respond(
        "https://a.test/css/main.css",
        200,
        &[("Content-Type", "text/css")],
        b"@import url(\"https://a.test/css/nested.css\"); p{color:red}",
    );
    for url in [
        "https://b.test/own.css",
        "https://b.test/imp.css",
        "https://a.test/css/nested.css",
    ] {
        mock.respond(url, 200, &[("Content-Type", "text/css")], b"p{margin:0}");
    }
    mock.respond("https://b.test/f.woff2", 404, &[], b"");
    let engine = Engine::new(EngineConfig::default());
    let view = engine.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    let mut s = Setup { view, mock };
    s.view.load_url(PAGE);
    settle(&mut s.view);
    // Same-origin <link>: the full URL; cross-origin: the origin.
    assert_eq!(
        s.referrer("https://a.test/css/main.css").as_deref(),
        Some(PAGE_FULL)
    );
    // The attribute overrides the document policy.
    assert_eq!(
        s.referrer("https://b.test/own.css").as_deref(),
        Some(PAGE_FULL)
    );
    // @import in <style>: the document; @import in a sheet: that sheet's URL (same origin: full).
    assert_eq!(
        s.referrer("https://b.test/imp.css").as_deref(),
        Some(PAGE_ORIGIN)
    );
    assert_eq!(
        s.referrer("https://a.test/css/nested.css").as_deref(),
        Some("https://a.test/css/main.css")
    );
    // Fonts: the document policy.
    assert_eq!(
        s.referrer("https://b.test/f.woff2").as_deref(),
        Some(PAGE_ORIGIN)
    );
}

#[test]
fn form_submission_uses_the_document_policy_and_rel_noreferrer() {
    let form = |rel: &str, method: &str| {
        format!(
            "<form id=f action=\"https://b.test/submit\" method={method} {rel}>\
             <input name=q value=1><button id=go type=submit>go</button></form>"
        )
    };
    for (method, url) in [
        ("get", "https://b.test/submit?q=1"),
        ("post", "https://b.test/submit"),
    ] {
        let mut s = setup(&[("Referrer-Policy", "unsafe-url")], &form("", method));
        next_page(&s, url);
        s.click("go");
        assert_eq!(s.referrer(url).as_deref(), Some(PAGE_FULL), "{method}");
    }
    // The default policy: cross origin sends the origin only.
    let mut s = setup(&[], &form("", "get"));
    next_page(&s, "https://b.test/submit?q=1");
    s.click("go");
    assert_eq!(
        s.referrer("https://b.test/submit?q=1").as_deref(),
        Some(PAGE_ORIGIN)
    );
    // rel=noreferrer on the form.
    let mut s = setup(
        &[("Referrer-Policy", "unsafe-url")],
        &form("rel=noreferrer", "get"),
    );
    next_page(&s, "https://b.test/submit?q=1");
    s.click("go");
    assert_eq!(s.referrer("https://b.test/submit?q=1"), None);
    // `referrerpolicy` on a form is not an HTML attribute: ignored.
    let mut s = setup(
        &[("Referrer-Policy", "unsafe-url")],
        &form("referrerpolicy=no-referrer", "get"),
    );
    next_page(&s, "https://b.test/submit?q=1");
    s.click("go");
    assert_eq!(
        s.referrer("https://b.test/submit?q=1").as_deref(),
        Some(PAGE_FULL)
    );
}

#[test]
fn refresh_navigations_carry_the_page_as_referrer() {
    let mut s = setup(&[("Referrer-Policy", "unsafe-url")], "");
    s.mock.respond(
        "https://a.test/dir/refreshing",
        200,
        &[
            ("Content-Type", "text/html"),
            ("Referrer-Policy", "unsafe-url"),
            ("Refresh", "0; url=https://b.test/after"),
        ],
        html("<p>wait").as_bytes(),
    );
    next_page(&s, "https://b.test/after");
    s.view.load_url("https://a.test/dir/refreshing");
    settle(&mut s.view);
    s.view.pump(Instant::now());
    settle(&mut s.view);
    assert_eq!(
        s.referrer("https://b.test/after").as_deref(),
        Some("https://a.test/dir/refreshing")
    );
}

#[test]
fn sheet_headers_restrict_imports_without_broadening_the_document_policy() {
    for (doc, policy, expected) in [
        ("unsafe-url", "invalid, no-referrer, invalid", None),
        ("no-referrer", "unsafe-url", None),
        (
            "strict-origin-when-cross-origin",
            "origin",
            Some(PAGE_ORIGIN),
        ),
        (
            "same-origin",
            "unsafe-url",
            Some("https://a.test/theme.css?query"),
        ),
    ] {
        let mut s = setup(&[("Referrer-Policy", doc)], "<p>text</p>");
        s.mock.respond(
            "https://a.test/theme.css?query",
            200,
            &[("Content-Type", "text/css"), ("Referrer-Policy", policy)],
            b"@import 'child.css';",
        );
        s.mock.respond(
            "https://a.test/child.css",
            200,
            &[("Content-Type", "text/css")],
            b"p{color:red}",
        );
        s.view.mutate(|d| {
            let link = d.create_element("link");
            d.set_attribute(link, "rel", "stylesheet");
            d.set_attribute(link, "href", "/theme.css?query");
            let head = d.elements_by_tag("head")[0];
            d.append_child(head, link);
        });
        s.view.pump(Instant::now());
        settle(&mut s.view);
        assert_eq!(
            s.referrer("https://a.test/child.css").as_deref(),
            expected,
            "{doc}, {policy}"
        );
    }
}
