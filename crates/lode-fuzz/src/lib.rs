//! Fuzzing entry points for Lodestone, shared by the libFuzzer targets in `fuzz/` and the
//! stable-toolchain driver (`cargo run --release -p lode-fuzz`).
//!
//! Each `fuzz_*` function must never panic, whatever the input.

mod csp;
pub mod generate;
mod ipc;
mod net;
pub mod rng;
mod script;
mod wasm;
mod websocket;
pub mod wire;

pub use csp::fuzz_csp;
pub use ipc::fuzz_ipc;
pub use net::{fuzz_http_headers, fuzz_redirects, fuzz_sniff, fuzz_url_policy};
pub use script::fuzz_script;
pub use wasm::fuzz_wasm;
pub use websocket::fuzz_websocket;

use lode_css::Origin;
use lodestone::{AllowAll, Engine, EngineConfig, InputEvent, Url, ViewConfig};

/// A fuzz target: bytes in, must not panic.
pub type FuzzFn = fn(&[u8]);

/// The fuzz targets, by name.
pub const TARGETS: &[(&str, FuzzFn)] = &[
    ("html", fuzz_html),
    ("xhtml", fuzz_xhtml),
    ("css", fuzz_css),
    ("style_attr", fuzz_style_attr),
    ("pipeline", fuzz_pipeline),
    ("restyle", fuzz_restyle),
    ("relayout", fuzz_relayout),
    ("frames", fuzz_frames),
    ("decode", fuzz_decode),
    ("data_url", fuzz_data_url),
    ("image_decode", fuzz_image_decode),
    ("svg", fuzz_svg),
    ("woff2", fuzz_woff2),
    ("sniff", fuzz_sniff),
    ("redirects", fuzz_redirects),
    ("url_policy", fuzz_url_policy),
    ("http_headers", fuzz_http_headers),
    ("csp", fuzz_csp),
    ("ipc", fuzz_ipc),
    ("websocket", fuzz_websocket),
    ("script", fuzz_script),
    ("wasm", fuzz_wasm),
];

/// Looks a target up by name.
pub fn target(name: &str) -> Option<FuzzFn> {
    TARGETS.iter().find(|(n, _)| *n == name).map(|(_, f)| *f)
}

pub fn fuzz_html(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = lode_html::parse_document(&text);
    // The scripting flag changes how `noscript` is parsed: fuzz that path too.
    let _ = lode_html::parse_document_with_options(
        &text,
        lode_html::ParserOptions {
            scripting: true,
            ..Default::default()
        },
    );
    fuzz_html_script_hook(data);
}

/// The script hook of the tree builder: at the end of every script element a seeded random
/// sequence of tree mutations runs (detach, move, re-parent, create, set text and attributes,
/// free detached nodes), and parsing must go on without a panic. The seed is a hash of the
/// input, so a failing input reproduces.
fn fuzz_html_script_hook(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    // Scripts are needed for the hook to run at all: make sure the input has some.
    let text = if text.contains("</script") {
        text.into_owned()
    } else {
        format!("<script>1</script>{text}<script></script>")
    };
    let seed = data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let options = lode_html::ParserOptions {
        scripting: true,
        ..Default::default()
    };
    // The input is hostile too: bound the number of scripts that change something or write.
    let script = |doc: &mut lode_dom::Document, rng: &mut rng::Rng, calls: &mut u32| {
        *calls += 1;
        if *calls > 200 {
            return None;
        }
        change_tree(doc, rng);
        let written = [
            "<p>w",
            "</b><td>",
            "<script>2</script>",
            "<link rel=modulepreload>",
            "<!--",
        ];
        rng.chance(20).then(|| rng.pick(&written).to_string())
    };
    let (mut rng, mut calls) = (rng::Rng::new(seed), 0);
    let whole =
        lode_html::parse_document_with_script_and_preload_hook(&text, options, &mut |doc, _, _| {
            script(doc, &mut rng, &mut calls)
        });
    // The parser that stops at each script makes the same tree of the same changes.
    let (mut rng, mut calls) = (rng::Rng::new(seed), 0);
    let mut doc = lode_dom::Document::new();
    let mut parser = lode_html::Parser::new(&text, options);
    let mut wrote = false;
    let mut step = parser.run(&mut doc);
    while let lode_html::Step::Script(..) = step {
        step = lode_html::Step::More;
        if let Some(written) = script(&mut doc, &mut rng, &mut calls)
            && parser.begin_writing()
        {
            // At once, as far as the first script in it. Text that is cut in two there can be an
            // error twice.
            wrote = true;
            parser.push(&written);
            step = parser.run(&mut doc);
            parser.end_writing();
        }
        if step == lode_html::Step::More {
            step = parser.run(&mut doc);
        }
    }
    let errors = parser.take_errors();
    let tree = lode_html::serialize_html5lib;
    assert!(
        tree(&doc) == tree(&whole.document) && (wrote || errors.len() == whole.errors.len()),
        "a parse in steps differs, seed {seed:#x}: {text}"
    );
    fuzz_html_in_parts(&text, options, seed);
}

/// A document that comes in parts, as with `document.write()`, is the one of the whole text.
fn fuzz_html_in_parts(text: &str, options: lode_html::ParserOptions, seed: u64) {
    // A line break that is cut in two is two of them.
    let text = text.replace('\r', "\n");
    let mut rng = rng::Rng::new(seed);
    let mut doc = lode_dom::Document::new();
    let mut parser = lode_html::Parser::open(options);
    let (mut rest, mut parts) = (&*text, 0);
    while !rest.is_empty() {
        parts += 1;
        let longest = if parts > 100 { rest.len() } else { 12 };
        let at = rest.floor_char_boundary(1 + rng.below(longest as u32) as usize);
        let (part, after) = rest.split_at(at.max(rest.chars().next().map_or(1, char::len_utf8)));
        rest = after;
        parser.push(part);
        while parser.run(&mut doc) != lode_html::Step::More {}
    }
    parser.finish();
    while parser.run(&mut doc) != lode_html::Step::End {}
    let whole = lode_html::parse_document_with_options(&text, options).document;
    let tree = lode_html::serialize_html5lib;
    assert!(
        tree(&doc) == tree(&whole),
        "a parse in parts differs, seed {seed:#x}: {text}"
    );
}

/// Changes `doc` as a script may (see [`fuzz_html_script_hook`]).
fn change_tree(doc: &mut lode_dom::Document, rng: &mut rng::Rng) {
    use lode_dom::NodeId;
    let pick = |doc: &lode_dom::Document, rng: &mut rng::Rng| -> Option<NodeId> {
        let n = doc.len() as u32;
        (0..4).find_map(|_| doc.id_at(rng.below(n) as usize))
    };
    for _ in 0..rng.below(8) {
        match rng.below(11) {
            0 => {
                if let Some(n) = pick(doc, rng).filter(|n| *n != doc.root()) {
                    doc.detach(n);
                }
            }
            1 | 2 => {
                if let (Some(a), Some(b)) = (pick(doc, rng), pick(doc, rng)) {
                    let _ = doc.append_child(a, b);
                }
            }
            3 => {
                let e = doc.create_element(rng.pick(&["p", "b", "table", "td", "x-y"]), Vec::new());
                if let Some(p) = pick(doc, rng) {
                    let _ = doc.append_child(p, e);
                }
            }
            4 => {
                let t = doc.create_text("t");
                if let Some(p) = pick(doc, rng) {
                    let _ = doc.append_child(p, t);
                }
            }
            5 => {
                if let Some(n) = pick(doc, rng) {
                    doc.set_attribute(n, "class", "c");
                }
            }
            6 => {
                if let Some(n) = pick(doc, rng) {
                    doc.set_text(n, "changed");
                }
            }
            7 => {
                for n in [doc.head(), doc.body(), doc.document_element()]
                    .into_iter()
                    .flatten()
                {
                    if rng.chance(40) {
                        doc.detach(n);
                    }
                }
            }
            8 => {
                let all: Vec<NodeId> = doc.descendants(doc.root()).take(256).collect();
                for n in all {
                    if n != doc.root() && doc.element(n).is_some() && rng.chance(30) {
                        doc.detach(n);
                    }
                }
            }
            9 => {
                doc.collect();
            }
            _ => {
                if let Some(n) = pick(doc, rng) {
                    doc.remove_attribute(n, "id");
                }
            }
        }
    }
}

/// The XML path: the encoding of an XML document, the parse (raw, and inside an XHTML skeleton
/// so that the conversion and the later stages see more than error pages), the XHTML root test,
/// and the whole pipeline on an `application/xhtml+xml` response. The first byte selects how
/// the rest is wrapped.
pub fn fuzz_xhtml(data: &[u8]) {
    let (&mode, rest) = data.split_first().unwrap_or((&0, &[]));
    let (text, _) = lode_html::decode_xml(rest);
    let _ = lode_html::is_xhtml_document(&text);
    let wrapped = match mode % 3 {
        0 => text.to_string(),
        1 => format!("<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>{text}</body></html>"),
        _ => format!(
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"x.dtd\">\
             <html xmlns=\"http://www.w3.org/1999/xhtml\"><head><style><![CDATA[{text}]]></style>\
             </head><body>{text}</body></html>"
        ),
    };
    let parsed = lode_html::parse_xhtml(&wrapped);
    if let Ok(out) = &parsed {
        assert!(out.errors.is_empty());
    }
    let mock = std::sync::Arc::new(lode_net::MockFetcher::new());
    mock.respond(
        "http://fuzz.test/x",
        200,
        &[("Content-Type", "application/xhtml+xml")],
        wrapped.as_bytes(),
    );
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view_with(
        ViewConfig {
            width: 64,
            height: 64,
            scale_factor: 1.0,
        },
        lodestone::ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    view.load_url("http://fuzz.test/x");
    let _ = view.drain_events();
    let _ = view.render();
}

/// Encoding sniffing and decoding: arbitrary bytes, with the prescan and the three decoders
/// also run directly so each is exercised whatever the first bytes say.
pub fn fuzz_decode(data: &[u8]) {
    let (text, _) = lode_html::decode(data);
    // Output is at most 3 bytes per input byte (U+FFFD for a bad byte).
    assert!(text.len() <= data.len().saturating_mul(3));
    let _ =
        lode_html::encoding::prescan(&data[..data.len().min(lode_html::encoding::PRESCAN_LIMIT)]);
    let _ = lode_html::encoding::decode_utf8(data);
    let _ = lode_html::encoding::decode_utf16(data, false);
    let _ = lode_html::encoding::decode_utf16(data, true);
    let _ = lode_html::encoding::decode_windows_1252(data);
    // Every multi-byte decoder, and every encoding the label list knows, on the same bytes.
    // The first byte picks the single-byte decoder; the others run unconditionally.
    for f in [
        lode_html::encoding::decode_gb18030,
        lode_html::encoding::decode_big5,
        lode_html::encoding::decode_euc_jp,
        lode_html::encoding::decode_iso_2022_jp,
        lode_html::encoding::decode_shift_jis,
        lode_html::encoding::decode_euc_kr,
        lode_html::encoding::decode_replacement,
        lode_html::encoding::decode_x_user_defined,
    ] {
        assert!(f(data).len() <= data.len().saturating_mul(3));
    }
    let _ = lode_html::Encoding::from_label(&String::from_utf8_lossy(data));
}

/// `data:` URL decoding: the processor on a parsed URL, the MIME type parser and the
/// forgiving-base64 decoder directly. The decoded body never exceeds the limit.
pub fn fuzz_data_url(data: &[u8]) {
    use lode_net::data_url::parse_mime_type;
    use lode_net::data_url::{decode_data_url, decode_data_url_input, forgiving_base64_decode};
    let text = String::from_utf8_lossy(data);
    for limit in [0u64, 7, 4096] {
        if let Ok(url) = Url::parse(&format!("data:{text}"))
            && let Ok(d) = decode_data_url(&url, limit)
        {
            assert!(d.body.len() as u64 <= limit);
            // The serialization of a parsed MIME type parses back to itself.
            let again = parse_mime_type(&d.mime.to_string());
            assert_eq!(again.as_ref(), Some(&d.mime));
        }
        if let Ok(d) = decode_data_url_input(&text, limit) {
            assert!(d.body.len() as u64 <= limit);
        }
        if let Ok(b) = forgiving_base64_decode(data, limit) {
            assert!(b.len() as u64 <= limit);
        }
    }
    let _ = parse_mime_type(&text);
}

/// Image decoding (PNG, JPEG, GIF, WebP) under small limits, so that an input with a huge
/// declared size is rejected from its header and the run stays cheap: success gives a bitmap of
/// exactly the probed size within the limits, with premultiplied pixels (no channel above alpha).
pub fn fuzz_image_decode(data: &[u8]) {
    let limits = lode_image::ImageLimits {
        max_encoded_bytes: 1 << 20,
        max_side: 2048,
        max_pixels: 1 << 18,
        max_alloc: 64 << 20,
    };
    let probed = lode_image::probe(data, &limits);
    if let Ok(img) = lode_image::decode(data, &limits) {
        assert!(img.width() <= limits.max_side && img.height() <= limits.max_side);
        let screen = u64::from(img.width()) * u64::from(img.height());
        assert!(screen <= limits.max_pixels);
        // An animated GIF holds its frames within one pixel budget over all frames.
        assert!(img.frame_count() >= 1 && img.frame_count() <= lode_image::MAX_ANIMATION_FRAMES);
        assert_eq!(img.rgba().len() as u64, screen * 4);
        assert_eq!(img.byte_len(), screen * 4 * u64::from(img.frame_count()));
        assert!(img.byte_len() <= limits.max_pixels * 4);
        // Every frame is premultiplied; the clock and frame selection stay in range.
        assert_eq!(img.current_frame(), 0);
        assert!(!img.set_current_frame(0));
        if img.frame_count() > 1 {
            for i in 0..img.frame_count() {
                assert_eq!(img.set_current_frame(i), i != 0);
                assert_eq!(img.current_frame(), i);
                assert!(
                    img.rgba()
                        .chunks_exact(4)
                        .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
                );
                assert!(img.frame_delay(i).is_some());
            }
            img.set_current_frame(0);
        }
        assert_eq!(probed, Ok((img.width(), img.height())));
        assert!(
            img.rgba()
                .chunks_exact(4)
                .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3])
        );
    }
}

/// WOFF2 decoding: the container decoder directly (no panic, the rebuilt `sfnt` within the
/// size cap, a valid offset table and the whole-file checksum when it has a `head` table), and
/// the public parser, which also runs the font parser on whatever the decoder accepts.
pub fn fuzz_woff2(data: &[u8]) {
    if let Ok(sfnt) = lode_text::decode_woff2(data) {
        if sfnt.starts_with(b"ttcf") {
            assert!(sfnt.len() <= lode_text::MAX_WEB_COLLECTION_BYTES);
            assert!(sfnt.len() % 4 == 0 && sfnt.len() >= 20);
            let count = u32::from_be_bytes([sfnt[8], sfnt[9], sfnt[10], sfnt[11]]) as usize;
            assert!((1..=lode_text::MAX_COLLECTION_FACES).contains(&count));
        } else {
            assert!(
                sfnt.len() <= lode_text::MAX_WEB_FONT_BYTES + 12 + 20 * lode_text::MAX_WOFF_TABLES
            );
            assert!(sfnt.len() % 4 == 0 && sfnt.len() >= 12);
            let sum = sfnt.chunks(4).fold(0u32, |s, c| {
                s.wrapping_add(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
            });
            let has_head = sfnt[12..].chunks(16).any(|e| e.starts_with(b"head"));
            assert!(!has_head || sum == 0xB1B0_AFBA);
        }
    }
    let _ = lode_text::WebFont::parse(data.to_vec());
}

pub fn fuzz_css(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = lode_css::parse_stylesheet(&text, Origin::Author);
    if let Some(queries) = lode_css::MediaCondition::cssom_queries(&text) {
        assert!(queries.len() <= 64);
        assert!(queries.join(", ").len() <= lode_css::MAX_RULE_LIST_BYTES);
    }
    if let Some((parts, _)) = lode_css::split_nested_body(&text) {
        assert!(parts.len() <= lode_css::MAX_RULES_PER_LIST || parts.len() < 65536);
        for part in parts {
            if let lode_css::NestedPart::Declarations(d) = part {
                assert!(d.len() <= lode_css::MAX_RULE_LIST_BYTES);
            }
        }
    }
    let _ = lode_css::valid_nested_selector(&text);
    let _ = lode_css::nested_selector_text(&text);
    if let Some((rules, _)) = lode_css::split_rule_text(&text) {
        let mut namespaces = lode_css::RuleNamespaces::default();
        for rule in rules {
            if rule.kind == "import"
                && let Some(import) = lode_css::ImportText::parse(&rule.prelude)
            {
                assert!(import.css_text.len() <= lode_css::MAX_RULE_LIST_BYTES);
            }
            if let Some(parts) = rule.container_conditions() {
                assert!(!parts.is_empty() && parts.len() <= 64);
                assert!(
                    parts.iter().map(|(a, b)| a.len() + b.len()).sum::<usize>()
                        <= lode_css::MAX_RULE_LIST_BYTES
                );
            }
            if rule.kind == "namespace" && rule.body.is_none() {
                let _ = namespaces.declare(&rule.prelude);
            }
            if rule.kind.is_empty() && namespaces.valid_selector(&rule.prelude) {
                let _ = namespaces.selector_text(&rule.prelude);
            }
            if let Some(head) = lode_css::cssom_prelude(&rule.prelude) {
                assert!(head.len() <= lode_css::MAX_RULE_LIST_BYTES);
            }
            if let Some(body) = rule.body {
                use lode_css::CssomBlock;
                if rule.kind == "page" {
                    let _ = lode_css::page_prelude(&rule.prelude, false);
                    if let Some(mut style) = lode_css::PageStyle::parse(&body) {
                        let _ = style.set("margin", &body, "");
                        let _ = style.css_text();
                        style.remove("padding");
                    }
                }
                if rule.kind == "font-feature-values"
                    && let Some(values) =
                        lode_css::FontFeatureValues::from_rule_text(&rule.prelude, &body)
                {
                    assert!(values.name_count() <= lode_css::MAX_FEATURE_NAMES);
                    assert!(lode_css::FontFeatureValues::family_text(&values.families).is_some());
                }
                if rule.kind == "counter-style" {
                    let _ = lode_css::CounterRuleText::parse(&rule.prelude, &body, None);
                }
                let kind = match rule.kind.as_str() {
                    "font-face" => CssomBlock::FontFace,
                    "property" => CssomBlock::Property,
                    "page" => CssomBlock::Page,
                    _ => CssomBlock::Style,
                };
                if let Some(css) = kind.serialize(&body, None, data.len() % 2 == 1) {
                    assert!(css.len() <= lode_css::MAX_RULE_LIST_BYTES);
                    assert!(css.is_empty() || css.ends_with(';'));
                }
            }
        }
    }
}

pub fn fuzz_style_attr(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = lode_css::parse_declaration_list(&text);
}

/// Whole pipeline: load, resize, scroll, render, with cheap invariant checks.
/// The first bytes pick the resize and scroll; the rest is the document.
pub fn fuzz_pipeline(data: &[u8]) {
    let (ctl, rest) = data.split_at(data.len().min(6));
    let byte = |i: usize| ctl.get(i).copied().unwrap_or(0);
    let html = String::from_utf8_lossy(rest);

    let (w, h) = (64u32, 64u32);
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(&html, Url::parse("https://fuzz.test/").expect("static url"));
    let _ = view.drain_events();

    let (mut w, mut h) = (w, h);
    if byte(0) & 1 == 1 {
        w = 16 + u32::from(byte(1)) % 112;
        h = 16 + u32::from(byte(2)) % 112;
        view.resize(ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        });
    }
    // Delta spans well past both ends of any document.
    let delta = (f32::from(byte(3)) - 96.0) * (1.0 + f32::from(byte(4)) * 8.0);
    view.send_input(InputEvent::Wheel { delta_y: delta });
    // A wheel over the page scrolls scroll containers, with chaining.
    view.send_input(InputEvent::WheelAt {
        x: f32::from(byte(5)) % w as f32,
        y: f32::from(byte(6)) % h as f32,
        delta_x: -delta,
        delta_y: delta / 3.0,
    });

    // Edit the document through the embedder interface and run the rendering update with its
    // collection: a detached subtree and a new element reusing a freed slot.
    if byte(0) & 2 == 2 {
        view.mutate(|e| {
            let divs = e.elements_by_tag("div");
            if !divs.is_empty() {
                e.detach(divs[usize::from(byte(1)) % divs.len()]);
            }
            let fresh = e.create_element("div");
            e.set_attribute(fresh, "style", "height:5px;background:#00f");
            if let Some(&body) = e.elements_by_tag("body").first() {
                e.append_child(body, fresh);
            }
        });
        view.pump(std::time::Instant::now());
    }

    let frame = view.render();
    assert_eq!(
        (frame.width, frame.height),
        (w, h),
        "frame size != viewport"
    );
    assert_eq!(frame.rgba.len(), (w * h * 4) as usize, "frame buffer size");
    assert!(
        frame.rgba.chunks_exact(4).all(|p| p[3] == 255),
        "frame not fully opaque"
    );
    let doc_h = view.document_height();
    assert!(doc_h.is_finite() && doc_h >= 0.0, "document_height {doc_h}");
    let sy = view.scroll_y();
    assert!(sy.is_finite() && sy >= 0.0, "scroll_y {sy}");
    assert!(
        sy <= (doc_h - h as f32).max(0.0) + 1.0,
        "scroll_y {sy} beyond document_height {doc_h} (viewport {h})"
    );
}

/// Incremental restyle against a full one: the first third of the input is a stylesheet, the rest
/// a document; a seeded sequence of attribute, class, text, insert and remove mutations follows,
/// and after each batch `lode_css::restyle_animated` must leave the styles
/// `compute_styles_animated` computes with the same animated values (or decline with `None`).
/// Some runs add a sheet of `transition` declarations with durations of a few frames (on
/// elements and on `::before`, `::after` and `::marker` boxes, which classes change or take
/// away) and some `style` values declare their own: after each batch the transitions are decided as a view
/// does (`Transitions::after_style`, then a restyle of the elements whose animated values
/// changed), time advances by a seeded few milliseconds (`Transitions::tick`, then a restyle
/// again), and every step is compared with a full cascade. Bounded: 10 batches of at most 4
/// mutations on at most 128 nodes.
pub fn fuzz_restyle(data: &[u8]) {
    let _ = restyle_run(data);
}

/// [`fuzz_restyle`]; returns the number of frames checked while transitions ran, so that a test
/// can check that the target exercises the transitions at all.
pub fn restyle_run(data: &[u8]) -> u64 {
    let split = data.len() / 3;
    let css = String::from_utf8_lossy(&data[..split]);
    let html = String::from_utf8_lossy(&data[split..]);
    let mut doc = lode_html::parse_document(&html).document;
    if doc.len() > 128 {
        return 0;
    }
    doc.enable_mutation_log();
    let mut animated_frames = 0;
    let seed = data.iter().fold(0x5eedu64, |h, &b| {
        h.wrapping_mul(31).wrapping_add(u64::from(b))
    });
    let mut rng = rng::Rng::new(seed);
    let sheet = lode_css::parse_stylesheet(&css, Origin::Author);
    let transition_css = match rng.below(4) {
        0 => RESTYLE_TRANSITION_CSS,
        1 => generate::TRANSITION_ALL_CSS,
        _ => "",
    };
    let transition_sheet = lode_css::parse_stylesheet(transition_css, Origin::Author);
    // The sheets of the shadow trees the document starts with.
    let tree_sheets: Vec<_> = doc
        .descendants(doc.root())
        .filter(|&n| doc.is_element(n, "style"))
        .filter_map(|n| {
            let root = doc.containing_shadow_root(n)?;
            let mut sheet = lode_css::parse_stylesheet(&doc.text_content(n), Origin::Author);
            sheet.add_to_tree(root, 0);
            Some(sheet)
        })
        .collect();
    let dependent: String = (0..rng.below(5))
        .map(|_| *rng.pick(&generate::RESTYLE_DEPENDENT_RULES))
        .collect();
    let dependent = lode_css::parse_stylesheet(&dependent, Origin::Author);
    let mut sheets = vec![
        lode_css::user_agent_stylesheet(),
        &sheet,
        &transition_sheet,
        &dependent,
    ];
    sheets.extend(&tree_sheets);
    let vp = lode_css::Viewport {
        width: 200.0,
        height: 100.0,
        device_pixel_ratio: 1.0,
    };
    // Some elements have a size, should they be query containers.
    let mut sizes = lode_css::ContainerSizes::new();
    for (i, n) in doc.descendants(doc.root()).enumerate() {
        if i % 3 != 0 {
            sizes.insert(n, (i * 7 % 60) as f32, (i * 5 % 40) as f32);
        }
    }
    let fonts = lode_css::NoFontMetrics;
    let mut transitions = lode_css::Transitions::new();
    let full = |doc: &lode_dom::Document, transitions: &lode_css::Transitions| {
        lode_css::compute_styles_animated(doc, &sheets, vp, &sizes, &fonts, transitions.overrides())
    };
    let mut styled = full(&doc, &transitions);
    let t0 = std::time::Instant::now();
    let mut t = std::time::Duration::ZERO;
    // The first style change: elements with a starting style transition from it.
    let first = transitions.after_style(&doc, &mut styled, Some(t0));
    // Restyles `roots` with the current animated values and compares with a full cascade; a
    // restyle that declines is replaced by the full one (whose before-change styles are the
    // replaced ones, as in a view).
    let restyle = |doc: &lode_dom::Document,
                   styled: &mut lode_css::StyledDocument,
                   transitions: &lode_css::Transitions,
                   roots: Option<Vec<lode_css::DirtyRoot>>,
                   step: &str| {
        let outcome = roots.and_then(|roots| {
            lode_css::restyle_animated(
                doc,
                &sheets,
                vp,
                styled,
                &roots,
                &fonts,
                transitions.overrides(),
            )
        });
        let mut reference = full(doc, transitions);
        if outcome.is_some() {
            assert!(
                styled.same_styles(&reference, doc),
                "incremental restyle differs from a full one {step}"
            );
        } else {
            reference.keep_before_change(styled);
            *styled = reference;
        }
    };
    let roots = first
        .iter()
        .map(|&n| lode_css::DirtyRoot::new(n).with(lode_css::DirtyKind::Animated))
        .collect();
    restyle(
        &doc,
        &mut styled,
        &transitions,
        Some(roots),
        "after the first style change",
    );
    const CLASSES: [&str; 4] = ["a", "b", "c", "a b"];
    const STYLES: [&str; 9] = [
        "color:red",
        "opacity:.3",
        "transform:rotate(1deg);background-color:red",
        "width:30px",
        "display:none",
        "font-size:2em",
        "color:blue;width:10%;transition:all 25ms -5ms",
        "opacity:.5;margin-left:3px;transition:opacity 30ms steps(2),margin-left 20ms 10ms",
        "letter-spacing:2px;visibility:hidden;transition:letter-spacing 40ms,visibility 20ms",
    ];
    for _ in 0..10 {
        for _ in 0..=rng.below(4) {
            let els: Vec<_> = doc
                .descendants(doc.root())
                .filter(|&n| doc.element(n).is_some())
                .collect();
            if els.is_empty() {
                return animated_frames;
            }
            let n = *rng.pick(&els);
            match rng.below(if doc.has_shadow_roots() { 17 } else { 12 }) {
                12 => {
                    doc.set_attribute(n, "slot", *rng.pick(&["a", ""]));
                }
                13 => {
                    let (name, value) = *rng.pick(&[
                        ("name", "a"),
                        ("name", ""),
                        ("part", "p"),
                        ("part", "q"),
                        ("exportparts", "p"),
                        ("exportparts", "p: q"),
                    ]);
                    doc.set_attribute(n, name, value);
                }
                14 => {
                    let slot = doc.create_element("slot", Vec::new());
                    let _ = doc.append_child(n, slot);
                }
                15 => {
                    // A move, between trees at times; refused into its own subtree.
                    let to = *rng.pick(&els);
                    if !doc.is_inclusive_ancestor(n, to) {
                        let _ = doc.append_child(to, n);
                    }
                }
                16 => {
                    if let Some(root) = doc.attach_shadow(n, lode_dom::ShadowInit::default()) {
                        let e = doc.create_element(rng.pick(&["p", "slot"]), Vec::new());
                        let _ = doc.append_child(root, e);
                    }
                }
                7 => {
                    let tag = rng.pick(&["form", "fieldset", "select", "option", "textarea", "p"]);
                    let e = doc.create_element(tag, Vec::new());
                    let _ = doc.append_child(n, e);
                }
                8 => {
                    let attrs = [
                        ("type", "radio"),
                        ("type", "checkbox"),
                        ("type", "submit"),
                        ("placeholder", "p"),
                        ("placeholder", "p"),
                    ];
                    let (name, value) = *rng.pick(&attrs);
                    let e =
                        doc.create_element("input", vec![lode_dom::Attribute::new(name, value)]);
                    let before = doc.first_dom_child(n).filter(|_| rng.chance(50));
                    let _ = doc.insert_before(n, e, before);
                }
                9 => {
                    let controls: Vec<_> = els
                        .iter()
                        .filter(|&&n| {
                            matches!(
                                doc.element(n).map(|e| e.name.as_str()),
                                Some("input" | "select" | "option" | "textarea" | "fieldset")
                            )
                        })
                        .collect();
                    if !controls.is_empty() {
                        let n = **rng.pick(&controls);
                        match rng.below(5) {
                            0 => drop(doc.set_control_checked(n, rng.chance(60))),
                            1 => doc.mark_interaction(n, rng.chance(70)),
                            2 => drop(doc.set_control_value(n, rng.pick(&["", "x"]))),
                            _ => {
                                let name = *rng.pick(&[
                                    "name",
                                    "required",
                                    "disabled",
                                    "checked",
                                    "placeholder",
                                    "type",
                                ]);
                                if rng.chance(70) {
                                    doc.set_attribute(n, name, "g");
                                } else {
                                    doc.remove_attribute(n, name);
                                }
                            }
                        }
                    }
                }
                10 => {
                    let target = (!rng.chance(25)).then_some(n);
                    match rng.below(8) {
                        0 => doc.set_active(target),
                        1 | 2 => doc.set_focus(target, rng.chance(50)),
                        3 => doc.set_target(target),
                        _ => doc.set_hover(target),
                    };
                }
                11 => {
                    if let Some(t) = doc.children(n).find(|&c| doc.element(c).is_none()) {
                        doc.set_text(t, *rng.pick(&["", "y"]));
                    }
                }
                0 => {
                    doc.set_attribute(n, "class", *rng.pick(&CLASSES));
                }
                1 => {
                    doc.set_attribute(n, "id", *rng.pick(&["a", "b", ""]));
                }
                2 => {
                    doc.set_attribute(n, "style", *rng.pick(&STYLES));
                }
                3 => {
                    doc.remove_attribute(n, "class");
                }
                4 => {
                    let t = doc.create_text("x");
                    let _ = doc.append_child(n, t);
                }
                5 => {
                    let e = doc.create_element("div", Vec::new());
                    let _ = doc.append_child(n, e);
                }
                _ => doc.detach(n),
            }
        }
        let batch = doc.take_mutations();
        transitions.note_mutations(&batch);
        let roots = lode_css::roots_from_mutations(&doc, &batch);
        restyle(&doc, &mut styled, &transitions, roots, "after the edits");
        // The style change event: transitions start, reverse or are cancelled, and their
        // elements show their animated values.
        let changed = transitions.after_style(&doc, &mut styled, Some(t0 + t));
        let roots = changed
            .iter()
            .map(|&n| lode_css::DirtyRoot::new(n).with(lode_css::DirtyKind::Animated))
            .collect();
        restyle(
            &doc,
            &mut styled,
            &transitions,
            Some(roots),
            "after the style change",
        );
        // Frames.
        for _ in 0..rng.below(3) {
            if transitions.running() > 0 {
                animated_frames += 1;
            }
            t += std::time::Duration::from_millis(u64::from(4 + rng.below(24)));
            let changed = transitions.tick(t0 + t);
            let roots = changed
                .iter()
                .map(|&n| lode_css::DirtyRoot::new(n).with(lode_css::DirtyKind::Animated))
                .collect();
            restyle(
                &doc,
                &mut styled,
                &transitions,
                Some(roots),
                "after a frame",
            );
            let changed = transitions.after_style(&doc, &mut styled, Some(t0 + t));
            let roots = changed
                .iter()
                .map(|&n| lode_css::DirtyRoot::new(n).with(lode_css::DirtyKind::Animated))
                .collect();
            restyle(
                &doc,
                &mut styled,
                &transitions,
                Some(roots),
                "after a frame's style change",
            );
        }
        // Free the detached nodes: later insertions reuse their slots, and the styles must not
        // follow them there.
        if doc.collect() > 0 {
            styled.forget_dead(&doc);
            transitions.forget_dead(&doc);
        }
    }
    animated_frames
}

/// The transitions of some [`fuzz_restyle`] runs: durations of a few frames, some delays
/// negative, on the properties the run's `style` values and classes change, and
/// `@starting-style` rules (top level and nested) that new and shown elements transition from,
/// and a generated box hiding with a `display` transition (`allow-discrete`).
const RESTYLE_TRANSITION_CSS: &str = "
div, p, span, .a { transition: color 30ms linear, width 25ms 5ms, opacity 40ms -10ms, \
letter-spacing 20ms steps(3), visibility 30ms, margin-left 15ms ease-in }
.a { color: green; width: 50px } .b { opacity: .2; letter-spacing: 1px } #a { margin-left: 5% }
div::before, p::after, li::marker { content: 'x'; transition: color 30ms linear, \
letter-spacing 20ms steps(3), opacity 25ms 5ms, width 20ms }
.a::before, .a::after, .a::marker { color: blue; letter-spacing: 2px; opacity: .5 }
li.c::marker { display: none; transition: display 30ms allow-discrete, color 25ms }
.b::before, .b::marker { content: none } .c::after { display: none } #a::before { width: 9px }
.c.a::after { opacity: 0; transition: display 30ms allow-discrete, opacity 25ms }
@starting-style { div, p { color: red; opacity: .1 } div::before, li::marker { letter-spacing: \
4px } }
.a { @starting-style { width: 5px; margin-left: 1px } }
";

/// Incremental layout against a layout from scratch: a document of [`generate::relayout_doc`]
/// (seeded by a hash of the input) is loaded, then a seeded sequence of attribute, class,
/// `style` and `lang` changes, text edits, insertions, moves, removals and viewport resizes is
/// applied through the embedder interface ([`lodestone::View::mutate`], `pump`, `resize`).
/// After each step the kept styles, layout and display list must equal those of a full cascade
/// and a layout from scratch of the same document, with the same animated values of the
/// running CSS transitions ([`lodestone::View::debug_check_incremental_layout`]); a mismatch
/// panics with the seed, the document and the edits so far. Some documents and `style` values
/// declare transitions of a few frames: time advances by a seeded few milliseconds per pump,
/// and up to two frames without edits are pumped and checked after each step. At times the styles
/// are read, and checked, before the layout is made. Bounded: 8 steps
/// of at most 3 edits on about 60 elements.
pub fn fuzz_relayout(data: &[u8]) {
    let _ = relayout_run(data);
}

/// The texts, `style` attributes and widths the edits of [`fuzz_relayout`] choose from.
const RELAYOUT_STYLES: [&str; 40] = [
    "",
    "width:31px;transition:all 35ms",
    "width:52px;margin-top:2px;transition:width 25ms -5ms ease-out,margin-top 20ms",
    "opacity:.2;transition:opacity 40ms linear",
    "margin-top:6px;letter-spacing:1px;transition:margin-top 30ms,letter-spacing 20ms 10ms",
    "text-transform:uppercase",
    "text-transform:capitalize",
    "white-space:pre",
    "white-space:nowrap",
    "float:left;width:20px",
    "display:contents",
    "display:inline",
    "opacity:.4",
    "width:50%",
    "margin-top:3.5px",
    "font-size:13px",
    "letter-spacing:2px",
    "word-spacing:-1px;text-align:right",
    "display:flex",
    "display:grid;grid-template-columns:1fr 1fr",
    "display:table-cell",
    "display:inline-block",
    "display:none",
    "position:absolute;right:0",
    "column-count:2",
    "list-style:decimal inside",
    "counter-reset:n 5",
    "white-space:pre-wrap;text-indent:-3px",
    "overflow:hidden;height:9px",
    "line-height:0",
    "width:23px;height:7px;vertical-align:middle",
    "display:inline-block;padding:2px;border:1px solid",
    "background:linear-gradient(red,blue);transition:background-position 30ms,box-shadow 30ms",
    "background:linear-gradient(90deg,red,lime) 3px 5px/20px 20px;box-shadow:0 0 3px red",
    "box-shadow:1px 1px red;border-radius:4px;filter:blur(1px);transition:all 30ms",
    "filter:blur(3px);border-radius:0 9px;outline:2px dotted blue",
    "translate:3px;transition:translate 30ms,border-color 20ms;border:1px solid red",
    "translate:9px 4px;rotate:4deg;border:1px solid lime;clip-path:inset(1px)",
    "mask-image:linear-gradient(red,transparent);mask-position:4px;border-color:red",
    "backdrop-filter:blur(1px);transform-origin:0 0;scale:2;outline:1px solid",
];
const RELAYOUT_TAGS: [&str; 17] = [
    "p", "div", "span", "section", "article", "b", "em", "li", "ul", "body", "ol", "table", "td",
    "tr", "html", "br", "img",
];

/// [`fuzz_relayout`]; returns the number of text blocks and of containers the cache reused and
/// the number of frames checked while transitions ran and of styles read before their layout was
/// made, so that a test can check that the target exercises all of them.
pub fn relayout_run(data: &[u8]) -> [u64; 4] {
    use lodestone::NodeHandle;
    let seed = data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let mut rng = rng::Rng::new(seed);
    // Upper-casing drops the Greek tonos depending on the `lang` of an ancestor, which is not
    // part of the computed style (the block cache keys on it separately), so runs mix `lang=el`
    // with accented Greek text.
    let langs: &[&str] = &["en", "el", "el-GR", "tr", "de", "ja", "", "x-el"];
    let greek_text = true;
    let html = generate::relayout_doc(&mut rng, langs, greek_text);
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 300,
            height: 150,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(&html, Url::parse("https://fuzz.test/").expect("static url"));
    let _ = view.drain_events();
    let mut log: Vec<String> = Vec::new();
    let fail = |log: &[String], step: &str, e: &str| -> ! {
        panic!(
            "relayout mismatch {step}: {e}\nseed {seed:#x}\ndocument: {}\nedits:\n  {}",
            html.replace(generate::RELAYOUT_CSS, "<RELAYOUT_CSS>"),
            log.join("\n  ")
        );
    };
    let check = |view: &lodestone::View, log: &[String], step: &str| {
        if let Err(e) = view.debug_check_incremental_layout() {
            fail(log, step, &e);
        }
    };
    // Of its own, so that the edits of a seed do not depend on it.
    let mut reads = rng::Rng::new(seed ^ 0x5eed);
    let mut style_reads = 0;
    // The oracle must hold for the document as loaded, or the edits below prove nothing.
    check(&view, &log, "after the load");
    // Transitions are timed by the `now` of each pump alone: a fixed origin and seeded steps.
    let t0 = std::time::Instant::now();
    let mut t = std::time::Duration::ZERO;
    let mut animated_frames = 0;
    for step in 0..8 {
        if rng.chance(12) {
            let (w, h) = (100 + rng.below(320), 80 + rng.below(160));
            log.push(format!("{step}: resize {w}x{h}"));
            view.resize(ViewConfig {
                width: w,
                height: h,
                scale_factor: 1.0,
            });
            check(&view, &log, &format!("after step {step}"));
            continue;
        }
        if rng.chance(15) {
            // The user scrolls the scroll containers under a point (`auto` and `scroll` ones,
            // then the page), or script scrolls a `div` or `section` (when it is a scroll
            // container): later passes reuse them with their offsets, which the check applies
            // to the layout from scratch.
            let (dx, dy) = (rng.below(40) as f32 - 15.0, rng.below(90) as f32 - 30.0);
            let boxes = view
                .mutate(|d| {
                    let mut v = d.elements_by_tag("div");
                    v.extend(d.elements_by_tag("section"));
                    v
                })
                .unwrap_or_default();
            if rng.chance(50) || boxes.is_empty() {
                let (x, y) = (rng.below(300) as f32, rng.below(150) as f32);
                log.push(format!("{step}: wheel at ({x}, {y}) by ({dx}, {dy})"));
                view.send_input(InputEvent::WheelAt {
                    x,
                    y,
                    delta_x: dx,
                    delta_y: dy,
                });
            } else {
                let i = rng.below(boxes.len() as u32) as usize;
                let to = view.set_scroll_offset_of(boxes[i], dx.abs(), dy.abs());
                log.push(format!("{step}: scroll box {i} to ({dx}, {dy}): {to:?}"));
            }
            view.pump(t0 + t);
            check(&view, &log, &format!("after step {step}"));
            continue;
        }
        let edits = 1 + rng.below(3);
        let mut ops: Vec<String> = Vec::new();
        view.mutate(|d| {
            for _ in 0..edits {
                let els: Vec<(&str, usize, NodeHandle)> = RELAYOUT_TAGS
                    .iter()
                    .flat_map(|&t| {
                        d.elements_by_tag(t)
                            .into_iter()
                            .enumerate()
                            .map(move |(i, h)| (t, i, h))
                    })
                    .collect();
                if els.is_empty() {
                    return;
                }
                let (tag, i, el) = *rng.pick(&els);
                let name = format!("{tag}[{i}]");
                match rng.below(15) {
                    0 | 1 => {
                        let class = generate::relayout_class(&mut rng);
                        d.set_attribute(el, "class", &class);
                        ops.push(format!("{name}.class = {class:?}"));
                    }
                    2 => {
                        d.remove_attribute(el, "class");
                        ops.push(format!("{name}: remove class"));
                    }
                    3 => {
                        let style = *rng.pick(&RELAYOUT_STYLES);
                        d.set_attribute(el, "style", style);
                        ops.push(format!("{name}.style = {style:?}"));
                    }
                    4 => {
                        let lang = *rng.pick(langs);
                        d.set_attribute(el, "lang", lang);
                        ops.push(format!("{name}.lang = {lang:?}"));
                    }
                    5 => {
                        d.remove_attribute(el, "lang");
                        ops.push(format!("{name}: remove lang"));
                    }
                    6 | 7 => {
                        // At times none: `:empty` starts to match, and `dir=auto` looks further.
                        let text = match reads.chance(15) {
                            true => String::new(),
                            false => generate::relayout_text(&mut rng, greek_text),
                        };
                        let kids = d.children(el);
                        if let Some(k) = kids.iter().position(|&k| d.set_text(k, &text)) {
                            ops.push(format!("{name}.child[{k}].text = {text:?}"));
                        }
                    }
                    8 => {
                        // A new paragraph or inline, at any position.
                        let new_tag = *rng.pick(&["p", "p", "span", "div", "li", "td"]);
                        let fresh = d.create_element(new_tag);
                        let class = generate::relayout_class(&mut rng);
                        if !class.is_empty() {
                            d.set_attribute(fresh, "class", &class);
                        }
                        let text = generate::relayout_text(&mut rng, greek_text);
                        let t = d.create_text(&text);
                        d.append_child(fresh, t);
                        let kids = d.children(el);
                        let at = rng.below(kids.len() as u32 + 1) as usize;
                        if d.insert_before(el, fresh, kids.get(at).copied()) {
                            ops.push(format!(
                                "{name}: insert <{new_tag} class={class:?}>{text:?} at {at}"
                            ));
                        }
                    }
                    9 => {
                        if tag != "body" && tag != "html" {
                            d.detach(el);
                            ops.push(format!("{name}: remove"));
                        }
                    }
                    10 => {
                        // Move to another container (refused into its own subtree).
                        let (ptag, pi, parent) = *rng.pick(&els);
                        let kids = d.children(parent);
                        let at = rng.below(kids.len() as u32 + 1) as usize;
                        if d.insert_before(parent, el, kids.get(at).copied()) {
                            ops.push(format!("{name}: move into {ptag}[{pi}] at {at}"));
                        }
                    }
                    11 => {
                        // Lists and block formatting contexts: an item inserted into or removed
                        // from a list (the later items are renumbered), or a container that
                        // starts or stops being a block formatting context, or a float that
                        // moves in or out of one.
                        let pick = |tags: &[&str], rng: &mut rng::Rng| {
                            let all: Vec<NodeHandle> = els
                                .iter()
                                .filter(|(t, ..)| tags.contains(t))
                                .map(|&(.., h)| h)
                                .collect();
                            (!all.is_empty()).then(|| *rng.pick(&all))
                        };
                        match rng.below(3) {
                            0 => {
                                if let Some(list) = pick(&["ol", "ul", "div", "section"], &mut rng) {
                                    let li = d.create_element("li");
                                    let class = *rng.pick(&["", "lin", "lsd", "lsn", "mk"]);
                                    if !class.is_empty() {
                                        d.set_attribute(li, "class", class);
                                    }
                                    let text = generate::relayout_text(&mut rng, greek_text);
                                    let t = d.create_text(&text);
                                    d.append_child(li, t);
                                    let kids = d.children(list);
                                    let at = rng.below(kids.len() as u32 + 1) as usize;
                                    if d.insert_before(list, li, kids.get(at).copied()) {
                                        ops.push(format!(
                                            "{name}: insert <li class={class:?}>{text:?} into a list at {at}"
                                        ));
                                    }
                                }
                            }
                            1 => {
                                if let Some(li) = pick(&["li"], &mut rng) {
                                    d.detach(li);
                                    ops.push(format!("{name}: remove a list item"));
                                }
                            }
                            _ => {
                                if let Some(c) = pick(&["div", "section"], &mut rng) {
                                    let class =
                                        *rng.pick(&["bfc", "ovc", "", "pad", "fl2", "bfc pad", "oce", "ocl", "oca", "ocs", "ocx", "lr"]);
                                    d.set_attribute(c, "class", class);
                                    ops.push(format!("{name}: a div or section gets class {class:?}"));
                                }
                            }
                        }
                    }
                    12 => {
                        // Attributes that sibling, child and attribute selectors match on
                        // (`#a + *`, `[data-k] p`), and `dir`, which `dir=auto` resolves from
                        // the text.
                        let attr = *rng.pick(&["id", "data-k", "dir", "title", "slot", "part"]);
                        let values: &[&str] = match attr {
                            "dir" => &["auto", "rtl", "ltr"],
                            // Read by `attr()` in generated content.
                            "title" => &["t", "tt", "a b", ""],
                            _ => &["a", "b"],
                        };
                        if rng.chance(25) {
                            d.remove_attribute(el, attr);
                            ops.push(format!("{name}: remove {attr}"));
                        } else {
                            let v = *rng.pick(values);
                            d.set_attribute(el, attr, v);
                            ops.push(format!("{name}.{attr} = {v:?}"));
                        }
                    }
                    13 => {
                        // Attributes that layout reads directly or that map to styles (table
                        // spans, list numbering, `hidden`, alignment and width hints).
                        let (attr, value) = *rng.pick(&[
                            ("colspan", "2"),
                            ("rowspan", "2"),
                            ("start", "5"),
                            ("value", "3"),
                            ("reversed", ""),
                            ("hidden", ""),
                            ("align", "center"),
                            ("width", "40"),
                            // The size of an image (and of an atomic inline on a line).
                            ("width", "17"),
                            ("height", "11"),
                        ]);
                        if rng.chance(30) {
                            d.remove_attribute(el, attr);
                            ops.push(format!("{name}: remove {attr}"));
                        } else {
                            d.set_attribute(el, attr, value);
                            ops.push(format!("{name}.{attr} = {value:?}"));
                        }
                    }
                    _ => {
                        if rng.chance(50) {
                            // Values of different lengths: `attr(title)` generated content
                            // shows them.
                            let title = *rng.pick(&["t", "tt", "a longer title"]);
                            d.set_attribute(el, "title", title);
                            ops.push(format!("{name}.title = {title:?}"));
                        } else {
                            d.remove_attribute(el, "title");
                            ops.push(format!("{name}: remove title"));
                        }
                    }
                }
            }
        });
        log.extend(ops.into_iter().map(|o| format!("{step}: {o}")));
        // A script reads a style: the layout is left for later. Then at times more edits come
        // before it is made.
        if reads.chance(30) {
            let of_body = reads.chance(50);
            let mut read = |view: &mut lodestone::View, log: &mut Vec<String>| {
                let whose = if of_body { " of the body" } else { "" };
                log.push(format!("{step}: read the styles{whose}"));
                match view.debug_read_styles(of_body) {
                    Ok(waits) => style_reads += u64::from(waits),
                    Err(e) => fail(log, &format!("reading a style in step {step}"), &e),
                }
            };
            read(&mut view, &mut log);
            // A text alone changes, which asks for a layout and at times for styles too.
            if reads.chance(50) {
                let text = *reads.pick(&["", "", "abc", "\u{5e9}\u{5dc}"]);
                let tag = *reads.pick(&["p", "div", "span", "b", "li", "td"]);
                let set = view.mutate(|d| {
                    let all = d.elements_by_tag(tag);
                    let el = *all.get(reads.below(all.len().max(1) as u32) as usize)?;
                    let i = d.children(el).iter().position(|&k| d.set_text(k, text))?;
                    Some(format!("a {tag}.child[{i}].text = {text:?}"))
                });
                log.extend(set.flatten().map(|op| format!("{step}: {op}")));
                read(&mut view, &mut log);
            }
            if reads.chance(40) {
                continue;
            }
        }
        t += std::time::Duration::from_millis(u64::from(rng.below(20)));
        log.push(format!("{step}: pump at {} ms", t.as_millis()));
        // A document without script wants a next frame only while transitions run.
        let mut running = view.pump(t0 + t).next_wakeup.is_some();
        check(&view, &log, &format!("after step {step}"));
        for frame in 0..rng.below(3) {
            if running {
                animated_frames += 1;
            }
            t += std::time::Duration::from_millis(u64::from(4 + rng.below(24)));
            log.push(format!("{step}: frame {frame} at {} ms", t.as_millis()));
            running = view.pump(t0 + t).next_wakeup.is_some();
            check(&view, &log, &format!("after frame {frame} of step {step}"));
        }
    }
    // Edits after the last frame are still to be shown.
    view.pump(t0 + t);
    check(&view, &log, "at the end");
    let counters = view.debug_counters();
    [
        counters.reused_text_blocks,
        counters.reused_containers,
        animated_frames,
        style_reads,
    ]
}

/// Incremental restyle and layout of frame documents against full ones: a page of
/// [`generate::frames_page`] (seeded by a hash of the input) with one to three `srcdoc`
/// iframes, some nested one level deeper, some sandboxed, with their own sheets (transitions of
/// a few frames, media queries on the frame viewport, `:hover`). About half the runs have
/// scripting on: frame scripts then edit their own documents at once, from timers, intervals,
/// animation frames and `message` listeners the page script posts to, as real frame scripts
/// do. Between pumps the page edits the iframes through the embedder interface (size, `display`,
/// `sandbox`, a new `srcdoc`, moves, removals, a new iframe), resizes the view or moves the
/// pointer over it. After every pump the frame documents' kept styles and layouts must equal a
/// full cascade and a layout from scratch ([`lodestone::View::debug_check_frames`]) and the
/// rendered frame must have the viewport's size; a mismatch panics with the seed, the page and
/// the edits so far. Bounded: 8 steps, each pumped at one time until no frame script is left
/// over (the per-pump script budget is wall-clock time), then up to two later frames.
pub fn fuzz_frames(data: &[u8]) {
    let _ = frames_run(data);
}

/// [`fuzz_frames`]; returns the number of incremental and full frame restyles and of uncaught
/// script errors, so that a test can check that the target exercises the incremental frame
/// paths at all and that the generated scripts run.
pub fn frames_run(data: &[u8]) -> (u64, u64, u64) {
    let data = data.to_vec();
    // The page and frame scripts run on Boa, which needs a large native stack in debug builds.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn_scoped(scope, move || frames_inner(&data))
            .expect("frames thread")
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e))
    })
}

fn frames_inner(data: &[u8]) -> (u64, u64, u64) {
    let seed = data.iter().fold(0x8422_2325_cbf2_9ce4u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let mut rng = rng::Rng::new(seed);
    let scripting = rng.chance(50);
    let html = generate::frames_page(&mut rng, scripting);
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    let (mut w, mut h) = (300u32, 150u32);
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(&html, Url::parse("https://fuzz.test/").expect("static url"));
    let _ = view.drain_events();
    let mut log: Vec<String> = Vec::new();
    let t0 = std::time::Instant::now();
    let mut t = std::time::Duration::ZERO;
    // Pumps at `t0 + t` until no work is left over for the same time (the frame scripts that the
    // wall-clock budget of a pump did not reach run at the next one), renders and checks.
    // Returns whether a later frame is wanted.
    let mut script_errors = 0u64;
    let mut step_check = |view: &mut lodestone::View, t: std::time::Duration, log: &[String]| {
        let now = t0 + t;
        let mut next = None;
        for _ in 0..32 {
            next = view.pump(now).next_wakeup;
            if next.is_none_or(|n| n > now) {
                break;
            }
        }
        let frame = view.render();
        // Every generated statement is wrapped in a `try`: an uncaught error is a script the
        // generator got wrong (counted for a test) or a limit that stopped one.
        script_errors += view
            .drain_events()
            .iter()
            .filter(|e| matches!(e, lodestone::ViewEvent::ScriptError { .. }))
            .count() as u64;
        let fail = |what: String| -> ! {
            panic!(
                "frames: {what} at {} ms\nseed {seed:#x} scripting {scripting}\npage: {}\nedits:\n  {}",
                t.as_millis(),
                html.replace(generate::RELAYOUT_CSS, "<RELAYOUT_CSS>")
                    .replace(
                        &generate::attr_escape(generate::RELAYOUT_CSS),
                        "<RELAYOUT_CSS>"
                    ),
                log.join("\n  ")
            )
        };
        let vp = view.viewport();
        let (vw, vh) = (vp.width, vp.height);
        if (frame.width, frame.height) != (vw, vh) || frame.rgba.len() != (vw * vh * 4) as usize {
            fail(format!(
                "frame {}x{} ({} bytes) for a {vw}x{vh} viewport",
                frame.width,
                frame.height,
                frame.rgba.len()
            ));
        }
        if let Err(e) = view.debug_check_frames() {
            fail(format!("frame mismatch: {e}"));
        }
        next.is_some()
    };
    step_check(&mut view, t, &log);
    for step in 0..8 {
        match rng.below(10) {
            0 => {
                (w, h) = (60 + rng.below(320), 40 + rng.below(220));
                log.push(format!("{step}: resize {w}x{h}"));
                view.resize(ViewConfig {
                    width: w,
                    height: h,
                    scale_factor: 1.0,
                });
            }
            1 => {
                let (x, y) = (rng.below(w) as f32, rng.below(h) as f32);
                log.push(format!("{step}: pointer at ({x}, {y})"));
                view.send_input(InputEvent::PointerMove { x, y });
                if rng.chance(30) {
                    let d = rng.below(60) as f32 - 20.0;
                    log.push(format!("{step}: wheel by {d}"));
                    view.send_input(InputEvent::WheelAt {
                        x,
                        y,
                        delta_x: 0.0,
                        delta_y: d,
                    });
                }
            }
            2..=6 => {
                let mut ops = Vec::new();
                view.mutate(|d| {
                    let frames = d.elements_by_tag("iframe");
                    let Some(&f) = (!frames.is_empty()).then(|| rng.pick(&frames)) else {
                        return;
                    };
                    let i = frames.iter().position(|&x| x == f).unwrap_or(0);
                    match rng.below(8) {
                        0 | 1 => {
                            let style = format!(
                                "width:{}px;height:{}px{}",
                                20 + rng.below(260),
                                15 + rng.below(160),
                                rng.pick(&["", ";border:0", ";display:block", ";border:4px solid"])
                            );
                            ops.push(format!("iframe[{i}].style = {style:?}"));
                            d.set_attribute(f, "style", &style);
                        }
                        2 => {
                            ops.push(format!("iframe[{i}].style = display:none"));
                            d.set_attribute(f, "style", "display:none");
                        }
                        3 => {
                            if rng.chance(50) {
                                let v = *rng.pick(&["", "allow-scripts", "allow-same-origin"]);
                                ops.push(format!("iframe[{i}].sandbox = {v:?}"));
                                d.set_attribute(f, "sandbox", v);
                            } else {
                                ops.push(format!("iframe[{i}]: remove sandbox"));
                                d.remove_attribute(f, "sandbox");
                            }
                        }
                        4 => {
                            let doc = generate::frame_doc(&mut rng, 1, scripting);
                            ops.push(format!("iframe[{i}].srcdoc = <{} bytes>", doc.len()));
                            d.set_attribute(f, "srcdoc", &doc);
                        }
                        5 => {
                            ops.push(format!("iframe[{i}]: remove"));
                            d.detach(f);
                        }
                        6 => {
                            // Moved to the end of the body (or into a `p`): the frame stays
                            // connected, its slot is kept or rebuilt.
                            let ps = d.elements_by_tag("p");
                            let (to, name) = if !ps.is_empty() && rng.chance(50) {
                                let k = rng.below(ps.len() as u32) as usize;
                                (ps[k], format!("p[{k}]"))
                            } else if let Some(&b) = d.elements_by_tag("body").first() {
                                (b, "body".to_owned())
                            } else {
                                return;
                            };
                            ops.push(format!("iframe[{i}]: move to the end of {name}"));
                            d.append_child(to, f);
                        }
                        _ => {
                            let fresh = d.create_element("iframe");
                            let doc = generate::frame_doc(&mut rng, 1, scripting);
                            d.set_attribute(fresh, "srcdoc", &doc);
                            d.set_attribute(fresh, "style", "width:80px;height:50px");
                            if let Some(&b) = d.elements_by_tag("body").first() {
                                ops.push(format!("new iframe with <{} bytes>", doc.len()));
                                d.append_child(b, fresh);
                            }
                        }
                    }
                });
                log.extend(ops.into_iter().map(|o| format!("{step}: {o}")));
            }
            _ => log.push(format!("{step}: no edit")),
        }
        t += std::time::Duration::from_millis(u64::from(rng.below(40)));
        log.push(format!("{step}: pump at {} ms", t.as_millis()));
        let mut wanted = step_check(&mut view, t, &log);
        for frame in 0..rng.below(3) {
            if !wanted {
                break;
            }
            t += std::time::Duration::from_millis(u64::from(4 + rng.below(30)));
            log.push(format!("{step}: frame {frame} at {} ms", t.as_millis()));
            wanted = step_check(&mut view, t, &log);
        }
    }
    let c = view.debug_counters();
    (
        c.frame_incremental_restyles,
        c.frame_restyles,
        script_errors,
    )
}

/// SVG images have no resource loader, script runtime or external font lookup.
pub fn fuzz_svg(data: &[u8]) {
    let limits = lode_image::ImageLimits {
        max_encoded_bytes: 65536,
        max_pixels: 65536,
        max_side: 512,
        max_alloc: 1024 * 1024,
    };
    for part in lode_svg::sprite::parts(data, "p-", &["", "a", "g"], &mut (1 << 20)) {
        let part = part.map_or(String::new(), |p| p.xml);
        let icon = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{part}</svg>");
        let _ = lode_svg::draw(&icon, (8.0, 8.0), 1.0, &limits, &mut (1 << 20), &|_| None);
    }
    if let Ok(img) = lode_svg::decode(data, &limits) {
        let n = u64::from(img.width()) * u64::from(img.height());
        assert!(n > 0 && n <= limits.max_pixels);
        assert_eq!(img.rgba().len() as u64, n * 4);
        for p in img.rgba().chunks_exact(4) {
            assert!(p[..3].iter().all(|c| *c <= p[3]));
        }
        let natural = img.natural_size();
        for area in [(300.0, 150.0), (7.5, 90.0)] {
            let size = natural.concrete(None, None, area);
            assert!(size.0.is_finite() && size.1.is_finite(), "{natural:?}");
            for size in [size, natural.cover(area), natural.contain(area)] {
                if let Some(drawn) = img.drawn_at(size, (size.0.min(64.0), size.1.min(64.0))) {
                    let n = u64::from(drawn.width()) * u64::from(drawn.height());
                    assert_eq!(drawn.rgba().len() as u64, n * 4);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    /// `n`, or fewer for the `frames` target, which builds a page with script contexts per
    /// input (about half a second each in a debug build; `frames_exercise_incremental_frame_restyles`
    /// runs it more).
    fn runs_of(name: &str, n: u32) -> u32 {
        if name == "frames" { 20 } else { n }
    }

    /// The generated inputs of `name`, from a seeded stream of its own.
    fn generated_inputs(name: &str) -> Vec<Vec<u8>> {
        let mut rng = Rng::new(0x5eed);
        (0..runs_of(name, 300))
            .map(|_| match name {
                "css" => generate::css(&mut rng, 2000),
                "style_attr" => generate::declarations(&mut rng, 8),
                "sniff" => generate::sniff(&mut rng),
                "redirects" => generate::redirects(&mut rng),
                "url_policy" => generate::url_policy(&mut rng),
                "http_headers" => generate::http_headers(&mut rng),
                "ipc" => generate::ipc(&mut rng),
                "websocket" => generate::websocket(&mut rng),
                "pipeline" => {
                    let mut v: Vec<u8> = (0..6).map(|_| rng.next_u32() as u8).collect();
                    v.extend(generate::html(&mut rng, 2000));
                    v
                }
                _ => generate::html(&mut rng, 2000),
            })
            .collect()
    }

    /// The random byte strings `name` gets, up to 300 bytes each.
    fn random_inputs(name: &str) -> Vec<Vec<u8>> {
        let mut rng = Rng::new(7);
        (0..runs_of(name, 200))
            .map(|_| {
                let len = rng.below(300) as usize;
                (0..len).map(|_| rng.next_u32() as u8).collect()
            })
            .collect()
    }

    /// Runs target `name` on every `shards`th of `inputs`, starting at `shard`. The slow targets
    /// are split into shards, each a test of its own, so that they run in parallel.
    fn survive(name: &str, inputs: Vec<Vec<u8>>, shard: usize, shards: usize) {
        assert!(shard < shards);
        let f = target(name).expect("a target of TARGETS");
        for input in inputs.into_iter().skip(shard).step_by(shards) {
            f(&input);
        }
    }

    /// For each target in `TARGETS` order, a module with the tests `generated_inputs` and
    /// `random_bytes`; a target followed by shards (`[s0 = 0, s1 = 1]`) gets one test per shard
    /// in each instead (`generated_inputs::s0`, ...).
    macro_rules! survive_tests {
        ($($name:ident $([$($shard:ident = $i:literal),+])?),+ $(,)?) => {
            mod survive {
                $(mod $name {
                    survive_tests!(@target $name $([$($shard = $i),+])?);
                })+

                #[test]
                fn every_target_is_tested_once_in_order() {
                    let names: Vec<&str> = super::TARGETS.iter().map(|(n, _)| *n).collect();
                    assert_eq!(names, [$(stringify!($name)),+]);
                }
            }
        };
        (@target $name:ident) => {
            #[test]
            fn generated_inputs() {
                let name = stringify!($name);
                super::super::survive(name, super::super::generated_inputs(name), 0, 1);
            }
            #[test]
            fn random_bytes() {
                let name = stringify!($name);
                super::super::survive(name, super::super::random_inputs(name), 0, 1);
            }
        };
        (@target $name:ident [$($shard:ident = $i:literal),+]) => {
            const SHARDS: usize = [$($i),+].len();

            #[test]
            fn shards_are_numbered_in_order() {
                assert_eq!([$($i),+], std::array::from_fn::<usize, SHARDS, _>(|i| i));
            }

            mod generated_inputs {
                $(#[test]
                fn $shard() {
                    let name = stringify!($name);
                    let inputs = super::super::super::generated_inputs(name);
                    super::super::super::survive(name, inputs, $i, super::SHARDS);
                })+
            }

            mod random_bytes {
                $(#[test]
                fn $shard() {
                    let name = stringify!($name);
                    let inputs = super::super::super::random_inputs(name);
                    super::super::super::survive(name, inputs, $i, super::SHARDS);
                })+
            }
        };
    }

    // Every target survives generated inputs and random bytes. The targets that build a page
    // and check it against a layout or restyle from scratch take seconds per hundred inputs in a
    // debug build, so their inputs are sharded.
    survive_tests!(
        html,
        xhtml,
        css,
        style_attr,
        pipeline[s0 = 0, s1 = 1, s2 = 2],
        restyle[s0 = 0, s1 = 1, s2 = 2],
        relayout[s0 = 0, s1 = 1, s2 = 2, s3 = 3, s4 = 4, s5 = 5],
        frames[s0 = 0, s1 = 1, s2 = 2],
        decode,
        data_url,
        image_decode,
        svg,
        woff2,
        sniff,
        redirects,
        url_policy,
        http_headers,
        csp,
        ipc,
        websocket,
        script[s0 = 0, s1 = 1, s2 = 2],
        wasm,
    );

    #[test]
    fn relayout_exercises_the_layout_cache() {
        // The differential check proves nothing unless cached blocks are reused. 80 documents:
        // in the first 40, the few containers the layout cache reuses whole vary with the shapes
        // the generator draws.
        let runs: Vec<[u64; 4]> = (0..80u8).map(|i| relayout_run(&[i, 7])).collect();
        let reused: u64 = runs.iter().map(|r| r[0]).sum();
        assert!(reused > 100, "only {reused} reused text blocks");
        let containers: u64 = runs.iter().map(|r| r[1]).sum();
        assert!(containers > 5, "only {containers} reused containers");
        // Nor the transitions unless frames are checked while they run.
        let animated: u64 = runs.iter().map(|r| r[2]).sum();
        assert!(
            animated > 20,
            "only {animated} frames with running transitions"
        );
        let read: u64 = runs.iter().map(|r| r[3]).sum();
        assert!(read > 20, "only {read} styles read before their layout");
    }

    #[test]
    fn restyle_exercises_transitions() {
        // The comparison of animated styles proves nothing unless frames run transitions.
        let mut rng = Rng::new(0x5eed);
        let animated: u64 = (0..200)
            .map(|_| restyle_run(&generate::html(&mut rng, 2000)))
            .sum();
        assert!(
            animated > 20,
            "only {animated} frames with running transitions"
        );
    }

    #[test]
    fn relayout_sheets_parse_without_dropping_rules() {
        // A rule the parser drops tests nothing, silently.
        for css in [
            generate::RELAYOUT_CSS,
            generate::RELAYOUT_HAS_CSS,
            generate::RELAYOUT_COMBINATOR_CSS,
            generate::RELAYOUT_TRANSITION_CSS,
            generate::TRANSITION_ALL_CSS,
            RESTYLE_TRANSITION_CSS,
            ".fln::first-line { letter-spacing: 2px }",
        ] {
            let sheet = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
            assert_eq!(sheet.diagnostics(), &[] as &[String], "{css}");
        }
    }

    #[test]
    fn a_class_edit_in_a_relayout_document_restyles_incrementally() {
        // The sheets must leave the incremental restyle on, or the target compares a full
        // restyle with itself.
        for extra in [
            "",
            generate::RELAYOUT_HAS_CSS,
            generate::RELAYOUT_COMBINATOR_CSS,
            ".fln::first-line { letter-spacing: 2px }",
        ] {
            let html = format!(
                "<style>{}{extra}</style><div><p class=up>hello</p><p>world <b>x</b></p></div>",
                generate::RELAYOUT_CSS
            );
            let mut view = Engine::new(EngineConfig::default()).create_view(
                ViewConfig {
                    width: 300,
                    height: 150,
                    scale_factor: 1.0,
                },
                Box::new(AllowAll),
            );
            view.load_html(&html, Url::parse("https://fuzz.test/").expect("static url"));
            let before = view.debug_counters().restyles;
            view.mutate(|d| {
                let p = d.elements_by_tag("p")[0];
                d.set_attribute(p, "class", "cap");
            });
            view.pump(std::time::Instant::now());
            view.debug_check_incremental_layout().unwrap();
            assert_eq!(view.debug_counters().restyles, before, "{extra}");
        }
    }

    /// The `srcdoc` values of the iframes of `html`, as the parser reads them back.
    fn srcdocs(html: &str) -> Vec<String> {
        let doc = lode_html::parse_document(html).document;
        doc.descendants(doc.root())
            .filter_map(|n| doc.element(n))
            .filter(|e| e.name.as_str() == "iframe")
            .filter_map(|e| e.attr("srcdoc").map(str::to_owned))
            .collect()
    }

    #[test]
    fn frame_documents_survive_two_levels_of_attribute_escaping() {
        // Escaping that loses a quote or an ampersand would test broken frame documents.
        let inner = "<p title=\"a&amp;b\">x &lt; \"y\"</p>";
        let middle = format!(
            "<iframe srcdoc=\"{}\"></iframe>",
            generate::attr_escape(inner)
        );
        let outer = format!(
            "<iframe srcdoc=\"{}\"></iframe>",
            generate::attr_escape(&middle)
        );
        assert_eq!(srcdocs(&outer), [middle.as_str()]);
        assert_eq!(srcdocs(&middle), [inner]);
        // Generated pages: every frame document (nested ones too) keeps its sheet whole.
        let mut nested = 0;
        for i in 0..40 {
            let page = generate::frames_page(&mut Rng::new(i), true);
            let mut level = srcdocs(&page);
            assert!(!level.is_empty());
            for depth in 1..=2 {
                let mut next = Vec::new();
                for doc in &level {
                    assert!(doc.starts_with("<!DOCTYPE html><style>"), "{doc}");
                    assert!(doc.contains(generate::RELAYOUT_CSS), "depth {depth}");
                    next.extend(srcdocs(doc));
                }
                if depth == 2 {
                    assert!(next.is_empty(), "frames nest at most two levels");
                }
                nested += next.len();
                level = next;
            }
        }
        assert!(nested > 0, "no nested frame documents");
    }

    #[test]
    fn frames_exercise_incremental_frame_restyles() {
        // The differential check proves nothing unless frame documents are restyled
        // incrementally: by transitions, script edits and iframe size changes.
        let runs: Vec<(u64, u64, u64)> = (0..24u8).map(|i| frames_run(&[i, 3])).collect();
        let incremental: u64 = runs.iter().map(|r| r.0).sum();
        assert!(
            incremental > 50,
            "only {incremental} incremental frame restyles"
        );
        // A generated script that does not parse would edit nothing.
        let errors: u64 = runs.iter().map(|r| r.2).sum();
        assert_eq!(errors, 0, "uncaught errors in generated scripts");
    }

    #[test]
    fn mutation_keeps_working() {
        let mut rng = Rng::new(3);
        let seed = b"<p class=a>hello <b>world</p><style>p{color:red}</style>".to_vec();
        for _ in 0..200 {
            let m = generate::mutate(&mut rng, &seed, 4096);
            fuzz_pipeline(&m);
        }
    }
}
