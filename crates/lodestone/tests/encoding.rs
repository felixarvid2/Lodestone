//! Encoding sniffing through the public API: documents are decoded by BOM, then an HTTP
//! `charset`, then the `<meta>` prescan, then UTF-8, and the chosen encoding is reported.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{AllowAll, Encoding, Engine, EngineConfig, Url, View, ViewConfig, ViewServices};

fn temp_file(bytes: &[u8]) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "lodestone-enc-test-{}-{}.html",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn new_view() -> View {
    let engine = Engine::new(EngineConfig {
        allow_file_urls: true,
        max_document_bytes: 1 << 20,
        ..EngineConfig::default()
    });
    engine.create_view(
        ViewConfig {
            width: 200,
            height: 80,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    )
}

fn load_bytes(bytes: &[u8]) -> View {
    let path = temp_file(bytes);
    let mut v = new_view();
    v.load_url(Url::from_file_path(&path).unwrap().as_str());
    let _ = std::fs::remove_file(path);
    v
}

#[test]
fn windows_1252_page_renders_the_right_text() {
    let mut bytes = b"<!DOCTYPE html><meta charset=windows-1252><title>caf".to_vec();
    bytes.push(0xE9);
    bytes.extend_from_slice(b"</title><p>caf");
    bytes.push(0xE9);
    bytes.push(0x80); // euro sign
    let mut v = load_bytes(&bytes);
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.document_encoding().unwrap().name(), "windows-1252");
    assert_eq!(v.title().as_deref(), Some("café"));
    assert!(v.html_source().unwrap().ends_with("<p>café\u{20AC}"));

    // The same document as an already decoded string paints identically.
    let mut reference = new_view();
    reference.load_html(
        "<!DOCTYPE html><meta charset=windows-1252><title>café</title><p>café\u{20AC}",
        Url::parse("file:///reference.html").unwrap(),
    );
    assert_eq!(reference.document_encoding(), Some(Encoding::Utf8));
    assert_eq!(v.render().rgba, reference.render().rgba);
}

#[test]
fn http_equiv_meta_default_bom_and_unknown_label() {
    let v = load_bytes(
        b"<meta http-equiv=\"Content-Type\" content=\"text/html; charset=ISO-8859-1\"><title>\xE9</title>",
    );
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.title().as_deref(), Some("é"));

    // No BOM, no meta: UTF-8 (invalid bytes become U+FFFD).
    let v = load_bytes(b"<title>\xC3\xA9\xE9</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
    assert_eq!(v.title().as_deref(), Some("é\u{FFFD}"));

    // A BOM wins over a conflicting meta and is stripped.
    let v = load_bytes(b"\xEF\xBB\xBF<meta charset=latin1><title>\xC3\xA9</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
    assert_eq!(v.title().as_deref(), Some("é"));

    // UTF-16LE with a BOM.
    let mut utf16 = vec![0xFF, 0xFE];
    for u in "<title>é😀</title>".encode_utf16() {
        utf16.extend_from_slice(&u.to_le_bytes());
    }
    let v = load_bytes(&utf16);
    assert_eq!(v.document_encoding(), Some(Encoding::Utf16Le));
    assert_eq!(v.title().as_deref(), Some("é😀"));

    // Unknown label: UTF-8.
    let v = load_bytes(b"<meta charset=shift_jis_x><title>a</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
}

#[test]
fn string_documents_report_utf8_and_no_document_reports_none() {
    let mut v = new_view();
    assert_eq!(v.document_encoding(), None);
    v.load_html("<title>x</title>", Url::parse("about:blank").unwrap());
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
}

#[test]
fn single_byte_pages_decode_by_meta_label() {
    // KOI8-R: a Russian word in the title and body.
    let koi8 = [0xD0, 0xD2, 0xC9, 0xD7, 0xC5, 0xD4];
    let mut bytes = b"<!DOCTYPE html><meta charset=koi8-r><title>".to_vec();
    bytes.extend_from_slice(&koi8);
    bytes.extend_from_slice(b"</title><p>");
    bytes.extend_from_slice(&koi8);
    let v = load_bytes(&bytes);
    assert_eq!(v.document_encoding(), Some(Encoding::Koi8R));
    assert_eq!(v.document_encoding().unwrap().name(), "KOI8-R");
    assert_eq!(v.title().as_deref(), Some("привет"));
    assert!(v.html_source().unwrap().ends_with("<p>привет"));

    // ISO-8859-2 through an alias and http-equiv: 0xA1 is U+0104.
    let v = load_bytes(
        b"<meta http-equiv=\"Content-Type\" content=\"text/html; charset=latin2\"><title>\xA1</title>",
    );
    assert_eq!(v.document_encoding(), Some(Encoding::Iso8859_2));
    assert_eq!(v.title().as_deref(), Some("\u{0104}"));

    // windows-1251 (0xC6 is U+0416) and windows-874 (0xA1 is U+0E01).
    let v = load_bytes(b"<meta charset=cp1251><title>\xC6</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1251));
    assert_eq!(v.title().as_deref(), Some("\u{0416}"));
    let v = load_bytes(b"<meta charset=dos-874><title>\xA1</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Windows874));
    assert_eq!(v.title().as_deref(), Some("\u{0E01}"));

    // An unknown label stays UTF-8.
    let v = load_bytes(b"<meta charset=bogus><title>a</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
}

#[test]
fn multi_byte_pages_render_the_right_text() {
    // "日本語" in Shift_JIS, EUC-JP, Big5, GBK (a plain GB2312 pair is enough: 0xB0 0xA1 is
    // U+554A), EUC-KR ("한" is 0xC7 0xD1) and ISO-2022-JP.
    let cases: [(&str, &[u8], Encoding, &str); 6] = [
        (
            "shift_jis",
            b"\x93\xFA\x96\x7B\x8C\xEA",
            Encoding::ShiftJis,
            "日本語",
        ),
        (
            "euc-jp",
            b"\xC6\xFC\xCB\xDC\xB8\xEC",
            Encoding::EucJp,
            "日本語",
        ),
        (
            "big5",
            b"\xA4\xE9\xA5\xBB\xBB\x79",
            Encoding::Big5,
            "日本語",
        ),
        ("gbk", b"\xB0\xA1", Encoding::Gbk, "啊"),
        ("euc-kr", b"\xC7\xD1", Encoding::EucKr, "한"),
        (
            "iso-2022-jp",
            b"\x1B$B$\"$$\x1B(B",
            Encoding::Iso2022Jp,
            "あい",
        ),
    ];
    for (label, text, enc, expected) in cases {
        let mut bytes = format!("<!DOCTYPE html><meta charset={label}><title>").into_bytes();
        bytes.extend_from_slice(text);
        bytes.extend_from_slice(b"</title><p>");
        bytes.extend_from_slice(text);
        let v = load_bytes(&bytes);
        assert_eq!(v.document_encoding(), Some(enc), "{label}");
        assert_eq!(v.title().as_deref(), Some(expected), "{label}");
        let source = v.html_source().unwrap();
        assert!(
            source.ends_with(&format!("<p>{expected}")),
            "{label}: {source}"
        );
    }

    // The prescan turns x-user-defined into windows-1252; `replacement` labels give U+FFFD.
    let v = load_bytes(b"<meta charset=x-user-defined><title>\x80</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.title().as_deref(), Some("\u{20AC}"));
    let v = load_bytes(b"<meta charset=iso-2022-kr><title>a</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Replacement));
    assert_eq!(v.html_source(), Some("\u{FFFD}"));
}

/// A view that loads `https://example.test/page`, served by `mock` with `content_type` and
/// `body`; it pumps once so a deferred load completes.
fn fetch_page(mock: &Arc<MockFetcher>, content_type: &str, body: &[u8]) -> View {
    let url = "https://example.test/page";
    mock.respond(url, 200, &[("Content-Type", content_type)], body);
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 80,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.load_url(url);
    v.pump(Instant::now());
    v
}

#[test]
fn http_charset_decodes_a_page_without_meta() {
    let mock = Arc::new(MockFetcher::new());
    let mut bytes = b"<!DOCTYPE html><title>caf".to_vec();
    bytes.push(0xE9);
    bytes.extend_from_slice(b"</title><p>caf");
    bytes.push(0xE9);
    bytes.push(0x80); // euro sign
    let v = fetch_page(&mock, "text/html; charset=windows-1252", &bytes);
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.title().as_deref(), Some("café"));
    assert!(v.html_source().unwrap().ends_with("<p>café\u{20AC}"));

    // A quoted label, other parameters before it, and a case-insensitive name and value.
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(
        &mock,
        "Text/HTML; x=y; CHARSET=\"ISO-8859-1\"",
        b"<title>caf\xE9</title>",
    );
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.title().as_deref(), Some("café"));

    // Plain text takes the header charset too.
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(&mock, "text/plain; charset=windows-1252", b"caf\xE9");
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert!(v.html_source().unwrap().contains("café"));

    // XHTML: the header charset wins over the XML declaration (and over its absence).
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(
        &mock,
        "application/xhtml+xml; charset=windows-1252",
        b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\
          <html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>caf\xE9</title></head><body/></html>",
    );
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.title().as_deref(), Some("café"));
}

#[test]
fn bom_overrides_http_charset() {
    // The UTF-8 BOM wins over `charset=windows-1252`, which would decode "é" as "Ã©".
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice("<title>é</title>".as_bytes());
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(&mock, "text/html; charset=windows-1252", &bytes);
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
    assert_eq!(v.title().as_deref(), Some("é"));
}

#[test]
fn http_charset_overrides_meta_and_unknown_labels_are_ignored() {
    // The header wins over a conflicting `<meta charset>`.
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(
        &mock,
        "text/html; charset=windows-1252",
        b"<meta charset=utf-8><title>caf\xE9</title>",
    );
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.title().as_deref(), Some("café"));

    // An unknown label is ignored: the `<meta>` prescan still decides.
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(
        &mock,
        "text/html; charset=x-bogus",
        b"<meta charset=windows-1252><title>caf\xE9</title>",
    );
    assert_eq!(v.document_encoding(), Some(Encoding::Windows1252));
    assert_eq!(v.title().as_deref(), Some("café"));

    // An unknown label and no meta: UTF-8.
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(
        &mock,
        "text/html; charset=x-bogus",
        b"<title>\xC3\xA9\xE9</title>",
    );
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
    assert_eq!(v.title().as_deref(), Some("é\u{FFFD}"));

    // A malformed `Content-Type` has no charset either.
    let mock = Arc::new(MockFetcher::new());
    let v = fetch_page(&mock, "charset=windows-1252", b"<title>caf\xC3\xA9</title>");
    assert_eq!(v.document_encoding(), Some(Encoding::Utf8));
    assert_eq!(v.title().as_deref(), Some("café"));
}

#[test]
fn http_charset_decodes_a_frame_and_wins_over_its_meta() {
    let mock = Arc::new(MockFetcher::new());
    let page = b"<!DOCTYPE html><style>body{margin:0}iframe{border:0;width:100px;\
                 height:60px;display:block}</style>\
                 <iframe src=\"https://example.test/frame\"></iframe>";
    mock.respond(
        "https://example.test/page",
        200,
        &[("Content-Type", "text/html")],
        page,
    );
    // The frame has its own `<meta charset=utf-8>`, which conflicts with the header. Only if
    // the header wins does the id decode to "café" and match the UTF-8 stylesheet selector.
    let frame = b"<!DOCTYPE html><meta charset=utf-8>\
                  <link rel=stylesheet href=/frame.css>\
                  <body style=margin:0><div id=caf\xE9 style=height:60px></div>";
    mock.respond(
        "https://example.test/frame",
        200,
        &[("Content-Type", "text/html; charset=windows-1252")],
        frame,
    );
    // The sheet is UTF-8 by its HTTP charset: the frame is windows-1252, so the sheet's
    // environment encoding alone would read its UTF-8 é as "Ã©".
    mock.respond(
        "https://example.test/frame.css",
        200,
        &[("Content-Type", "text/css; charset=utf-8")],
        "#café{background:#f00}".as_bytes(),
    );
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 80,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.load_url("https://example.test/page");
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        v.pump(Instant::now());
        let f = v.render();
        let i = ((5 * f.width + 5) * 4) as usize;
        let got = [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]];
        if got == [255, 0, 0, 255] {
            break;
        }
        assert!(Instant::now() < end, "the frame is not red: {got:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The title a page's script sets: the page `https://example.test/page` is served with
/// `page_type` and `page`, the script `https://example.test/s.js` with `script_type` and
/// `script`. Scripts are on; the view is pumped until a title appears (or five seconds pass).
fn script_title(page_type: &str, page: &[u8], script_type: &str, script: &[u8]) -> Option<String> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://example.test/page",
        200,
        &[("Content-Type", page_type)],
        page,
    );
    mock.respond(
        "https://example.test/s.js",
        200,
        &[("Content-Type", script_type)],
        script,
    );
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 80,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.load_url("https://example.test/page");
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        v.pump(Instant::now());
        if let Some(title) = v.title().filter(|t| !t.is_empty()) {
            return Some(title);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

const SCRIPT_1252: &[u8] = b"document.title = 'caf\xE9'";

#[test]
fn hyperlink_queries_use_the_pages_encoding_but_fragments_keep_utf8() {
    let title = script_title(
        "text/html; charset=windows-1252",
        br#"<a href="/p?&#8224;&amp;x=&#20320;#&#8224;"></a><script src=/s.js></script>"#,
        "text/javascript",
        br#"const a = document.querySelector("a");
            document.title = [a.search, a.hash, new URL(a.getAttribute("href"), document.URL).search].join("|");"#,
    );
    assert_eq!(
        title.as_deref(),
        Some("?%86&x=%26%2320320%3B|#%E2%80%A0|?%E2%80%A0&x=%E4%BD%A0")
    );
}

#[test]
fn http_charset_decodes_a_classic_script() {
    // The script's header charset wins over the page's UTF-8.
    let title = script_title(
        "text/html; charset=utf-8",
        b"<script src=/s.js></script>",
        "text/javascript; charset=windows-1252",
        SCRIPT_1252,
    );
    assert_eq!(title.as_deref(), Some("café"));
    // ... and over the element's `charset` attribute.
    let title = script_title(
        "text/html; charset=utf-8",
        b"<script src=/s.js charset=utf-8></script>",
        "text/javascript; charset=windows-1252",
        SCRIPT_1252,
    );
    assert_eq!(title.as_deref(), Some("café"));
    // A BOM wins over the header.
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice("document.title = 'é'".as_bytes());
    let title = script_title(
        "text/html",
        b"<script src=/s.js></script>",
        "text/javascript; charset=windows-1252",
        &bom,
    );
    assert_eq!(title.as_deref(), Some("é"));
}

#[test]
fn a_classic_script_without_a_charset_falls_back_to_its_element_then_its_document() {
    // No header charset: the `charset` attribute decides.
    let title = script_title(
        "text/html; charset=utf-8",
        b"<script src=/s.js charset=windows-1252></script>",
        "text/javascript",
        SCRIPT_1252,
    );
    assert_eq!(title.as_deref(), Some("café"));
    // An unknown header label and no attribute: the document's encoding (here from its header).
    let title = script_title(
        "text/html; charset=windows-1252",
        b"<script src=/s.js></script>",
        "text/javascript; charset=x-bogus",
        SCRIPT_1252,
    );
    assert_eq!(title.as_deref(), Some("café"));
    // An unknown attribute label: the document's encoding (UTF-8), so the byte is U+FFFD.
    let title = script_title(
        "text/html; charset=utf-8",
        b"<script src=/s.js charset=x-bogus></script>",
        "text/javascript",
        SCRIPT_1252,
    );
    assert_eq!(title.as_deref(), Some("caf\u{FFFD}"));
}

#[test]
fn a_module_script_is_always_utf8() {
    let title = script_title(
        "text/html; charset=windows-1252",
        b"<script type=module src=/s.js charset=windows-1252></script>",
        "text/javascript; charset=windows-1252",
        SCRIPT_1252,
    );
    assert_eq!(title.as_deref(), Some("caf\u{FFFD}"));
}
