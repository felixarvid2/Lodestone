//! Reproducers and adversarial inputs for the engine, run through the same entry points the
//! fuzzer uses. No crash or hang was found by `lode-fuzz` so far (see docs/agent/BACKLOG.md),
//! so these are hand-picked inputs for the newer features (calc, var(), @media, selectors,
//! opacity layers, overflow clipping, border-radius, relative offsets, list markers). When
//! the fuzzer finds a failure, add its minimized input here.
//!
//! Each test asserts "no panic" (any panic fails the test) and completion within a budget.

use std::time::{Duration, Instant};

use lode_fuzz::{fuzz_css, fuzz_html, fuzz_pipeline, fuzz_relayout, fuzz_style_attr};

/// Generous even for unoptimized test builds on a slow CI machine; a hang or quadratic blow-up
/// misses it by orders of magnitude.
const BUDGET: Duration = Duration::from_secs(60);

fn run_all(name: &str, html: &str) {
    let t = Instant::now();
    fuzz_html(html.as_bytes());
    // Pipeline input: 6 control bytes (resize + scroll), then the document.
    for ctl in [[0u8; 6], [1, 100, 100, 200, 255, 0]] {
        let mut v = ctl.to_vec();
        v.extend_from_slice(html.as_bytes());
        fuzz_pipeline(&v);
    }
    let elapsed = t.elapsed();
    assert!(elapsed < BUDGET, "{name}: took {elapsed:?}");
}

fn page(style: &str, body: &str) -> String {
    format!("<!DOCTYPE html><style>{style}</style><body>{body}")
}

fn nest(tag: &str, style: &str, depth: usize, leaf: &str) -> String {
    let open = format!("<{tag} style=\"{style}\">");
    let mut s = open.repeat(depth);
    s.push_str(leaf);
    s.push_str(&format!("</{tag}>").repeat(depth));
    s
}

#[test]
fn deep_calc_nesting() {
    for depth in [8usize, 16, 32, 64, 256, 2000] {
        let mut v = "1px".to_string();
        for _ in 0..depth {
            v = format!("calc({v} + 1px)");
        }
        let paren = format!("{}1px{}", "(".repeat(depth), ")".repeat(depth));
        let css = format!(
            "div{{width:{v};height:calc({paren});margin:min(1px,max(2px,clamp(1px,{v},9px)))}}"
        );
        run_all("deep calc", &page(&css, "<div>x</div>"));
        fuzz_css(css.as_bytes());
        fuzz_style_attr(css.as_bytes());
    }
}

#[test]
fn nan_and_infinite_calc() {
    let css = "div{width:calc(1px/0);height:calc(0px/0);margin:calc(1e308px*1e308) calc(-1e308px*10);\
               padding:calc(1px + calc(0/0)*1px);top:calc(1e30px*1e30);min-width:min(1px/0,2px);\
               max-height:clamp(calc(0px/0),1px,calc(1px/0));border-radius:calc(1px/0);opacity:calc(0/0);\
               position:relative;left:calc(1px/0);overflow:hidden}";
    run_all("nan calc", &page(css, "<div><p>text</p><div>y</div></div>"));
}

#[test]
fn var_cycles() {
    let css = ":root{--a:var(--b);--b:var(--a);--c:var(--c);--d:var(--e,var(--d))}\
               div{margin:var(--a);width:var(--c);height:var(--d, 3px);color:var(--nope)}";
    run_all("var cycle", &page(css, "<div>x</div>"));
}

#[test]
fn var_fallback_chains() {
    for depth in [8usize, 32, 64, 128, 1000] {
        let mut v = "5px".to_string();
        for i in 0..depth {
            v = format!("var(--u{i},{v})");
        }
        let css = format!("div{{margin:{v};width:calc({v} + 1px)}}");
        run_all("var fallback", &page(&css, "<div>x</div>"));
        // Long chains of custom properties each referencing the previous one twice.
        let n = depth.min(500);
        let mut css = String::from(":root{--p0:1px;");
        for i in 1..n {
            css.push_str(&format!("--p{i}:var(--p{}) var(--p{});", i - 1, i - 1));
        }
        css.push_str(&format!("}}div{{margin:var(--p{})}}", n - 1));
        run_all("var doubling", &page(&css, "<div>x</div>"));
    }
}

#[test]
fn nested_overflow_and_opacity() {
    for depth in [300, 3000] {
        let body = nest(
            "div",
            "overflow:hidden;opacity:.5;border-radius:3px;padding:1px",
            depth,
            "leaf text",
        );
        run_all("nested overflow+opacity", &page("", &body));
    }
}

#[test]
fn nested_relative_float_inline_block() {
    for style in [
        "position:relative;top:10px;left:-10px",
        "float:left;overflow:hidden;position:relative;opacity:.3",
        "display:inline-block;width:50%;vertical-align:middle;overflow:hidden",
        "display:list-item;list-style-type:upper-alpha",
    ] {
        run_all("nested div", &page("", &nest("div", style, 400, "x y z")));
        run_all("nested li", &page("", &nest("li", style, 400, "x y z")));
    }
}

#[test]
fn hostile_scroll_margin_and_padding() {
    // Huge, negative, percentage and `calc()` values (also mixed) for the scroll-into-view
    // properties, on deeply nested scroll containers.
    for style in [
        "scroll-margin:-1e30px 50% auto;scroll-padding:calc(1e30px + 5%) -1px",
        "overflow:auto;scroll-padding:1e9px 50%;scroll-margin:calc(1px + 1em) -9px",
        "scroll-margin:1e30px;scroll-padding:auto 100% 0 -0",
        "scroll-margin:calc(1e30px*1e30px);scroll-padding:calc(-1e30px);overflow:scroll",
    ] {
        run_all(
            "hostile scroll margin",
            &page("", &nest("div", style, 300, "x")),
        );
        fuzz_css(style.as_bytes());
        fuzz_style_attr(style.as_bytes());
    }
}

#[test]
fn nested_wrapping_flex_measures_each_box_once() {
    // 150 nested wrapping flex containers around 600 nested flex spans: intrinsic sizing
    // re-measured every subtree once per nesting level before, so this page (179 DOM
    // nodes) took seconds; each box now memoizes its content measure.
    let spans = nest(
        "span",
        "display:flex;flex:1 1 0%;align-items:baseline;margin:auto",
        600,
        "x",
    );
    let body = nest(
        "div",
        "display:flex;flex-wrap:wrap;gap:1e30px 5%;align-content:space-evenly;height:1e7px",
        150,
        &spans,
    );
    let start = Instant::now();
    run_all("nested wrapping flex", &page("", &body));
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(10),
        "nested wrapping flex: took {elapsed:?} (intrinsic measures must be memoized)"
    );
}

#[test]
fn nested_stretched_grid_items_lay_out_once_per_level() {
    // A flex row whose text item makes the line taller than its other item, a chain of nested
    // grids with 1000 columns each (or flex containers, or both in turn): the line stretches
    // that item, so it is laid out again at a definite height, which stretches its own item,
    // and so on down. Each of those layouts measured its item's whole subtree at an auto height
    // again first, so the work grew with the square of the depth times the track count (CI
    // fuzz-smoke, pipeline seed 109: 3.3 s in a release build). Auto-height item measures are
    // memoized per layout pass now, and every level is laid out about twice: the stretched
    // chain costs a small multiple of the same chain without the text item (laid out once per
    // level), whatever the machine's speed. It was about ten times slower than that before.
    let grid = "display:grid;grid-template-columns:repeat(2147483647,1fr);gap:1e30px;width:1e30px";
    for styles in [&[grid][..], &["display:flex"], &["display:flex", grid]] {
        let chain: String = (0..220)
            .map(|i| format!("<div style=\"{}\">", styles[i % styles.len()]))
            .collect();
        let time = |text: &str| {
            let body = format!("<div style=\"display:flex\">{text}{chain}");
            let start = Instant::now();
            run_all("nested stretched grid items", &page("", &body));
            start.elapsed()
        };
        let plain = time("");
        let stretched = time("x");
        assert!(
            stretched < plain * 4 + Duration::from_millis(200),
            "nested stretched items {styles:?}: took {stretched:?}, {plain:?} unstretched \
             (item measures must be memoized)"
        );
    }
}

#[test]
fn huge_border_radius() {
    let css = "div{width:50px;height:50px;border:3px solid red;\
               border-radius:1e30px;background:#00f;overflow:hidden}\
               p{border-radius:50% 1e308px 0 -5px / 1e30px 1px;border:1px solid;opacity:.5;overflow:hidden}\
               span{border-top-left-radius:99999999999px;display:inline-block;width:10px;height:10px;background:red}";
    run_all(
        "border-radius",
        &page(
            css,
            "<div><p>x<span></span></p></div><div style=\"border-radius:-1e30px\"></div>",
        ),
    );
}

#[test]
fn extreme_position_offsets() {
    let css = "div{position:relative;top:1e30px;left:-1e30px;right:1e308px;bottom:-1e308px;width:10px;height:10px}\
               p{position:relative;top:calc(1e30px*1e30);left:50%;overflow:hidden;opacity:.5}";
    run_all(
        "offsets",
        &page(
            css,
            "<div><p>text</p></div><div style=\"top:1e999px;left:-1e999px\">y</div>",
        ),
    );
}

#[test]
fn huge_ol_start_and_markers() {
    let mut body = String::new();
    for start in [
        "2147483647",
        "-2147483648",
        "99999999999999999999",
        "-99999999999999999999",
        "0",
        "1e30",
        "",
        "x",
    ] {
        for ty in ["1", "a", "A", "i", "I", "x"] {
            body.push_str(&format!(
                "<ol start=\"{start}\" type={ty}><li>a<li value=2147483647>b<li>c<li value=-2147483648>d<li>e</ol>\
                 <ol reversed start=\"{start}\"><li>a<li>b<li>c</ol>"
            ));
        }
    }
    let css = "li{list-style-type:upper-alpha}li:nth-child(2n){list-style-type:lower-roman}\
               ol{list-style-type:lower-greek}ul{list-style-type:disc square}";
    run_all("ol start", &page(css, &body));
    run_all("ol start unstyled", &page("", &body));
}

#[test]
fn deep_nested_lists() {
    let body = format!(
        "{}<li>x{}",
        "<ol start=2147483647><li>".repeat(1000),
        "</ol>".repeat(1000)
    );
    run_all("nested ol", &page("", &body));
}

#[test]
fn selectors_at_the_limit() {
    let mut sel = String::from("b");
    for _ in 0..200 {
        sel = format!(":is({sel}, i):not(.zz)");
    }
    let mut chain = String::new();
    for _ in 0..500 {
        chain.push_str("div > p + b ~ i ");
    }
    let css = format!(
        "{sel}{{color:red}}{chain}x{{color:blue}}{}*{{margin:0}}",
        ":not(".repeat(2000)
    );
    run_all(
        "selectors",
        &page(&css, &nest("div", "", 100, "<b>x</b><i>y</i>")),
    );
    fuzz_css(css.as_bytes());
}

#[test]
fn nested_media_and_malformed_queries() {
    let mut css = String::new();
    for _ in 0..500 {
        css.push_str("@media (min-width: 1px) and (max-width: 1e30px) {");
    }
    css.push_str("p{color:red}");
    css.push_str(&"}".repeat(500));
    css.push_str(
        "@media (min-width: calc(1px/0)) {p{margin:0}}@media not (((((all {p{margin:1px}}\
         @media (min-width:1e999px),(max-width:-1e999px),print,,{p{margin:2px}}@media",
    );
    run_all("media", &page(&css, "<p>x</p>"));
    fuzz_css(css.as_bytes());
}

#[test]
fn font_shorthand_edge_cases() {
    let css = "p{font:italic small-caps bold 1e30px/1e30 'a', serif}\
               b{font:12px/calc(1px/0) x}i{font:var(--none) serif}u{font:}\
               div{font:99999999999999999999 12px a,b,c,d,e,f,g,h}\
               em{font:caption}strong{font:small-caption}span{font:bold caption}\
               abbr{font:caption 12px}";
    run_all(
        "font",
        &page(
            css,
            "<p>a</p><b>b</b><i>c</i><u>d</u><div>e</div><em>f</em><strong>g</strong>\
             <span>h</span><abbr>i</abbr>",
        ),
    );
}

#[test]
fn style_attribute_mixed() {
    let decl = "width:calc(1px/0);margin:var(--a,var(--a));opacity:1e30;border-radius:1e30px;\
                position:relative;top:1e30px;overflow:hidden;display:inline-block;\
                list-style-type:upper-alpha";
    fuzz_style_attr(decl.as_bytes());
    run_all(
        "style attr",
        &page(
            "",
            &format!("<div style=\"{decl}\"><span style=\"{decl}\">x</span></div>"),
        ),
    );
}

#[test]
fn nested_flex_containers() {
    for style in [
        "display:flex;flex:1 1 0%;align-items:baseline;margin:auto",
        "display:flex;flex-direction:column;flex-grow:1e9;min-height:1e7px;height:50%",
        "display:inline-flex;flex-direction:row-reverse;justify-content:space-around;padding:1e7px",
        "display:flex;flex-direction:column-reverse;align-items:center;flex-shrink:1e9;margin:-1e7px auto",
        "display:flex;flex-wrap:wrap;gap:1e30px 5%;align-content:space-evenly;height:1e7px",
        "display:inline-flex;flex-flow:column wrap-reverse;row-gap:3px;column-gap:1e9px;max-height:50px",
        "display:flex;flex-wrap:wrap;order:-2147483648;flex:1 0 1e9px;align-content:center;padding:1e7px",
    ] {
        run_all("nested flex", &page("", &nest("div", style, 400, "x y z")));
        run_all(
            "nested flex li",
            &page("", &nest("li", style, 400, "x y z")),
        );
    }
}

#[test]
fn first_line_on_hostile_content() {
    // Every block has a rule, the first line is many blocks deep, spans and text are long, and
    // first-letter, floats, inline blocks and soft hyphens are mixed in.
    let css = "div::first-line,p::first-line,li::first-line{color:red;font-size:40px;line-height:3;\
               text-transform:uppercase;background:red}\
               div::first-letter{font-size:300%}p{width:50px}";
    let deep = nest(
        "div",
        "",
        300,
        "<span>a<b>b</b>&shy;c</span> text more text",
    );
    run_all("deep first line", &page(css, &deep));
    let long = format!("<p>{}</p>", "x".repeat(100_000));
    run_all("long first line", &page(css, &long));
    let spans = format!("<p>{}</p>", "<b>a</b> <i>b&shy;c</i> ".repeat(4_000));
    run_all("many spans", &page(css, &spans));
    let blocks = "<div>a b c</div>".repeat(4_000);
    run_all("many blocks", &page(css, &blocks));
    let mixed = "<div><span style='float:left'>f</span><span style='display:inline-block'>i</span>\
                 <p>one two three</p><br>after</div>"
        .repeat(200);
    run_all("mixed", &page(css, &mixed));
    fuzz_css(css.as_bytes());
}

#[test]
fn image_decode_survives_hostile_inputs() {
    use lode_fuzz::fuzz_image_decode;
    // Signatures with no or truncated content, and a PNG header claiming 100000 x 100000.
    let mut huge = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
    huge.extend_from_slice(b"IHDR");
    huge.extend_from_slice(&100_000u32.to_be_bytes());
    huge.extend_from_slice(&100_000u32.to_be_bytes());
    huge.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let inputs: [&[u8]; 8] = [
        b"",
        b"\x89PNG\r\n\x1a\n",
        b"GIF89a",
        b"GIF89a\xff\xff\xff\xff",
        b"RIFF\0\0\0\0WEBPVP8L",
        b"\xff\xd8\xff\xe0\0\x10JFIF\0",
        b"\xff\xd8\xff\xc0\0\x0b\x08\xff\xff\xff\xff\x01\x01\x11\0",
        &huge,
    ];
    for input in inputs {
        fuzz_image_decode(input);
    }
}

#[test]
fn woff2_survives_hostile_inputs() {
    use lode_fuzz::fuzz_woff2;
    // Signatures with no or truncated content, a table count and sizes that lie, and a
    // directory that declares a 4 GiB table.
    let mut huge = b"wOF2\0\x01\0\0\0\0\0\x30\0\x01\0\0\0\0\0\0\0\0\0\x04".to_vec();
    huge.extend_from_slice(&[0; 32]);
    huge.extend_from_slice(&[1, 0x8F, 0xFF, 0xFF, 0xFF, 0x7F, 0x03, 0, 0, 0, 0]);
    let inputs: [&[u8]; 6] = [
        b"",
        b"wOF2",
        b"wOF2\0\x01\0\0",
        b"wOF2ttcf\0\0\0\x30\0\x01",
        &[0xFF; 100],
        &huge,
    ];
    for input in inputs {
        fuzz_woff2(input);
    }
}

#[test]
fn sniff_target_hostile_declared_types() {
    use lode_fuzz::fuzz_sniff;
    use lode_fuzz::wire::Writer;
    // Found by the `sniff` target: a no-break space around the type was trimmed, so
    // `\u{a0}text/html` was taken as HTML. It is unparsable (sniffed or refused) now.
    let cases: [(&str, bool, &[u8]); 8] = [
        ("\u{a0}text/html", false, b"<html>"),
        ("\u{a0}text/html", true, b"<html>"),
        ("text/html\u{85}", false, b"\x89PNG\r\n\x1a\n"),
        ("image/svg+xml", false, b"<html><script>"),
        ("application/octet-stream", false, b"<!DOCTYPE html>"),
        ("text/plain", false, b"<script>alert(1)</script>"),
        ("", false, b"  <html "),
        ("*/*", true, b"<html>"),
    ];
    for (ct, nosniff, body) in cases {
        let mut w = Writer::default();
        w.u8(2 | u8::from(nosniff)).string(ct).raw(body);
        fuzz_sniff(&w.0);
    }
    // No type, a body longer than the sniffed window with the HTML past it, and empty input.
    let mut w = Writer::default();
    w.u8(0).raw(&[b' '; 1500]).raw(b"<html>");
    fuzz_sniff(&w.0);
    fuzz_sniff(b"");
}

#[test]
fn redirects_target_loops_and_hostile_locations() {
    use lode_fuzz::fuzz_redirects;
    use lode_fuzz::wire::Writer;
    let huge = format!("/{}", "../".repeat(30_000));
    // (document, entries of (url, status index, location))
    type Entries<'a> = Vec<(&'a str, u8, String)>;
    let sets: [(&str, Entries); 5] = [
        // A two-cycle on an https page.
        (
            "https://a.test/p",
            vec![
                ("https://a.test/0", 1, "https://a.test/1".into()),
                ("https://a.test/1", 2, "https://a.test/0".into()),
            ],
        ),
        // Hostile targets: a local file, a bad port, a script URL.
        (
            "https://a.test/p",
            vec![
                ("https://a.test/0", 1, "file:///etc/hosts".into()),
                ("https://a.test/1", 1, "http://a.test:25/".into()),
                ("https://a.test/2", 1, "javascript:alert(1)".into()),
            ],
        ),
        (
            "file:///tmp/doc.html",
            vec![("file:///tmp/a.html", 1, "https://a.test/".into())],
        ),
        ("https://a.test/p", vec![("http://a.test/0", 1, huge)]),
        (
            "http://a.test/",
            vec![("http://a.test/0", 1, "https://u:p@b.test:8443/x#f".into())],
        ),
    ];
    for (doc, entries) in sets {
        for init in [0u8, 1] {
            for dest in 0u8..4 {
                for max in [0u8, 1, 20] {
                    let mut w = Writer::default();
                    w.u8(init).u8(dest).u8(max).u8(0).string(doc);
                    w.u8((entries.len() - 1) as u8);
                    for (url, status, location) in &entries {
                        w.string(url).u8(*status).u8(1).string(location);
                    }
                    fuzz_redirects(&w.0);
                }
            }
        }
    }
}

#[test]
fn url_policy_target_edge_cases() {
    use lode_fuzz::fuzz_url_policy;
    use lode_fuzz::wire::Writer;
    // `http://h:443/` upgrades to `https://h/` and `http://h/` to `https://h/`: the default
    // ports map to each other, which the target had to learn.
    let docs = [
        "https://a.test/",
        "http://a.test/",
        "file:///tmp/x",
        "data:,x",
    ];
    let targets = [
        "http://a.test:443/x",
        "http://b.test/",
        "http://localhost:8080/",
        "file:///etc/hosts",
        "data:text/html,hi",
        "about:blank",
        "ftp://a.test/",
        "http://a.test:25/",
        "https://u:p@a.test/#f",
        "blob:https://a.test/u",
        // Not idempotent in the url crate: reparsing drops a segment (fuzz-libfuzzer find).
        "file://S...ZCL\n/L:\n../*..\n",
    ];
    for dest in 0u8..4 {
        for doc in docs {
            for target in targets {
                let mut w = Writer::default();
                w.u8(dest).u8(1).string(doc).string(target).string("/rel");
                fuzz_url_policy(&w.0);
            }
        }
    }
    fuzz_url_policy(b"");
    // The raw libFuzzer input that found the non-idempotent `file:` URL.
    fuzz_url_policy(b"\x8a\x83\xe5file://S...ZCL\n/L:\n../*..\n");
    // `Url::join("..")` on the base `file::/s:` fails a `debug_assert!` in url 2.5.9
    // (fuzz-libfuzzer find); the target resolves through `lode_net::join_url`, which turns it
    // into a failed join. The target text does not parse, so the relative reference is used.
    let mut w = Writer::default();
    w.u8(0)
        .u8(1)
        .string("file::/s:")
        .string("\u{1}")
        .string("..");
    fuzz_url_policy(&w.0);
    // The same assertion through the base `file:$/M:` (`file:///$/M:`) and `..`, which
    // fuzz-libfuzzer found after the catch above: libFuzzer aborts on any panic, even a caught
    // one, so `join_url` now resolves such references without reaching the assertion.
    fuzz_url_policy(b"\x8a1\x8bfile:/]z.///\x00\x00</Mj//\xc7.*\xff\xff\xff\xff/MJ/..//\x01\x00e:/]z.//.///\x00\x00</Mj//\xc7.*\xff\xff\xff\xff\xff\xff:/$/MD/..//\x01\x00e:/]z.///\x00\x00</\xff\xff\xff\xff\xff\xff\xffx:/$/M:/../.*jx\xba/$/M:/..//\x01./.*jx:i/$/M:/..//\x01\x00e:/]z.//.///\x00\x00</Mj//\xc7.*\xff\xff\xff\x00\x00</\xff\xff\xff\xff\xff\xff\xff\xff\xffM:/../.*jx:/$/M:/..//\x01\x00\x00\xfd\xff\xff\xff\x08/<&\xcf!///");
}

#[test]
fn http_headers_target_hostile_headers() {
    use lode_fuzz::fuzz_http_headers;
    use lode_fuzz::wire::Writer;
    let body = vec![b'x'; 200];
    for limit in 0u8..6 {
        for flags in 0u8..4 {
            for cl in [
                "0",
                "100",
                "101",
                "18446744073709551616",
                "-1",
                " 7 ",
                "5, 5",
                "",
            ] {
                let mut w = Writer::default();
                w.u8(limit).u8(flags).u8(3);
                w.string("content-length").string(cl);
                w.string("X-Content-Type-Options").string("nosniff, x");
                w.string("Content-Type").string("\u{a0}text/css");
                w.raw(&body);
                fuzz_http_headers(&w.0);
            }
        }
    }
}

/// Fuzz input slow-seed165-iter8809 (3.3 s in release): ~150 nested bordered spans over many
/// lines gave lines x depth inline box fragments (capped by `MAX_INLINE_BOX_FRAGMENTS`).
#[test]
fn many_lines_in_deeply_nested_bordered_spans() {
    let style = "border-radius:50%;border:2px solid red;padding:1px;opacity:0.99";
    let leaf = "word ".repeat(6000);
    run_all(
        "nested bordered spans",
        &page("", &nest("span", style, 150, &leaf)),
    );
}

/// `text-wrap: pretty` lays a block of at most `MAX_PRETTY_LINES` lines out again at most
/// `PRETTY_STEPS` times, each trial stopping once it has more lines than the block: many break
/// opportunities (one per character with `word-break: break-all`), a short last line, floats
/// and a first-line style stay within the budget.
#[test]
fn pretty_rebreaks_bounded_blocks() {
    let css = "p{width:60px;font-size:10px;line-height:10px;text-wrap:pretty;word-break:break-all}\
               p::first-line{font-size:12px}";
    // 2000 characters break per character into many lines: far past `MAX_PRETTY_LINES`.
    let long = format!("<p>{}</p>", "ab ".repeat(666));
    run_all("pretty long", &page(css, &long));
    // Four lines, the last of them a single character: the trials re-break it.
    let few = format!("<p>{}a</p>", "ab ".repeat(6));
    run_all("pretty short", &page(css, &few));
    // Justified, with a float beside the lines.
    let floats = format!(
        "<p style='text-align:justify'><span style='float:left;width:20px;height:100px'></span>{}</p>",
        "ab ".repeat(7)
    );
    run_all("pretty floats", &page(css, &floats));
    fuzz_css(css.as_bytes());
}

/// `text-decoration-skip-ink` measures the ink of at most `MAX_INK_GLYPHS` glyphs of one
/// fragment and keeps at most `MAX_INK_GAPS` gaps of one line: a long underlined run of
/// descenders, many fragments and a line-through and overline under a huge font stay within
/// the budget.
#[test]
fn skip_ink_bounded_ink_work() {
    let css = "p{font-size:12px;text-decoration:underline red;\
               text-decoration-skip-ink:all;word-break:break-all;width:100px}\
               q{font-size:2000px;text-decoration:overline line-through blue;\
               text-decoration-skip-ink:auto}";
    let long = format!("<p>{}</p>", "gjpqy ".repeat(2000));
    run_all("skip ink long", &page(css, &long));
    let huge = format!("<q>{}</q>", "gjpqy".repeat(200));
    run_all("skip ink huge font", &page(css, &huge));
    fuzz_css(css.as_bytes());
}

#[test]
fn csp_targets_hostile_policies() {
    use lode_fuzz::fuzz_csp;
    use lode_fuzz::wire::Writer;
    let huge = format!("img-src {}", "https://a.test ".repeat(5000));
    let many = "img-src *,".repeat(100);
    let dirs: String = (0..200).map(|i| format!("x{i} a;")).collect();
    for header in [
        "",
        ";;;,,,",
        "img-src",
        "img-src 'none'",
        "img-src 'none' *",
        "default-src 'none'; img-src *",
        "img-src %zz% ://x https://:99999 *.* [::1] 'nonce-' 'sha256-'",
        "style-src 'unsafe-inline' 'nonce-abc'",
        huge.as_str(),
        many.as_str(),
        dirs.as_str(),
    ] {
        for (doc, target) in [
            ("https://a.test/", "https://b.test/x"),
            ("file:///a/b.html", "file:///a/c.png"),
            ("data:text/html,x", "data:image/png;base64,AAAA"),
            ("about:blank", "http://[::1]:99/x"),
        ] {
            for dest in 0u8..4 {
                let mut w = Writer::default();
                w.string(header).string(header).string(doc).string(target);
                w.string("abc").u8(dest);
                fuzz_csp(&w.0);
            }
        }
    }
    fuzz_csp(b"");
}

#[test]
fn restyle_template_contents_keep_the_ancestor_path() {
    // Minimised from a CI fuzz-smoke find (seed 182): an empty sheet and
    // `<ul><template><e>h</template><ul>`; styling the template contents in place emptied the
    // ancestor path, so the full cascade lost `ul ul` for the list after the template.
    lode_fuzz::fuzz_restyle(b"></ol>></l></ol><ul><template><e>h</template><ul>");
}

/// `initial-letter` drop caps (CSS Inline Layout 3 §3.1): huge and fractional sizes and
/// sinks, several cap pieces, right-to-left and bidi text, and a cap in nested blocks stay
/// bounded and panic-free.
#[test]
fn initial_letter_hostile_drop_caps() {
    let css = "p{font-size:16px;line-height:16px;width:100px;margin:0}\
               p::first-letter{initial-letter:1000000 1000000}\
               q{font-size:16px;line-height:16px;width:100px;margin:0}\
               q::first-letter{initial-letter:2.5}\
               r{display:block;direction:rtl;width:100px}\
               r::first-letter{initial-letter:3;color:red}\
               s{display:block;unicode-bidi:bidi-override;direction:rtl;width:100px}\
               s::first-letter{initial-letter:400 200;padding:0 4px}\
               v{display:block;writing-mode:vertical-rl;height:100px;width:100px;font-size:16px;line-height:16px}\
               v::first-letter{initial-letter:1000000 1000000}\
               w{display:block;writing-mode:vertical-lr;height:100px;width:100px;font-size:16px;line-height:16px}\
               w::first-letter{initial-letter:3 2}\
               ruby{ruby-position:under}rt{font-size:80px}";
    let long = "word ".repeat(200);
    let body = format!(
        "<p>{long}</p><q>{long}</q><r>{long}</r><s>{long}</s>\
         <div><div><p style='width:50px'>{long}</p></div></div>\
         <div style='writing-mode:vertical-rl;height:100px'>{long}</div>\
         <v>{long}</v><w>{long}</w>\
         <p><ruby>{long}<rt>annotation</rt></ruby></p>"
    );
    run_all("initial letter huge", &page(css, &body));
    fuzz_css(css.as_bytes());
}

/// `initial-letter`'s full grammar: keywords in either order, `calc()` numbers and integers,
/// non-finite and huge results, and malformed values stay bounded and panic-free.
#[test]
fn hostile_initial_letter_grammar() {
    let css = "p::first-letter{initial-letter:drop 1.23}\
               q::first-letter{initial-letter:raise calc(1e30)}\
               r::first-letter{initial-letter:calc(1e300) calc(1e300)}\
               s::first-letter{initial-letter:calc(1/0) drop}\
               t::first-letter{initial-letter:raise 1e999}\
               u::first-letter{initial-letter:drop drop}\
               v::first-letter{initial-letter:1 2 3}\
               w::first-letter{initial-letter:1 calc(2 3)}";
    let body = "<p>x</p><q>x</q><r>x</r><s>x</s><t>x</t><u>x</u><v>x</v><w>x</w>";
    run_all("initial letter grammar", &page(css, body));
    fuzz_css(css.as_bytes());
}

#[test]
fn hostile_scroll_snap_properties() {
    // Huge, negative, percentage and `calc()` scroll padding and margins with every snap
    // axis, strictness and stop, on deeply nested scroll containers: bounded and panic-free.
    for style in [
        "scroll-snap-type:y mandatory;scroll-snap-align:start end;scroll-snap-stop:always",
        "overflow:auto;scroll-snap-type:both proximity;scroll-snap-align:center;scroll-padding:calc(1e30px + 5%) 50%;scroll-margin:-1e30px",
        "overflow:auto;scroll-snap-type:x mandatory;white-space:nowrap;scroll-snap-align:start;scroll-padding:1e9px;scroll-margin:calc(1e30px*1e30px)",
        "overflow:scroll;scroll-snap-type:block mandatory;scroll-snap-align:end center;scroll-padding:auto 100% 0 -0",
    ] {
        run_all(
            "hostile scroll snap",
            &page("", &nest("div", style, 300, "x")),
        );
        fuzz_css(style.as_bytes());
        fuzz_style_attr(style.as_bytes());
    }
}

/// `image-set()` parsing in `background-image`, `content` and `list-style-image`: huge lists,
/// resolutions, type strings and nesting stay bounded and panic-free.
#[test]
fn hostile_image_set_values() {
    let many = |n: usize| -> String {
        (0..n)
            .map(|i| format!("url(u{i}.png) {}x type(\"image/png\")", i + 1))
            .collect::<Vec<_>>()
            .join(",")
    };
    let long = "a".repeat(5000);
    let values = [
        format!("image-set({})", many(64)),
        format!("image-set({})", many(65)),
        format!("image-set({})", many(500)),
        "image-set(url(a.png) 1e308x, url(b.png) 1e-308dppx, url(c.png) 1e308dpi)".to_string(),
        "image-set(url(a.png) type(\"image/png; charset=x\"))".to_string(),
        format!("image-set(url(a.png) 1x type(\"{long}\"))"),
        "image-set(url(a.png) 1x, url(b.png) 2x, url(c.png) 3x,)".to_string(),
        "image-set(\"\", url(a.png))".to_string(),
        "image-set(url(a.png) 1x type(\"\"))".to_string(),
        "image-set(url(a.png) 1x type(\"image/svg+xml\"))".to_string(),
        "-webkit-image-set(image-set(url(a.png) 1x) 1x)".to_string(),
        format!("image-set({}", "url(a.png) 1x,".repeat(200)),
    ];
    for v in values {
        let css = format!(
            "div{{background-image:{v};content:{v};list-style-image:{v}}}\
             div::before{{content:{v}}}"
        );
        run_all("hostile image set", &page(&css, "<div>x</div>"));
        fuzz_css(css.as_bytes());
        fuzz_style_attr(css.as_bytes());
    }
}

/// Gradients in generated `content` (CSS Generated Content 3 §2, CSS Images 3 §3): the
/// gradient parser's caps, huge and non-finite geometry, malformed functions and long stop
/// lists stay bounded and panic-free through parsing, style, layout and paint.
#[test]
fn hostile_gradient_content_values() {
    let many = |n: usize, stop: &str| -> String {
        format!("linear-gradient({})", vec![stop; n].join(","))
    };
    let values = [
        "linear-gradient()".to_string(),
        "linear-gradient(red,blue,)".to_string(),
        "linear-gradient(red)".to_string(),
        many(256, "red"),
        many(257, "red"),
        many(1000, "red 50%"),
        "radial-gradient(circle at 1e308px -1e308px,red -1e308px,blue 1e308px)".to_string(),
        "radial-gradient(ellipse 1e308px 1e-308px,red,blue)".to_string(),
        "conic-gradient(from 1e308deg at 1e308% 1e308%,red,blue)".to_string(),
        "repeating-linear-gradient(red 1e-308px,blue 1e308px)".to_string(),
        "repeating-conic-gradient(red 0deg,blue 1e-308deg)".to_string(),
        format!(
            "{} linear-gradient(red,blue) {}",
            many(32, "red"),
            many(33, "blue")
        ),
    ];
    for v in values {
        let css = format!(
            "div{{content:{v};width:1e9px;height:1e9px}}\
             div::before{{content:'a' {v}}}div::after{{content:radial-gradient(circle,red,blue) / 'alt'}}"
        );
        run_all("hostile gradient content", &page(&css, "<div>x</div>"));
        fuzz_css(css.as_bytes());
        fuzz_style_attr(css.as_bytes());
    }
}

/// `::placeholder` (CSS Pseudo-Elements 4 §3.4): huge font sizes and opacity, rules on every
/// element, malformed single-colon and chained pseudo-elements, and many controls stay
/// bounded and panic-free.
#[test]
fn hostile_placeholder_rules() {
    let css = "input::placeholder{color:red;font-size:1000000px;opacity:1000000}\
               textarea::placeholder{color:blue;font:1px/1px serif}\
               input:placeholder-shown::placeholder{color:green}\
               *::placeholder{background:red;margin:1e30px}\
               input::placeholder::before{color:red}\
               input:placeholder{color:red}";
    let controls = "<input placeholder='Name'><input value='x' placeholder='Name'>\
                    <textarea placeholder='Hi'></textarea><div placeholder='no'></div>"
        .repeat(50);
    run_all("hostile placeholder", &page(css, &controls));
    fuzz_css(css.as_bytes());
    fuzz_style_attr(css.as_bytes());
    let long = format!(
        "input{}::placeholder{{color:red}}",
        ":placeholder-shown".repeat(100)
    );
    fuzz_css(long.as_bytes());
}

/// `text-overflow` with two values and `<string>` values: huge strings, escaped line breaks,
/// malformed tokens and three-value forms stay bounded and panic-free.
#[test]
fn hostile_text_overflow_values() {
    let long = "a".repeat(100_000);
    let values = [
        "clip".to_string(),
        "ellipsis".to_string(),
        "\"...\"".to_string(),
        "\"\"".to_string(),
        "\"a\\A b\" \"c\\D d\"".to_string(),
        "clip ellipsis".to_string(),
        "ellipsis clip".to_string(),
        format!("\"{long}\""),
        format!("\"{long}\" \"{long}\""),
        "\"a\" \"b\" \"c\"".to_string(),
        "\"unterminated".to_string(),
        "fade".to_string(),
    ];
    for v in values {
        let css = format!(
            "div{{width:40px;overflow:hidden;white-space:nowrap;text-overflow:{v}}}\
             p{{text-overflow:{v}}}"
        );
        run_all(
            "hostile text overflow",
            &page(&css, "<div>text long enough to overflow</div><p>x</p>"),
        );
        fuzz_css(css.as_bytes());
        fuzz_style_attr(css.as_bytes());
    }
}

/// `<meta name="theme-color">` discovery: many meta elements, invalid colours, huge content
/// and `media` lists, and template contents stay bounded and panic-free.
#[test]
fn hostile_theme_color_metas() {
    let long = "a".repeat(100_000);
    let metas = [
        format!("<meta name=theme-color content='{long}'>"),
        format!("<meta name=theme-color content=red media='{long}'>"),
        format!("<meta name=theme-color content='{long}' media='{long}'>"),
        "<meta name=theme-color content='not a colour'>".to_string(),
        "<meta name=theme-color content='rgb(1 2 3 / 50%)' media='(min-width: 1px)'>".to_string(),
        "<meta name=theme-color content='color-mix(in srgb, red 50%, blue)'>".to_string(),
        "<meta name=theme-color content=red media='(min-width: )'>".to_string(),
        "<template><meta name=theme-color content=red></template>".to_string(),
    ];
    for meta in metas {
        let html = format!("<!DOCTYPE html><head>{meta}</head><body>x</body>");
        run_all("hostile theme color", &html);
    }
    let many_invalid = format!(
        "<!DOCTYPE html><head>{}</head><body>x</body>",
        "<meta name=theme-color content=nope>".repeat(5000)
    );
    run_all(
        "hostile theme color",
        &format!("{many_invalid}<meta name=theme-color content=red>"),
    );
    let many_media = format!(
        "<!DOCTYPE html><head><meta name=theme-color content=red media='{}'></head>",
        "(min-width: 1px), ".repeat(5000)
    );
    run_all("hostile theme color", &many_media);
}

/// Relayout fuzz crash seed 16913 iteration 9709: an animated transform grew the document
/// while a body background image was propagated to the canvas, and painting only the changed
/// boxes left the canvas gradient at its old height.
#[test]
fn relayout_transform_growing_the_document_repaints_the_canvas_background() {
    let input = [
        0x7f, 0x50, 0xf4, 0x1b, 0x46, 0xd1, 0x4f, 0x0d, 0x1a, 0xfd, 0x89, 0xc2, 0x89, 0xb5, 0x6b,
        0xb8, 0x44, 0x38, 0xf1, 0x21, 0xb5, 0x6b, 0xa8, 0x44, 0x38, 0xf1, 0x21,
    ];
    fuzz_relayout(&input);
}

/// `@font-face` ranged `font-feature-settings` descriptors: huge lists, reversed or
/// out-of-range endpoints, overflowing numbers and many range boundaries stay bounded and
/// panic-free.
#[test]
fn hostile_font_face_feature_ranges() {
    let long = "a".repeat(100_000);
    let list = |n: usize, item: &str| (0..n).map(|_| item).collect::<Vec<_>>().join(",");
    let cases = [
        format!(
            "@font-face{{font-family:F;src:url(a);font-feature-settings:{}}}p{{font-family:F;font-feature-settings:'liga' 0 65 90}}",
            list(5000, "'f001' 0 100 200")
        ),
        format!(
            "@font-face{{font-family:F;src:url(a);font-feature-settings:{}}}p{{font-family:F}}",
            list(500, "'liga' 4294967296 1114111 0")
        ),
        format!(
            "@font-face{{font-family:F;src:url(a);font-feature-settings:'liga' {long}}}p{{font-family:F}}"
        ),
        "@font-face{font-family:F;src:url(a);font-feature-settings:'liga' 0 0 1114111,'dlig' off 65 90}p{font-family:F;font-feature-settings:'liga' 1 0 1114111}".to_string(),
    ];
    for css in cases {
        run_all(
            "hostile font-face feature ranges",
            &page(&css, "<p>fist fi</p>"),
        );
        fuzz_css(css.as_bytes());
        fuzz_style_attr(css.as_bytes());
    }
}

/// Nested anchor functions in fallbacks: deep nesting, huge token lists and malformed
/// functions stay bounded and panic-free through parsing, style and layout.
#[test]
fn hostile_nested_anchor_fallbacks() {
    let deep = format!(
        "{}1px{}",
        "anchor(--a top, ".repeat(2_000),
        ")".repeat(2_000)
    );
    let deep_size = format!(
        "{}1px{}",
        "anchor-size(--a width, ".repeat(2_000),
        ")".repeat(2_000)
    );
    let open = "anchor(--a top, ".repeat(5_000);
    let calc_terms = format!(
        "anchor(--a top, calc({}1px))",
        "anchor(--a top) + ".repeat(1_000)
    );
    let many = format!(
        "anchor(--a top, {})",
        "anchor-size(--a width, 1px) ".repeat(10_000)
    );
    let cases = [
        format!("p{{inset: 1px; top:{deep}}}"),
        format!("p{{width: 1px; width: {deep_size}}}"),
        format!("p{{top: {open}}}"),
        format!("p{{top: {calc_terms}}}"),
        format!("p{{top: {many}}}"),
        "p{top:anchor(--a top, anchor(--a top, anchor-size(--b width, calc(anchor(--c left) + 1px))))}"
            .into(),
        "p{width:anchor-size(--a width, anchor-size(--a width, anchor(--b height)))}".into(),
        "p{top: anchor(--a top, \u{0})}".to_string(),
    ];
    for css in cases {
        run_all("hostile nested anchor fallbacks", &page(&css, "<p>x</p>"));
        fuzz_css(css.as_bytes());
        fuzz_style_attr(css.as_bytes());
    }
}

/// Nested grids whose items are stretched and placed with huge spans measured the whole
/// subtree again at every nesting level (depth × subtree size). With N = 150 levels around a
/// table of 1600 cells the measuring passes are bounded by `MAX_GRID_MEASURE_WORK`.
///
/// The time says so in seconds on an ordinary machine. A slow one is asked instead whether the
/// size of the table matters: within the budget 1600 cells take as long as 100, without it more
/// than four times as long.
#[test]
fn nested_grid_measuring_passes_are_bounded() {
    fn time(cells: usize) -> Duration {
        const N: usize = 150;
        let open = "<b style=\"display:grid;grid-column:99999999999 / span 99999999;\
                    grid-row:-99999999999;grid-auto-rows:1e30px\">";
        let mut html = open.repeat(N);
        html.push_str("<table><tr>");
        html.push_str(&"<td style=\"width:50%;padding:1e9px\">x".repeat(cells));
        html.push_str("</table>");
        html.push_str(&"</b>".repeat(N));
        let mut input = vec![1, 0, 0, 0, 0, 0];
        input.extend_from_slice(html.as_bytes());
        let t = Instant::now();
        fuzz_pipeline(&input);
        t.elapsed()
    }
    let elapsed = time(1600);
    if elapsed < Duration::from_secs(8) {
        return;
    }
    let small = time(100);
    assert!(
        elapsed < small.mul_f64(2.5),
        "nested grid measuring took {elapsed:?}, and {small:?} for a small table"
    );
}

/// One SMIL `<animate>` made every SVG element with an `id` scan the whole document for
/// `href` animations during the cascade and SVG snapshots (elements × document size: 8000
/// rects took 7.7 s in a release build). The scan is now done once per pass.
#[test]
fn smil_href_lookups_scan_the_document_once_per_pass() {
    const N: usize = 8000;
    let mut html = String::from(
        "<!DOCTYPE html><svg><animate attributeName=\"x\" from=\"0\" to=\"10\" dur=\"1s\"/>",
    );
    for i in 0..N {
        html.push_str(&format!("<rect id=\"r{i}\" width=\"1\" height=\"1\"/>"));
    }
    html.push_str("</svg>");
    let mut input = vec![1, 0, 0, 0, 0, 0];
    input.extend_from_slice(html.as_bytes());
    let t = Instant::now();
    fuzz_pipeline(&input);
    let elapsed = t.elapsed();
    assert!(
        elapsed < Duration::from_secs(8),
        "SMIL lookups took {elapsed:?}"
    );
}
