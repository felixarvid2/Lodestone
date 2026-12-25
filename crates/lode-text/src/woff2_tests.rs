//! WOFF2: decoding of the bundled fonts through a test encoder (glyf/loca and hmtx transforms,
//! Brotli stored in uncompressed meta-blocks, since there is no compressor in the workspace),
//! hand-built transformed `glyf` tables, and hostile input.

use crate::woff2::KNOWN_TAGS;
use crate::*;

const SERIF: &[u8] = include_bytes!("../fonts/DejaVuSerif.ttf");
const MONO: &[u8] = include_bytes!("../fonts/DejaVuSansMono.ttf");
const SANS: &[u8] = include_bytes!("../fonts/DejaVuSans.ttf");
const SANS_BOLD: &[u8] = include_bytes!("../fonts/DejaVuSans-Bold.ttf");

fn be16(d: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([d[at], d[at + 1]]))
}
fn be32(d: &[u8], at: usize) -> usize {
    u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) as usize
}
fn bei16(d: &[u8], at: usize) -> i16 {
    i16::from_be_bytes([d[at], d[at + 1]])
}

type Tables = Vec<([u8; 4], Vec<u8>)>;

fn parse_sfnt(d: &[u8]) -> Tables {
    (0..be16(d, 4))
        .map(|i| {
            let e = 12 + 16 * i;
            let (off, len) = (be32(d, e + 8), be32(d, e + 12));
            (d[e..e + 4].try_into().unwrap(), d[off..off + len].to_vec())
        })
        .collect()
}

fn table<'a>(t: &'a Tables, tag: &[u8; 4]) -> &'a [u8] {
    &t.iter().find(|(g, _)| g == tag).unwrap().1
}

/// A Brotli stream (RFC 7932) of uncompressed meta-blocks: window 16 bits, up to 64 KiB each.
fn brotli_store(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, chunk) in data.chunks(65536).enumerate() {
        // [WBITS=16: one 0 bit, first block only] ISLAST=0, MNIBBLES=0 (4 nibbles), MLEN-1
        // (16 bits), ISUNCOMPRESSED=1; then padding to a byte boundary.
        let mut bits: u64 = 0;
        let mut n = 0;
        let mut put = |v: u64, w: u32| {
            bits |= v << n;
            n += w;
        };
        if i == 0 {
            put(0, 1);
        }
        put(0, 1);
        put(0, 2);
        put(chunk.len() as u64 - 1, 16);
        put(1, 1);
        out.extend_from_slice(&bits.to_le_bytes()[..n.div_ceil(8) as usize]);
        out.extend_from_slice(chunk);
    }
    // ISLAST=1, ISLASTEMPTY=1 (the very first byte also holds the WBITS bit for empty input).
    out.push(if data.is_empty() { 0b110 } else { 0b11 });
    out
}

fn base128(mut v: u32) -> Vec<u8> {
    let mut groups = vec![(v & 0x7F) as u8];
    v >>= 7;
    while v > 0 {
        groups.push((v & 0x7F) as u8 | 0x80);
        v >>= 7;
    }
    groups.reverse();
    groups
}

fn u255(v: u16) -> Vec<u8> {
    match v {
        0..=252 => vec![v as u8],
        253..=505 => vec![255, (v - 253) as u8],
        506..=761 => vec![254, (v - 506) as u8],
        _ => vec![253, (v >> 8) as u8, v as u8],
    }
}

/// One directory entry as written: flags byte (tag index and transform version), the tag when
/// arbitrary, origLength, and the transformed length when the table is transformed.
#[derive(Clone)]
struct Ent {
    tag: [u8; 4],
    version: u8,
    orig: u32,
    transform_len: Option<u32>,
}

fn ent(tag: &[u8; 4], version: u8, orig: usize, transform: Option<Vec<u8>>) -> Ent {
    match transform {
        Some(t) => Ent {
            tag: *tag,
            version,
            orig: orig as u32,
            transform_len: Some(t.len() as u32),
        },
        None => Ent {
            tag: *tag,
            version,
            orig: orig as u32,
            transform_len: None,
        },
    }
}

/// A WOFF2 file from entries whose `data` is the stream content (plain tables fill it in).
fn woff2_from(flavor: &[u8], ents: &[Ent], stream: &[u8]) -> Vec<u8> {
    let mut dir = Vec::new();
    for e in ents {
        let idx = KNOWN_TAGS.iter().position(|t| **t == e.tag);
        dir.push(idx.map_or(63, |i| i as u8) | e.version << 6);
        if idx.is_none() {
            dir.extend_from_slice(&e.tag);
        }
        dir.extend(base128(e.orig));
        if let Some(t) = e.transform_len {
            dir.extend(base128(t));
        }
    }
    let comp = brotli_store(stream);
    let mut out = Vec::new();
    out.extend_from_slice(b"wOF2");
    out.extend_from_slice(flavor);
    out.extend_from_slice(&[0; 4]); // length, patched below
    out.extend_from_slice(&(ents.len() as u16).to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&[0; 4]); // totalSfntSize (informational)
    out.extend_from_slice(&(comp.len() as u32).to_be_bytes());
    out.extend_from_slice(&[0, 1, 0, 0]); // version 1.0
    out.extend_from_slice(&[0; 20]); // no metadata, no private data
    out.extend(dir);
    out.extend(comp);
    out.resize(out.len().div_ceil(4) * 4, 0);
    let len = out.len() as u32;
    out[8..12].copy_from_slice(&len.to_be_bytes());
    out
}

/// A WOFF2 file with every table of `sfnt` stored with the null transform.
fn woff2_null(sfnt: &[u8]) -> Vec<u8> {
    let tables = parse_sfnt(sfnt);
    let (mut ents, mut stream) = (Vec::new(), Vec::new());
    for (tag, data) in &tables {
        let v = if matches!(tag, b"glyf" | b"loca") {
            3
        } else {
            0
        };
        ents.push(ent(tag, v, data.len(), None));
        stream.extend_from_slice(data);
    }
    woff2_from(&sfnt[..4], &ents, &stream)
}

/// The inverse of the triplet decoding: a flag byte (without the on-curve bit) and its bytes.
fn encode_triplet(dx: i32, dy: i32) -> (u8, Vec<u8>) {
    let (ax, ay) = (dx.unsigned_abs(), dy.unsigned_abs());
    let s = u8::from(dx > 0) | u8::from(dy > 0) << 1;
    if dx == 0 && ay < 1280 {
        (
            (((ay >> 8) << 1) as u8) | u8::from(dy > 0),
            vec![(ay & 0xFF) as u8],
        )
    } else if dy == 0 && ax < 1280 {
        (
            10 + (((ax >> 8) << 1) as u8) + u8::from(dx > 0),
            vec![(ax & 0xFF) as u8],
        )
    } else if (1..=64).contains(&ax) && (1..=64).contains(&ay) {
        (
            20 + (((ax - 1) & 0x30) as u8) + ((((ay - 1) & 0x30) >> 2) as u8) + s,
            vec![((((ax - 1) & 0xF) << 4) | ((ay - 1) & 0xF)) as u8],
        )
    } else if (1..=768).contains(&ax) && (1..=768).contains(&ay) {
        (
            84 + 12 * (((ax - 1) >> 8) as u8) + 4 * (((ay - 1) >> 8) as u8) + s,
            vec![((ax - 1) & 0xFF) as u8, ((ay - 1) & 0xFF) as u8],
        )
    } else if ax < 4096 && ay < 4096 {
        (
            120 + s,
            vec![
                (ax >> 4) as u8,
                (((ax & 0xF) << 4) | (ay >> 8)) as u8,
                (ay & 0xFF) as u8,
            ],
        )
    } else {
        (
            124 + s,
            vec![(ax >> 8) as u8, ax as u8, (ay >> 8) as u8, ay as u8],
        )
    }
}

/// The transformed `glyf` of an sfnt's `glyf`/`loca`. Glyphs in `force_overlap` get the
/// overlapSimple bit.
fn transform_glyf(glyf: &[u8], loca: &[u8], long: bool, force_overlap: &[usize]) -> Vec<u8> {
    let n = if long { loca.len() / 4 } else { loca.len() / 2 } - 1;
    let off = |i: usize| {
        if long {
            be32(loca, 4 * i)
        } else {
            2 * be16(loca, 2 * i)
        }
    };
    let (mut nc_s, mut np_s, mut fl_s, mut gl_s, mut co_s, mut bb_s, mut in_s) =
        (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let mut bbox_bits = vec![0u8; 4 * n.div_ceil(32)];
    let mut overlap_bits = vec![0u8; n.div_ceil(8)];
    for gid in 0..n {
        let g = &glyf[off(gid)..off(gid + 1)];
        if g.is_empty() {
            nc_s.extend_from_slice(&0i16.to_be_bytes());
            continue;
        }
        let nc = bei16(g, 0);
        nc_s.extend_from_slice(&nc.to_be_bytes());
        let header_bbox = [bei16(g, 2), bei16(g, 4), bei16(g, 6), bei16(g, 8)];
        let mut explicit = nc < 0;
        if nc > 0 {
            let nc = nc as usize;
            let ends: Vec<usize> = (0..nc).map(|c| be16(g, 10 + 2 * c)).collect();
            let total = ends[nc - 1] + 1;
            let mut prev: Option<usize> = None;
            for &e in &ends {
                let len = prev.map_or(e + 1, |p| e - p);
                np_s.extend(u255(len as u16));
                prev = Some(e);
            }
            let ilen = be16(g, 10 + 2 * nc);
            let instr = &g[12 + 2 * nc..12 + 2 * nc + ilen];
            let mut at = 12 + 2 * nc + ilen;
            // Flags, with repeats.
            let mut flags = Vec::with_capacity(total);
            while flags.len() < total {
                let f = g[at];
                at += 1;
                flags.push(f);
                if f & 8 != 0 {
                    let r = g[at];
                    at += 1;
                    flags.extend(std::iter::repeat_n(f, usize::from(r)));
                }
            }
            assert_eq!(flags.len(), total);
            let mut coords = |short: u8, same: u8| -> Vec<i32> {
                let mut v = Vec::new();
                let mut cur = 0i32;
                for &f in &flags {
                    if f & short != 0 {
                        let d = i32::from(g[at]);
                        at += 1;
                        cur += if f & same != 0 { d } else { -d };
                    } else if f & same == 0 {
                        cur += i32::from(bei16(g, at));
                        at += 2;
                    }
                    v.push(cur);
                }
                v
            };
            let xs = coords(0x02, 0x10);
            let ys = coords(0x04, 0x20);
            let (mut px, mut py) = (0, 0);
            for i in 0..total {
                let (f, bytes) = encode_triplet(xs[i] - px, ys[i] - py);
                fl_s.push(f | if flags[i] & 1 == 0 { 0x80 } else { 0 });
                gl_s.extend(bytes);
                (px, py) = (xs[i], ys[i]);
            }
            gl_s.extend(u255(ilen as u16));
            in_s.extend_from_slice(instr);
            let computed = [
                *xs.iter().min().unwrap(),
                *ys.iter().min().unwrap(),
                *xs.iter().max().unwrap(),
                *ys.iter().max().unwrap(),
            ];
            explicit = computed.map(|v| v as i16) != header_bbox;
            if flags[0] & 0x40 != 0 || force_overlap.contains(&gid) {
                overlap_bits[gid >> 3] |= 0x80 >> (gid & 7);
            }
        } else if nc < 0 {
            let mut at = 10;
            let mut have_instr = false;
            loop {
                let f = be16(g, at);
                let mut len = 4 + if f & 1 != 0 { 4 } else { 2 };
                len += if f & 0x8 != 0 {
                    2
                } else if f & 0x40 != 0 {
                    4
                } else if f & 0x80 != 0 {
                    8
                } else {
                    0
                };
                co_s.extend_from_slice(&g[at..at + len]);
                at += len;
                have_instr |= f & 0x100 != 0;
                if f & 0x20 == 0 {
                    break;
                }
            }
            if have_instr {
                let ilen = be16(g, at);
                gl_s.extend(u255(ilen as u16));
                in_s.extend_from_slice(&g[at + 2..at + 2 + ilen]);
            }
        }
        if explicit {
            bbox_bits[gid >> 3] |= 0x80 >> (gid & 7);
            for v in header_bbox {
                bb_s.extend_from_slice(&v.to_be_bytes());
            }
        }
    }
    bbox_bits.extend(bb_s);
    glyf_xform(
        n,
        u16::from(long),
        !force_overlap.is_empty() || overlap_bits.iter().any(|&b| b != 0),
        [nc_s, np_s, fl_s, gl_s, co_s, bbox_bits, in_s],
        &overlap_bits,
    )
}

/// A transformed `glyf` table from its streams (contours, points, flags, glyphs, composites,
/// bbox, instructions).
fn glyf_xform(
    n_glyphs: usize,
    index_format: u16,
    overlap: bool,
    streams: [Vec<u8>; 7],
    overlap_bits: &[u8],
) -> Vec<u8> {
    let mut t = vec![0, 0];
    t.extend_from_slice(&u16::from(overlap).to_be_bytes());
    t.extend_from_slice(&(n_glyphs as u16).to_be_bytes());
    t.extend_from_slice(&index_format.to_be_bytes());
    for s in &streams {
        t.extend_from_slice(&(s.len() as u32).to_be_bytes());
    }
    for s in &streams {
        t.extend_from_slice(s);
    }
    if overlap {
        t.extend_from_slice(overlap_bits);
    }
    t
}

/// The transformed `hmtx` of an sfnt, with the left side bearings left out where they equal the
/// glyph's `xMin`. Returns the table and the flags it used.
fn transform_hmtx(t: &Tables, loca_long: bool) -> (Vec<u8>, u8) {
    let hmtx = table(t, b"hmtx");
    let glyf = table(t, b"glyf");
    let loca = table(t, b"loca");
    let n_glyphs = be16(table(t, b"maxp"), 4);
    let n_metrics = be16(table(t, b"hhea"), 34);
    let off = |i: usize| {
        if loca_long {
            be32(loca, 4 * i)
        } else {
            2 * be16(loca, 2 * i)
        }
    };
    let x_min = |gid: usize| {
        if off(gid) == off(gid + 1) {
            0
        } else {
            bei16(glyf, off(gid) + 2)
        }
    };
    let lsb = |gid: usize| {
        if gid < n_metrics {
            bei16(hmtx, 4 * gid + 2)
        } else {
            bei16(hmtx, 4 * n_metrics + 2 * (gid - n_metrics))
        }
    };
    let prop_same = (0..n_metrics).all(|g| lsb(g) == x_min(g));
    let mono_same = (n_metrics..n_glyphs).all(|g| lsb(g) == x_min(g));
    let flags = u8::from(prop_same) | u8::from(mono_same) << 1;
    let mut out = vec![flags];
    for g in 0..n_metrics {
        out.extend_from_slice(&hmtx[4 * g..4 * g + 2]);
    }
    if !prop_same {
        for g in 0..n_metrics {
            out.extend_from_slice(&lsb(g).to_be_bytes());
        }
    }
    if !mono_same {
        for g in n_metrics..n_glyphs {
            out.extend_from_slice(&lsb(g).to_be_bytes());
        }
    }
    (out, flags)
}

/// The directory entries and stream for an sfnt with the glyf/loca transform and, when `hmtx`,
/// the hmtx transform.
fn sfnt_entries(sfnt: &[u8], hmtx: bool, force_overlap: &[usize]) -> (Vec<Ent>, Vec<u8>, u8) {
    let t = parse_sfnt(sfnt);
    let long = bei16(table(&t, b"head"), 50) != 0;
    let mut hmtx_flags = 0;
    let (mut ents, mut stream) = (Vec::new(), Vec::new());
    for (tag, data) in &t {
        let (e, bytes) = match tag {
            b"glyf" => {
                let x = transform_glyf(data, table(&t, b"loca"), long, force_overlap);
                (ent(tag, 0, data.len(), Some(x.clone())), x)
            }
            b"loca" => (ent(tag, 0, data.len(), Some(Vec::new())), Vec::new()),
            b"hmtx" if hmtx => {
                let (x, f) = transform_hmtx(&t, long);
                hmtx_flags = f;
                (ent(tag, 1, data.len(), Some(x.clone())), x)
            }
            _ => (ent(tag, 0, data.len(), None), data.clone()),
        };
        ents.push(e);
        stream.extend(bytes);
    }
    (ents, stream, hmtx_flags)
}

/// A WOFF2 file for an sfnt with the glyf/loca transform and, when `hmtx`, the hmtx transform.
fn woff2_transformed(sfnt: &[u8], hmtx: bool, force_overlap: &[usize]) -> (Vec<u8>, u8) {
    let (ents, stream, flags) = sfnt_entries(sfnt, hmtx, force_overlap);
    (woff2_from(&sfnt[..4], &ents, &stream), flags)
}

/// A WOFF2 collection from directory entries and permissions.
fn build_woff2_collection(
    ents: &[Ent],
    stream: &[u8],
    version: u32,
    fonts: &[([u8; 4], Vec<u32>)],
) -> Vec<u8> {
    let mut dir = Vec::new();
    for e in ents {
        let idx = KNOWN_TAGS.iter().position(|t| **t == e.tag);
        dir.push(idx.map_or(63, |i| i as u8) | e.version << 6);
        if idx.is_none() {
            dir.extend_from_slice(&e.tag);
        }
        dir.extend(base128(e.orig));
        if let Some(t) = e.transform_len {
            dir.extend(base128(t));
        }
    }
    dir.extend_from_slice(&version.to_be_bytes());
    dir.extend(u255(fonts.len() as u16));
    for (flavor, indices) in fonts {
        // WOFF2 §5.2 CollectionFontEntry: numTables (255UInt16), flavor, index[] (255UInt16).
        dir.extend(u255(indices.len() as u16));
        dir.extend_from_slice(flavor);
        for &i in indices {
            dir.extend(u255(i as u16));
        }
    }
    let comp = brotli_store(stream);
    let mut out = Vec::new();
    out.extend_from_slice(b"wOF2");
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(ents.len() as u16).to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(comp.len() as u32).to_be_bytes());
    out.extend_from_slice(&[0, 1, 0, 0]);
    out.extend_from_slice(&[0; 20]);
    out.extend(dir);
    out.extend(comp);
    out.resize(out.len().div_ceil(4) * 4, 0);
    let len = out.len() as u32;
    out[8..12].copy_from_slice(&len.to_be_bytes());
    out
}

/// A WOFF2 collection with transforms, sharing the entries of an identical repeated font.
fn woff2_collection(fonts: &[&[u8]], version: u32, hmtx: bool) -> Vec<u8> {
    let mut ents: Vec<Ent> = Vec::new();
    let mut stream: Vec<u8> = Vec::new();
    let mut built: Vec<(&[u8], [u8; 4], Vec<u32>)> = Vec::new();
    let mut list: Vec<([u8; 4], Vec<u32>)> = Vec::new();
    for &src in fonts {
        if let Some((_, flavor, indices)) = built.iter().find(|(s, _, _)| *s == src) {
            list.push((*flavor, indices.clone()));
            continue;
        }
        let (f_ents, f_stream, _) = sfnt_entries(src, hmtx, &[]);
        let base = ents.len() as u32;
        let indices: Vec<u32> = (0..f_ents.len() as u32).map(|i| base + i).collect();
        ents.extend(f_ents);
        stream.extend_from_slice(&f_stream);
        let flavor: [u8; 4] = src[..4].try_into().unwrap();
        built.push((src, flavor, indices.clone()));
        list.push((flavor, indices));
    }
    build_woff2_collection(&ents, &stream, version, &list)
}

/// A WOFF2 collection with every table copied (null transform), sharing an identical font.
fn woff2_collection_null(fonts: &[&[u8]], version: u32) -> Vec<u8> {
    let mut ents: Vec<Ent> = Vec::new();
    let mut stream: Vec<u8> = Vec::new();
    let mut built: Vec<(&[u8], [u8; 4], Vec<u32>)> = Vec::new();
    let mut list: Vec<([u8; 4], Vec<u32>)> = Vec::new();
    for &src in fonts {
        if let Some((_, flavor, indices)) = built.iter().find(|(s, _, _)| *s == src) {
            list.push((*flavor, indices.clone()));
            continue;
        }
        let tables = parse_sfnt(src);
        let base = ents.len() as u32;
        let mut f_ents = Vec::new();
        for (tag, data) in &tables {
            let v = if matches!(tag, b"glyf" | b"loca") {
                3
            } else {
                0
            };
            f_ents.push(ent(tag, v, data.len(), None));
            stream.extend_from_slice(data);
        }
        let indices: Vec<u32> = (0..f_ents.len() as u32).map(|i| base + i).collect();
        ents.extend(f_ents);
        let flavor: [u8; 4] = src[..4].try_into().unwrap();
        built.push((src, flavor, indices.clone()));
        list.push((flavor, indices));
    }
    build_woff2_collection(&ents, &stream, version, &list)
}

fn desc(family: &str) -> WebFaceDesc {
    WebFaceDesc {
        family: family.into(),
        weight: (400, 400),
        style: WebStyle::Normal,
        auto_weight: false,
        width: None,
        slant: None,
        features: Vec::new(),
        variations: Vec::new(),
        unicode_ranges: vec![],
        order: 0,
        ascent_override: None,
        descent_override: None,
        line_gap_override: None,
        size_adjust: 1.0,
    }
}

fn file_checksum(d: &[u8]) -> u32 {
    d.chunks(4).fold(0u32, |s, c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        s.wrapping_add(u32::from_be_bytes(w))
    })
}

/// Registers the source font and the decoded WOFF2 font and requires every glyph's outline, and
/// the advances of some text, to be identical.
fn assert_same_font(source: &[u8], decoded: &[u8]) {
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(desc("Src"), &WebFont::parse(source.to_vec()).unwrap())
        .unwrap();
    ctx.add_web_face(desc("Dec"), &WebFont::parse(decoded.to_vec()).unwrap())
        .unwrap();
    let q = FontQuery {
        family: Family::SansSerif,
        weight: 400,
        italic: false,
    };
    let (a, b) = (
        ctx.select_named(&q, &["Src"]),
        ctx.select_named(&q, &["Dec"]),
    );
    assert_ne!(a, b);
    let n_glyphs = be16(table(&parse_sfnt(source), b"maxp"), 4);
    let mut outlines = 0;
    for gid in 0..n_glyphs as u16 {
        let (x, y) = (
            ctx.glyph_outline(a, gid, 64.0),
            ctx.glyph_outline(b, gid, 64.0),
        );
        assert_eq!(x, y, "glyph {gid}");
        outlines += usize::from(x.is_some());
    }
    assert!(outlines > 100, "only {outlines} outlines compared");
    let text = "Hamburgefonts 0123 \u{e9}\u{3b1}\u{416} AVATAR fi";
    let (ra, rb) = (ctx.shape(a, 20.0, text), ctx.shape(b, 20.0, text));
    assert_eq!(ra.glyphs.len(), rb.glyphs.len());
    assert!(ra.width > 50.0);
    for (x, y) in ra.glyphs.iter().zip(&rb.glyphs) {
        assert_eq!(
            (x.glyph_id, x.x_advance, x.x_offset),
            (y.glyph_id, y.x_advance, y.x_offset)
        );
    }
}

#[test]
fn transformed_woff2_decodes_to_the_same_font() {
    let mut omitted = 0;
    for src in [MONO, SERIF, SANS, SANS_BOLD] {
        let (woff2, hmtx_flags) = woff2_transformed(src, true, &[]);
        omitted |= hmtx_flags;
        let sfnt = decode_woff2(&woff2).expect("valid WOFF2");
        assert_same_font(src, &sfnt);
        // The rebuilt hmtx, loca and glyph data are the source's, up to glyph padding.
        let (a, b) = (parse_sfnt(src), parse_sfnt(&sfnt));
        assert_eq!(table(&a, b"hmtx"), table(&b, b"hmtx"));
        for tag in [b"cmap", b"head", b"maxp", b"hhea", b"post", b"name"] {
            let (x, y) = (table(&a, tag), table(&b, tag));
            // head differs only in checkSumAdjustment.
            if tag == b"head" {
                assert_eq!(x[..8], y[..8]);
                assert_eq!(x[12..], y[12..]);
            } else {
                assert_eq!(x, y, "{}", String::from_utf8_lossy(tag));
            }
        }
        // A valid sfnt: sorted unique tags, table checksums, and the whole-file checksum.
        assert_eq!(file_checksum(&sfnt), 0xB1B0_AFBA);
        let n = be16(&sfnt, 4);
        let mut last = [0u8; 4];
        for i in 0..n {
            let e = 12 + 16 * i;
            let tag: [u8; 4] = sfnt[e..e + 4].try_into().unwrap();
            assert!(tag > last);
            last = tag;
            if &tag != b"head" {
                let (off, len) = (be32(&sfnt, e + 8), be32(&sfnt, e + 12));
                assert_eq!(
                    file_checksum(&sfnt[off..off + len]) as usize,
                    be32(&sfnt, e + 4)
                );
                assert_eq!(off % 4, 0);
            }
        }
        // Through the public entry point, by signature.
        assert!(WebFont::parse(woff2).is_ok());
    }
    // At least one bundled font has its left side bearings left out, so that path ran.
    assert_ne!(omitted, 0);
}

#[test]
fn woff2_without_the_hmtx_transform_and_with_the_null_transform() {
    let (woff2, flags) = woff2_transformed(SERIF, false, &[]);
    assert_eq!(flags, 0);
    assert_same_font(SERIF, &decode_woff2(&woff2).unwrap());
    // Every table copied: the output is the source's tables, byte for byte.
    let sfnt = decode_woff2(&woff2_null(MONO)).unwrap();
    assert_same_font(MONO, &sfnt);
    let (a, b) = (parse_sfnt(MONO), parse_sfnt(&sfnt));
    for (tag, data) in &a {
        if tag != b"head" {
            assert_eq!(table(&b, tag), data.as_slice());
        }
    }
}

#[test]
fn the_overlap_simple_bitmap_sets_the_overlap_flag() {
    let first_flag = |sfnt: &[u8], gid: usize| {
        let t = parse_sfnt(sfnt);
        let loca = table(&t, b"loca");
        let long = bei16(table(&t, b"head"), 50) != 0;
        let off = if long {
            be32(loca, 4 * gid)
        } else {
            2 * be16(loca, 2 * gid)
        };
        let g = &table(&t, b"glyf")[off..];
        let nc = be16(g, 0);
        g[12 + 2 * nc + be16(g, 10 + 2 * nc)]
    };
    // A simple glyph of the font: 'H' (glyph id from the cmap is not needed, 36 is a letter).
    let plain = decode_woff2(&woff2_transformed(MONO, true, &[]).0).unwrap();
    assert_eq!(first_flag(&plain, 36) & 0x40, 0);
    let (woff2, _) = woff2_transformed(MONO, true, &[36]);
    let flagged = decode_woff2(&woff2).unwrap();
    assert_ne!(first_flag(&flagged, 36) & 0x40, 0);
    assert_eq!(first_flag(&flagged, 37) & 0x40, 0);
    assert_same_font(MONO, &flagged);
}

/// A WOFF2 file of just a hand-built transformed glyf (and its empty loca transform).
fn glyf_only(xform: Vec<u8>) -> Vec<u8> {
    woff2_from(
        b"\0\x01\0\0",
        &[
            ent(b"glyf", 0, 0, Some(xform.clone())),
            ent(b"loca", 0, 0, Some(Vec::new())),
        ],
        &xform,
    )
}

#[test]
fn a_hand_built_glyph_is_reconstructed() {
    // One simple glyph, one contour, three points: (0,100) on, (50,100) on, (54,94) off.
    let (n_contours, n_points) = (1i16.to_be_bytes().to_vec(), vec![3]);
    let flags = vec![1, 11, 0x80 | 21];
    let glyph = vec![100, 50, 0x35, 2]; // coordinates, then 2 instruction bytes
    let instr = vec![0xB0, 0x01];
    let x = glyf_xform(
        1,
        1,
        false,
        [
            n_contours,
            n_points,
            flags,
            glyph,
            vec![],
            vec![0; 4],
            instr,
        ],
        &[],
    );
    let sfnt = decode_woff2(&glyf_only(x)).unwrap();
    let t = parse_sfnt(&sfnt);
    let g = table(&t, b"glyf");
    assert_eq!(table(&t, b"loca"), [0, 0, 0, 0, 0, 0, 0, g.len() as u8]);
    assert_eq!(g.len() % 4, 0);
    assert_eq!(bei16(g, 0), 1);
    // bbox computed from the points.
    assert_eq!(
        [bei16(g, 2), bei16(g, 4), bei16(g, 6), bei16(g, 8)],
        [0, 94, 54, 100]
    );
    assert_eq!(be16(g, 10), 2); // end point of the contour
    assert_eq!(be16(g, 12), 2); // instruction length
    assert_eq!(g[14..16], [0xB0, 1]);
    // flags: on (x same, y +100 short), on (x +50 short, y same), off (x +4, y -6 short).
    assert_eq!(g[16..19], [0x35, 0x33, 0x16]);
    assert_eq!(g[19..21], [50, 4]);
    assert_eq!(g[21..23], [100, 6]);
}

#[test]
fn glyf_streams_that_lie_are_errors() {
    let streams = |nc: Vec<u8>, np: Vec<u8>, fl: Vec<u8>, gl: Vec<u8>, co: Vec<u8>, bb: Vec<u8>| {
        [nc, np, fl, gl, co, bb, vec![]]
    };
    let one = |s: [Vec<u8>; 7], n: usize| decode_woff2(&glyf_only(glyf_xform(n, 1, false, s, &[])));
    let bbox0 = vec![0; 4];
    // The reference glyph (a point) is valid.
    assert!(
        one(
            streams(
                vec![0, 1],
                vec![1],
                vec![1],
                vec![5, 0],
                vec![],
                bbox0.clone()
            ),
            1
        )
        .is_ok()
    );
    for (what, s) in [
        (
            "contour count below -1",
            streams(
                vec![0xFF, 0xFE],
                vec![],
                vec![],
                vec![],
                vec![],
                bbox0.clone(),
            ),
        ),
        (
            "contour without points",
            streams(vec![0, 1], vec![0], vec![], vec![0], vec![], bbox0.clone()),
        ),
        (
            "missing flags",
            streams(
                vec![0, 1],
                vec![2],
                vec![1],
                vec![5, 5, 0],
                vec![],
                bbox0.clone(),
            ),
        ),
        (
            "missing coordinates",
            streams(vec![0, 1], vec![1], vec![1], vec![], vec![], bbox0.clone()),
        ),
        (
            "missing instruction length",
            streams(vec![0, 1], vec![1], vec![1], vec![5], vec![], bbox0.clone()),
        ),
        (
            "instructions past the stream",
            streams(
                vec![0, 1],
                vec![1],
                vec![1],
                vec![5, 9],
                vec![],
                bbox0.clone(),
            ),
        ),
        (
            "explicit bbox missing",
            streams(
                vec![0, 1],
                vec![1],
                vec![1],
                vec![5, 0],
                vec![],
                vec![0x80, 0, 0, 0],
            ),
        ),
        (
            "composite without bbox",
            streams(
                vec![0xFF, 0xFF],
                vec![],
                vec![],
                vec![],
                vec![0, 0, 0, 1, 0, 0],
                bbox0.clone(),
            ),
        ),
        (
            "empty glyph with bbox",
            streams(
                vec![0, 0],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
        ),
        (
            "truncated composite",
            streams(
                vec![0xFF, 0xFF],
                vec![],
                vec![],
                vec![],
                vec![0x00, 0x20, 0, 1],
                vec![0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
        ),
        (
            "coordinate overflow",
            streams(
                vec![0, 1],
                vec![3],
                vec![127, 127, 127],
                vec![0x7F, 0xFF, 0, 0, 0x7F, 0xFF, 0, 0, 0x7F, 0xFF, 0, 0, 0],
                vec![],
                bbox0.clone(),
            ),
        ),
        (
            "no bbox bitmap",
            streams(vec![0, 0], vec![], vec![], vec![], vec![], vec![]),
        ),
    ] {
        assert!(one(s, 1).is_err(), "{what}");
    }
    // More glyphs than the contour stream has entries.
    assert!(
        one(
            streams(vec![0, 0], vec![], vec![], vec![], vec![], bbox0.clone()),
            5
        )
        .is_err()
    );
    // A glyph over the point cap.
    let many = u255(MAX_WOFF2_GLYPH_POINTS as u16 + 1);
    assert_eq!(
        one(
            streams(vec![0, 1], many, vec![], vec![], vec![], bbox0.clone()),
            1
        ),
        Err(WebFontError::TooLarge)
    );
    // The option flags and the version are reserved.
    let mut x = glyf_xform(
        1,
        1,
        false,
        streams(vec![0, 0], vec![], vec![], vec![], vec![], bbox0.clone()),
        &[],
    );
    assert!(decode_woff2(&glyf_only(x.clone())).is_ok());
    x[3] = 2;
    assert!(decode_woff2(&glyf_only(x.clone())).is_err());
    x[3] = 0;
    x[1] = 1;
    assert!(decode_woff2(&glyf_only(x.clone())).is_err());
    // Index format 2, trailing bytes, and a stream size past the table.
    let mut y = glyf_xform(
        1,
        1,
        false,
        streams(vec![0, 0], vec![], vec![], vec![], vec![], bbox0.clone()),
        &[],
    );
    y[7] = 2;
    assert!(decode_woff2(&glyf_only(y)).is_err());
    let mut z = glyf_xform(
        1,
        1,
        false,
        streams(vec![0, 0], vec![], vec![], vec![], vec![], bbox0),
        &[],
    );
    z.push(0);
    assert!(decode_woff2(&glyf_only(z.clone())).is_err());
    z.pop();
    z[11] = 0xFF;
    assert!(decode_woff2(&glyf_only(z)).is_err());
}

#[test]
fn short_loca_needs_offsets_that_fit() {
    // 65535 glyphs of 4 bytes each overflow a short loca (offset / 2 over 16 bits): an error,
    // not a wrapped offset. One point per glyph keeps the streams small (about 650 KiB total).
    let n = 40000usize;
    let nc: Vec<u8> = (0..n).flat_map(|_| 1i16.to_be_bytes()).collect();
    let np = vec![1u8; n];
    let fl = vec![1u8; n];
    let mut gl = Vec::new();
    for _ in 0..n {
        gl.extend_from_slice(&[1, 0]);
    }
    let bits = vec![0u8; 4 * n.div_ceil(32)];
    let mk = |fmt| {
        glyf_xform(
            n,
            fmt,
            false,
            [
                nc.clone(),
                np.clone(),
                fl.clone(),
                gl.clone(),
                vec![],
                bits.clone(),
                vec![],
            ],
            &[],
        )
    };
    assert!(decode_woff2(&glyf_only(mk(1))).is_ok());
    assert!(decode_woff2(&glyf_only(mk(0))).is_err());
}

#[test]
fn bad_containers_are_errors() {
    let (good, _) = woff2_transformed(SERIF, true, &[]);
    assert!(decode_woff2(&good).is_ok());
    let cuts = [0, 3, 4, 47, 48, 49, 60, 100, good.len() / 2, good.len() - 5];
    for cut in cuts {
        assert!(decode_woff2(&good[..cut]).is_err(), "cut {cut}");
        assert!(WebFont::parse(good[..cut].to_vec()).is_err(), "cut {cut}");
    }
    // Trailing garbage changes the declared length.
    let mut longer = good.clone();
    longer.extend_from_slice(&[0; 8]);
    assert!(decode_woff2(&longer).is_err());
    let patch = |at: usize, bytes: &[u8]| {
        let mut d = good.clone();
        d[at..at + bytes.len()].copy_from_slice(bytes);
        d
    };
    let bad_header = [
        ("signature", patch(0, b"wOF1")),
        ("reserved", patch(14, &[0, 1])),
        ("zero tables", patch(12, &[0, 0])),
        ("too many tables", patch(12, &[1, 0])),
        (
            "compressed size too big",
            patch(20, &[0x7F, 0xFF, 0xFF, 0xFF]),
        ),
        ("compressed size zero", patch(20, &[0, 0, 0, 0])),
        (
            "metadata outside the file",
            patch(28, &[0, 0, 0, 4, 0, 0, 0xFF, 0]),
        ),
        (
            "private data outside the file",
            patch(40, &[0, 0, 0, 4, 0, 0, 0xFF, 0]),
        ),
    ];
    for (what, d) in bad_header {
        assert!(decode_woff2(&d).is_err(), "{what}");
    }
}

/// The shards of [`flipped_bytes_never_panic`]: each a test of its own, so they run in parallel.
const FLIP_SHARDS: usize = 8;

/// A flipped byte anywhere in the directory or the stream never panics. That is about 1200 full
/// decodes, half a minute in a debug build; shard `shard` flips every `FLIP_SHARDS`th byte.
fn flipped_bytes_never_panic(shard: usize) {
    assert!(shard < FLIP_SHARDS);
    let (good, _) = woff2_transformed(SERIF, true, &[]);
    assert!(decode_woff2(&good).is_ok());
    let positions = (48..good.len().min(400)).chain((good.len() - 40)..good.len());
    for at in positions.skip(shard).step_by(FLIP_SHARDS) {
        for xor in [0x01, 0x80, 0xFF] {
            let mut d = good.clone();
            d[at] ^= xor;
            let _ = decode_woff2(&d);
        }
    }
}

macro_rules! flip_shards {
    ($($name:ident: $shard:literal),* $(,)?) => {
        $(#[test]
        fn $name() {
            flipped_bytes_never_panic($shard);
        })*
        #[test]
        fn every_flip_shard_runs() {
            assert_eq!([$($shard),*], std::array::from_fn::<usize, FLIP_SHARDS, _>(|i| i));
        }
    };
}

flip_shards!(
    flipped_bytes_never_panic_0: 0,
    flipped_bytes_never_panic_1: 1,
    flipped_bytes_never_panic_2: 2,
    flipped_bytes_never_panic_3: 3,
    flipped_bytes_never_panic_4: 4,
    flipped_bytes_never_panic_5: 5,
    flipped_bytes_never_panic_6: 6,
    flipped_bytes_never_panic_7: 7,
);

#[test]
fn bad_directories_are_errors() {
    let head = vec![0u8; 54];
    let cases: Vec<(&str, Vec<Ent>, Vec<u8>)> = vec![
        // The Brotli data is shorter or longer than the directory says.
        (
            "short stream",
            vec![ent(b"head", 0, 60, None)],
            head.clone(),
        ),
        ("long stream", vec![ent(b"head", 0, 40, None)], head.clone()),
        // Reserved transform versions.
        (
            "glyf version 1",
            vec![ent(b"glyf", 1, 0, Some(vec![]))],
            vec![],
        ),
        (
            "glyf version 2",
            vec![ent(b"glyf", 2, 0, Some(vec![]))],
            vec![],
        ),
        (
            "head version 1",
            vec![ent(b"head", 1, 54, Some(head.clone()))],
            head.clone(),
        ),
        (
            "hmtx version 2",
            vec![ent(b"hmtx", 2, 0, Some(vec![]))],
            vec![],
        ),
        (
            "arbitrary tag version 1",
            vec![ent(b"ABCD", 1, 0, Some(vec![]))],
            vec![],
        ),
        // glyf without loca, loca without glyf, one of the two null.
        (
            "glyf alone",
            vec![ent(b"glyf", 0, 0, Some(vec![0; 36]))],
            vec![0; 36],
        ),
        ("loca alone", vec![ent(b"loca", 0, 0, Some(vec![]))], vec![]),
        (
            "glyf transformed, loca null",
            vec![
                ent(b"glyf", 0, 0, Some(vec![0; 36])),
                ent(b"loca", 3, 4, None),
            ],
            [vec![0; 36], vec![0; 4]].concat(),
        ),
        // A transformed loca is empty.
        (
            "loca with data",
            vec![
                ent(b"glyf", 0, 0, Some(vec![0; 36])),
                ent(b"loca", 0, 0, Some(vec![0; 4])),
            ],
            vec![0; 40],
        ),
        // hmtx transformed needs maxp and hhea.
        (
            "hmtx without maxp",
            vec![ent(b"hmtx", 1, 4, Some(vec![0; 1]))],
            vec![0],
        ),
        // Duplicate tags.
        (
            "duplicate",
            vec![ent(b"head", 0, 54, None), ent(b"head", 0, 54, None)],
            [head.clone(), head.clone()].concat(),
        ),
        // A head table too short for checkSumAdjustment.
        ("short head", vec![ent(b"head", 0, 8, None)], vec![0; 8]),
    ];
    for (what, ents, stream) in cases {
        let d = woff2_from(b"\0\x01\0\0", &ents, &stream);
        assert!(decode_woff2(&d).is_err(), "{what}");
    }
    // Sizes over the cap are TooLarge, before anything is allocated for them.
    let huge = woff2_from(
        b"\0\x01\0\0",
        &[ent(b"head", 0, MAX_WEB_FONT_BYTES + 1, None)],
        &head,
    );
    assert_eq!(decode_woff2(&huge), Err(WebFontError::TooLarge));
    let huge2 = woff2_from(
        b"\0\x01\0\0",
        &[
            ent(b"head", 0, MAX_WEB_FONT_BYTES, None),
            ent(b"cmap", 0, MAX_WEB_FONT_BYTES, None),
        ],
        &head,
    );
    assert_eq!(decode_woff2(&huge2), Err(WebFontError::TooLarge));
    // A transformed length over the cap.
    let mut e = ent(b"hmtx", 1, 4, Some(vec![]));
    e.transform_len = Some(u32::MAX);
    assert_eq!(
        decode_woff2(&woff2_from(b"\0\x01\0\0", &[e], &[])),
        Err(WebFontError::TooLarge)
    );
}

#[test]
fn directory_integers_are_validated() {
    // Hand-built directory bytes behind a valid header for one table.
    let build = |dir: &[u8]| {
        let comp = brotli_store(&[0; 54]);
        let mut d = Vec::new();
        d.extend_from_slice(b"wOF2\0\x01\0\0\0\0\0\0\0\x01\0\0");
        d.extend_from_slice(&[0; 4]);
        d.extend_from_slice(&(comp.len() as u32).to_be_bytes());
        d.extend_from_slice(&[0, 1, 0, 0]);
        d.extend_from_slice(&[0; 20]);
        d.extend_from_slice(dir);
        d.extend(comp);
        let len = d.len() as u32;
        d[8..12].copy_from_slice(&len.to_be_bytes());
        d
    };
    assert!(decode_woff2(&build(&[1, 54])).is_ok()); // head, origLength 54
    assert!(decode_woff2(&build(&[1, 0x80, 54])).is_err()); // leading zero group
    assert!(decode_woff2(&build(&[0x81, 0x80, 0x80, 0x80, 0x80, 54])).is_err()); // six bytes
    assert!(decode_woff2(&build(&[1, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F])).is_err()); // over 2^32
    assert!(decode_woff2(&build(&[1, 0xB6])).is_err()); // cut off value
    assert!(decode_woff2(&build(&[1])).is_err());
    assert!(decode_woff2(&build(&[63, b'A', b'B', b'C'])).is_err()); // cut off tag
    assert!(decode_woff2(&build(&[63, b'A', b'B', b'C', b'D', 54])).is_ok());
}

/// Identifies the face selected for `selected` by comparing outlines and shaping with `source`.
fn assert_selected_is(selected: &WebFont, desc_selected: &WebFaceDesc, source: &[u8]) {
    let ctx = FontContext::with_bundled_fonts();
    ctx.add_web_face(desc_selected.clone(), selected).unwrap();
    ctx.add_web_face(desc("Src"), &WebFont::parse(source.to_vec()).unwrap())
        .unwrap();
    let q = FontQuery {
        family: Family::SansSerif,
        weight: 400,
        italic: false,
    };
    let a = ctx.select_named(&q, &["Src"]);
    let b = ctx.select_named(&q, &[desc_selected.family.as_str()]);
    let n_glyphs = be16(table(&parse_sfnt(source), b"maxp"), 4) as u16;
    for gid in 0..n_glyphs {
        assert_eq!(
            ctx.glyph_outline(a, gid, 64.0),
            ctx.glyph_outline(b, gid, 64.0),
            "glyph {gid}"
        );
    }
    let text = "Hamburgefonts 0123 AVATAR fi";
    let (ra, rb) = (ctx.shape(a, 20.0, text), ctx.shape(b, 20.0, text));
    assert_eq!(ra.glyphs.len(), rb.glyphs.len());
    for (x, y) in ra.glyphs.iter().zip(&rb.glyphs) {
        assert_eq!(
            (x.glyph_id, x.x_advance, x.x_offset),
            (y.glyph_id, y.x_advance, y.x_offset)
        );
    }
}

fn desc_weight(family: &str, weight: (u16, u16)) -> WebFaceDesc {
    WebFaceDesc {
        weight,
        ..desc(family)
    }
}

#[test]
fn woff2_collections_decode_and_select_faces() {
    // Transformed collection: regular serif, bold sans, and a repeated serif sharing entries.
    let w = woff2_collection(&[SERIF, SANS_BOLD, SERIF], 0x0001_0000, true);
    let sfnt = decode_woff2(&w).expect("collection decodes");
    assert!(sfnt.starts_with(b"ttcf"));
    assert_eq!(be32(&sfnt, 4), 0x0001_0000);
    assert_eq!(be32(&sfnt, 8), 3);
    let font = WebFont::parse(w).expect("collection parses");
    assert_selected_is(&font, &desc_weight("Picked", (400, 400)), SERIF);
    assert_selected_is(&font, &desc_weight("Picked", (700, 700)), SANS_BOLD);
    // The decoded TTC parses the same way.
    let decoded = WebFont::parse(sfnt).expect("the rebuilt TTC parses");
    assert_selected_is(&decoded, &desc_weight("Picked", (400, 400)), SERIF);
    assert_selected_is(&decoded, &desc_weight("Picked", (700, 700)), SANS_BOLD);

    // Version 2.0 collection, and one with copied (null-transform) tables.
    let v2 = woff2_collection(&[SANS_BOLD, SERIF], 0x0002_0000, false);
    let font = WebFont::parse(v2).expect("v2 collection parses");
    assert_selected_is(&font, &desc_weight("Picked", (700, 700)), SANS_BOLD);
    assert_selected_is(&font, &desc_weight("Picked", (400, 400)), SERIF);
    let null = woff2_collection_null(&[MONO, SERIF, MONO], 0x0001_0000);
    let sfnt = decode_woff2(&null).expect("null-transform collection decodes");
    assert!(sfnt.starts_with(b"ttcf"));
    assert_eq!(be32(&sfnt, 8), 3);
    let font = WebFont::parse(null).expect("null-transform collection parses");
    assert_selected_is(&font, &desc_weight("Picked", (400, 400)), MONO);
}

#[test]
fn malformed_woff2_collections_fail_cleanly() {
    let good = woff2_collection(&[SERIF, SANS_BOLD], 0x0001_0000, true);
    for cut in [0, 1, 4, 20, 47, 48, good.len() / 2, good.len() - 1] {
        assert!(decode_woff2(&good[..cut]).is_err(), "cut {cut}");
    }
    let head = ent(b"head", 0, 54, None);
    let stream = vec![0u8; 54];
    let font = |indices: Vec<u32>| ([0, 1, 0, 0], indices);
    // Unknown collection version.
    let d = build_woff2_collection(
        std::slice::from_ref(&head),
        &stream,
        0x0003_0000,
        &[font(vec![0])],
    );
    assert_eq!(decode_woff2(&d), Err(WebFontError::UnsupportedFormat));
    // No faces, and more faces than the cap.
    let d = build_woff2_collection(std::slice::from_ref(&head), &stream, 0x0001_0000, &[]);
    assert_eq!(decode_woff2(&d), Err(WebFontError::BadContainer));
    let many: Vec<_> = (0..=MAX_COLLECTION_FACES).map(|_| font(vec![0])).collect();
    let d = build_woff2_collection(std::slice::from_ref(&head), &stream, 0x0001_0000, &many);
    assert_eq!(decode_woff2(&d), Err(WebFontError::BadContainer));
    // A table index out of range, a duplicate tag, and no tables for a face.
    let d = build_woff2_collection(
        std::slice::from_ref(&head),
        &stream,
        0x0001_0000,
        &[font(vec![1])],
    );
    assert_eq!(decode_woff2(&d), Err(WebFontError::BadContainer));
    let two_heads = [head.clone(), ent(b"head", 0, 54, None)];
    let d = build_woff2_collection(
        &two_heads,
        &[0u8; 108],
        0x0001_0000,
        &[([0, 1, 0, 0], vec![0, 1])],
    );
    assert_eq!(decode_woff2(&d), Err(WebFontError::BadContainer));
    let d = build_woff2_collection(
        std::slice::from_ref(&head),
        &stream,
        0x0001_0000,
        &[([0, 1, 0, 0], vec![])],
    );
    assert_eq!(decode_woff2(&d), Err(WebFontError::BadContainer));
    // A transformed glyf without its loca, and a transformed hmtx without maxp/hhea.
    let no_loca = [ent(b"glyf", 0, 10, Some(vec![0; 5]))];
    let d = build_woff2_collection(&no_loca, &[0; 5], 0x0001_0000, &[([0, 1, 0, 0], vec![0])]);
    assert_eq!(decode_woff2(&d), Err(WebFontError::BadContainer));
    let no_maxp = [ent(b"hmtx", 1, 4, Some(vec![0; 2]))];
    let d = build_woff2_collection(&no_maxp, &[0; 2], 0x0001_0000, &[([0, 1, 0, 0], vec![0])]);
    assert_eq!(decode_woff2(&d), Err(WebFontError::BadContainer));
    // Mutations never panic.
    let mut state = 0x9e37_79b9u32;
    for _ in 0..200 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let mut d = good.clone();
        let at = (state as usize) % d.len();
        d[at] ^= (state >> 8) as u8;
        let _ = decode_woff2(&d);
        let _ = WebFont::parse(d);
    }
}

#[test]
fn brotli_that_is_not_brotli_is_an_error() {
    let mut d = woff2_from(b"\0\x01\0\0", &[ent(b"head", 0, 54, None)], &[0; 54]);
    let at = d.len() - 8;
    for b in &mut d[at..] {
        *b = 0xFF;
    }
    let _ = decode_woff2(&d);
    // Noise as the whole stream, at several sizes.
    for n in [1usize, 2, 7, 100, 1000] {
        let mut x = 0x2545_F491u32;
        let stream: Vec<u8> = (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let mut d = woff2_from(b"\0\x01\0\0", &[ent(b"head", 0, 54, None)], &[0; 54]);
        let dir_end = 48 + 2;
        d.truncate(dir_end);
        d.extend_from_slice(&stream);
        d.resize(d.len().div_ceil(4) * 4, 0);
        let len = d.len() as u32;
        d[8..12].copy_from_slice(&len.to_be_bytes());
        d[20..24].copy_from_slice(&(stream.len() as u32).to_be_bytes());
        assert!(decode_woff2(&d).is_err(), "noise of {n} bytes");
    }
}
