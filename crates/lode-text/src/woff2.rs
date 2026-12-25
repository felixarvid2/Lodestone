//! WOFF 2.0 (W3C Recommendation, <https://www.w3.org/TR/WOFF2/>): the container is unpacked into
//! an `sfnt` that the font parser reads like any TrueType or OpenType file.
//!
//! A WOFF2 file is a 48-byte header, a table directory (UIntBase128 lengths, a one-byte tag
//! index into the 63 known tags), and one Brotli stream holding all table data back to back.
//! Tables are either copied (null transform) or reconstructed: `glyf` and `loca` from the
//! transformed `glyf` (§5.1: seven streams for contour counts, point counts, flags, coordinate
//! triplets, composite data, bounding boxes and instructions, plus the optional `overlapSimple`
//! bitmap) and `hmtx` with the left side bearings left out (§5.4). The output has its table
//! records sorted by tag, every table checksum recomputed and `head.checkSumAdjustment` set.
//!
//! The data is untrusted: every read is bounds checked and every length is checked before it is
//! used for an allocation. Caps: [`MAX_WEB_FONT_BYTES`] for the stream the Brotli decoder may
//! produce (read under the declared size plus one byte, so a compression bomb stops there) and
//! for the rebuilt `sfnt`, [`MAX_WOFF_TABLES`] tables, [`MAX_WOFF2_GLYPHS`] glyphs and
//! [`MAX_WOFF2_GLYPH_POINTS`] points in one glyph. Every violation is an error.
//!
//! Font collections (`ttcf` flavor): the Collection Directory names each face's flavor and the
//! directory entries of its tables; the rebuilt output is a TTC whose fonts share the rebuilt
//! table data (each face keeps its own `head` for its checksum adjustment). Table data is bounded
//! by [`MAX_WEB_FONT_BYTES`], the output by [`MAX_WEB_COLLECTION_BYTES`], a collection by
//! [`MAX_COLLECTION_FACES`] faces and [`MAX_WOFF_TABLES`] tables per face (at most
//! [`MAX_WOFF_TABLES`] × [`MAX_COLLECTION_FACES`] directory entries).
//!
//! Deliberate deviations: the metadata and private blocks are not read (only their offsets are
//! checked), `totalSfntSize` is only informational (the rebuilt size is what the cap applies to),
//! and collection versions other than 1.0 and 2.0 are refused.

use std::collections::HashMap;
use std::io::Read;

use crate::web::{
    MAX_COLLECTION_FACES, MAX_WEB_COLLECTION_BYTES, MAX_WEB_FONT_BYTES, MAX_WOFF_TABLES,
    WebFontError,
};

/// Most glyphs a transformed `glyf` may declare (the `numGlyphs` field is 16 bits).
pub const MAX_WOFF2_GLYPHS: usize = 65535;
/// Most points one simple glyph may have after reconstruction.
pub const MAX_WOFF2_GLYPH_POINTS: usize = 16384;

type Res<T> = Result<T, WebFontError>;
const BAD: WebFontError = WebFontError::BadContainer;

/// The 63 table tags a directory entry can name by index (WOFF2 §5.1, "Known Table Tags").
pub(crate) const KNOWN_TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm",
    b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern",
    b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC",
    b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar",
    b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty",
    b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

/// A bounds-checked reader over a byte slice.
struct Rd<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn new(d: &'a [u8]) -> Self {
        Rd { d, p: 0 }
    }
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.p.checked_add(n).ok_or(BAD)?;
        let s = self.d.get(self.p..end).ok_or(BAD)?;
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Res<u16> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn i16(&mut self) -> Res<i16> {
        Ok(self.u16()? as i16)
    }
    fn u32(&mut self) -> Res<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn is_empty(&self) -> bool {
        self.p == self.d.len()
    }
    /// `UIntBase128` (§6.1.1): at most 5 bytes, no leading zero group, value below 2^32.
    fn base128(&mut self) -> Res<u32> {
        let mut acc = 0u32;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 0 && b == 0x80 {
                return Err(BAD);
            }
            if acc & 0xFE00_0000 != 0 {
                return Err(BAD);
            }
            acc = (acc << 7) | u32::from(b & 0x7F);
            if b & 0x80 == 0 {
                return Ok(acc);
            }
        }
        Err(BAD)
    }
    /// `255UInt16` (§6.1.2).
    fn u255(&mut self) -> Res<u16> {
        match self.u8()? {
            253 => self.u16(),
            254 => Ok(506 + u16::from(self.u8()?)),
            255 => Ok(253 + u16::from(self.u8()?)),
            b => Ok(u16::from(b)),
        }
    }
}

struct Entry {
    tag: [u8; 4],
    /// Whether the table is stored transformed.
    transformed: bool,
    /// The table's length in the decoded sfnt as the directory declares it.
    orig: usize,
    /// Its length in the decompressed stream.
    len: usize,
}

/// Decodes a WOFF2 file into an `sfnt`.
pub fn decode_woff2(d: &[u8]) -> Result<Vec<u8>, WebFontError> {
    let mut r = Rd::new(d);
    if r.take(4)? != b"wOF2" {
        return Err(BAD);
    }
    let flavor = r.u32()?;
    let collection = flavor == u32::from_be_bytes(*b"ttcf");
    let length = r.u32()? as usize;
    let num_tables = usize::from(r.u16()?);
    let reserved = r.u16()?;
    let _total_sfnt = r.u32()?;
    let comp_len = r.u32()? as usize;
    let _version = r.u32()?;
    let meta_off = r.u32()? as usize;
    let meta_len = r.u32()? as usize;
    let _meta_orig = r.u32()?;
    let priv_off = r.u32()? as usize;
    let priv_len = r.u32()? as usize;
    let max_tables = if collection {
        MAX_WOFF_TABLES * MAX_COLLECTION_FACES
    } else {
        MAX_WOFF_TABLES
    };
    if length != d.len() || reserved != 0 || num_tables == 0 || num_tables > max_tables {
        return Err(BAD);
    }

    let mut entries: Vec<Entry> = Vec::with_capacity(num_tables);
    let (mut sum_len, mut sum_orig) = (0usize, 0usize);
    for _ in 0..num_tables {
        let flags = r.u8()?;
        let (index, version) = (usize::from(flags & 0x3F), flags >> 6);
        let tag: [u8; 4] = if index == 63 {
            r.take(4)?.try_into().map_err(|_| BAD)?
        } else {
            *KNOWN_TAGS[index]
        };
        let orig = r.base128()? as usize;
        // glyf and loca: version 0 is the transform, 3 the null transform. hmtx: version 1 is
        // the transform. Every other version, and every other table's, is reserved.
        let transformed = match (&tag, version) {
            (b"glyf" | b"loca", 0) | (b"hmtx", 1) => true,
            (b"glyf" | b"loca", 3) | (_, 0) => false,
            _ => return Err(BAD),
        };
        let len = if transformed {
            r.base128()? as usize
        } else {
            orig
        };
        sum_len = sum_len.checked_add(len).ok_or(BAD)?;
        sum_orig = sum_orig.checked_add(orig).ok_or(BAD)?;
        if sum_len > MAX_WEB_FONT_BYTES || sum_orig > MAX_WEB_FONT_BYTES {
            return Err(WebFontError::TooLarge);
        }
        entries.push(Entry {
            tag,
            transformed,
            orig,
            len,
        });
    }
    let mut collection_version = 0u32;
    let mut fonts: Option<Vec<CollFont>> = None;
    if collection {
        collection_version = r.u32()?;
        if collection_version != 0x0001_0000 && collection_version != 0x0002_0000 {
            return Err(WebFontError::UnsupportedFormat);
        }
        let count = usize::from(r.u255()?);
        if count == 0 || count > MAX_COLLECTION_FACES {
            return Err(BAD);
        }
        let mut list = Vec::with_capacity(count);
        for _ in 0..count {
            // WOFF2 §5.2 CollectionFontEntry: numTables, flavor, index[numTables].
            let nt = usize::from(r.u255()?);
            if nt == 0 || nt > MAX_WOFF_TABLES {
                return Err(BAD);
            }
            let font_flavor = r.u32()?;
            if matches!(&font_flavor.to_be_bytes(), b"ttcf" | b"wOFF" | b"wOF2") {
                return Err(BAD);
            }
            let mut indices: Vec<usize> = Vec::with_capacity(nt);
            for _ in 0..nt {
                let index = usize::from(r.u255()?);
                if index >= entries.len()
                    || indices
                        .iter()
                        .any(|&j| entries[j].tag == entries[index].tag)
                {
                    return Err(BAD);
                }
                indices.push(index);
            }
            list.push(CollFont {
                flavor: font_flavor,
                indices,
            });
        }
        fonts = Some(list);
    }
    let compressed = r.take(comp_len)?;
    if comp_len == 0 {
        return Err(BAD);
    }
    // The metadata and private blocks follow the compressed data; they are not read, but must
    // lie inside the file.
    for (off, len) in [(meta_off, meta_len), (priv_off, priv_len)] {
        if len != 0 && (off < r.p || off.checked_add(len).is_none_or(|e| e > d.len())) {
            return Err(BAD);
        }
    }

    // Brotli: read at most the expected size plus one byte, and demand exactly the expected size.
    let mut stream = Vec::new();
    let mut br = brotli_decompressor::Decompressor::new(compressed, 4096).take(sum_len as u64 + 1);
    br.read_to_end(&mut stream).map_err(|_| BAD)?;
    if stream.len() != sum_len {
        return Err(BAD);
    }

    // Slice the stream per table.
    let mut at = 0usize;
    let mut slices: Vec<&[u8]> = Vec::with_capacity(entries.len());
    for e in &entries {
        slices.push(&stream[at..at + e.len]);
        at += e.len;
    }
    if let Some(fonts) = fonts {
        return decode_collection(collection_version, &entries, &slices, &fonts);
    }
    let find = |tag: &[u8; 4]| entries.iter().position(|e| &e.tag == tag);

    // glyf and loca are transformed together, or not at all.
    let (gi, li) = (find(b"glyf"), find(b"loca"));
    let glyf_xform = gi.is_some_and(|i| entries[i].transformed);
    let loca_xform = li.is_some_and(|i| entries[i].transformed);
    if glyf_xform != loca_xform {
        return Err(BAD);
    }
    let rebuilt = if let (true, Some(gi), Some(li)) = (glyf_xform, gi, li) {
        // The transformed loca is empty: the offsets come out of the glyf transform.
        if entries[li].len != 0 {
            return Err(BAD);
        }
        Some(rebuild_glyf(slices[gi])?)
    } else {
        None
    };

    let mut tables: Vec<([u8; 4], Vec<u8>)> = Vec::with_capacity(entries.len());
    let mut out_total = 0usize;
    for (i, e) in entries.iter().enumerate() {
        let data = if !e.transformed {
            slices[i].to_vec()
        } else if &e.tag == b"glyf" {
            rebuilt.as_ref().ok_or(BAD)?.glyf.clone()
        } else if &e.tag == b"loca" {
            rebuilt.as_ref().ok_or(BAD)?.loca.clone()
        } else {
            // hmtx. It needs maxp (glyph count), hhea (metric count) and, when the left side
            // bearings are left out, the glyph bounding boxes of the transformed glyf.
            let raw = |t: &[u8; 4]| -> Res<&[u8]> {
                let k = find(t).ok_or(BAD)?;
                if entries[k].transformed {
                    return Err(BAD);
                }
                Ok(slices[k])
            };
            rebuild_hmtx(
                slices[i],
                raw(b"maxp")?,
                raw(b"hhea")?,
                rebuilt.as_ref().map(|g| g.x_min.as_slice()),
            )?
        };
        out_total = out_total.checked_add(data.len()).ok_or(BAD)?;
        if out_total > MAX_WEB_FONT_BYTES {
            return Err(WebFontError::TooLarge);
        }
        // For a table that is copied the directory's origLength is its size.
        if !e.transformed && data.len() != e.orig {
            return Err(BAD);
        }
        tables.push((e.tag, data));
    }
    write_sfnt(flavor, tables)
}

/// The tables rebuilt from a transformed `glyf`.
struct Rebuilt {
    glyf: Vec<u8>,
    loca: Vec<u8>,
    /// `xMin` of every glyph (0 for an empty one): the left side bearing `hmtx` may omit.
    x_min: Vec<i16>,
}

/// Bit `i` of a bit array, most significant bit first.
fn bit(bytes: &[u8], i: usize) -> bool {
    bytes
        .get(i >> 3)
        .is_some_and(|b| b & (0x80 >> (i & 7)) != 0)
}

/// Reads one point's delta from the coordinate stream (§5.2, "Triplet Encoding").
fn triplet(flag: u8, g: &mut Rd) -> Res<(i32, i32, bool)> {
    let on_curve = flag & 0x80 == 0;
    let f = i32::from(flag & 0x7F);
    // The low bit of `bit` selects the sign: set is positive.
    let sign = |bit: i32, v: i32| if bit & 1 != 0 { v } else { -v };
    let (dx, dy) = if f < 10 {
        (0, sign(f, ((f & 14) << 7) + i32::from(g.u8()?)))
    } else if f < 20 {
        (sign(f, (((f - 10) & 14) << 7) + i32::from(g.u8()?)), 0)
    } else if f < 84 {
        let (b0, b1) = (f - 20, i32::from(g.u8()?));
        (
            sign(f, 1 + (b0 & 0x30) + (b1 >> 4)),
            sign(f >> 1, 1 + ((b0 & 0x0C) << 2) + (b1 & 0x0F)),
        )
    } else if f < 120 {
        let b0 = f - 84;
        let (a, b) = (i32::from(g.u8()?), i32::from(g.u8()?));
        (
            sign(f, 1 + ((b0 / 12) << 8) + a),
            sign(f >> 1, 1 + (((b0 % 12) >> 2) << 8) + b),
        )
    } else if f < 124 {
        let (a, b, c) = (i32::from(g.u8()?), i32::from(g.u8()?), i32::from(g.u8()?));
        (
            sign(f, (a << 4) + (b >> 4)),
            sign(f >> 1, ((b & 0x0F) << 8) + c),
        )
    } else {
        let (dx, dy) = (i32::from(g.u16()?), i32::from(g.u16()?));
        (sign(f, dx), sign(f >> 1, dy))
    };
    Ok((dx, dy, on_curve))
}

fn put16(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}

/// Reconstructs `glyf` and `loca` from the transformed `glyf` table (§5.1).
fn rebuild_glyf(t: &[u8]) -> Res<Rebuilt> {
    let mut r = Rd::new(t);
    let reserved = r.u16()?;
    let option_flags = r.u16()?;
    if reserved != 0 || option_flags & !1 != 0 {
        return Err(BAD);
    }
    let n_glyphs = usize::from(r.u16()?);
    let index_format = r.u16()?;
    if index_format > 1 || n_glyphs > MAX_WOFF2_GLYPHS {
        return Err(BAD);
    }
    let mut sizes = [0usize; 7];
    for s in &mut sizes {
        *s = r.u32()? as usize;
    }
    let mut streams = Vec::with_capacity(7);
    for s in sizes {
        streams.push(Rd::new(r.take(s)?));
    }
    let overlap = if option_flags & 1 != 0 {
        Some(r.take(n_glyphs.div_ceil(8))?)
    } else {
        None
    };
    if !r.is_empty() {
        return Err(BAD);
    }
    let [
        mut n_contours,
        mut n_points,
        mut flags,
        mut glyph,
        mut composite,
        mut bbox,
        mut instr,
    ] = <[Rd; 7]>::try_from(streams).map_err(|_| BAD)?;
    let bbox_bitmap = bbox.take(4 * n_glyphs.div_ceil(32))?;

    let mut glyf: Vec<u8> = Vec::new();
    let mut offsets: Vec<u32> = Vec::with_capacity(n_glyphs + 1);
    let mut x_min = Vec::with_capacity(n_glyphs);
    for gid in 0..n_glyphs {
        offsets.push(u32::try_from(glyf.len()).map_err(|_| BAD)?);
        let nc = n_contours.i16()?;
        let explicit = bit(bbox_bitmap, gid);
        let start = glyf.len();
        match nc {
            0 => {
                // An empty glyph has no data and no bounding box.
                if explicit {
                    return Err(BAD);
                }
                x_min.push(0);
                continue;
            }
            1.. => {
                let nc = nc as usize;
                let mut end_pts: Vec<u16> = Vec::with_capacity(nc);
                let mut total = 0usize;
                for _ in 0..nc {
                    let k = usize::from(n_points.u255()?);
                    total += k;
                    if k == 0 {
                        return Err(BAD);
                    }
                    if total > MAX_WOFF2_GLYPH_POINTS {
                        return Err(WebFontError::TooLarge);
                    }
                    end_pts.push((total - 1) as u16);
                }
                let point_flags = flags.take(total)?;
                let mut pts: Vec<(i16, i16, bool)> = Vec::with_capacity(total);
                let (mut x, mut y) = (0i32, 0i32);
                for &f in point_flags {
                    let (dx, dy, on) = triplet(f, &mut glyph)?;
                    x += dx;
                    y += dy;
                    pts.push((
                        i16::try_from(x).map_err(|_| BAD)?,
                        i16::try_from(y).map_err(|_| BAD)?,
                        on,
                    ));
                }
                let n_instr = usize::from(glyph.u255()?);
                let instructions = instr.take(n_instr)?;
                let bb = if explicit {
                    [bbox.i16()?, bbox.i16()?, bbox.i16()?, bbox.i16()?]
                } else {
                    let xs = pts.iter().map(|p| p.0);
                    let ys = pts.iter().map(|p| p.1);
                    [
                        xs.clone().min().unwrap_or(0),
                        ys.clone().min().unwrap_or(0),
                        xs.max().unwrap_or(0),
                        ys.max().unwrap_or(0),
                    ]
                };
                put16(&mut glyf, nc as i16);
                for v in bb {
                    put16(&mut glyf, v);
                }
                for e in &end_pts {
                    glyf.extend_from_slice(&e.to_be_bytes());
                }
                glyf.extend_from_slice(&(n_instr as u16).to_be_bytes());
                glyf.extend_from_slice(instructions);
                let overlap_first = overlap.is_some_and(|o| bit(o, gid));
                write_simple_points(&mut glyf, &pts, overlap_first);
                x_min.push(bb[0]);
            }
            -1 => {
                // A composite glyph always carries an explicit bounding box.
                if !explicit {
                    return Err(BAD);
                }
                let bb = [bbox.i16()?, bbox.i16()?, bbox.i16()?, bbox.i16()?];
                put16(&mut glyf, -1);
                for v in bb {
                    put16(&mut glyf, v);
                }
                let mut have_instr = false;
                loop {
                    let cflags = composite.u16()?;
                    let mut len = 2 + if cflags & 0x0001 != 0 { 4 } else { 2 };
                    len += match (
                        cflags & 0x0008 != 0,
                        cflags & 0x0040 != 0,
                        cflags & 0x0080 != 0,
                    ) {
                        (true, _, _) => 2,
                        (_, true, _) => 4,
                        (_, _, true) => 8,
                        _ => 0,
                    };
                    glyf.extend_from_slice(&cflags.to_be_bytes());
                    glyf.extend_from_slice(composite.take(len)?);
                    have_instr |= cflags & 0x0100 != 0;
                    if cflags & 0x0020 == 0 {
                        break;
                    }
                }
                if have_instr {
                    let n_instr = usize::from(glyph.u255()?);
                    glyf.extend_from_slice(&(n_instr as u16).to_be_bytes());
                    glyf.extend_from_slice(instr.take(n_instr)?);
                }
                x_min.push(bb[0]);
            }
            _ => return Err(BAD),
        }
        // Every glyph starts on a 4-byte boundary, so `loca` is valid in either format.
        while !(glyf.len() - start).is_multiple_of(4) {
            glyf.push(0);
        }
        if glyf.len() > MAX_WEB_FONT_BYTES {
            return Err(WebFontError::TooLarge);
        }
    }
    offsets.push(u32::try_from(glyf.len()).map_err(|_| BAD)?);
    let mut loca = Vec::new();
    for &o in &offsets {
        if index_format == 0 {
            loca.extend_from_slice(&u16::try_from(o / 2).map_err(|_| BAD)?.to_be_bytes());
        } else {
            loca.extend_from_slice(&o.to_be_bytes());
        }
    }
    Ok(Rebuilt { glyf, loca, x_min })
}

/// Appends the flags and coordinates of a simple glyph (`glyf` spec), repeating equal flags.
fn write_simple_points(out: &mut Vec<u8>, pts: &[(i16, i16, bool)], overlap_first: bool) {
    let (mut fl, mut xs, mut ys) = (Vec::new(), Vec::new(), Vec::new());
    let (mut px, mut py) = (0i32, 0i32);
    for (i, &(x, y, on)) in pts.iter().enumerate() {
        let (dx, dy) = (i32::from(x) - px, i32::from(y) - py);
        (px, py) = (i32::from(x), i32::from(y));
        let mut f = u8::from(on);
        if i == 0 && overlap_first {
            f |= 0x40;
        }
        for (d, short, same, buf) in [(dx, 0x02, 0x10, &mut xs), (dy, 0x04, 0x20, &mut ys)] {
            if d == 0 {
                f |= same;
            } else if d.abs() <= 255 {
                f |= short | if d > 0 { same } else { 0 };
                buf.push(d.unsigned_abs() as u8);
            } else {
                buf.extend_from_slice(&(d as i16).to_be_bytes());
            }
        }
        fl.push(f);
    }
    let mut i = 0;
    while i < fl.len() {
        let run = fl[i..]
            .iter()
            .take(256)
            .take_while(|&&f| f == fl[i])
            .count();
        if run > 1 {
            out.push(fl[i] | 0x08);
            out.push((run - 1) as u8);
        } else {
            out.push(fl[i]);
        }
        i += run;
    }
    out.extend_from_slice(&xs);
    out.extend_from_slice(&ys);
}

/// Rebuilds `hmtx` from its transform (§5.4): the advance widths, then the left side bearings
/// of the proportional and monospaced glyphs unless a flag says they equal the glyph's `xMin`.
fn rebuild_hmtx(t: &[u8], maxp: &[u8], hhea: &[u8], x_min: Option<&[i16]>) -> Res<Vec<u8>> {
    let be16 = |d: &[u8], at: usize| -> Res<usize> {
        let b = d.get(at..at + 2).ok_or(BAD)?;
        Ok(usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let n_glyphs = be16(maxp, 4)?;
    let n_metrics = be16(hhea, 34)?;
    if n_metrics == 0 || n_metrics > n_glyphs {
        return Err(BAD);
    }
    let mut r = Rd::new(t);
    let flags = r.u8()?;
    if flags & 0xFC != 0 {
        return Err(BAD);
    }
    let advances = r.take(2 * n_metrics)?;
    let mut lsbs = Vec::with_capacity(n_glyphs);
    for gid in 0..n_glyphs {
        let omitted = flags & if gid < n_metrics { 1 } else { 2 } != 0;
        lsbs.push(if omitted {
            x_min.and_then(|x| x.get(gid)).copied().ok_or(BAD)?
        } else {
            r.i16()?
        });
    }
    if !r.is_empty() {
        return Err(BAD);
    }
    let mut out = Vec::with_capacity(4 * n_metrics + 2 * (n_glyphs - n_metrics));
    for (gid, &lsb) in lsbs.iter().enumerate() {
        if gid < n_metrics {
            out.extend_from_slice(&advances[2 * gid..2 * gid + 2]);
        }
        put16(&mut out, lsb);
    }
    Ok(out)
}

fn checksum(d: &[u8]) -> u32 {
    let mut sum = 0u32;
    for c in d.chunks(4) {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        sum = sum.wrapping_add(u32::from_be_bytes(w));
    }
    sum
}

/// Writes the `sfnt`: offset table, records sorted by tag with checksums, the tables padded to 4
/// bytes, and `head.checkSumAdjustment`.
fn write_sfnt(flavor: u32, mut tables: Vec<([u8; 4], Vec<u8>)>) -> Res<Vec<u8>> {
    tables.sort_by_key(|t| t.0);
    if tables.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(BAD);
    }
    let n = tables.len();
    let mut entry_selector = 0u16;
    while (1usize << (entry_selector + 1)) <= n {
        entry_selector += 1;
    }
    let search_range = (1u16 << entry_selector) * 16;
    let mut out = Vec::new();
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&(n as u16 * 16 - search_range).to_be_bytes());
    let mut offset = 12 + 16 * n;
    let mut head_at = None;
    for (tag, data) in &mut tables {
        if tag == b"head" {
            if data.len() < 12 {
                return Err(BAD);
            }
            // The adjustment is zero while the checksums are computed.
            data[8..12].fill(0);
            head_at = Some(offset);
        }
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&u32::try_from(offset).map_err(|_| BAD)?.to_be_bytes());
        out.extend_from_slice(&u32::try_from(data.len()).map_err(|_| BAD)?.to_be_bytes());
        offset = offset.checked_add(data.len().div_ceil(4) * 4).ok_or(BAD)?;
    }
    if offset > MAX_WEB_FONT_BYTES + 12 + 16 * MAX_WOFF_TABLES + 4 * MAX_WOFF_TABLES {
        return Err(WebFontError::TooLarge);
    }
    out.reserve(offset - out.len());
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    if let Some(at) = head_at {
        let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[at + 8..at + 12].copy_from_slice(&adjust.to_be_bytes());
    }
    Ok(out)
}

/// One face of a WOFF2 collection: its sfnt flavor and the directory entries it uses.
struct CollFont {
    flavor: u32,
    indices: Vec<usize>,
}

/// Rebuilt table data slots shared by the fonts of a collection.
struct Slots {
    data: Vec<Vec<u8>>,
    bytes: usize,
}

impl Slots {
    fn add(&mut self, data: Vec<u8>) -> Res<usize> {
        self.bytes = self
            .bytes
            .checked_add(data.len())
            .ok_or(WebFontError::TooLarge)?;
        if self.bytes > MAX_WEB_FONT_BYTES {
            return Err(WebFontError::TooLarge);
        }
        self.data.push(data);
        Ok(self.data.len() - 1)
    }
}

struct RebuiltSlot {
    x_min: Vec<i16>,
    glyf: usize,
    loca: usize,
}

fn checked_slice<'a>(i: usize, entries: &[Entry], slices: &'a [&'a [u8]]) -> Res<&'a [u8]> {
    if entries[i].transformed || slices[i].len() != entries[i].orig {
        return Err(BAD);
    }
    Ok(slices[i])
}

/// Rebuilds a WOFF2 collection into a TTC (WOFF2 §5.2, §5.3).
fn decode_collection(
    version: u32,
    entries: &[Entry],
    slices: &[&[u8]],
    fonts: &[CollFont],
) -> Res<Vec<u8>> {
    let mut slots = Slots {
        data: Vec::new(),
        bytes: 0,
    };
    let mut copied: Vec<Option<usize>> = vec![None; entries.len()];
    let mut rebuilt: HashMap<usize, RebuiltSlot> = HashMap::new();
    let mut font_tables: Vec<Vec<([u8; 4], usize)>> = Vec::with_capacity(fonts.len());
    let mut head_slots: Vec<Option<usize>> = Vec::with_capacity(fonts.len());
    for font in fonts {
        let find = |tag: &[u8; 4]| {
            font.indices
                .iter()
                .copied()
                .find(|&i| &entries[i].tag == tag)
        };
        let gi = find(b"glyf");
        let li = find(b"loca");
        let glyf_xform = gi.is_some_and(|i| entries[i].transformed);
        let loca_xform = li.is_some_and(|i| entries[i].transformed);
        if glyf_xform != loca_xform {
            return Err(BAD);
        }
        let rebuilt_glyf = if glyf_xform {
            let gi = gi.ok_or(BAD)?;
            let li = li.ok_or(BAD)?;
            if entries[li].len != 0 {
                return Err(BAD);
            }
            if let std::collections::hash_map::Entry::Vacant(e) = rebuilt.entry(gi) {
                let r = rebuild_glyf(slices[gi])?;
                let glyf = slots.add(r.glyf)?;
                let loca = slots.add(r.loca)?;
                e.insert(RebuiltSlot {
                    x_min: r.x_min,
                    glyf,
                    loca,
                });
            }
            Some(gi)
        } else {
            None
        };
        let mut tables = Vec::with_capacity(font.indices.len());
        let mut head = None;
        for &i in &font.indices {
            let e = &entries[i];
            let slot = if !e.transformed {
                if &e.tag == b"head" {
                    if slices[i].len() != e.orig || slices[i].len() < 12 {
                        return Err(BAD);
                    }
                    let mut data = slices[i].to_vec();
                    data[8..12].fill(0);
                    let s = slots.add(data)?;
                    head = Some(s);
                    s
                } else if let Some(s) = copied[i] {
                    s
                } else {
                    if slices[i].len() != e.orig {
                        return Err(BAD);
                    }
                    let s = slots.add(slices[i].to_vec())?;
                    copied[i] = Some(s);
                    s
                }
            } else if &e.tag == b"glyf" {
                let gi = rebuilt_glyf.ok_or(BAD)?;
                rebuilt.get(&gi).ok_or(BAD)?.glyf
            } else if &e.tag == b"loca" {
                let gi = rebuilt_glyf.ok_or(BAD)?;
                rebuilt.get(&gi).ok_or(BAD)?.loca
            } else {
                let maxp = find(b"maxp").ok_or(BAD)?;
                let hhea = find(b"hhea").ok_or(BAD)?;
                let maxp_data = checked_slice(maxp, entries, slices)?;
                let hhea_data = checked_slice(hhea, entries, slices)?;
                let data = {
                    let x_min = match rebuilt_glyf {
                        Some(gi) => Some(rebuilt.get(&gi).ok_or(BAD)?.x_min.as_slice()),
                        None => None,
                    };
                    rebuild_hmtx(slices[i], maxp_data, hhea_data, x_min)?
                };
                slots.add(data)?
            };
            tables.push((e.tag, slot));
        }
        tables.sort_by_key(|t| t.0);
        font_tables.push(tables);
        head_slots.push(head);
    }
    write_ttc(version, fonts, &font_tables, &head_slots, &mut slots)
}

/// Writes the reconstructed TTC: header, per-font offset tables and directories, then the shared
/// table data on 4-byte boundaries. Every face keeps its own `head` copy so its checksum
/// adjustment can be computed independently.
fn write_ttc(
    version: u32,
    fonts: &[CollFont],
    font_tables: &[Vec<([u8; 4], usize)>],
    head_slots: &[Option<usize>],
    slots: &mut Slots,
) -> Res<Vec<u8>> {
    let n_fonts = fonts.len();
    let header_len = 12 + 4 * n_fonts + if version == 0x0002_0000 { 12 } else { 0 };
    let mut dir_offsets = Vec::with_capacity(n_fonts);
    let mut at = header_len;
    for tables in font_tables {
        dir_offsets.push(u32::try_from(at).map_err(|_| BAD)?);
        at = at
            .checked_add(12 + 16 * tables.len())
            .ok_or(WebFontError::TooLarge)?;
    }
    let mut data_offsets = Vec::with_capacity(slots.data.len());
    for data in &slots.data {
        at = at.checked_add(3).ok_or(WebFontError::TooLarge)? & !3;
        data_offsets.push(u32::try_from(at).map_err(|_| BAD)?);
        at = at.checked_add(data.len()).ok_or(WebFontError::TooLarge)?;
        if at > MAX_WEB_COLLECTION_BYTES {
            return Err(WebFontError::TooLarge);
        }
    }
    let output_len = at.div_ceil(4) * 4;
    if output_len > MAX_WEB_COLLECTION_BYTES {
        return Err(WebFontError::TooLarge);
    }
    let mut dirs: Vec<Vec<u8>> = Vec::with_capacity(n_fonts);
    for (fi, tables) in font_tables.iter().enumerate() {
        let n = tables.len();
        let mut entry_selector = 0u16;
        while (1usize << (entry_selector + 1)) <= n {
            entry_selector += 1;
        }
        let search_range = (1u16 << entry_selector) * 16;
        let range_shift = n as u16 * 16 - search_range;
        let mut dir = Vec::with_capacity(12 + 16 * n);
        dir.extend_from_slice(&fonts[fi].flavor.to_be_bytes());
        dir.extend_from_slice(&(n as u16).to_be_bytes());
        dir.extend_from_slice(&search_range.to_be_bytes());
        dir.extend_from_slice(&entry_selector.to_be_bytes());
        dir.extend_from_slice(&range_shift.to_be_bytes());
        for (tag, slot) in tables {
            let data = &slots.data[*slot];
            dir.extend_from_slice(tag);
            dir.extend_from_slice(&checksum(data).to_be_bytes());
            dir.extend_from_slice(&data_offsets[*slot].to_be_bytes());
            dir.extend_from_slice(&u32::try_from(data.len()).map_err(|_| BAD)?.to_be_bytes());
        }
        dirs.push(dir);
    }
    for fi in 0..n_fonts {
        let Some(head) = head_slots[fi] else {
            continue;
        };
        let mut sum = checksum(&dirs[fi]);
        for &(_, slot) in &font_tables[fi] {
            sum = sum.wrapping_add(checksum(&slots.data[slot]));
        }
        let adjust = 0xB1B0_AFBAu32.wrapping_sub(sum);
        slots.data[head][8..12].copy_from_slice(&adjust.to_be_bytes());
    }
    let mut out = Vec::with_capacity(output_len);
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&version.to_be_bytes());
    out.extend_from_slice(&(n_fonts as u32).to_be_bytes());
    for o in &dir_offsets {
        out.extend_from_slice(&o.to_be_bytes());
    }
    if version == 0x0002_0000 {
        out.extend_from_slice(&[0u8; 12]);
    }
    for dir in &dirs {
        out.extend_from_slice(dir);
    }
    for (i, data) in slots.data.iter().enumerate() {
        let target = data_offsets[i] as usize;
        if out.len() < target {
            out.resize(target, 0);
        }
        out.extend_from_slice(data);
    }
    out.resize(output_len, 0);
    if out.len() > MAX_WEB_COLLECTION_BYTES {
        return Err(WebFontError::TooLarge);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base128_follows_the_spec() {
        let read = |b: &[u8]| Rd::new(b).base128();
        assert_eq!(read(&[0x3F]), Ok(63));
        assert_eq!(read(&[0x85, 0x07]), Ok(647));
        assert_eq!(read(&[0x81, 0x00]), Ok(128));
        assert_eq!(read(&[0x8F, 0xFF, 0xFF, 0xFF, 0x7F]), Ok(u32::MAX));
        // A leading zero group, a sixth byte, an overflow and a cut-off value are errors.
        assert_eq!(read(&[0x80, 0x01]), Err(BAD));
        assert_eq!(read(&[0x81, 0x81, 0x81, 0x81, 0x81, 0x01]), Err(BAD));
        assert_eq!(read(&[0x90, 0x80, 0x80, 0x80, 0x00]), Err(BAD));
        assert_eq!(read(&[0xFF, 0xFF, 0xFF, 0xFF, 0x7F]), Err(BAD));
        assert_eq!(read(&[0x81]), Err(BAD));
        assert_eq!(read(&[]), Err(BAD));
    }

    #[test]
    fn u255_follows_the_spec() {
        let read = |b: &[u8]| Rd::new(b).u255();
        assert_eq!(read(&[0]), Ok(0));
        assert_eq!(read(&[252]), Ok(252));
        assert_eq!(read(&[255, 0]), Ok(253));
        assert_eq!(read(&[255, 252]), Ok(505));
        assert_eq!(read(&[254, 0]), Ok(506));
        assert_eq!(read(&[254, 255]), Ok(761));
        assert_eq!(read(&[253, 0x12, 0x34]), Ok(0x1234));
        assert_eq!(read(&[253, 0x12]), Err(BAD));
        assert_eq!(read(&[254]), Err(BAD));
    }

    #[test]
    fn triplets_decode_to_the_known_values() {
        let t = |flag: u8, bytes: &[u8]| {
            let mut r = Rd::new(bytes);
            let v = triplet(flag, &mut r).unwrap();
            assert!(r.is_empty(), "flag {flag} left bytes");
            v
        };
        assert_eq!(t(1, &[100]), (0, 100, true));
        assert_eq!(t(0, &[100]), (0, -100, true));
        assert_eq!(t(9, &[5]), (0, 1029, true));
        assert_eq!(t(11, &[50]), (50, 0, true));
        assert_eq!(t(10, &[50]), (-50, 0, true));
        assert_eq!(t(0x80 | 21, &[0x35]), (4, -6, false));
        assert_eq!(t(103, &[2, 3]), (259, 260, true));
        assert_eq!(t(122, &[0x12, 0x34, 0x56]), (-291, 1110, true));
        assert_eq!(t(127, &[1, 2, 3, 4]), (258, 772, true));
        assert_eq!(t(124, &[1, 2, 3, 4]), (-258, -772, true));
        // Missing bytes are an error.
        assert!(triplet(127, &mut Rd::new(&[1, 2, 3])).is_err());
    }

    #[test]
    fn known_tag_indices_match_the_spec() {
        for (i, tag) in [
            (0, b"cmap"),
            (1, b"head"),
            (3, b"hmtx"),
            (10, b"glyf"),
            (11, b"loca"),
            (13, b"CFF "),
            (36, b"SVG "),
            (47, b"fvar"),
            (62, b"Sill"),
        ] {
            assert_eq!(KNOWN_TAGS[i], tag);
        }
    }
}
