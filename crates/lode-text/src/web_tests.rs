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
        auto_weight: false,
        width: None,
        slant: None,
        features: Vec::new(),
        variations: Vec::new(),
        unicode_ranges: ranges.to_vec(),
        order: 0,
        ascent_override: None,
        descent_override: None,
        line_gap_override: None,
        size_adjust: 1.0,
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
    // The same text through that bundled face is the same width: the face is DejaVu Serif.
    let serif = ctx.select_named(&q(400, false), &["DejaVu Serif"]);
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
    let serif = ctx.select_named(&q(400, false), &["DejaVu Serif"]);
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
        WebFontError::BadContainer
    );
    let mut w = vec![0u8; 44];
    w[..4].copy_from_slice(b"wOFF");
    w[4..8].copy_from_slice(b"ttcf");
    w[8..12].copy_from_slice(&44u32.to_be_bytes());
    assert_eq!(
        WebFont::parse(w).unwrap_err(),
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
fn the_line_comes_from_the_table_the_font_asks_for() {
    // Writes big-endian 16-bit values at offsets into tables of the font.
    let line = |values: &[(&[u8; 4], usize, i16)]| {
        let mut data = SERIF.to_vec();
        for (tag, at, value) in values {
            let record = data[12..].chunks(16).find(|r| r[..4] == **tag).unwrap();
            let start = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize + at;
            data[start..start + 2].copy_from_slice(&value.to_be_bytes());
        }
        let c = FontContext::with_bundled_fonts();
        let face = desc("Line", (400, 400), WebStyle::Normal, &[]);
        c.add_web_face(face, &font(&data)).unwrap();
        let m = c.metrics(c.select_named(&q(400, false), &["Line"]), 2048.0);
        (m.ascent, m.descent, m.line_gap)
    };
    let hhea = [(b"hhea", 4, 1900), (b"hhea", 6, -500), (b"hhea", 8, 30)];
    let tight = [(b"hhea", 4, 1900), (b"hhea", 6, -500), (b"hhea", 8, -538)];
    assert_eq!(line(&tight), (1900.0, 500.0, 0.0));
    let empty = [(b"hhea", 4, 0), (b"hhea", 6, 0), (b"hhea", 8, 30)];
    let typo = [(b"OS/2", 68, 1500), (b"OS/2", 70, -400), (b"OS/2", 72, 200)];
    let no_typo = [(b"OS/2", 68, 0), (b"OS/2", 70, 0), (b"OS/2", 72, 200)];
    let win = [(b"OS/2", 74, 2000), (b"OS/2", 76, 600)];
    let (ask, plain) = ([(b"OS/2", 62, 0xC0)], [(b"OS/2", 62, 0x40)]);
    assert_eq!(
        line(&[&hhea[..], &typo, &win, &plain].concat()),
        (1900.0, 500.0, 30.0)
    );
    assert_eq!(
        line(&[&hhea[..], &typo, &win, &ask].concat()),
        (1500.0, 400.0, 200.0)
    );
    assert_eq!(
        line(&[&empty[..], &typo, &win, &plain].concat()),
        (1500.0, 400.0, 200.0)
    );
    assert_eq!(
        line(&[&empty[..], &no_typo, &win, &plain].concat()),
        (2000.0, 600.0, 0.0)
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
            auto_weight: false,
            width: None,
            slant: None,
            features: Vec::new(),
            variations: Vec::new(),
            unicode_ranges: vec![],
            order: 0,
            ascent_override: Some(0.9),
            descent_override: Some(0.1),
            line_gap_override: Some(0.25),
            size_adjust: 1.0,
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
            auto_weight: false,
            width: None,
            slant: None,
            features: Vec::new(),
            variations: Vec::new(),
            unicode_ranges: vec![],
            order: 0,
            ascent_override: Some(0.5),
            descent_override: None,
            line_gap_override: None,
            size_adjust: 1.0,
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

#[test]
fn size_adjust_scales_outlines_advances_and_metrics() {
    let ctx = FontContext::with_bundled_fonts();
    let add = |name: &str, size_adjust: f32, data: &[u8]| {
        ctx.add_web_face(
            WebFaceDesc {
                family: name.into(),
                size_adjust,
                ..desc(name, (400, 400), WebStyle::Normal, &[])
            },
            &font(data),
        )
        .unwrap();
        ctx.select_named(&q(400, false), &[name])
    };
    let plain = add("Plain", 1.0, SERIF);
    let half = add("Half", 0.5, SERIF);
    let double = add("Double", 2.0, SERIF);
    let at = |f: FontId, size: f32| {
        (
            ctx.metrics(f, size),
            ctx.shape(f, size, "Hamburge").width,
            ctx.x_height(f, size),
            ctx.cap_height(f, size),
            ctx.zero_advance(f, size),
            ctx.ideographic_advance(f, size, false),
            ctx.field_chars(f, size),
            ctx.decoration_metrics(f, size),
        )
    };
    // 50% at 100px is the face at 50px; 200% at 100px is the face at 200px.
    assert_eq!(at(half, 100.0), at(plain, 50.0));
    assert_eq!(at(double, 100.0), at(plain, 200.0));
    assert_ne!(at(plain, 100.0), at(half, 100.0));
    // Outlines scale too.
    let glyph = ctx.shape(plain, 100.0, "H").glyphs[0].glyph_id;
    let bounds = |f, size| ctx.glyph_outline(f, glyph, size).and_then(|o| o.bounds());
    assert_eq!(bounds(half, 100.0), bounds(plain, 50.0));
    assert_eq!(bounds(double, 100.0), bounds(plain, 200.0));
    assert!(bounds(half, 100.0).is_some());
    // The metric overrides multiply the adjusted size (CSS Fonts 5 §4.4–4.5).
    let ctx2 = FontContext::with_bundled_fonts();
    ctx2.add_web_face(
        WebFaceDesc {
            family: "HalfOver".into(),
            size_adjust: 0.5,
            ascent_override: Some(1.0),
            descent_override: Some(0.2),
            line_gap_override: Some(0.1),
            ..desc("HalfOver", (400, 400), WebStyle::Normal, &[])
        },
        &font(SERIF),
    )
    .unwrap();
    let over_font = ctx2.select_named(&q(400, false), &["HalfOver"]);
    let m = ctx2.metrics(over_font, 100.0);
    assert_eq!((m.ascent, m.descent, m.line_gap), (50.0, 10.0, 5.0));
    // Zero collapses everything safely.
    let zero = add("Zero", 0.0, SERIF);
    let m = ctx.metrics(zero, 100.0);
    assert_eq!((m.ascent, m.descent, m.line_gap), (0.0, 0.0, 0.0));
    assert_eq!(ctx.shape(zero, 100.0, "H").width, 0.0);
    assert_eq!(ctx.x_height(zero, 100.0), 0.0);
    assert_eq!(ctx.cap_height(zero, 100.0), 0.0);
    assert_eq!(ctx.zero_advance(zero, 100.0), 0.0);
    assert_eq!(ctx.ideographic_advance(zero, 100.0, false), 0.0);
    assert_eq!(ctx.field_chars(zero, 100.0), (0.0, 0.0));
    let dm = ctx.decoration_metrics(zero, 100.0);
    assert_eq!((dm.underline_offset, dm.underline_thickness,), (0.0, 0.0));
    let _ = ctx.glyph_outline(zero, glyph, 100.0);
    // A variation instance keeps its base face's multiplier.
    let vplain = add("VarPlain", 1.0, OPSZ);
    let vhalf = add("VarHalf", 0.5, OPSZ);
    let vp = ctx.vary_font(vplain, &[(*b"opsz", 40.0)]);
    let vh = ctx.vary_font(vhalf, &[(*b"opsz", 40.0)]);
    assert_ne!(vp, vplain);
    assert_eq!(ctx.metrics(vh, 100.0), ctx.metrics(vp, 50.0));
    assert_eq!(
        ctx.shape(vh, 100.0, "H").width,
        ctx.shape(vp, 50.0, "H").width
    );
    // Values past the cap are clamped to 1000% and invalid ones default to 100%.
    let clamped = add("Clamped", 1000.0, SERIF);
    assert_eq!(ctx.metrics(clamped, 10.0), ctx.metrics(plain, 100.0));
    let invalid = add("Invalid", f32::NAN, SERIF);
    assert_eq!(ctx.metrics(invalid, 100.0), ctx.metrics(plain, 100.0));
    let negative = add("Negative", -1.0, SERIF);
    assert_eq!(ctx.metrics(negative, 100.0), ctx.metrics(plain, 100.0));
}

fn styled(ctx: &FontContext, names: &[&str], weight: u16, width: f32, slant: f32) -> FontId {
    let style = FaceStyle {
        weight,
        width,
        slant,
        synthesize_bold: true,
    };
    ctx.select_styled(&q(weight.clamp(100, 900), slant != 0.0), names, &style)
}

/// The test font with its one axis (8 to 72, default 8) under another tag.
fn with_axis(tag: &[u8; 4]) -> WebFont {
    let mut data = OPSZ.to_vec();
    for i in 0..data.len() - 4 {
        if &data[i..i + 4] == b"opsz" {
            data[i..i + 4].copy_from_slice(tag);
        }
    }
    if tag == b"ital" {
        // The OpenType italic axis is binary. Give the fixture an actual
        // 0..1 fvar range instead of clamping both values to opsz's minimum 8.
        let record = b"ital\x00\x08\x00\x00\x00\x08\x00\x00\x00\x48\x00\x00";
        let i = data
            .windows(record.len())
            .position(|v| v == record)
            .unwrap();
        data[i + 4..i + 12].fill(0);
        data[i + 12..i + 16].copy_from_slice(&65536u32.to_be_bytes());
    }
    font(&data)
}

#[test]
fn a_variable_web_face_takes_the_weight_of_the_style() {
    let ctx = FontContext::with_bundled_fonts();
    let axis = with_axis(b"wght");
    ctx.add_web_face(desc("Ranged", (1, 40), WebStyle::Normal, &[]), &axis)
        .unwrap();
    let auto = WebFaceDesc {
        auto_weight: true,
        ..desc("Auto", (400, 400), WebStyle::Normal, &[])
    };
    ctx.add_web_face(auto, &axis).unwrap();
    let at = |font: FontId| ctx.variation_coords(font).first().copied().unwrap_or(0.0);
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} {b}");
    near(at(styled(&ctx, &["Ranged"], 24, 100.0, 0.0)), 0.25);
    // Clamped to the declared range, or to the axis without one.
    near(at(styled(&ctx, &["Ranged"], 900, 100.0, 0.0)), 0.5);
    near(at(styled(&ctx, &["Auto"], 900, 100.0, 0.0)), 1.0);
    // `font-variation-settings` win.
    let base = styled(&ctx, &["Ranged"], 24, 100.0, 0.0);
    near(at(ctx.vary_font(base, &[(*b"wght", 72.0)])), 1.0);
    // The glyphs carry the varied face, not the id of the stack.
    let glyph = ctx.shape(base, 20.0, "H").glyphs[0].font;
    assert_ne!(glyph, base);
    near(at(glyph), 0.25);
    // A size for `opsz` makes no new stack where the font has no such axis.
    assert_eq!(ctx.vary_font(base, &[(*b"opsz", 17.0)]), base);
}

#[test]
fn variation_settings_of_the_rule_are_defaults() {
    let ctx = FontContext::with_bundled_fonts();
    let axis = with_axis(b"wght");
    ctx.add_web_face(
        WebFaceDesc {
            variations: vec![(*b"wght", 40.0), (*b"opsz", 30.0)],
            ..desc("Defaults", (400, 400), WebStyle::Normal, &[])
        },
        &axis,
    )
    .unwrap();
    let at = |font: FontId| ctx.variation_coords(font).first().copied().unwrap_or(0.0);
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a} {b}");
    // The descriptor (40) overrides the basic weight (24); the main axis is `wght`, and the
    // `opsz` entry is ignored.
    let base = styled(&ctx, &["Defaults"], 24, 100.0, 0.0);
    near(at(base), 0.5);
    // An explicit `font-variation-settings` overrides the descriptor.
    let explicit = ctx.vary_font(base, &[(*b"wght", 72.0)]);
    near(at(explicit), 1.0);
    // Descriptor defaults apply even when the style sets no variation settings.
    let ctx2 = FontContext::with_bundled_fonts();
    ctx2.add_web_face(
        WebFaceDesc {
            variations: vec![(*b"slnt", 40.0)],
            ..desc("Lean", (400, 400), WebStyle::Normal, &[])
        },
        &with_axis(b"slnt"),
    )
    .unwrap();
    assert!(ctx2.is_slanted(styled(&ctx2, &["Lean"], 400, 100.0, 0.0)));
    // Values from the API are sanitized: finite, clamped, printable tags and at most 32.
    let ctx3 = FontContext::with_bundled_fonts();
    let mut variations: Vec<([u8; 4], f32)> =
        vec![(*b"wght", 1e30); MAX_WEB_VARIATION_SETTINGS + 4];
    variations[0] = (*b"wght", f32::NAN);
    variations[1] = (*b"wght", f32::INFINITY);
    variations[2] = (*b"w\'g\t", 100.0);
    ctx3.add_web_face(
        WebFaceDesc {
            variations,
            ..desc("Sanitized", (400, 400), WebStyle::Normal, &[])
        },
        &axis,
    )
    .unwrap();
    let base = styled(&ctx3, &["Sanitized"], 24, 100.0, 0.0);
    let coord = ctx3.variation_coords(base).first().copied().unwrap_or(0.0);
    near(coord, 1.0);
}

#[test]
fn a_style_leans_and_widens_a_variable_web_face() {
    let ctx = FontContext::with_bundled_fonts();
    let width = WebFaceDesc {
        width: Some((8.0, 40.0)),
        ..desc("Width", (400, 400), WebStyle::Normal, &[])
    };
    ctx.add_web_face(width, &with_axis(b"wdth")).unwrap();
    let font = styled(&ctx, &["Width"], 400, 100.0, 0.0);
    assert!((ctx.variation_coords(font)[0] - 0.5).abs() < 0.01);
    // The axis of the test font has only positive values, and `slnt` counts the other way.
    ctx.add_web_face(
        desc("Slant", (400, 400), WebStyle::Normal, &[]),
        &with_axis(b"slnt"),
    )
    .unwrap();
    let left = styled(&ctx, &["Slant"], 400, 100.0, -40.0);
    assert!((ctx.variation_coords(left)[0] - 0.5).abs() < 0.01);
    assert!(ctx.is_slanted(ctx.shape(left, 20.0, "H").glyphs[0].font));
    assert!(!ctx.is_slanted(styled(&ctx, &["Slant"], 400, 100.0, 0.0)));
}

#[test]
fn a_light_web_face_is_emboldened_without_getting_wider() {
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(
        desc("Light", (400, 400), WebStyle::Normal, &[]),
        &font(MONO),
    )
    .unwrap();
    ctx.add_web_face(desc("Bold", (700, 700), WebStyle::Italic, &[]), &font(MONO))
        .unwrap();
    let ink = |font: FontId| {
        let run = ctx.shape(font, 40.0, "l");
        let glyph = run.glyphs[0];
        let outline = ctx.glyph_outline(glyph.font, glyph.glyph_id, 40.0).unwrap();
        let (left, _, right, _) = outline.bounds().unwrap();
        (right - left, run.width)
    };
    let (thin, advance) = ink(styled(&ctx, &["Light"], 400, 100.0, 0.0));
    let (thick, same) = ink(styled(&ctx, &["Light"], 700, 100.0, 0.0));
    assert!(thick > thin + 0.5, "{thick} {thin}");
    assert_eq!(advance, same);
    // A face that says it is bold stays as it is.
    assert_eq!(ink(styled(&ctx, &["Bold"], 700, 100.0, 0.0)).0, thin);
    // `font-synthesis: none`.
    let style = FaceStyle {
        weight: 700,
        width: 100.0,
        slant: 0.0,
        synthesize_bold: false,
    };
    let plain = ctx.select_styled(&q(700, false), &["Light"], &style);
    assert_eq!(ink(plain).0, thin);
    // An italic face is not leaned once more.
    assert!(ctx.is_slanted(styled(&ctx, &["Bold"], 700, 100.0, 14.0)));
    assert!(!ctx.is_slanted(styled(&ctx, &["Light"], 400, 100.0, 14.0)));
}

#[test]
fn a_bold_or_italic_file_that_is_declared_normal_is_not_changed_again() {
    let ctx = FontContext::with_bundled_fonts();
    let file = include_bytes!("../fonts/LiberationSans-BoldItalic.ttf");
    ctx.add_web_face(
        desc("Heading", (400, 400), WebStyle::Normal, &[]),
        &font(file),
    )
    .unwrap();
    let normal = styled(&ctx, &["Heading"], 400, 100.0, 0.0);
    let bold = styled(&ctx, &["Heading"], 700, 100.0, 14.0);
    let outline = |f: FontId| {
        let glyph = ctx.shape(f, 40.0, "l").glyphs[0];
        let outline = ctx.glyph_outline(glyph.font, glyph.glyph_id, 40.0);
        (outline.unwrap().bounds(), ctx.is_slanted(glyph.font))
    };
    assert_eq!(outline(bold), outline(normal));
    assert!(outline(bold).1);
}

#[test]
fn the_whole_family_list_is_searched_for_each_character() {
    let ctx = FontContext::with_bundled_fonts();
    let add = |name: &str, data: &[u8], ranges: &[(u32, u32)], order: u32| {
        let d = WebFaceDesc {
            order,
            ..desc(name, (400, 400), WebStyle::Normal, ranges)
        };
        ctx.add_web_face(d, &font(data)).unwrap();
    };
    add("Digits", SANS_BOLD, &[(0x30, 0x39)], 0);
    add("Text", MONO, &[(0, 0xff)], 1);
    add("Text", SERIF, &[(0x100, 0x2ff)], 2);
    let font = styled(&ctx, &["Digits", "Text"], 400, 100.0, 0.0);
    let run = ctx.shape(font, 20.0, "a1 \u{101}");
    let ids: Vec<u16> = run.glyphs.iter().map(|g| g.font.0 - 0x4000).collect();
    assert_eq!(ids, [1, 0, 1, 2]);
    // The line is that of the first face with a space, and so is a space on its own.
    let mono = ctx.select_named(&q(400, false), &["Digits", "Text"]).0;
    assert_eq!(mono, 0x4000, "the first family, whatever it covers");
    assert_eq!(ctx.metrics(font, 20.0), ctx.metrics(FontId(0x4001), 20.0));
    let space = ctx.shape(font, 20.0, " ");
    assert_eq!(space.glyphs[0].font, FontId(0x4001));
    // A bundled face before a web family, and the generic face after them.
    let icons = styled(&ctx, &["Arial", "Digits"], 400, 100.0, 0.0);
    let run = ctx.shape(icons, 20.0, "1");
    assert!(ctx.is_bundled(run.glyphs[0].font));
    let serif = FontQuery {
        family: Family::Serif,
        ..q(400, false)
    };
    let style = FaceStyle {
        weight: 400,
        width: 100.0,
        slant: 0.0,
        synthesize_bold: true,
    };
    let font = ctx.select_styled(&serif, &["Digits"], &style);
    assert_eq!(
        ctx.shape(font, 20.0, "a").glyphs[0].font,
        ctx.select(&serif)
    );
    assert_eq!(
        ctx.metrics(font, 20.0),
        ctx.metrics(ctx.select(&serif), 20.0)
    );
}

#[test]
fn width_and_features_of_the_rule() {
    let ctx = FontContext::with_bundled_fonts();
    for (i, width) in [(75.0, 75.0), (100.0, 100.0), (125.0, 150.0)]
        .into_iter()
        .enumerate()
    {
        let d = WebFaceDesc {
            order: i as u32,
            width: Some(width),
            ..desc("W", (400, 400), WebStyle::Normal, &[])
        };
        ctx.add_web_face(d, &font(MONO)).unwrap();
    }
    let pick = |width: f32| {
        let font = styled(&ctx, &["W"], 400, width, 0.0);
        ctx.shape(font, 20.0, "a").glyphs[0].font.0 - 0x4000
    };
    assert_eq!(
        [50.0, 80.0, 100.0, 110.0, 140.0, 200.0].map(pick),
        [0, 0, 1, 2, 2, 2]
    );
    // `liga` off in the rule, on again in the style.
    let sans = include_bytes!("../fonts/DejaVuSans.ttf");
    let d = WebFaceDesc {
        features: vec![ShapingFeature {
            tag: *b"liga",
            value: 0,
            range: None,
        }],
        ..desc("L", (400, 400), WebStyle::Normal, &[])
    };
    ctx.add_web_face(d, &font(sans)).unwrap();
    let l = styled(&ctx, &["L"], 400, 100.0, 0.0);
    let glyphs = |features: &[([u8; 4], u32)]| {
        ctx.shape_features(l, 20.0, "fi", false, features)
            .glyphs
            .len()
    };
    assert_eq!(glyphs(&[]), 2);
    assert_eq!(glyphs(&[(*b"liga", 1)]), 1);
}

#[test]
fn ranged_descriptor_features_apply_only_to_their_code_points() {
    let ctx = FontContext::with_bundled_fonts();
    let sans = include_bytes!("../fonts/DejaVuSans.ttf");
    let feat = |tag: &[u8; 4], value: u32, range: Option<(u32, u32)>| ShapingFeature {
        tag: *tag,
        value,
        range,
    };
    let add = |family: &str, features: Vec<ShapingFeature>| {
        let d = WebFaceDesc {
            features,
            ..desc(family, (400, 400), WebStyle::Normal, &[])
        };
        ctx.add_web_face(d, &font(sans)).unwrap();
        styled(&ctx, &[family], 400, 100.0, 0.0)
    };
    let count = |f, text: &str, features: &[([u8; 4], u32)]| {
        ctx.shape_features(f, 20.0, text, false, features)
            .glyphs
            .len()
    };
    // `liga` off only for `f` (U+0066): "fi" splits at the range boundary and does not ligate.
    let f_only = add("FOnly", vec![feat(b"liga", 0, Some((0x66, 0x66)))]);
    assert_eq!(count(f_only, "fi", &[]), 2);
    // Outside the range the face's own default stays, so "fi" still ligates.
    let upper = add("Upper", vec![feat(b"liga", 0, Some((0x41, 0x5A)))]);
    assert_eq!(count(upper, "fi", &[]), 1);
    // `dlig` on only for `s` and `t`: the ligature forms in their range and nowhere else.
    let st = add("ST", vec![feat(b"dlig", 1, Some((0x73, 0x74)))]);
    assert_eq!(count(st, "fist", &[]), 2);
    let st_outside = add("STOutside", vec![feat(b"dlig", 1, Some((0x41, 0x5A)))]);
    assert_eq!(count(st_outside, "st", &[]), 2);
    // The style's setting wins for the same tag, inside and outside the range.
    assert_eq!(count(f_only, "fi", &[(*b"liga", 1)]), 1);
    assert_eq!(count(upper, "fi", &[(*b"liga", 0)]), 2);
    // Ranged style features combine with the face's ranged defaults; clusters stay offsets.
    let style = [feat(b"liga", 0, Some((0x66, 0x69)))];
    let run =
        ctx.shape_features_ranged(f_only, 20.0, "fist fi", false, &style, EmojiVariant::Normal);
    assert!(run.glyphs.iter().all(|g| {
        usize::try_from(g.cluster).is_ok_and(|c| c <= 7 && "fist fi".is_char_boundary(c))
    }));
    // Emoji variation selectors stay with their base character's range.
    let heart = add("Heart", vec![feat(b"liga", 1, Some((0x2764, 0x2764)))]);
    let run = ctx.shape_features_ranged(heart, 20.0, "a\u{2764}b", false, &[], EmojiVariant::Text);
    assert!(run.glyphs.iter().all(|g| {
        usize::try_from(g.cluster).is_ok_and(|c| c <= 5 && "a\u{2764}b".is_char_boundary(c))
    }));
    // RTL sub-runs keep every glyph and a finite width.
    let rtl = ctx.shape_features(f_only, 20.0, "fist", true, &[]);
    assert_eq!(
        rtl.glyphs.len(),
        ctx.shape_features(f_only, 20.0, "fist", false, &[])
            .glyphs
            .len()
    );
    assert!(rtl.width.is_finite());
    // Many alternating range boundaries and more than 64 descriptor entries are bounded.
    let long: String = std::iter::repeat_n("f1", 5000).collect();
    let many = add(
        "Many",
        vec![
            feat(b"liga", 0, Some((0x66, 0x66))),
            feat(b"tnum", 1, Some((0x31, 0x31))),
        ],
    );
    assert!(
        !ctx.shape_features(many, 20.0, &long, false, &[])
            .glyphs
            .is_empty()
    );
    let mut extra = Vec::new();
    for i in 0..100u32 {
        let n = i.to_be_bytes();
        extra.push(ShapingFeature {
            tag: [b'f', n[1], n[2], n[3]],
            value: 1,
            range: Some((0x61, 0x7A)),
        });
    }
    let capped = add("Capped", extra);
    assert!(
        !ctx.shape_features(capped, 20.0, "abc", false, &[])
            .glyphs
            .is_empty()
    );
}

#[test]
fn explicit_zero_slant_disables_the_implicit_axis_and_italic_faces_use_ital() {
    let ctx = FontContext::with_bundled_fonts();
    for (family, tag) in [("Italic", b"ital"), ("Slanted", b"slnt")] {
        ctx.add_web_face(
            desc(family, (400, 400), WebStyle::Normal, &[]),
            &with_axis(tag),
        )
        .unwrap();
        let tilted = styled(&ctx, &[family], 400, 100., -40.);
        assert!(ctx.is_slanted(tilted), "{family}");
        assert!(
            !ctx.is_slanted(ctx.vary_font(tilted, &[(*tag, 0.)])),
            "{family}"
        );
    }
}

#[test]
fn an_icon_font_without_an_x_has_its_ascent_as_x_height() {
    let ctx = FontContext::with_bundled_fonts();
    let face = desc("Icons", (400, 400), WebStyle::Normal, &[]);
    ctx.add_web_face(face, &font(OPSZ)).unwrap();
    let icons = ctx.select_named(&q(400, false), &["Icons"]);
    assert_ne!(ctx.shape(icons, 100.0, "x").glyphs[0].font, icons);
    let ascent = ctx.metrics(icons, 100.0).ascent;
    assert!(ascent > 0.0);
    assert_eq!(ctx.x_height(icons, 100.0), ascent);
    let style = FaceStyle {
        weight: 400,
        width: 100.0,
        slant: 0.0,
        synthesize_bold: false,
    };
    let listed = ctx.select_styled(&q(400, false), &["Icons", "Arial"], &style);
    assert_eq!(ctx.x_height(listed, 100.0), ascent);
}

#[test]
fn a_list_of_families_has_the_letter_heights_of_its_first_face() {
    let ctx = FontContext::with_bundled_fonts();
    let face = desc("Text", (400, 400), WebStyle::Normal, &[]);
    ctx.add_web_face(face, &font(SERIF)).unwrap();
    let plain = ctx.select_named(&q(400, false), &["Text"]);
    let style = FaceStyle {
        weight: 400,
        width: 100.0,
        slant: 0.0,
        synthesize_bold: false,
    };
    let listed = ctx.select_styled(&q(400, false), &["Text", "Arial"], &style);
    // The id of the list is not the id its glyphs have.
    assert_eq!(ctx.shape(listed, 100.0, "x").glyphs[0].font, plain);
    assert_ne!(listed, plain);
    let ascent = ctx.metrics(plain, 100.0).ascent;
    for (list, face) in [
        (ctx.x_height(listed, 100.0), ctx.x_height(plain, 100.0)),
        (ctx.cap_height(listed, 100.0), ctx.cap_height(plain, 100.0)),
    ] {
        assert_eq!(list, face);
        assert!(list > 0.0 && list < 0.9 * ascent);
    }
}

const LIB_SANS: &[u8] = include_bytes!("../fonts/LiberationSans-Regular.ttf");
const LIB_SANS_ITALIC: &[u8] = include_bytes!("../fonts/LiberationSans-Italic.ttf");
const LIB_SANS_BOLD: &[u8] = include_bytes!("../fonts/LiberationSans-Bold.ttf");

/// A TTC (version 1.0 or 2.0) holding whole `sfnt` fonts as separate faces.
fn to_ttc(fonts: &[&[u8]], version: u32) -> Vec<u8> {
    struct F {
        flavor: [u8; 4],
        tables: Vec<([u8; 4], Vec<u8>)>,
    }
    let n_fonts = fonts.len();
    let header_len = 12 + 4 * n_fonts + if version == 0x0002_0000 { 12 } else { 0 };
    let mut parsed = Vec::new();
    for f in fonts {
        let n = u16::from_be_bytes([f[4], f[5]]) as usize;
        let mut tables = Vec::new();
        for i in 0..n {
            let e = 12 + 16 * i;
            let tag: [u8; 4] = f[e..e + 4].try_into().unwrap();
            let off = u32::from_be_bytes(f[e + 8..e + 12].try_into().unwrap()) as usize;
            let len = u32::from_be_bytes(f[e + 12..e + 16].try_into().unwrap()) as usize;
            tables.push((tag, f[off..off + len].to_vec()));
        }
        tables.sort_by_key(|t| t.0);
        parsed.push(F {
            flavor: f[..4].try_into().unwrap(),
            tables,
        });
    }
    let mut dirs: Vec<Vec<u8>> = Vec::new();
    for font in &parsed {
        let n = font.tables.len();
        let mut entry_selector = 0u16;
        while (1usize << (entry_selector + 1)) <= n {
            entry_selector += 1;
        }
        let search_range = (1u16 << entry_selector) * 16;
        let mut dir = Vec::new();
        dir.extend_from_slice(&font.flavor);
        dir.extend_from_slice(&(n as u16).to_be_bytes());
        dir.extend_from_slice(&search_range.to_be_bytes());
        dir.extend_from_slice(&entry_selector.to_be_bytes());
        dir.extend_from_slice(&(n as u16 * 16 - search_range).to_be_bytes());
        dir.extend_from_slice(&vec![0u8; 16 * n]);
        dirs.push(dir);
    }
    let mut at = header_len + dirs.iter().map(|d| d.len()).sum::<usize>();
    let mut offsets = Vec::new();
    for font in &parsed {
        let mut recs = Vec::new();
        for (_, data) in &font.tables {
            at = at.div_ceil(4) * 4;
            recs.push((at, data.len()));
            at += data.len();
        }
        offsets.push(recs);
    }
    for (fi, font) in parsed.iter().enumerate() {
        for (ti, (tag, data)) in font.tables.iter().enumerate() {
            let e = 12 + 16 * ti;
            let (off, len) = offsets[fi][ti];
            let sum = data.chunks(4).fold(0u32, |s, c| {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                s.wrapping_add(u32::from_be_bytes(w))
            });
            dirs[fi][e..e + 4].copy_from_slice(tag);
            dirs[fi][e + 4..e + 8].copy_from_slice(&sum.to_be_bytes());
            dirs[fi][e + 8..e + 12].copy_from_slice(&(off as u32).to_be_bytes());
            dirs[fi][e + 12..e + 16].copy_from_slice(&(len as u32).to_be_bytes());
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&version.to_be_bytes());
    out.extend_from_slice(&(n_fonts as u32).to_be_bytes());
    let mut dir_off = header_len;
    for d in &dirs {
        out.extend_from_slice(&(dir_off as u32).to_be_bytes());
        dir_off += d.len();
    }
    if version == 0x0002_0000 {
        out.extend_from_slice(&[0u8; 12]);
    }
    for d in &dirs {
        out.extend_from_slice(d);
    }
    for (fi, font) in parsed.iter().enumerate() {
        for (ti, (_, data)) in font.tables.iter().enumerate() {
            let (off, _) = offsets[fi][ti];
            while out.len() < off {
                out.push(0);
            }
            out.extend_from_slice(data);
        }
    }
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// The outline of 'H' for a web face `desc` using `font`, identifying the selected face.
fn face_outline(desc: &WebFaceDesc, font: &WebFont) -> Vec<PathCmd> {
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(desc.clone(), font).unwrap();
    let names = [desc.family.as_str()];
    let id = ctx.select_named(&q(400, false), &names);
    let run = ctx.shape(id, 20.0, "H");
    let glyph = run.glyphs[0];
    ctx.glyph_outline(glyph.font, glyph.glyph_id, 20.0)
        .expect("H has an outline")
        .commands
}

#[test]
fn collections_select_a_face_by_family_weight_and_style() {
    let ttc = to_ttc(&[LIB_SANS, LIB_SANS_ITALIC, LIB_SANS_BOLD], 0x0001_0000);
    let collection = WebFont::parse(ttc).expect("a valid collection parses");
    let family = "Liberation Sans";
    for (weight, style, reference) in [
        ((400, 400), WebStyle::Normal, LIB_SANS),
        ((400, 400), WebStyle::Italic, LIB_SANS_ITALIC),
        ((700, 700), WebStyle::Normal, LIB_SANS_BOLD),
    ] {
        let picked = face_outline(&desc(family, weight, style, &[]), &collection);
        let direct = face_outline(
            &desc("Ref", (400, 400), WebStyle::Normal, &[]),
            &font(reference),
        );
        assert_eq!(picked, direct, "weight {weight:?} style {style:?}");
    }
    // A declaration range uses its midpoint; a style preference still selects the italic face.
    let picked = face_outline(
        &desc("Liberation Sans", (200, 600), WebStyle::Italic, &[]),
        &collection,
    );
    let direct = face_outline(
        &desc("Ref", (400, 400), WebStyle::Normal, &[]),
        &font(LIB_SANS_ITALIC),
    );
    assert_eq!(picked, direct);

    // TTC header version 2.0 parses too.
    let v2 = to_ttc(&[SERIF, MONO], 0x0002_0000);
    let two = WebFont::parse(v2).expect("a v2 collection parses");
    let serif_ref = face_outline(
        &desc("Ref", (400, 400), WebStyle::Normal, &[]),
        &font(SERIF),
    );
    let mono_ref = face_outline(&desc("Ref", (400, 400), WebStyle::Normal, &[]), &font(MONO));
    let by_family = face_outline(
        &desc("DejaVu Serif", (400, 400), WebStyle::Normal, &[]),
        &two,
    );
    assert_eq!(by_family, serif_ref);
    let by_family = face_outline(
        &desc("DejaVu Sans Mono", (400, 400), WebStyle::Normal, &[]),
        &two,
    );
    assert_eq!(by_family, mono_ref);
    // No internal family matches: the first usable member is used.
    let unknown = face_outline(&desc("Webby", (400, 400), WebStyle::Normal, &[]), &two);
    assert_eq!(unknown, serif_ref);
}

#[test]
fn malformed_collections_fail_cleanly() {
    let good = to_ttc(&[SERIF, MONO], 0x0001_0000);
    for cut in [0, 1, 3, 4, 8, 11, 12, 16, 20] {
        assert!(WebFont::parse(good[..cut].to_vec()).is_err(), "cut {cut}");
    }
    for cut in (0..good.len()).step_by(1009) {
        let _ = WebFont::parse(good[..cut].to_vec());
    }
    // Unknown TTC version.
    let mut bad = good.clone();
    bad[4..8].copy_from_slice(&0x0003_0000u32.to_be_bytes());
    assert_eq!(
        WebFont::parse(bad).unwrap_err(),
        WebFontError::UnsupportedFormat
    );
    // No faces, and more than the collection cap.
    let mut bad = good.clone();
    bad[8..12].copy_from_slice(&0u32.to_be_bytes());
    assert_eq!(WebFont::parse(bad).unwrap_err(), WebFontError::BadContainer);
    let count = MAX_COLLECTION_FACES as u32 + 1;
    let mut bad = vec![0u8; 12 + 4 * (MAX_COLLECTION_FACES + 1)];
    bad[..4].copy_from_slice(b"ttcf");
    bad[4..8].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    bad[8..12].copy_from_slice(&count.to_be_bytes());
    assert_eq!(WebFont::parse(bad).unwrap_err(), WebFontError::BadContainer);
    // Bad, misaligned and out-of-file face offsets.
    for offset in [0u32, 13, 0xFFFF_FF00] {
        let mut bad = good.clone();
        bad[12..16].copy_from_slice(&offset.to_be_bytes());
        assert_eq!(WebFont::parse(bad).unwrap_err(), WebFontError::BadContainer);
    }
    // One unusable face is skipped, the other is still selectable.
    let mut partly = good.clone();
    let second = u32::from_be_bytes(good[16..20].try_into().unwrap()) as usize;
    for b in &mut partly[second..second + 24] {
        *b = 0xFF;
    }
    let font = WebFont::parse(partly).expect("the first face is usable");
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(desc("Partial", (400, 400), WebStyle::Normal, &[]), &font)
        .unwrap();
    // All faces unusable.
    let mut none = good.clone();
    let first = u32::from_be_bytes(good[12..16].try_into().unwrap()) as usize;
    for b in &mut none[first..first + 24] {
        *b = 0xFF;
    }
    for b in &mut none[second..second + 24] {
        *b = 0xFF;
    }
    assert!(WebFont::parse(none).is_err());
    // Deterministic mutations never panic.
    let mut state = 0x1234_5678u32;
    for _ in 0..200 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let mut d = good.clone();
        let at = (state as usize) % d.len();
        d[at] ^= (state >> 8) as u8;
        let _ = WebFont::parse(d);
    }
    // The face cap counts collection-derived registrations too.
    let ttc = to_ttc(&[SERIF], 0x0001_0000);
    let parsed = WebFont::parse(ttc).unwrap();
    let ctx = FontContext::with_bundled_fonts();
    for i in 0..MAX_WEB_FACES {
        ctx.add_web_face(
            desc(&format!("c{i}"), (400, 400), WebStyle::Normal, &[]),
            &parsed,
        )
        .unwrap();
    }
    assert_eq!(
        ctx.add_web_face(desc("more", (400, 400), WebStyle::Normal, &[]), &parsed),
        Err(WebFontError::TooMany)
    );
}
