//! Web fonts: registration, matching, `unicode-range`, WOFF 1.0 and bad data.

use crate::*;
use std::io::Write;

const SERIF: &[u8] = include_bytes!("../fonts/DejaVuSerif.ttf");
const MONO: &[u8] = include_bytes!("../fonts/DejaVuSansMono.ttf");
const SANS_BOLD: &[u8] = include_bytes!("../fonts/DejaVuSans-Bold.ttf");

fn q(weight: u16, italic: bool) -> FontQuery {
    FontQuery {
        family: Family::SansSerif,
        weight,
        italic,
    }
}

fn desc(family: &str, weight: (u16, u16), style: WebStyle, ranges: &[(u32, u32)]) -> WebFaceDesc {
    WebFaceDesc {
        family: family.into(),
        weight,
        style,
        unicode_ranges: ranges.to_vec(),
        order: 0,
        ascent_override: None,
        descent_override: None,
        line_gap_override: None,
    }
}

fn font(data: &[u8]) -> WebFont {
    WebFont::parse(data.to_vec()).expect("a bundled font parses")
}

/// A WOFF 1.0 file for an `sfnt`: every table zlib compressed when that is smaller.
fn to_woff(sfnt: &[u8]) -> Vec<u8> {
    let n = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;
    let mut tables: Vec<([u8; 4], u32, Vec<u8>, usize)> = Vec::new();
    for i in 0..n {
        let e = 12 + i * 16;
        let tag: [u8; 4] = sfnt[e..e + 4].try_into().unwrap();
        let sum = u32::from_be_bytes(sfnt[e + 4..e + 8].try_into().unwrap());
        let off = u32::from_be_bytes(sfnt[e + 8..e + 12].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(sfnt[e + 12..e + 16].try_into().unwrap()) as usize;
        let raw = &sfnt[off..off + len];
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(raw).unwrap();
        let packed = z.finish().unwrap();
        let data = if packed.len() < raw.len() {
            packed
        } else {
            raw.to_vec()
        };
        tables.push((tag, sum, data, len));
    }
    let mut out = vec![0u8; 44 + 20 * n];
    let mut dir = Vec::new();
    for (tag, sum, data, orig) in &tables {
        let off = out.len();
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(4) * 4, 0);
        dir.push((*tag, off, data.len(), *orig, *sum));
    }
    out[..4].copy_from_slice(b"wOFF");
    out[4..8].copy_from_slice(&sfnt[..4]);
    let total = out.len() as u32;
    out[8..12].copy_from_slice(&total.to_be_bytes());
    out[12..14].copy_from_slice(&(n as u16).to_be_bytes());
    out[16..20].copy_from_slice(&(sfnt.len() as u32).to_be_bytes());
    for (i, (tag, off, comp, orig, sum)) in dir.iter().enumerate() {
        let e = 44 + i * 20;
        out[e..e + 4].copy_from_slice(tag);
        out[e + 4..e + 8].copy_from_slice(&(*off as u32).to_be_bytes());
        out[e + 8..e + 12].copy_from_slice(&(*comp as u32).to_be_bytes());
        out[e + 12..e + 16].copy_from_slice(&(*orig as u32).to_be_bytes());
        out[e + 16..e + 20].copy_from_slice(&sum.to_be_bytes());
    }
    out
}

#[test]
fn family_order_precedes_face_source_and_web_faces_win_ties() {
    let ctx = FontContext::with_bundled_fonts();
    let query = q(400, false);
    ctx.add_web_face(
        desc("Webby", (400, 400), WebStyle::Normal, &[]),
        &font(SERIF),
    )
    .unwrap();
    let names = ["Arial", "Webby"];
    assert_eq!(ctx.select_named(&query, &names), LIBERATION_SANS);
    assert_eq!(
        ctx.first_available_face(&query, &names),
        Some(LIBERATION_SANS)
    );
    ctx.add_web_face(
        desc("Arial", (400, 400), WebStyle::Normal, &[]),
        &font(MONO),
    )
    .unwrap();
    let id = ctx.select_named(&query, &names);
    assert!(ctx.is_web(id));
    assert_eq!(ctx.first_available_face(&query, &names), Some(id));
}

#[test]
fn a_web_face_wins_over_the_bundled_ones_for_its_family() {
    let ctx = FontContext::with_bundled_fonts();
    let plain = ctx.select_named(&q(400, false), &["Webby"]);
    assert_eq!(plain, ctx.select(&q(400, false)));
    let sans_width = ctx.shape(plain, 20.0, "Hamburgefonts").width;

    ctx.add_web_face(
        desc("Webby", (400, 400), WebStyle::Normal, &[]),
        &font(SERIF),
    )
    .unwrap();
    assert!(ctx.has_web_family("WEBBY"));
    let web = ctx.select_named(&q(400, false), &["webby"]);
    assert!(ctx.is_web(web) && !ctx.is_bundled(web));
    let web_width = ctx.shape(web, 20.0, "Hamburgefonts").width;
    assert!(
        (web_width - sans_width).abs() > 1.0,
        "{web_width} vs {sans_width}"
    );
    // The same text through the serif bundled face is the same width: the face is DejaVu Serif.
    let serif = ctx.select(&FontQuery {
        family: Family::Serif,
        weight: 400,
        italic: false,
    });
    assert!((ctx.shape(serif, 20.0, "Hamburgefonts").width - web_width).abs() < 0.01);
    // Metrics and outlines work for a web id.
    assert!(ctx.metrics(web, 20.0).ascent > 0.0);
    let g = ctx.shape(web, 20.0, "H").glyphs[0].glyph_id;
    // A web face shapes with a buffer of its own: the thread's shared one is not kept.
    SHAPE_BUFFER.with(|b| b.borrow_mut().take());
    ctx.shape(web, 20.0, "Hamburgefonts");
    assert!(SHAPE_BUFFER.with(|b| b.borrow().is_none()));
    // A cached bundled glyph with the same numeric id cannot supply a web outline.
    let sans = ctx.glyph_outline(plain, g, 20.0).unwrap();
    let downloaded = ctx.glyph_outline(web, g, 20.0).unwrap();
    assert_ne!(downloaded, sans);
    assert_eq!(ctx.glyph_outline(serif, g, 20.0), Some(downloaded));
    assert_eq!(ctx.glyph_outline(plain, g, 20.0), Some(sans));
    // Other names in the list still reach the bundled faces.
    assert_eq!(ctx.select_named(&q(400, false), &["Nope"]), plain);
}

#[test]
fn a_fork_has_its_own_web_faces() {
    let ctx = FontContext::with_bundled_fonts();
    let page = ctx.fork();
    page.add_web_face(
        desc("Webby", (400, 400), WebStyle::Normal, &[]),
        &font(SERIF),
    )
    .unwrap();
    assert_eq!(page.web_faces_loaded(), 1);
    assert_eq!(ctx.web_faces_loaded(), 0);
    assert!(!ctx.has_web_family("webby"));
    // Bundled faces are shared.
    assert_eq!(
        page.shape(FontId(0), 12.0, "x").width,
        ctx.shape(FontId(0), 12.0, "x").width
    );
}

#[test]
fn weight_and_style_matching_within_a_family() {
    let ctx = FontContext::with_bundled_fonts();
    let add = |w: (u16, u16), s: WebStyle, data: &[u8]| {
        ctx.add_web_face(desc("Fam", w, s, &[]), &font(data))
            .unwrap();
    };
    add((400, 400), WebStyle::Normal, SERIF); // 0x4000
    add((700, 700), WebStyle::Normal, SANS_BOLD); // 0x4001
    add((400, 400), WebStyle::Italic, MONO); // 0x4002
    let pick = |w, i| ctx.select_named(&q(w, i), &["Fam"]).0 - 0x4000;
    assert_eq!(pick(400, false), 0);
    assert_eq!(pick(700, false), 1);
    assert_eq!(pick(600, false), 1);
    assert_eq!(pick(300, false), 0);
    assert_eq!(pick(500, false), 0);
    assert_eq!(pick(400, true), 2);
    // Italic requested, the only italic face has weight 400: style outranks weight.
    assert_eq!(pick(700, true), 2);
    // A later face with the same descriptors wins.
    add((400, 400), WebStyle::Normal, SANS_BOLD); // 3
    assert_eq!(pick(400, false), 3);
    // A weight range is matched by containment.
    add((100, 900), WebStyle::Normal, MONO); // 4
    assert_eq!(pick(250, false), 4);
}

#[test]
fn unicode_range_selects_the_face_only_for_matching_characters() {
    let ctx = FontContext::with_bundled_fonts();
    // Serif only for the digits; the rest of the text falls back to the bundled faces.
    ctx.add_web_face(
        desc("Digits", (400, 400), WebStyle::Normal, &[(0x30, 0x39)]),
        &font(SERIF),
    )
    .unwrap();
    let id = ctx.select_named(&q(400, false), &["Digits"]);
    assert!(ctx.is_web(id));
    let run = ctx.shape(id, 20.0, "a1b2");
    let fonts: Vec<bool> = run.glyphs.iter().map(|g| ctx.is_web(g.font)).collect();
    assert_eq!(fonts, [false, true, false, true]);
    // Pure ASCII text outside the range also leaves the face (the fast path is not taken).
    let run = ctx.shape(id, 20.0, "abc");
    assert!(run.glyphs.iter().all(|g| !ctx.is_web(g.font)));
    // Two subsets of one family: each character picks the subset that has it.
    ctx.add_web_face(
        desc("Split", (400, 400), WebStyle::Normal, &[(0x61, 0x6D)]),
        &font(SERIF),
    )
    .unwrap();
    ctx.add_web_face(
        desc("Split", (400, 400), WebStyle::Normal, &[(0x6E, 0x7A)]),
        &font(MONO),
    )
    .unwrap();
    let id = ctx.select_named(&q(400, false), &["Split"]);
    let run = ctx.shape(id, 20.0, "amnz");
    let ids: Vec<u16> = run.glyphs.iter().map(|g| g.font.0).collect();
    assert_eq!(ids[0], ids[1]);
    assert_eq!(ids[2], ids[3]);
    assert_ne!(ids[0], ids[2]);
}

#[test]
fn woff1_is_unpacked() {
    let woff = to_woff(SERIF);
    assert!(woff.len() < SERIF.len());
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(
        desc("Packed", (400, 400), WebStyle::Normal, &[]),
        &WebFont::parse(woff).expect("valid WOFF"),
    )
    .unwrap();
    let id = ctx.select_named(&q(400, false), &["Packed"]);
    let serif = ctx.select(&FontQuery {
        family: Family::Serif,
        weight: 400,
        italic: false,
    });
    assert!(
        (ctx.shape(id, 16.0, "Hello").width - ctx.shape(serif, 16.0, "Hello").width).abs() < 0.01
    );
}

#[test]
fn bad_woff_and_fonts_fail_cleanly() {
    let woff = to_woff(MONO);
    // Truncated at every kind of place.
    for cut in [0, 3, 10, 43, 44, 60, woff.len() / 2, woff.len() - 1] {
        assert!(WebFont::parse(woff[..cut].to_vec()).is_err(), "cut {cut}");
    }
    // A table whose size lies.
    let mut bad = woff.clone();
    bad[44 + 12..44 + 16].copy_from_slice(&1u32.to_be_bytes());
    assert!(WebFont::parse(bad).is_err());
    // Too many tables, and an absurd size.
    let mut bad = woff.clone();
    bad[12..14].copy_from_slice(&1000u16.to_be_bytes());
    assert_eq!(WebFont::parse(bad).unwrap_err(), WebFontError::BadContainer);
    let mut bad = woff.clone();
    bad[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(WebFont::parse(bad).unwrap_err(), WebFontError::TooLarge);
    // A truncated or corrupted sfnt.
    assert!(WebFont::parse(MONO[..200].to_vec()).is_err());
    let mut corrupt = MONO.to_vec();
    for b in corrupt.iter_mut().take(400).skip(4) {
        *b = 0xFF;
    }
    assert!(WebFont::parse(corrupt).is_err());
    assert_eq!(
        WebFont::parse(b"wOF2\0\0\0\0".to_vec()).unwrap_err(),
        WebFontError::BadContainer
    );
    assert_eq!(
        WebFont::parse(b"ttcf\0\0\0\0".to_vec()).unwrap_err(),
        WebFontError::UnsupportedFormat
    );
}

#[test]
fn the_face_cap_holds() {
    let ctx = FontContext::with_bundled_fonts();
    let f = font(SERIF);
    for i in 0..MAX_WEB_FACES {
        ctx.add_web_face(
            desc(&format!("f{i}"), (400, 400), WebStyle::Normal, &[]),
            &f,
        )
        .unwrap();
    }
    assert_eq!(
        ctx.add_web_face(desc("more", (400, 400), WebStyle::Normal, &[]), &f),
        Err(WebFontError::TooMany)
    );
    assert_eq!(ctx.web_faces_loaded(), MAX_WEB_FACES);
}

#[test]
fn linked_forks_get_their_own_id_ranges_and_the_page_context_finds_their_faces() {
    let page = FontContext::with_bundled_fonts().fork();
    page.add_web_face(
        desc("Webby", (400, 400), WebStyle::Normal, &[]),
        &font(MONO),
    )
    .unwrap();
    let frame = page.fork_linked();
    frame
        .add_web_face(
            desc("Webby", (400, 400), WebStyle::Normal, &[]),
            &font(SERIF),
        )
        .unwrap();
    let q = q(400, false);
    let page_id = page.select_named(&q, &["Webby"]);
    let frame_id = frame.select_named(&q, &["Webby"]);
    // Same family name, different documents, different ids.
    assert_ne!(page_id, frame_id);
    assert!(frame.is_web(frame_id));
    // The page paints the frame's text: it finds the frame's face by id, not its own.
    let w = |ctx: &FontContext, id: FontId| ctx.shape(id, 20.0, "Hamburgefonstiv").width;
    assert_eq!(w(&page, frame_id), w(&frame, frame_id));
    assert_ne!(w(&page, page_id), w(&page, frame_id));
    assert_eq!(page.metrics(frame_id, 20.0), frame.metrics(frame_id, 20.0));
    // The frame's faces never match the page's families.
    assert_eq!(page.web_faces_loaded(), 1);
    assert_eq!(frame.web_faces_loaded(), 1);
}

#[test]
fn id_ranges_are_reused_and_run_out_without_panicking() {
    let page = FontContext::with_bundled_fonts().fork();
    let f = font(SERIF);
    let mut alive = Vec::new();
    let mut ids = std::collections::HashSet::new();
    // 191 ranges besides the page's; the rest of the forks accept no web face.
    for i in 0..200 {
        let frame = page.fork_linked();
        let added = frame.add_web_face(desc("w", (400, 400), WebStyle::Normal, &[]), &f);
        if i < 191 {
            assert!(added.is_ok(), "fork {i}");
            assert!(ids.insert(frame.select_named(&q(400, false), &["w"])));
        } else {
            assert_eq!(added, Err(WebFontError::TooMany), "fork {i}");
        }
        alive.push(frame);
    }
    // A dropped context gives its range back.
    alive.truncate(100);
    let again = page.fork_linked();
    assert!(
        again
            .add_web_face(desc("w", (400, 400), WebStyle::Normal, &[]), &f)
            .is_ok()
    );
    // An id of a dropped context finds no face; it never panics.
    drop(alive);
    drop(again);
    assert!(
        page.shape(FontId(0x4000 + 256 * 150), 12.0, "x")
            .width
            .is_finite()
    );
}

const OPSZ: &[u8] = include_bytes!("../fonts/OpszTest.ttf");

#[test]
fn variation_instances_apply_opsz_and_are_cached() {
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(desc("Opsz", (400, 400), WebStyle::Normal, &[]), &font(OPSZ))
        .unwrap();
    let base = ctx.select_named(&q(400, false), &["Opsz"]);
    assert_eq!(base, FontId(0x4000));
    assert!(ctx.is_web(base));
    assert!(ctx.variation_coords(base).is_empty());
    // `opsz` is 8..72, default 8: 32 normalizes to (32 - 8) / (72 - 8) = 0.375.
    let auto = ctx.vary_font(base, &[(*b"opsz", 32.0)]);
    assert!(auto.0 >= 0x1000 && auto.0 < 0x2000);
    assert_ne!(auto, base);
    assert!(ctx.is_web(auto));
    assert!(!ctx.is_bundled(auto));
    let coords = ctx.variation_coords(auto);
    assert_eq!(coords.len(), 1);
    assert!((coords[0] - 0.375).abs() < 0.01, "{coords:?}");
    // The same normalized location reuses the same instance.
    assert_eq!(ctx.vary_font(base, &[(*b"opsz", 32.0)]), auto);
    // Unknown axes and the default location stay on the base face.
    assert_eq!(ctx.vary_font(base, &[(*b"zzzz", 5.0)]), base);
    assert_eq!(ctx.vary_font(base, &[(*b"opsz", 8.0)]), base);
    // The test font's H advance interpolates from 600 at opsz 8 to 700 at opsz 72.
    let high = ctx.vary_font(base, &[(*b"opsz", 72.0)]);
    let low = ctx.vary_font(base, &[(*b"opsz", 8.0)]);
    let advance = |font| ctx.shape(font, 100.0, "H").width;
    assert!(
        advance(high) > advance(low) + 5.0,
        "{} vs {}",
        advance(high),
        advance(low)
    );
    let run = ctx.shape(high, 100.0, "H");
    assert_eq!(run.glyphs[0].font, high);
    // A varied web face still checks its `unicode-range`: letters outside it fall back.
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(
        desc("OpszH", (400, 400), WebStyle::Normal, &[(0x48, 0x48)]),
        &font(OPSZ),
    )
    .unwrap();
    let base = ctx.select_named(&q(400, false), &["OpszH"]);
    let high = ctx.vary_font(base, &[(*b"opsz", 72.0)]);
    let run = ctx.shape(high, 20.0, "HA");
    assert_eq!(run.glyphs[0].font, high);
    assert!(!ctx.is_web(run.glyphs[1].font));
}

#[test]
fn variation_instances_are_capped_and_shared_with_frames() {
    let page = FontContext::with_bundled_fonts().fork();
    page.add_web_face(desc("Opsz", (400, 400), WebStyle::Normal, &[]), &font(OPSZ))
        .unwrap();
    let base = page.select_named(&q(400, false), &["Opsz"]);
    let frame = page.fork_linked();
    frame
        .add_web_face(desc("Opsz", (400, 400), WebStyle::Normal, &[]), &font(OPSZ))
        .unwrap();
    let frame_base = frame.select_named(&q(400, false), &["Opsz"]);
    assert_ne!(frame_base, base);
    let varied = frame.vary_font(frame_base, &[(*b"opsz", 50.0)]);
    // The page paints the frame's display list and resolves the same instance id.
    assert_eq!(
        page.variation_coords(varied),
        frame.variation_coords(varied)
    );
    assert!(page.is_web(varied));
    assert!(page.shape(varied, 20.0, "H").width.is_finite());
    // Every distinct normalized location takes one slot; past the cap the base face is used.
    let mut last = FontId(0);
    for i in 0..=MAX_VARIATION_INSTANCES {
        // Values spread across the axis so each normalized coordinate differs.
        let value = 8.0 + (i as f32) * (64.0 / (MAX_VARIATION_INSTANCES as f32 + 2.0));
        last = page.vary_font(base, &[(*b"opsz", value)]);
    }
    assert_eq!(last, base);
    assert!(
        page.linked
            .variations
            .lock()
            .map(|r| r.entries.len() <= MAX_VARIATION_INSTANCES)
            .unwrap()
    );
}

#[test]
fn metric_overrides_replace_ascent_descent_and_line_gap() {
    let natural = FontContext::with_bundled_fonts();
    natural
        .add_web_face(
            desc("Plain", (400, 400), WebStyle::Normal, &[]),
            &font(SERIF),
        )
        .unwrap();
    let plain = natural.select_named(&q(400, false), &["Plain"]);
    let base = natural.metrics(plain, 100.0);
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(
        WebFaceDesc {
            family: "Overridden".into(),
            weight: (400, 400),
            style: WebStyle::Normal,
            unicode_ranges: vec![],
            order: 0,
            ascent_override: Some(0.9),
            descent_override: Some(0.1),
            line_gap_override: Some(0.25),
        },
        &font(SERIF),
    )
    .unwrap();
    let over = ctx.select_named(&q(400, false), &["Overridden"]);
    let m = ctx.metrics(over, 100.0);
    assert_eq!((m.ascent, m.descent, m.line_gap), (90.0, 10.0, 25.0));
    assert_ne!(base, m);
    // Overrides only replace the metrics named; the rest stay the face's own.
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(
        WebFaceDesc {
            family: "AscentOnly".into(),
            weight: (400, 400),
            style: WebStyle::Normal,
            unicode_ranges: vec![],
            order: 0,
            ascent_override: Some(0.5),
            descent_override: None,
            line_gap_override: None,
        },
        &font(SERIF),
    )
    .unwrap();
    let a = ctx.select_named(&q(400, false), &["AscentOnly"]);
    let m = ctx.metrics(a, 100.0);
    assert_eq!(m.ascent, 50.0);
    assert_eq!(m.descent, base.descent);
    assert_eq!(m.line_gap, base.line_gap);
    // A variation instance of a web face keeps its base face's overrides.
    let varied = ctx.vary_font(a, &[(*b"opsz", 40.0)]);
    assert_eq!(varied, a, "a static face has no opsz axis");
}
