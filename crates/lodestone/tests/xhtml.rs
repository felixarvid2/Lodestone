//! XHTML documents end to end: `application/xhtml+xml` responses, `application/xml` with an
//! XHTML root, `.xht`/`.xhtml` files and iframes are parsed as XML (CDATA sections, entities,
//! namespaces, the XML declaration's encoding); a document that is not well-formed gets the
//! "XML Parsing Error" page. Uses `MockFetcher` and temporary files; no sockets.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Encoding, Engine, EngineConfig, Frame, LoadError, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

const GREEN: [u8; 4] = [0, 128, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

const NS: &str = "xmlns=\"http://www.w3.org/1999/xhtml\"";

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 120,
        scale_factor: 1.0,
    }
}

fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * frame.width + x) * 4) as usize;
    frame.rgba[i..i + 4].try_into().unwrap()
}

/// A green 100x100 square, its CSS in a CDATA section (which the HTML parser would leave in the
/// CSS text and so break the first rule).
fn square_page() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \
         \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">\n\
         <html {NS}><head><title>Sq&amp;uare</title>\
         <style type=\"text/css\"><![CDATA[\n\
         body {{ margin: 0; }}\n\
         div {{ width: 100px; height: 100px; background: green; }}\n\
         ]]></style></head><body><div></div></body></html>"
    )
}

fn mock_view(mock: &Arc<MockFetcher>) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view_with(
        config(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    )
}

fn temp_file(ext: &str, bytes: &[u8]) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "lodestone-xhtml-test-{}-{}.{ext}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn file_view() -> View {
    let engine = Engine::new(EngineConfig {
        allow_file_urls: true,
        max_document_bytes: 1 << 20,
        ..EngineConfig::default()
    });
    engine.create_view(config(), Box::new(AllowAll))
}

fn load_file(ext: &str, bytes: &[u8]) -> (View, Vec<ViewEvent>) {
    let path = temp_file(ext, bytes);
    let mut v = file_view();
    v.load_url(Url::from_file_path(&path).unwrap().as_str());
    let events = v.drain_events();
    let _ = std::fs::remove_file(path);
    (v, events)
}

fn load_http(content_type: &str, body: &[u8]) -> (View, Vec<ViewEvent>) {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "http://a.test/p",
        200,
        &[("Content-Type", content_type)],
        body,
    );
    let mut v = mock_view(&mock);
    v.load_url("http://a.test/p");
    let events = v.drain_events();
    (v, events)
}

fn assert_square(frame: &Frame) {
    assert_eq!(pixel(frame, 50, 50), GREEN);
    assert_eq!(pixel(frame, 99, 99), GREEN);
    assert_eq!(pixel(frame, 150, 50), WHITE);
    assert_eq!(pixel(frame, 50, 110), WHITE);
}

/// The text of the element `id`, or `None` when there is none.
fn text_of(v: &mut View, id: &str) -> Option<String> {
    v.mutate(|d| d.element_by_id(id).map(|n| d.text_content(n)))
        .flatten()
}

fn failed(events: &[ViewEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, ViewEvent::LoadFailed { .. }))
}

fn downloaded(events: &[ViewEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, ViewEvent::DownloadRequested { .. }))
}

#[test]
fn an_xht_file_renders_with_cdata_css() {
    let (mut v, events) = load_file("xht", square_page().as_bytes());
    assert!(!failed(&events));
    assert_eq!(v.title().as_deref(), Some("Sq&uare"));
    assert_square(&v.render());
}

#[test]
fn an_xhtml_file_renders_too_and_html_files_still_use_the_html_parser() {
    let (mut v, _) = load_file("xhtml", square_page().as_bytes());
    assert_square(&v.render());
    // The same bytes as `.html` go through the HTML parser, where the CDATA markers stay in
    // the CSS text and break the first rule: the page does not look the same.
    let (mut h, _) = load_file("html", square_page().as_bytes());
    assert_ne!(
        h.render().rgba,
        v.render().rgba,
        "the HTML path must not parse it as XML"
    );
}

#[test]
fn an_http_xhtml_response_renders_with_cdata_css() {
    let (mut v, events) = load_http(
        "application/xhtml+xml; charset=utf-8",
        square_page().as_bytes(),
    );
    assert!(!failed(&events));
    assert_eq!(v.title().as_deref(), Some("Sq&uare"));
    assert_square(&v.render());
}

#[test]
fn html_and_xhtml_of_the_same_markup_paint_the_same() {
    let css = "body{margin:0}p{margin:0;padding:10px;background:#00f;color:#fff;width:80px}";
    let xhtml = format!(
        "<html {NS}><head><style>{css}</style></head><body><p>a&nbsp;b</p><table><tbody><tr>\
         <td>1</td><td>2</td></tr></tbody></table><img alt=\"x\"/></body></html>"
    );
    let html = format!(
        "<html><head><style>{css}</style></head><body><p>a&nbsp;b</p><table><tbody><tr>\
         <td>1</td><td>2</td></tr></tbody></table><img alt=\"x\"></body></html>"
    );
    let (mut x, _) = load_http("application/xhtml+xml", xhtml.as_bytes());
    let (mut h, _) = load_http("text/html", html.as_bytes());
    assert_eq!(x.render().rgba, h.render().rgba);
}

#[test]
fn a_document_that_is_not_well_formed_shows_the_error_page() {
    let body = format!(
        "<html {NS}><head><title>T</title></head>\n<body>\n  <p id=\"secret\">secret text</p>\n</div></body></html>"
    );
    for (mut v, events) in [
        load_http("application/xhtml+xml", body.as_bytes()),
        load_file("xht", body.as_bytes()),
    ] {
        // The load itself succeeds: the error document is the page.
        assert!(!failed(&events));
        assert_eq!(v.title().as_deref(), Some("XML Parsing Error"));
        let src = v.html_source().unwrap().to_string();
        assert!(src.contains("secret text"), "the source is kept as is");
        let text = text_of(&mut v, "xml-error").expect("error page");
        assert!(text.contains("XML Parsing Error"), "{text}");
        assert!(text.contains("Line 4"), "{text}");
        assert_eq!(text_of(&mut v, "secret"), None, "no partial rendering");
        assert!(
            !text.contains("secret text"),
            "no partial rendering: {text}"
        );
    }
}

#[test]
fn named_entities_work_with_an_xhtml_doctype_or_none_and_fail_otherwise() {
    let with = |doctype: &str| {
        format!(
            "{doctype}<html {NS}><head><title>e</title></head><body><p id=\"p\">a&nbsp;&copy;&amp;</p></body></html>"
        )
    };
    let none = with("");
    let strict = with(
        "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">",
    );
    for body in [none, strict] {
        let (mut v, _) = load_http("application/xhtml+xml", body.as_bytes());
        assert_eq!(v.title().as_deref(), Some("e"));
        assert_eq!(text_of(&mut v, "p").as_deref(), Some("a\u{a0}\u{a9}&"));
    }
    let (v, _) = load_http("application/xhtml+xml", with("<!DOCTYPE html>").as_bytes());
    assert_eq!(v.title().as_deref(), Some("XML Parsing Error"));
}

#[test]
fn the_xml_declaration_sets_the_encoding_and_a_bom_wins() {
    let mut bytes = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>caf".to_vec();
    bytes.push(0xE9);
    bytes.extend_from_slice(b"</title></head><body/></html>");
    let (v, _) = load_file("xht", &bytes);
    assert_eq!(v.title().as_deref(), Some("café"));
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    // Without a declaration: UTF-8.
    let (v, _) = load_file(
        "xht",
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>café</title></head></html>"
            .as_bytes(),
    );
    assert_eq!(v.title().as_deref(), Some("café"));
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
    // A UTF-16 BOM.
    let mut u16 = vec![0xFF, 0xFE];
    for c in "<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>é</title></head></html>"
        .encode_utf16()
    {
        u16.extend_from_slice(&c.to_le_bytes());
    }
    let (v, _) = load_file("xht", &u16);
    assert_eq!(v.title().as_deref(), Some("é"));
    assert_eq!(v.document_encoding(), Some(Encoding::Utf16Le));
}

#[test]
fn application_xml_renders_only_with_an_xhtml_root() {
    let xhtml = square_page();
    for ct in ["application/xml", "text/xml"] {
        let (mut v, events) = load_http(ct, xhtml.as_bytes());
        assert!(!failed(&events) && !downloaded(&events), "{ct}");
        assert_square(&v.render());
        // Not XHTML (other root, no namespace, not well-formed): not renderable, a download.
        for other in [
            "<feed xmlns=\"http://www.w3.org/2005/Atom\"/>",
            "<html><body/></html>",
            "<html xmlns=\"http://www.w3.org/1999/xhtml\">",
        ] {
            let (_, events) = load_http(ct, other.as_bytes());
            assert!(!failed(&events), "{ct} {other}");
            assert!(downloaded(&events), "{ct} {other}");
        }
    }
}

#[test]
fn an_unknown_namespace_element_is_not_an_html_element() {
    let body = format!(
        "<html {NS}><head><style>div{{background:green;width:100px;height:100px}}body{{margin:0}}</style></head>\
         <body><div xmlns=\"urn:other\">x</div></body></html>"
    );
    let (mut v, _) = load_http("application/xhtml+xml", body.as_bytes());
    // The foreign `div` gets no HTML styling (`div` does not match it).
    assert_eq!(pixel(&v.render(), 50, 50), WHITE);
}

#[test]
fn iframes_load_xhtml_from_http_data_and_file() {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "http://a.test/page",
        200,
        &[("Content-Type", "text/html")],
        b"<body style=\"margin:0\"><iframe src=\"/frame\" width=\"200\" height=\"120\" style=\"border:0\"></iframe>",
    );
    mock.respond(
        "http://a.test/frame",
        200,
        &[("Content-Type", "application/xhtml+xml")],
        square_page().as_bytes(),
    );
    let mut v = mock_view(&mock);
    v.load_url("http://a.test/page");
    let _ = v.drain_events();
    assert_square(&v.render());

    // `data:` URL.
    let data = format!(
        "data:application/xhtml+xml;base64,{}",
        base64(square_page().as_bytes())
    );
    let page = format!(
        "<body style=\"margin:0\"><iframe src=\"{data}\" width=\"200\" height=\"120\" style=\"border:0\"></iframe>"
    );
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(config(), Box::new(AllowAll));
    v.load_html(&page, Url::parse("https://a.test/").unwrap());
    assert_square(&v.render());

    // A `.xht` file frame (a file document may frame a file).
    let path = temp_file("xht", square_page().as_bytes());
    let outer = temp_file(
        "html",
        format!(
            "<body style=\"margin:0\"><iframe src=\"{}\" width=\"200\" height=\"120\" style=\"border:0\"></iframe>",
            Url::from_file_path(&path).unwrap()
        )
        .as_bytes(),
    );
    let mut v = file_view();
    v.load_url(Url::from_file_path(&outer).unwrap().as_str());
    let _ = v.drain_events();
    assert_square(&v.render());
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(outer);
}

#[test]
fn deep_nesting_is_an_error_page_not_a_crash() {
    let n = lodestone_xml_depth() + 1;
    let body = format!("{}{}", "<div>".repeat(n), "</div>".repeat(n));
    let doc = format!("<html {NS}><body>{body}</body></html>");
    let (v, events) = load_http("application/xhtml+xml", doc.as_bytes());
    assert!(!failed(&events));
    assert_eq!(v.title().as_deref(), Some("XML Parsing Error"));
}

#[test]
fn other_types_are_still_downloads() {
    let (_, events) = load_http("application/json", b"{}");
    assert!(downloaded(&events));
    assert!(!events.iter().any(|e| matches!(
        e,
        ViewEvent::LoadFailed {
            error: LoadError::NotRenderable { .. },
            ..
        }
    )));
}

fn lodestone_xml_depth() -> usize {
    lode_html::MAX_XML_DEPTH
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |a, &b| (a << 8) | u32::from(b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

const RED: [u8; 4] = [255, 0, 0, 255];
const PI_GREEN: &str = "data:text/css,div%7Bwidth:10px;height:10px;background:green%7D";
const PI_RED: &str = "data:text/css,div%7Bwidth:10px;height:10px;background:red%7D";

/// A `xml-stylesheet` processing instruction with the pseudo-attributes `attrs`.
fn pi(attrs: &str) -> String {
    format!("<?xml-stylesheet {attrs}?>")
}

/// An XHTML document with the processing instructions `pis` before the root element, `head`
/// inside `<head>` and `<div/>` in the body.
fn pi_page(pis: &[String], head: &str) -> String {
    let mut page = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    for item in pis {
        page.push_str(item);
        page.push('\n');
    }
    page.push_str(&format!(
        "<html {NS}><head><title>pi</title>{head}</head><body><div/></body></html>"
    ));
    page
}

#[test]
fn an_xml_stylesheet_pi_styles_an_xhtml_file() {
    let page = pi_page(&[pi(&format!("type=\"text/css\" href=\"{PI_GREEN}\""))], "");
    let (mut v, events) = load_file("xhtml", page.as_bytes());
    assert!(!failed(&events));
    let frame = v.render();
    assert_eq!(pixel(&frame, 10, 10), GREEN);
    assert_eq!(pixel(&frame, 50, 50), WHITE);
    let s = v.stylesheet_stats();
    assert_eq!((s.links, s.applied, s.failed), (0, 1, 0));
    // The same page through an HTTP response loads the sheet from the view's fetcher.
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "http://a.test/s.css",
        200,
        &[("Content-Type", "text/css")],
        b"div{width:10px;height:10px;background:green}",
    );
    let page = pi_page(&[pi("type=\"text/css\" href=\"s.css\"")], "");
    mock.respond(
        "http://a.test/p",
        200,
        &[("Content-Type", "application/xhtml+xml")],
        page.as_bytes(),
    );
    let mut v = mock_view(&mock);
    v.load_url("http://a.test/p");
    assert_eq!(pixel(&v.render(), 10, 10), GREEN);
    assert_eq!(v.stylesheet_stats().applied, 1);
}

#[test]
fn xml_stylesheet_pi_media_gates_the_sheet() {
    let page = pi_page(&[pi(&format!("href=\"{PI_GREEN}\" media=\"print\""))], "");
    let (mut v, _) = load_file("xhtml", page.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), WHITE);
    assert_eq!(v.stylesheet_stats().applied, 1);
    let page = pi_page(
        &[pi(&format!(
            "href=\"{PI_GREEN}\" media=\"(min-width: 100px)\""
        ))],
        "",
    );
    let (mut v, _) = load_file("xhtml", page.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), GREEN);
    let page = pi_page(
        &[pi(&format!(
            "href=\"{PI_GREEN}\" media=\"(min-width: 400px)\""
        ))],
        "",
    );
    let (mut v, _) = load_file("xhtml", page.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), WHITE);
}

#[test]
fn xml_stylesheet_pi_alternate_is_not_applied() {
    for attrs in [
        format!("href=\"{PI_GREEN}\" alternate=\"yes\" title=\"Alt\""),
        format!("type=\"text/css\" href=\"{PI_GREEN}\" alternate=\"yes\""),
    ] {
        let page = pi_page(&[pi(&attrs)], "");
        let (mut v, _) = load_file("xhtml", page.as_bytes());
        assert_eq!(pixel(&v.render(), 10, 10), WHITE, "{attrs}");
        assert_eq!(v.stylesheet_stats().applied, 0, "{attrs}");
    }
    // `alternate="yes"` is a case-sensitive match; another value and a title are applied.
    for attrs in [
        format!("href=\"{PI_GREEN}\" alternate=\"no\" title=\"T\""),
        format!("href=\"{PI_GREEN}\" alternate=\"YES\""),
        format!("href=\"{PI_GREEN}\" title=\"Preferred\""),
    ] {
        let page = pi_page(&[pi(&attrs)], "");
        let (mut v, _) = load_file("xhtml", page.as_bytes());
        assert_eq!(pixel(&v.render(), 10, 10), GREEN, "{attrs}");
    }
}

#[test]
fn xml_stylesheet_pis_come_in_document_order_before_links_and_styles() {
    // Two instructions: the second sheet wins.
    let page = pi_page(
        &[
            pi(&format!("type=\"text/css\" href=\"{PI_GREEN}\"")),
            pi(&format!("type=\"text/css\" href=\"{PI_RED}\"")),
        ],
        "",
    );
    let (mut v, _) = load_file("xhtml", page.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), RED);
    assert_eq!(v.stylesheet_stats().applied, 2);
    // A `<style>` element comes after the instructions and wins over them.
    let page = pi_page(
        &[pi(&format!("type=\"text/css\" href=\"{PI_GREEN}\""))],
        "<style>div{width:10px;height:10px;background:red}</style>",
    );
    let (mut v, _) = load_file("xhtml", page.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), RED);
}

#[test]
fn xml_stylesheet_pis_that_do_not_apply() {
    let ignored = [
        pi(
            "type=\"text/xsl\" href=\"data:text/css,div%7Bwidth:10px;height:10px;background:green%7D\"",
        ),
        pi("type=\"text/css\""),
        pi("href=\"\""),
        pi("href=unquoted.css"),
        format!("<?xml-stylesheet href=\"{PI_GREEN}\" href=\"{PI_RED}\"?>"),
        format!("<?xml-stylesheet promise href=\"{PI_GREEN}\"?>"),
        format!("<?xml-stylesheet href=\"{PI_GREEN}\" junk?>"),
        format!("<?xml-stylesheet href=\"{PI_GREEN}\" junk=\"x\"=\"y\"?>"),
    ];
    for item in &ignored {
        let page = pi_page(std::slice::from_ref(item), "");
        let (mut v, _) = load_file("xhtml", page.as_bytes());
        assert_eq!(pixel(&v.render(), 10, 10), WHITE, "{item}");
        assert_eq!(v.stylesheet_stats().applied, 0, "{item}");
    }
    // After the root element, inside an element, and the old `xml:stylesheet` target: no sheet.
    let after = format!(
        "<html {NS}><head><title>t</title></head><body><div/></body></html>\
         <?xml-stylesheet href=\"{PI_GREEN}\"?>"
    );
    let (mut v, _) = load_file("xhtml", after.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), WHITE);
    let inside = format!(
        "<html {NS}><head><title>t</title><?xml-stylesheet href=\"{PI_GREEN}\"?></head>\
         <body><div/></body></html>"
    );
    let (mut v, _) = load_file("xhtml", inside.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), WHITE);
    let old = format!(
        "<?xml:stylesheet href=\"{PI_GREEN}\"?>\
         <html {NS}><head><title>t</title></head><body><div/></body></html>"
    );
    let (mut v, _) = load_file("xhtml", old.as_bytes());
    assert_eq!(pixel(&v.render(), 10, 10), WHITE);
    // `type` is advisory: absent, empty or another case of `text/css` are all CSS.
    for ty in [
        String::new(),
        " type=\"\"".to_string(),
        " type=\"TEXT/CSS\"".to_string(),
    ] {
        let page = pi_page(&[pi(&format!("{ty} href=\"{PI_GREEN}\""))], "");
        let (mut v, _) = load_file("xhtml", page.as_bytes());
        assert_eq!(pixel(&v.render(), 10, 10), GREEN, "{ty:?}");
    }
    // Huge or malformed instruction data never panics and never loads a sheet.
    let junk = "x".repeat(1 << 16);
    for item in [
        format!("<?xml-stylesheet href=\"{PI_GREEN}\" {junk}?>"),
        format!("<?xml-stylesheet {junk}=\"x\" {junk}=\"y\"?>"),
        format!("<?xml-stylesheet href=\"data:text/css,{junk}\" junk"),
    ] {
        let page = pi_page(std::slice::from_ref(&item), "");
        let (v, _) = load_file("xhtml", page.as_bytes());
        assert_eq!(v.stylesheet_stats().applied, 0, "{item:.40}");
    }
}

#[test]
fn xml_stylesheet_pi_charset_is_the_sheet_encoding() {
    // A windows-1252 sheet: `é` is the single byte 0xE9. With `charset="windows-1252"` the
    // class selector decodes to `café` and matches the UTF-8 class name of the page.
    let sheet: &[u8] = b"div.caf\xe9{width:10px;height:10px;background:green}";
    let page = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <?xml-stylesheet type=\"text/css\" href=\"s.css\" charset=\"windows-1252\"?>\n\
         <html {NS}><head><title>t</title></head>\
         <body><div class=\"caf\u{e9}\"/></body></html>"
    );
    let load = |html: String| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "http://a.test/s.css",
            200,
            &[("Content-Type", "text/css")],
            sheet,
        );
        mock.respond(
            "http://a.test/p",
            200,
            &[("Content-Type", "application/xhtml+xml")],
            html.as_bytes(),
        );
        let mut v = mock_view(&mock);
        v.load_url("http://a.test/p");
        v.render()
    };
    assert_eq!(pixel(&load(page.clone()), 10, 10), GREEN);
    // Without the charset pseudo-attribute the environment encoding is the document's (UTF-8):
    // the selector has a replacement character and matches nothing.
    let without = page.replace(" charset=\"windows-1252\"", "");
    assert_eq!(pixel(&load(without), 10, 10), WHITE);
}

/// A CDATA section is a node of its own, and still text to layout, style and script.
#[test]
fn cdata_sections_are_rendered_and_read_as_text() {
    let page = format!(
        "<html {NS}><head><style>body{{margin:0}}div{{width:100px;background:green}}\
         </style><style><![CDATA[ div {{ height: 50px }} ]]></style></head>\
         <body><div></div><p id=\"w\" style=\"margin:0\">a<![CDATA[<b>]]>c</p>\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"40\" display=\"block\">\
         <style><![CDATA[ rect {{ fill: green }} ]]></style><rect width=\"100\" height=\"40\"/></svg>\
         </body></html>"
    );
    let plain = page.replace("a<![CDATA[<b>]]>c", "a&lt;b&gt;c");
    let (mut v, _) = load_http("application/xhtml+xml", page.as_bytes());
    let (mut p, _) = load_http("application/xhtml+xml", plain.as_bytes());
    assert_eq!(text_of(&mut v, "w").as_deref(), Some("a<b>c"));
    let frame = v.render();
    // The second style sheet and the one inside the drawing are CDATA sections.
    assert_eq!(pixel(&frame, 50, 25), GREEN);
    assert_eq!(pixel(&frame, 50, 88), GREEN, "the drawing");
    assert_eq!(
        frame.rgba,
        p.render().rgba,
        "the section paints as text does"
    );
}
