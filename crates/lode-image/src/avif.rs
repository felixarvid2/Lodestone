//! AVIF still images: the HEIF container (ISO/IEC 14496-12 boxes and ISO/IEC 23008-12 items)
//! around AV1 data, and the step from YUV planes to premultiplied RGBA8. `lode-av1` decodes the
//! AV1.
//!
//! Shown: the primary item, either one AV1 picture or a `grid` of them, with its alpha item,
//! `clap`, `irot` and `imir`. An image sequence (`avis`) is its primary item only. ICC profiles
//! are ignored as for the other formats.

use lode_av1::{Limits, Picture, Plane};

use crate::{DecodedImage, ImageError, ImageLimits, Orientation, transform};

/// Bounds on what a file can make the parser hold.
const MAX_BOXES: usize = 4096;
const MAX_ITEMS: usize = 1024;
const MAX_EXTENTS: usize = 4096;
const MAX_GRID_CELLS: usize = 256;

/// The brands of the file type box that mark an AV1 image.
pub(crate) fn is_avif(bytes: &[u8]) -> bool {
    let Some((kind, body)) = Boxes::new(bytes).next() else {
        // A file type box cut short is still recognisably one.
        return false;
    };
    kind == *b"ftyp"
        && body
            .chunks_exact(4)
            .enumerate()
            // The second word is the version, not a brand.
            .any(|(i, b)| i != 1 && matches!(b, b"avif" | b"avis"))
}

fn corrupt(what: &str) -> ImageError {
    ImageError::Corrupt(format!("AVIF: {what}"))
}

/// The boxes that follow each other in a slice: (type, contents).
struct Boxes<'a> {
    data: &'a [u8],
    left: usize,
}

impl<'a> Boxes<'a> {
    fn new(data: &'a [u8]) -> Self {
        Boxes {
            data,
            left: MAX_BOXES,
        }
    }
}

impl<'a> Iterator for Boxes<'a> {
    type Item = ([u8; 4], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        self.left = self.left.checked_sub(1)?;
        let mut r = Reader(self.data);
        let size = r.u32()?;
        let kind = r.four()?;
        let (size, header) = match size {
            0 => (self.data.len() as u64, 8),
            1 => (r.u64()?, 16),
            n => (u64::from(n), 8),
        };
        let size = usize::try_from(size).ok()?;
        let body = self.data.get(header..size)?;
        self.data = &self.data[size..];
        Some((kind, body))
    }
}

/// Big-endian fields, `None` past the end.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    /// An unsigned integer of `n` bytes, at most 8; none reads as zero.
    fn int(&mut self, n: usize) -> Option<u64> {
        if n > 8 {
            return None;
        }
        Some(
            self.bytes(n)?
                .iter()
                .fold(0, |v, &b| (v << 8) | u64::from(b)),
        )
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.int(2).map(|v| v as u16)
    }

    fn u32(&mut self) -> Option<u32> {
        self.int(4).map(|v| v as u32)
    }

    fn u64(&mut self) -> Option<u64> {
        self.int(8)
    }

    fn four(&mut self) -> Option<[u8; 4]> {
        self.bytes(4)?.try_into().ok()
    }

    /// The version and flags of a full box.
    fn version(&mut self) -> Option<(u8, u32)> {
        let v = self.u32()?;
        Some(((v >> 24) as u8, v & 0xff_ffff))
    }
}

#[derive(Default)]
struct Location {
    /// 0: offsets into the file, 1: into the `idat` box.
    method: u8,
    /// (offset, length); a length of zero means to the end.
    extents: Vec<(u64, u64)>,
}

#[derive(Default)]
struct Item {
    id: u32,
    kind: [u8; 4],
    location: Option<Location>,
    /// Indices into the properties, in the order they are associated.
    properties: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Colour {
    matrix: u16,
    full_range: bool,
}

#[derive(Clone, Copy)]
enum Property {
    Size(u32, u32),
    Colour(Colour),
    Rotate(u8),
    Mirror(u8),
    Clean([u32; 8]),
    Alpha,
    Other,
}

struct Reference {
    kind: [u8; 4],
    from: u32,
    to: Vec<u32>,
}

#[derive(Default)]
struct Container<'a> {
    file: &'a [u8],
    idat: &'a [u8],
    primary: u32,
    items: Vec<Item>,
    properties: Vec<Property>,
    references: Vec<Reference>,
}

impl<'a> Container<'a> {
    fn parse(file: &'a [u8]) -> Result<Self, ImageError> {
        let meta = Boxes::new(file)
            .find(|(k, _)| k == b"meta")
            .ok_or_else(|| corrupt("no meta box"))?
            .1;
        let mut c = Container {
            file,
            ..Container::default()
        };
        // meta is a full box.
        let children = meta.get(4..).ok_or_else(|| corrupt("empty meta box"))?;
        let mut locations = Vec::new();
        let mut associations = Vec::new();
        for (kind, body) in Boxes::new(children) {
            let parsed = match &kind {
                b"pitm" => c.primary_item(body),
                b"iinf" => c.item_info(body),
                b"iloc" => item_locations(body, &mut locations),
                b"iref" => c.item_references(body),
                b"iprp" => c.item_properties(body, &mut associations),
                b"idat" => {
                    c.idat = body;
                    Some(())
                }
                _ => Some(()),
            };
            parsed.ok_or_else(|| corrupt("bad box in meta"))?;
        }
        for (id, location) in locations {
            if let Some(item) = c.items.iter_mut().find(|i| i.id == id) {
                item.location = Some(location);
            }
        }
        for (id, property) in associations {
            if let Some(item) = c.items.iter_mut().find(|i| i.id == id)
                && item.properties.len() < 64
            {
                item.properties.push(property);
            }
        }
        Ok(c)
    }

    fn primary_item(&mut self, body: &[u8]) -> Option<()> {
        let mut r = Reader(body);
        let (version, _) = r.version()?;
        self.primary = if version == 0 {
            u32::from(r.u16()?)
        } else {
            r.u32()?
        };
        Some(())
    }

    fn item_info(&mut self, body: &[u8]) -> Option<()> {
        let mut r = Reader(body);
        let (version, _) = r.version()?;
        r.bytes(if version == 0 { 2 } else { 4 })?;
        for (kind, entry) in Boxes::new(r.0) {
            if &kind != b"infe" {
                continue;
            }
            let mut r = Reader(entry);
            let (version, _) = r.version()?;
            if version < 2 {
                continue;
            }
            let id = if version == 2 {
                u32::from(r.u16()?)
            } else {
                r.u32()?
            };
            r.u16()?; // protection
            let kind = r.four()?;
            if self.items.len() >= MAX_ITEMS {
                return None;
            }
            self.items.push(Item {
                id,
                kind,
                ..Item::default()
            });
        }
        Some(())
    }

    fn item_references(&mut self, body: &[u8]) -> Option<()> {
        let mut r = Reader(body);
        let (version, _) = r.version()?;
        let id_len = if version == 0 { 2 } else { 4 };
        for (kind, body) in Boxes::new(r.0) {
            let mut r = Reader(body);
            let from = r.int(id_len)? as u32;
            let count = usize::from(r.u16()?);
            if count > MAX_ITEMS || self.references.len() >= MAX_ITEMS {
                return None;
            }
            let to = (0..count)
                .map(|_| r.int(id_len).map(|v| v as u32))
                .collect::<Option<_>>()?;
            self.references.push(Reference { kind, from, to });
        }
        Some(())
    }

    fn item_properties(&mut self, body: &[u8], out: &mut Vec<(u32, usize)>) -> Option<()> {
        for (kind, body) in Boxes::new(body) {
            match &kind {
                b"ipco" => {
                    self.properties
                        .extend(Boxes::new(body).map(|(k, b)| property(k, b)));
                }
                b"ipma" => {
                    let mut r = Reader(body);
                    let (version, flags) = r.version()?;
                    let entries = r.u32()?;
                    for _ in 0..entries {
                        let id = r.int(if version < 1 { 2 } else { 4 })? as u32;
                        for _ in 0..r.u8()? {
                            let index = if flags & 1 != 0 {
                                r.u16()? & 0x7fff
                            } else {
                                u16::from(r.u8()? & 0x7f)
                            };
                            // Indices count from one; zero is no property.
                            if let Some(index) = usize::from(index).checked_sub(1) {
                                if out.len() >= MAX_ITEMS * 16 {
                                    return None;
                                }
                                out.push((id, index));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Some(())
    }

    fn item(&self, id: u32) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    fn properties_of<'s>(&'s self, item: &'s Item) -> impl Iterator<Item = Property> + 's {
        item.properties
            .iter()
            .filter_map(|&i| self.properties.get(i).copied())
    }

    /// The item's bytes; they are borrowed unless they lie in several pieces.
    fn data(&self, item: &Item, limit: u64) -> Result<std::borrow::Cow<'a, [u8]>, ImageError> {
        let location = item
            .location
            .as_ref()
            .ok_or_else(|| corrupt("item without location"))?;
        let source = match location.method {
            0 => self.file,
            1 => self.idat,
            _ => return Err(ImageError::UnsupportedFormat),
        };
        let piece = |&(offset, length): &(u64, u64)| {
            let start = usize::try_from(offset).ok()?;
            let rest = source.get(start..)?;
            if length == 0 {
                Some(rest)
            } else {
                rest.get(..usize::try_from(length).ok()?)
            }
        };
        let outside = || corrupt("item data outside the file");
        if let [extent] = location.extents[..] {
            return Ok(piece(&extent).ok_or_else(outside)?.into());
        }
        let mut data = Vec::new();
        for extent in &location.extents {
            let piece = piece(extent).ok_or_else(outside)?;
            // Extents may repeat one another.
            if (data.len() + piece.len()) as u64 > limit {
                return Err(ImageError::EncodedTooLarge { limit });
            }
            data.extend_from_slice(piece);
        }
        Ok(data.into())
    }

    /// The alpha item of `master` and whether the colours are already multiplied by it.
    fn alpha_of(&self, master: u32) -> Option<(&Item, bool)> {
        let alpha = self
            .references
            .iter()
            .filter(|r| &r.kind == b"auxl" && r.to.contains(&master))
            .filter_map(|r| self.item(r.from))
            .find(|i| self.properties_of(i).any(|p| matches!(p, Property::Alpha)))?;
        let premultiplied = self
            .references
            .iter()
            .any(|r| &r.kind == b"prem" && r.from == master && r.to.contains(&alpha.id));
        Some((alpha, premultiplied))
    }
}

fn item_locations(body: &[u8], out: &mut Vec<(u32, Location)>) -> Option<()> {
    let mut r = Reader(body);
    let (version, _) = r.version()?;
    if version > 2 {
        return None;
    }
    let sizes = r.u8()?;
    let (offset_size, length_size) = (usize::from(sizes >> 4), usize::from(sizes & 15));
    let sizes = r.u8()?;
    let base_size = usize::from(sizes >> 4);
    let index_size = if version == 0 {
        0
    } else {
        usize::from(sizes & 15)
    };
    let id_size = if version < 2 { 2 } else { 4 };
    let count = r.int(id_size)?;
    if count > MAX_ITEMS as u64 {
        return None;
    }
    let mut extents_left = MAX_EXTENTS;
    for _ in 0..count {
        let id = r.int(id_size)? as u32;
        let method = if version == 0 {
            0
        } else {
            (r.u16()? & 15) as u8
        };
        r.u16()?; // data reference index
        let base = r.int(base_size)?;
        let n = usize::from(r.u16()?);
        extents_left = extents_left.checked_sub(n)?;
        let mut extents = Vec::with_capacity(n);
        for _ in 0..n {
            r.int(index_size)?;
            let offset = base.checked_add(r.int(offset_size)?)?;
            extents.push((offset, r.int(length_size)?));
        }
        out.push((id, Location { method, extents }));
    }
    Some(())
}

/// One property of `ipco`; a malformed one counts as unknown.
fn property(kind: [u8; 4], body: &[u8]) -> Property {
    let mut r = Reader(body);
    let parsed = match &kind {
        b"ispe" => (|| {
            r.version()?;
            Some(Property::Size(r.u32()?, r.u32()?))
        })(),
        b"colr" => (|| {
            if &r.four()? != b"nclx" {
                return None;
            }
            r.u32()?; // primaries, transfer
            Some(Property::Colour(Colour {
                matrix: r.u16()?,
                full_range: r.u8()? & 0x80 != 0,
            }))
        })(),
        b"irot" => r.u8().map(|v| Property::Rotate(v & 3)),
        b"imir" => r.u8().map(|v| Property::Mirror(v & 1)),
        b"clap" => (|| {
            let mut v = [0; 8];
            for v in &mut v {
                *v = r.u32()?;
            }
            Some(Property::Clean(v))
        })(),
        b"auxC" => (|| {
            r.version()?;
            let name = r.0.split(|&b| b == 0).next()?;
            (name == b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha"
                || name == b"urn:mpeg:hevc:2015:auxid:1")
                .then_some(Property::Alpha)
        })(),
        _ => None,
    };
    parsed.unwrap_or(Property::Other)
}

/// The layout of a `grid` item.
struct Grid {
    rows: usize,
    cols: usize,
    width: u32,
    height: u32,
}

fn parse_grid(data: &[u8]) -> Option<Grid> {
    let mut r = Reader(data);
    if r.u8()? != 0 {
        return None;
    }
    let field = if r.u8()? & 1 != 0 { 4 } else { 2 };
    let rows = usize::from(r.u8()?) + 1;
    let cols = usize::from(r.u8()?) + 1;
    Some(Grid {
        rows,
        cols,
        width: r.int(field)? as u32,
        height: r.int(field)? as u32,
    })
}

fn check_size(width: u32, height: u32, limits: &ImageLimits) -> Result<(), ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::Empty);
    }
    let pixels = u64::from(width) * u64::from(height);
    if width > limits.max_side
        || height > limits.max_side
        || pixels > limits.max_pixels
        || pixels * 4 > limits.max_alloc
    {
        return Err(ImageError::TooLarge { width, height });
    }
    Ok(())
}

/// The transforms of an item as crop rectangles and orientations, in order, and the size after
/// them.
enum Step {
    Crop(u32, u32, u32, u32),
    Orient(Orientation),
}

fn steps(c: &Container, item: &Item, mut size: (u32, u32)) -> (Vec<Step>, (u32, u32)) {
    let mut out = Vec::new();
    for p in c.properties_of(item) {
        match p {
            Property::Clean(v) => {
                if let Some((x, y, w, h)) = clean_aperture(v, size) {
                    out.push(Step::Crop(x, y, w, h));
                    size = (w, h);
                }
            }
            // Quarter turns anticlockwise.
            Property::Rotate(turns) if turns != 0 => {
                let o = match turns {
                    1 => Orientation::Rotate270,
                    2 => Orientation::Rotate180,
                    _ => Orientation::Rotate90,
                };
                if o.swaps_axes() {
                    size = (size.1, size.0);
                }
                out.push(Step::Orient(o));
            }
            // Axis 0 exchanges top and bottom, axis 1 left and right.
            Property::Mirror(axis) => out.push(Step::Orient(if axis == 0 {
                Orientation::FlipVertical
            } else {
                Orientation::FlipHorizontal
            })),
            _ => {}
        }
    }
    (out, size)
}

/// The rectangle (x, y, width, height) of a clean aperture inside an image of `size`; `None`
/// if it is not a whole rectangle within it, and the box is then ignored.
fn clean_aperture(v: [u32; 8], size: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let axis = |n: u32, d: u32, off_n: u32, off_d: u32, full: u32| {
        if d == 0 || off_d == 0 || !n.is_multiple_of(d) {
            return None;
        }
        let len = n / d;
        // start = offset + (full - len) / 2, as a fraction over 2 * off_d.
        let num =
            2 * i64::from(off_n as i32) + (i64::from(full) - i64::from(len)) * i64::from(off_d);
        let den = 2 * i64::from(off_d);
        if num % den != 0 {
            return None;
        }
        let start = u32::try_from(num / den).ok()?;
        (len > 0 && u64::from(start) + u64::from(len) <= u64::from(full)).then_some((start, len))
    };
    let (x, w) = axis(v[0], v[1], v[4], v[5], size.0)?;
    let (y, h) = axis(v[2], v[3], v[6], v[7], size.1)?;
    Some((x, y, w, h))
}

/// What is known of the primary item before any AV1 is decoded.
struct Primary<'c, 'a> {
    container: &'c Container<'a>,
    item: &'c Item,
    grid: Option<Grid>,
    /// The size of the picture before the transforms.
    size: (u32, u32),
}

fn primary<'c, 'a>(
    c: &'c Container<'a>,
    limits: &ImageLimits,
) -> Result<Primary<'c, 'a>, ImageError> {
    let item = c
        .item(c.primary)
        .ok_or_else(|| corrupt("no primary item"))?;
    let grid = match &item.kind {
        b"av01" => None,
        b"grid" => {
            let data = c.data(item, limits.max_encoded_bytes)?;
            Some(parse_grid(&data).ok_or_else(|| corrupt("bad grid"))?)
        }
        _ => return Err(ImageError::UnsupportedFormat),
    };
    let size = match &grid {
        Some(g) => (g.width, g.height),
        None => c
            .properties_of(item)
            .find_map(|p| match p {
                Property::Size(w, h) => Some((w, h)),
                _ => None,
            })
            .ok_or_else(|| corrupt("item without size"))?,
    };
    check_size(size.0, size.1, limits)?;
    Ok(Primary {
        container: c,
        item,
        grid,
        size,
    })
}

fn container<'a>(bytes: &'a [u8], limits: &ImageLimits) -> Result<Container<'a>, ImageError> {
    if bytes.len() as u64 > limits.max_encoded_bytes {
        return Err(ImageError::EncodedTooLarge {
            limit: limits.max_encoded_bytes,
        });
    }
    Container::parse(bytes)
}

/// The size [`decode`] would give, from the boxes alone.
pub(crate) fn probe(bytes: &[u8], limits: &ImageLimits) -> Result<(u32, u32), ImageError> {
    let c = container(bytes, limits)?;
    let p = primary(&c, limits)?;
    Ok(steps(&c, p.item, p.size).1)
}

fn av1_error(e: lode_av1::Error) -> ImageError {
    match e {
        lode_av1::Error::TooLarge(width, height) => ImageError::TooLarge { width, height },
        other => ImageError::Corrupt(other.to_string()),
    }
}

/// One AV1 item of `size` pixels, or a grid of them put together.
fn picture(
    p: &Container,
    item: &Item,
    size: (u32, u32),
    limits: &ImageLimits,
) -> Result<Picture, ImageError> {
    // Grid cells may name the same bytes over and over.
    let mut read = 0u64;
    let mut one = |item: &Item, max: (u32, u32), max_pixels: u64| {
        if &item.kind != b"av01" {
            return Err(ImageError::UnsupportedFormat);
        }
        let data = p.data(item, limits.max_encoded_bytes)?;
        read += data.len() as u64;
        let limit = limits.max_encoded_bytes.saturating_mul(4);
        if read > limit {
            return Err(ImageError::EncodedTooLarge { limit });
        }
        let av1 = Limits {
            max_width: max.0,
            max_height: max.1,
            max_pixels,
            max_alloc: limits.max_alloc,
        };
        lode_av1::decode(&data, &av1).map_err(av1_error)
    };
    if &item.kind != b"grid" {
        let pixels = u64::from(size.0) * u64::from(size.1);
        let picture = one(item, size, pixels)?;
        if (picture.width, picture.height) != size {
            return Err(corrupt("picture and item sizes differ"));
        }
        return Ok(picture);
    }
    let data = p.data(item, limits.max_encoded_bytes)?;
    let grid = parse_grid(&data).ok_or_else(|| corrupt("bad grid"))?;
    if (grid.width, grid.height) != size {
        return Err(corrupt("grid and alpha sizes differ"));
    }
    let count = grid.rows * grid.cols;
    let tiles = p
        .references
        .iter()
        .find(|r| &r.kind == b"dimg" && r.from == item.id)
        .filter(|r| r.to.len() == count && count <= MAX_GRID_CELLS)
        .ok_or_else(|| corrupt("grid without its tiles"))?;
    // Tiles that cover the output with none to spare hold less than four times its pixels.
    let side = (size.0.saturating_mul(2), size.1.saturating_mul(2));
    let pixels = (4 * u64::from(size.0) * u64::from(size.1) / count as u64).max(4096);
    let mut out: Option<Picture> = None;
    let mut tile = (0, 0);
    for (i, &id) in tiles.to.iter().enumerate() {
        let item = p.item(id).ok_or_else(|| corrupt("grid tile is missing"))?;
        let part = one(item, side, pixels)?;
        let out = match &mut out {
            Some(out) => out,
            None => {
                tile = (part.width, part.height);
                let covers = |full: u32, tile: u32, n: usize| {
                    let n = n as u64;
                    u64::from(tile) * n >= u64::from(full)
                        && u64::from(tile) * (n - 1) < u64::from(full)
                };
                let even = |shift: u32, v: u32| shift == 0 || v.is_multiple_of(2);
                if !covers(size.0, tile.0, grid.cols)
                    || !covers(size.1, tile.1, grid.rows)
                    || !(grid.cols == 1 || even(part.subsampling.0, tile.0))
                    || !(grid.rows == 1 || even(part.subsampling.1, tile.1))
                {
                    return Err(corrupt("grid tiles do not fit"));
                }
                out.insert(blank(&part, size))
            }
        };
        if (part.width, part.height) != tile
            || part.bit_depth != out.bit_depth
            || part.mono != out.mono
            || part.subsampling != out.subsampling
        {
            return Err(corrupt("grid tiles differ"));
        }
        let x = (i % grid.cols) * tile.0 as usize;
        let y = (i / grid.cols) * tile.1 as usize;
        for (n, (from, to)) in part.planes.iter().zip(&mut out.planes).enumerate() {
            let (sx, sy) = if n == 0 { (0, 0) } else { part.subsampling };
            place(from, to, x >> sx, y >> sy);
        }
    }
    out.ok_or_else(|| corrupt("empty grid"))
}

/// A picture of `size` like `part`, to copy grid tiles into.
fn blank(part: &Picture, size: (u32, u32)) -> Picture {
    let mut out = Picture {
        width: size.0,
        height: size.1,
        planes: Default::default(),
        ..*part
    };
    for (n, plane) in out.planes.iter_mut().enumerate() {
        if n > 0 && part.mono {
            break;
        }
        let (sx, sy) = if n == 0 { (0, 0) } else { part.subsampling };
        let width = (size.0 as usize + sx as usize) >> sx;
        let height = (size.1 as usize + sy as usize) >> sy;
        *plane = Plane {
            data: vec![0; width * height],
            stride: width,
            width,
            height,
        };
    }
    out
}

/// Copies `from` to (`x`, `y`) of `to`, cut off at its edges.
fn place(from: &Plane, to: &mut Plane, x: usize, y: usize) {
    let w = from.width.min(to.width.saturating_sub(x));
    let h = from.height.min(to.height.saturating_sub(y));
    for row in 0..h {
        to.data[(y + row) * to.stride + x..][..w]
            .copy_from_slice(&from.data[row * from.stride..][..w]);
    }
}

pub(crate) fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<DecodedImage, ImageError> {
    let c = container(bytes, limits)?;
    let p = primary(&c, limits)?;
    let colour_picture = picture(p.container, p.item, p.size, limits)?;
    let colour = c
        .properties_of(p.item)
        .chain(
            // A grid may leave the colour to its tiles.
            p.grid
                .iter()
                .filter_map(|_| {
                    c.references
                        .iter()
                        .find(|r| &r.kind == b"dimg" && r.from == p.item.id)
                })
                .filter_map(|r| c.item(*r.to.first()?))
                .flat_map(|tile| c.properties_of(tile)),
        )
        .find_map(|p| match p {
            Property::Colour(colour) => Some(colour),
            _ => None,
        })
        .unwrap_or(Colour {
            matrix: colour_picture.matrix_coefficients as u16,
            full_range: colour_picture.full_range,
        });
    let mut rgba = to_rgba(&colour_picture, colour);
    drop(colour_picture);
    if let Some((item, premultiplied)) = c.alpha_of(p.item.id) {
        let alpha = picture(&c, item, p.size, limits)?;
        add_alpha(&mut rgba, &alpha, premultiplied);
    }

    let (mut width, mut height) = p.size;
    for step in steps(&c, p.item, p.size).0 {
        match step {
            Step::Crop(x, y, w, h) => {
                let mut out = Vec::with_capacity(w as usize * h as usize * 4);
                for row in y..y + h {
                    let start = (row as usize * width as usize + x as usize) * 4;
                    out.extend_from_slice(&rgba[start..start + w as usize * 4]);
                }
                (rgba, width, height) = (out, w, h);
            }
            Step::Orient(o) => {
                (rgba, width, height) =
                    transform(o, &rgba, width, height).ok_or(ImageError::Empty)?;
            }
        }
    }
    DecodedImage::from_premultiplied(width, height, rgba).ok_or(ImageError::Empty)
}

/// Fixed-point factors from samples of some bit depth to 8-bit RGB.
struct Matrix {
    y_offset: i32,
    y: i32,
    center: i32,
    r_v: i32,
    g_u: i32,
    g_v: i32,
    b_u: i32,
}

const SHIFT: u32 = 16;

impl Matrix {
    fn new(picture: &Picture, colour: Colour) -> Matrix {
        let depth = picture.bit_depth - 8;
        let max = f64::from((1u32 << picture.bit_depth) - 1);
        let (y_offset, y_range, c_range) = if colour.full_range {
            (0, max, max)
        } else {
            (
                16 << depth,
                f64::from(219u32 << depth),
                f64::from(224u32 << depth),
            )
        };
        // Kr and Kb of ITU-T H.273; an unspecified matrix is taken as BT.601, as libavif does.
        let (kr, kb) = match colour.matrix {
            1 => (0.2126, 0.0722),
            4 => (0.30, 0.11),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let kg = 1.0 - kr - kb;
        let fixed = |v: f64| (v * f64::from(1u32 << SHIFT)).round() as i32;
        let c = 255.0 / c_range;
        Matrix {
            y_offset,
            y: fixed(255.0 / y_range),
            center: 128 << depth,
            r_v: fixed(c * 2.0 * (1.0 - kr)),
            g_u: fixed(c * 2.0 * (1.0 - kb) * kb / kg),
            g_v: fixed(c * 2.0 * (1.0 - kr) * kr / kg),
            b_u: fixed(c * 2.0 * (1.0 - kb)),
        }
    }
}

#[inline]
fn pixel(v: i32) -> u8 {
    ((v + (1 << (SHIFT - 1))) >> SHIFT).clamp(0, 255) as u8
}

/// One row of a chroma plane brought to the luma resolution: bilinear with the chroma samples
/// centred between the luma ones, the edge samples repeated (libavif's default upsampling).
fn upsample(plane: &Plane, y: usize, (sx, sy): (u32, u32), out: &mut [u16]) {
    let row = |i: usize| &plane.data[i * plane.stride..][..plane.width];
    let near = y >> sy;
    // The other chroma row that the luma row lies towards.
    let far = if sy == 0 {
        near
    } else if y & 1 == 0 {
        near.saturating_sub(1)
    } else {
        (near + 1).min(plane.height - 1)
    };
    let (near, far) = (row(near), row(far));
    // Four times the value of the column, blended vertically.
    let column = |x: usize| 3 * u32::from(near[x]) + u32::from(far[x]);
    if sx == 0 {
        for (x, o) in out.iter_mut().enumerate() {
            *o = ((column(x) + 2) >> 2) as u16;
        }
        return;
    }
    let last = plane.width - 1;
    let mut previous = column(0);
    let mut current = previous;
    for (x, pair) in out.chunks_mut(2).enumerate() {
        let next = column((x + 1).min(last));
        pair[0] = if pair.len() == 1 {
            // An odd width: the last column has a chroma sample to itself.
            ((4 * current + 8) >> 4) as u16
        } else {
            ((3 * current + previous + 8) >> 4) as u16
        };
        if let Some(o) = pair.get_mut(1) {
            *o = ((3 * current + next + 8) >> 4) as u16;
        }
        previous = current;
        current = next;
    }
}

/// The picture as opaque RGBA8.
fn to_rgba(picture: &Picture, colour: Colour) -> Vec<u8> {
    let width = picture.width as usize;
    let height = picture.height as usize;
    let mut rgba = vec![255; width * height * 4];
    let m = Matrix::new(picture, colour);
    let [luma, cb, cr] = &picture.planes;
    let mut u = vec![0u16; width];
    let mut v = vec![0u16; width];
    // Identity: the planes are G, B and R.
    let identity = colour.matrix == 0 && !picture.mono;
    for (y, out) in rgba.chunks_exact_mut(width * 4).enumerate() {
        let luma = &luma.data[y * luma.stride..][..width];
        if picture.mono {
            for (px, &l) in out.chunks_exact_mut(4).zip(luma) {
                let g = pixel((i32::from(l) - m.y_offset) * m.y);
                px[..3].fill(g);
            }
            continue;
        }
        upsample(cb, y, picture.subsampling, &mut u);
        upsample(cr, y, picture.subsampling, &mut v);
        let samples = luma.iter().zip(&u).zip(&v);
        for (px, ((&l, &u), &v)) in out.chunks_exact_mut(4).zip(samples) {
            if identity {
                let scale = |s: u16| pixel((i32::from(s) - m.y_offset) * m.y);
                px[0] = scale(v);
                px[1] = scale(l);
                px[2] = scale(u);
                continue;
            }
            let l = (i32::from(l) - m.y_offset) * m.y;
            let u = i32::from(u) - m.center;
            let v = i32::from(v) - m.center;
            px[0] = pixel(l + m.r_v * v);
            px[1] = pixel(l - m.g_u * u - m.g_v * v);
            px[2] = pixel(l + m.b_u * u);
        }
    }
    rgba
}

/// Writes the alpha picture's samples into `rgba` and premultiplies.
fn add_alpha(rgba: &mut [u8], alpha: &Picture, premultiplied: bool) {
    let plane = &alpha.planes[0];
    let m = Matrix::new(
        alpha,
        Colour {
            matrix: 1,
            full_range: alpha.full_range,
        },
    );
    let width = alpha.width as usize;
    for (y, out) in rgba.chunks_exact_mut(width * 4).enumerate() {
        let row = &plane.data[y * plane.stride..][..width];
        for (px, &s) in out.chunks_exact_mut(4).zip(row) {
            let a = pixel((i32::from(s) - m.y_offset) * m.y);
            px[3] = a;
            if a != 255 {
                for c in &mut px[..3] {
                    *c = if premultiplied {
                        (*c).min(a)
                    } else {
                        ((u32::from(*c) * u32::from(a) + 127) / 255) as u8
                    };
                }
            }
        }
    }
}
