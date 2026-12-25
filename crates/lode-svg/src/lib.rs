//! An SVG **image** decoder. Its only inputs are bytes and image limits.
//! There is no browsing context, script engine, resource callback or font
//! lookup outside the bundled faces. Only local fragment links are followed.
pub mod bounds;
mod canvas;
mod clip_shape;
mod doctype;
mod filter;
mod image;
pub mod inline;
mod paste;
mod path;
pub mod sprite;

/// Share the image path grammar with Path2D, including relative commands and arcs.
pub fn path_data(d: &str, limit: usize) -> Option<tiny_skia::Path> {
    if d.len() > 65536 {
        return None;
    }
    path::parse(d, &mut limit.min(8192))
}

/// Bounds in a shape's local user coordinate space. This never resolves links.
pub fn shape_bounds(source: &str, viewport: (f32, f32)) -> Option<[f32; 4]> {
    let b = shape_path(source, viewport)?.compute_tight_bounds()?;
    Some([b.x(), b.y(), b.width(), b.height()])
}

fn shape_path(source: &str, viewport: (f32, f32)) -> Option<Path> {
    if source.len() > 65536 {
        return None;
    }
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 128,
            ..Default::default()
        },
    )
    .ok()?;
    let mut budget = 8192;
    shapes::shape(xml.root_element(), viewport, &mut budget)
}
mod shapes;
mod style;
mod text;
use canvas::{Canvas, Cover, Part};
use doctype::without_doctype;
pub use image::Pictures;
use lode_image::{DecodedImage, Drawing, ImageError, ImageLimits, NaturalSize};
use roxmltree::{Document, ParsingOptions};
use std::collections::HashMap;
use std::sync::Arc;
use style::Style;
use tiny_skia::{self as sk, FillRule, Mask, Path, Transform};

type N<'a> = roxmltree::Node<'a, 'a>;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_INPUT: u64 = 4 * 1024 * 1024;
const MAX_XML_NODES: u32 = 65536;
/// Bytes of attributes and rules that the elements of one drawing are matched and read with.
const MAX_STYLE_WORK: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 48;
const MAX_ELEMENTS: usize = 16384;

fn invalid() -> ImageError {
    ImageError::Corrupt("Invalid or over-budget SVG image".into())
}
fn length(s: &str, base: f32) -> Option<f32> {
    let s = s.trim();
    let i = s
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
        .len();
    let k = match &s[i..] {
        "" | "px" => 1.,
        "%" => base / 100.,
        "in" => 96.,
        "cm" => 96. / 2.54,
        "mm" => 96. / 25.4,
        "pt" => 96. / 72.,
        "pc" | "em" => 16.,
        "ex" => 8.,
        _ => return None,
    };
    let v = s[..i].parse::<f32>().ok()? * k;
    (v.is_finite() && v.abs() <= 1e7).then_some(v)
}
fn attr(n: N<'_>, k: &str, base: f32) -> f32 {
    n.attribute(k).and_then(|v| length(v, base)).unwrap_or(0.)
}
fn href<'a>(n: N<'a>) -> Option<&'a str> {
    n.attribute("href")
        .or_else(|| n.attribute(("http://www.w3.org/1999/xlink", "href")))?
        .strip_prefix('#')
}
fn fragment(s: &str) -> Option<&str> {
    s.strip_prefix("url(")?
        .strip_suffix(')')?
        .trim()
        .trim_matches(['\'', '"'])
        .strip_prefix('#')
}
fn viewbox(n: N<'_>) -> Option<(f32, f32, f32, f32)> {
    let v = path::numbers(n.attribute("viewBox")?, 4)?;
    let &[x, y, w, h] = v.as_slice() else {
        return None;
    };
    (w > 0. && h > 0.).then_some((x, y, w, h))
}
/// The natural size of the image: the `width` and `height` attributes that are lengths, and the
/// proportions of those or of the `viewBox` (SVG 2 §8.3.4). As in browsers the style of the root
/// has no say in it. The `viewBox` is that of `frame`: the root or a `<view>` in its place.
fn natural(root: N<'_>, frame: N<'_>) -> NaturalSize {
    let side = |k| {
        let v = root.attribute(k)?.trim();
        length(v, 1.).filter(|n| *n >= 0. && !v.ends_with('%'))
    };
    let (width, height) = (side("width"), side("height"));
    let ratio = match (width, height) {
        (Some(w), Some(h)) => NaturalSize::of(w, h).ratio,
        _ => viewbox(frame)
            .map(|(_, _, w, h)| w / h)
            .filter(|r| r.is_finite() && *r > 0.),
    };
    NaturalSize {
        width,
        height,
        ratio,
        stretches: stretches(frame),
    }
}
/// Whether the content fills the viewport in both directions, whatever its proportions.
fn stretches(n: N<'_>) -> bool {
    let words = n.attribute("preserveAspectRatio").unwrap_or("");
    words.split_ascii_whitespace().next() == Some("none")
}
/// The default size of an image (CSS Images 3 §4.3).
const DEFAULT_SIZE: (f32, f32) = (300., 150.);

#[derive(Clone, Copy)]
struct Space {
    t: Transform,
    size: (f32, f32),
    depth: usize,
}
impl Space {
    /// The viewport of an image whose root is `root`, `size` px large. Without a `viewBox` a
    /// natural width or height stretches the content that way, as if it were one.
    fn image(mut self, root: N<'_>, size: (f32, f32), natural: NaturalSize) -> Self {
        if viewbox(root).is_some() || (natural.width, natural.height) == (None, None) {
            return self.view(root, size);
        }
        self.size = (
            natural.width.unwrap_or(size.0),
            natural.height.unwrap_or(size.1),
        );
        self.t = self.t.pre_scale(size.0 / self.size.0, size.1 / self.size.1);
        self
    }
    fn view(mut self, n: N<'_>, (w, h): (f32, f32)) -> Self {
        self.size = (w, h);
        let Some((x, y, a, b)) = viewbox(n) else {
            return self;
        };
        self.size = (a, b);
        let ((sx, sy), (dx, dy)) = fit(n, (w, h), (a, b));
        self.t = self
            .t
            .pre_translate(dx, dy)
            .pre_scale(sx, sy)
            .pre_translate(-x, -y);
        self
    }
    fn valid(&self) -> bool {
        let t = self.t;
        t.is_valid()
            && t.tx.abs() <= 1e6
            && t.ty.abs() <= 1e6
            && [t.sx, t.sy, t.kx, t.ky].iter().all(|v| v.abs() <= 4096.)
    }
}

/// How content of `own` size goes into a viewport of `size`, by the `preserveAspectRatio` of
/// `n`: its scale, and where it starts.
fn fit(n: N<'_>, size: (f32, f32), own: (f32, f32)) -> ((f32, f32), (f32, f32)) {
    let (mut sx, mut sy) = (size.0 / own.0, size.1 / own.1);
    let mut words = n
        .attribute("preserveAspectRatio")
        .unwrap_or("")
        .split_ascii_whitespace();
    let align = words.next().unwrap_or("xMidYMid");
    if align != "none" {
        sx = if words.next() == Some("slice") {
            sx.max(sy)
        } else {
            sx.min(sy)
        };
        sy = sx;
    }
    let offset = |min, max, left| {
        if align.contains(min) {
            0.
        } else if align.contains(max) {
            left
        } else {
            left / 2.
        }
    };
    let start = (
        offset("xMin", "xMax", size.0 - own.0 * sx),
        offset("YMin", "YMax", size.1 - own.1 * sy),
    );
    ((sx, sy), start)
}

/// Most canvases whose bytes are kept for the next ones.
const MAX_SPARES: usize = 4;

struct Scene<'a> {
    ids: HashMap<&'a str, N<'a>>,
    rules: Vec<style::Rule<'a>>,
    visits: usize,
    bytes_left: usize,
    segments: usize,
    expansions: usize,
    text_bytes: usize,
    work: u64,
    /// How many bytes layers may take that are in use at the same time.
    layers: u64,
    /// The opacity of the shape that is drawn next.
    fade: f32,
    /// Whether the strokes count in the boxes that are looked for.
    strokes: bool,
    /// The pictures of the `<image>` elements so far, by their `href`, and where they come from.
    pictures: HashMap<&'a str, Option<Arc<DecodedImage>>>,
    given: Option<Pictures<'a>>,
    limits: ImageLimits,
    /// How many bytes more pictures may take.
    picture_bytes: u64,
    /// The bytes of canvases that are not in use any more, all zero.
    spares: Vec<Vec<u8>>,
}
impl<'a> Scene<'a> {
    fn new(
        ids: HashMap<&'a str, N<'a>>,
        rules: Vec<style::Rule<'a>>,
        work: u64,
        layers: u64,
    ) -> Self {
        Scene {
            ids,
            rules,
            visits: 65536,
            bytes_left: MAX_STYLE_WORK,
            segments: 262_144,
            expansions: 4096,
            text_bytes: 16384,
            work,
            layers,
            fade: 1.,
            strokes: false,
            pictures: HashMap::new(),
            given: None,
            limits: ImageLimits::default(),
            picture_bytes: 0,
            spares: Vec::new(),
        }
    }
    /// A clear canvas of `w` × `h` px.
    fn canvas(&mut self, w: u32, h: u32) -> Option<Canvas> {
        Canvas::new(w, h, self.spares.pop())
    }
    /// Takes back a canvas that nothing shows any more.
    fn spare(&mut self, canvas: Canvas) {
        if self.spares.len() < MAX_SPARES {
            self.spares.push(canvas.into_clear());
        }
    }
    fn visit(&mut self, n: N<'_>) -> Option<()> {
        self.visits = self.visits.checked_sub(1)?;
        let cost = n.attributes().map(|a| a.value().len()).sum::<usize>();
        self.bytes_left = self.bytes_left.checked_sub(cost)?;
        if n.attributes().len() > 128 {
            return None;
        }
        Some(())
    }
    fn work(&mut self, p: &Path, sp: Space, wh: (u32, u32)) -> Option<()> {
        if !sp.valid()
            || p.points()
                .iter()
                .any(|q| q.x.abs() > 1e6 || q.y.abs() > 1e6)
        {
            return None;
        }
        let rect = p.bounds().transform(sp.t)?;
        let w = rect.width().ceil().min(wh.0 as f32) as u64;
        let h = rect.height().ceil().min(wh.1 as f32) as u64;
        let cost = w * h + (p.len() as u64) * (h + 1);
        self.work = self.work.checked_sub(cost)?;
        Some(())
    }
    fn draw(&mut self, pix: &mut Canvas, p: Path, style: &Style<'a>, sp: Space) -> Option<()> {
        let fade = std::mem::replace(&mut self.fade, 1.);
        self.work(&p, sp, (pix.width(), pix.height()))?;
        for key in style.paint_order() {
            if key == "fill"
                && let Some(&pattern) = fragment(style.get(key))
                    .and_then(|k| self.ids.get(k))
                    .filter(|n| {
                        n.has_tag_name("pattern")
                            && n.attribute("patternUnits") == Some("userSpaceOnUse")
                    })
            {
                self.expansions = self.expansions.checked_sub(1)?;
                self.visit(pattern)?;
                let (w, h) = (
                    attr(pattern, "width", sp.size.0),
                    attr(pattern, "height", sp.size.1),
                );
                if w <= 0. || h <= 0. || w > MAX_SIDE as f32 || h > MAX_SIDE as f32 {
                    continue;
                }
                let (iw, ih) = (w.ceil() as u32, h.ceil() as u32);
                let area = u64::from(iw) * u64::from(ih);
                if area > MAX_PIXELS {
                    return None;
                }
                self.layers = self.layers.checked_sub(area * 4)?;
                self.work = self.work.checked_sub(area)?;
                let mut tile = self.canvas(iw, ih)?;
                let content = Space {
                    t: Transform::from_scale(iw as f32 / w, ih as f32 / h),
                    depth: sp.depth + 1,
                    ..sp
                };
                let base = Style::default().cascade(pattern, &self.rules, &mut self.bytes_left)?;
                for child in pattern.children().filter(N::is_element) {
                    self.node(&mut tile, child, &base, content, false)?;
                }
                let t = Transform::from_translate(
                    attr(pattern, "x", sp.size.0),
                    attr(pattern, "y", sp.size.1),
                )
                .pre_scale(w / iw as f32, h / ih as f32);
                let shader = sk::Pattern::new(
                    tile.as_ref(),
                    sk::SpreadMode::Repeat,
                    sk::FilterQuality::Nearest,
                    style.opacity("fill-opacity") * fade,
                    t,
                );
                pix.fill_path(
                    &p,
                    &sk::Paint {
                        shader,
                        ..Default::default()
                    },
                    rule(style.get("fill-rule")),
                    sp.t,
                );
                self.spare(tile);
                self.layers += area * 4;
                continue;
            }
            let Some(shader) = style.shader(key, fade, &p, self, sp.size) else {
                continue;
            };
            let paint = sk::Paint {
                shader,
                ..Default::default()
            };
            if key == "fill" {
                pix.fill_path(&p, &paint, rule(style.get("fill-rule")), sp.t)
            } else if let Some(stroke) = style.stroke(&p) {
                if style.get("vector-effect") == "non-scaling-stroke" {
                    pix.stroke_path(
                        &p.clone().transform(sp.t)?,
                        &paint,
                        &stroke,
                        Transform::identity(),
                    );
                } else {
                    pix.stroke_path(&p, &paint, &stroke, sp.t)
                }
            }
        }
        Some(())
    }
    /// The shapes of a `<clipPath>`, in px of the canvas.
    fn clip(&mut self, out: &mut Vec<Clip>, root: N<'a>, sp: Space) -> Option<()> {
        self.visit(root)?;
        if sp.depth > MAX_DEPTH {
            return None;
        }
        let t =
            sp.t.pre_concat(path::transform(root.attribute("transform").unwrap_or(""))?);
        let here = Space {
            t,
            depth: sp.depth + 1,
            ..sp
        };
        match root.tag_name().name() {
            "clipPath" | "g" => {
                for n in root.children().filter(N::is_element) {
                    self.clip(out, n, here)?
                }
            }
            "use" => {
                if let Some(n) = href(root).and_then(|id| self.ids.get(id)).copied() {
                    self.expansions = self.expansions.checked_sub(1)?;
                    let at = (attr(root, "x", sp.size.0), attr(root, "y", sp.size.1));
                    let here = Space {
                        t: t.pre_translate(at.0, at.1),
                        ..here
                    };
                    self.clip(out, n, here)?;
                }
            }
            _ => {
                if let Some(path) = shapes::shape(root, sp.size, &mut self.segments) {
                    out.push(Clip {
                        path,
                        rule: rule(root.attribute("clip-rule").unwrap_or("")),
                        sp: here,
                    });
                }
            }
        }
        Some(())
    }
    /// What `clips` let through on a canvas of `size` px whose origin is at `at`.
    fn clip_mask(&mut self, clips: &[Clip], at: (i32, i32), size: (u32, u32)) -> Option<Mask> {
        let mut mask = Mask::new(size.0, size.1)?;
        for c in clips {
            self.work(&c.path, c.sp, size)?;
            let t = c.sp.t.post_translate(-at.0 as f32, -at.1 as f32);
            mask.fill_path(&c.path, c.rule, true, t);
        }
        Some(mask)
    }
    /// What a `<mask>` lets through of `within`, on a canvas of `w` × `h` px; `Some(None)` is
    /// nothing. Its region (`x`, `y`, `width`, `height`) is not applied, and `maskContentUnits`
    /// is `userSpaceOnUse`.
    fn mask(
        &mut self,
        root: N<'a>,
        sp: Space,
        (w, h): (u32, u32),
        within: Part,
    ) -> Option<Option<Cover>> {
        self.visit(root)?;
        if sp.depth > MAX_DEPTH {
            return None;
        }
        let st = Style::default().cascade(root, &self.rules, &mut self.bytes_left)?;
        let mut layer = self.canvas(w, h)?;
        let here = Space {
            depth: sp.depth + 1,
            ..sp
        };
        for n in root.children().filter(N::is_element) {
            self.node(&mut layer, n, &st, here, false)?;
        }
        let kind = if st.get("mask-type") == "alpha" {
            sk::MaskType::Alpha
        } else {
            sk::MaskType::Luminance
        };
        let cover = layer.cover(within, kind);
        self.spare(layer);
        Some(cover)
    }
    fn text(&mut self, pix: &mut Canvas, n: N<'a>, s: &Style<'a>, sp: Space) -> Option<()> {
        let (_, pieces) = self.lay_out_text(n, s, sp.size)?;
        for piece in pieces {
            if piece.style.get("visibility") != "hidden"
                && let Some(p) = piece.path(&mut self.segments)
            {
                self.draw(pix, p, &piece.style, sp)?
            }
        }
        Some(())
    }
    /// Where a box of `n` is and its size, in its own coordinates. A stroke counts as if it went
    /// half its width out on every side.
    fn reference_box(
        &mut self,
        n: N<'a>,
        s: &Style<'a>,
        sp: Space,
        reference: clip_shape::Reference,
    ) -> Option<((f32, f32), (f32, f32))> {
        if reference == clip_shape::Reference::View {
            return Some(((0., 0.), sp.size));
        }
        if let Some(p) = shapes::shape(n, sp.size, &mut self.segments) {
            let b = p.bounds();
            let stroke = if reference == clip_shape::Reference::Stroke {
                s.stroke_extent()
            } else {
                0.
            };
            return Some((
                (b.x() - stroke / 2., b.y() - stroke / 2.),
                (b.width() + stroke, b.height() + stroke),
            ));
        }
        let strokes = reference == clip_shape::Reference::Stroke;
        let before = std::mem::replace(&mut self.strokes, strokes);
        let found = self.untransformed_box(n, s, sp);
        self.strokes = before;
        let [l, t, r, b] = found?;
        Some(((l, t), (r - l, b - t)))
    }
    /// The shape that the `clip-path` of `n` is, if it is one. A viewport has none.
    #[inline(never)]
    fn clip_shape(&mut self, n: N<'a>, s: &Style<'a>, sp: Space) -> Option<Vec<Clip>> {
        if n.has_tag_name("svg") {
            return None;
        }
        let value = clip_shape::value(s.get("clip-path"))?;
        let (at, size) = self.reference_box(n, s, sp, value.reference)?;
        let (path, rule) = value.outline(at, size, &mut self.segments)?;
        Some(
            path.into_iter()
                .map(|path| Clip { path, rule, sp })
                .collect(),
        )
    }
    /// The coordinates in `n`, whose style is `s`, in the coordinates `sp`: its transform, and
    /// the viewport of a nested `<svg>`.
    fn placed(&mut self, n: N<'a>, s: &Style<'a>, mut sp: Space) -> Space {
        let (mut origin, mut size) = ((0., 0.), sp.size);
        // A box is only looked for where something turns about it: that of a group takes a walk
        // through all that is in it.
        let reference = match s.get("transform-box") {
            "fill-box" => clip_shape::Reference::Fill,
            "stroke-box" => clip_shape::Reference::Stroke,
            _ => clip_shape::Reference::View,
        };
        if !matches!(s.get("transform"), "" | "none")
            && let Some(b) = self.reference_box(n, s, sp, reference)
        {
            (origin, size) = b;
        }
        // One value leaves the other in the middle, and two names of sides come in any order.
        let mut pos = s.get("transform-origin").split_ascii_whitespace();
        let given = match (pos.next(), pos.next()) {
            (Some(y @ ("top" | "bottom")), x) => (x.unwrap_or("center"), y),
            (Some(x), Some(y @ ("left" | "right"))) => (y, x),
            (Some(x), y) => (x, y.unwrap_or("center")),
            (None, _) => ("0", "0"),
        };
        let offset = |v, base| match v {
            "center" => base / 2.,
            "right" | "bottom" => base,
            v => length(v, base).unwrap_or_default(),
        };
        let (x, y) = (
            origin.0 + offset(given.0, size.0),
            origin.1 + offset(given.1, size.1),
        );
        let t = Transform::from_translate(x, y)
            .pre_concat(path::sized_transform(s.get("transform"), size).unwrap_or_default())
            .pre_translate(-x, -y);
        sp.t = sp.t.pre_concat(t);
        if sp.depth > 0 && n.has_tag_name("svg") {
            sp.t =
                sp.t.pre_translate(attr(n, "x", sp.size.0), attr(n, "y", sp.size.1));
            let (w, h) = sp.size;
            sp = sp.view(
                n,
                (
                    n.attribute("width").and_then(|v| length(v, w)).unwrap_or(w),
                    n.attribute("height")
                        .and_then(|v| length(v, h))
                        .unwrap_or(h),
                ),
            );
        }
        sp
    }
    fn node(
        &mut self,
        pix: &mut Canvas,
        n: N<'a>,
        parent: &Style<'a>,
        mut sp: Space,
        instance: bool,
    ) -> Option<()> {
        self.visit(n)?;
        if sp.depth > MAX_DEPTH {
            return None;
        }
        if !svg(n) {
            return Some(());
        }
        if matches!(n.tag_name().name(), "svg" | "symbol") && empty_view(n) {
            return Some(());
        }
        let s = parent.cascade(n, &self.rules, &mut self.bytes_left)?;
        if s.get("display") == "none" || s.get("visibility") == "hidden" {
            return Some(());
        }
        if s.get("display") == "contents" {
            if sp.depth == 0 || !matches!(n.tag_name().name(), "svg" | "g" | "a" | "use") {
                return Some(());
            }
            sp.depth += 1;
            return self.content(pix, n, &s, sp, instance);
        }
        let opacity = s.opacity("opacity");
        if opacity == 0. {
            return Some(());
        }
        sp = self.placed(n, &s, sp);
        sp.depth += 1;
        if !sp.valid() {
            return Some(());
        }
        let clip = fragment(s.get("clip-path"))
            .and_then(|id| self.ids.get(id))
            .copied()
            .filter(|n| n.has_tag_name("clipPath"));
        let mut clips = match s.get("clip-path") {
            "" | "none" => None,
            _ if clip.is_some() => Some(Vec::new()),
            _ => self.clip_shape(n, &s, sp),
        };
        let luminance = fragment(s.get("mask"))
            .and_then(|id| self.ids.get(id))
            .copied()
            .filter(|n| n.has_tag_name("mask"));
        let (w, h) = (pix.width(), pix.height());
        let filter = self.filter(n, &s, sp, (w, h));
        if clips.is_none() && luminance.is_none() && filter.is_none() {
            if opacity == 1. {
                return self.content(pix, n, &s, sp, instance);
            }
            if one_paint(n, &s) {
                self.fade = opacity;
                let done = self.content(pix, n, &s, sp, instance);
                self.fade = 1.;
                return done;
            }
        }
        if let Some(clips) = &mut clips {
            if let Some(root) = clip {
                self.clip(clips, root, sp)?;
            }
            if luminance.is_none() && filter.is_none() {
                return self.clipped(pix, n, &s, sp, (clips, opacity, instance));
            }
        }
        let area = u64::from(w) * u64::from(h);
        let before = self.layers;
        self.layers = self.layers.checked_sub(area * u64::from(clips.is_some()))?;
        let Some((layer, at)) = self.layer(filter, n, &s, sp, (w, h), instance)? else {
            self.layers = before;
            return Some(());
        };
        let mut cover = None;
        if let Some(clips) = &clips {
            let mask = self.clip_mask(clips, (0, 0), (w, h))?;
            cover = Some(Cover { mask, at: (0, 0) });
        }
        if let Some(root) = luminance {
            self.layers = self.layers.checked_sub(area * 5)?;
            self.work = self.work.checked_sub(area)?;
            let within = layer.used().moved(at);
            let Some(mut mask) = self.mask(root, sp, (w, h), within)? else {
                self.layers = before;
                self.spare(layer);
                return Some(());
            };
            if let Some(clip) = &cover {
                mask.and(&clip.mask);
            }
            cover = Some(mask);
        }
        self.layers = before;
        pix.paste(&layer, at, opacity, cover.as_ref());
        self.spare(layer);
        Some(())
    }
    /// The content of `n` through `clips`, on an image as large as they are. Out of line, as
    /// elements nest.
    #[inline(never)]
    fn clipped(
        &mut self,
        pix: &mut Canvas,
        n: N<'a>,
        s: &Style<'a>,
        mut sp: Space,
        (clips, opacity, instance): (&[Clip], f32, bool),
    ) -> Option<()> {
        let Some((at, size)) = shown_box(clips, (pix.width(), pix.height())) else {
            return Some(());
        };
        let area = u64::from(size.0) * u64::from(size.1);
        let before = self.layers;
        self.layers = self.layers.checked_sub(area * 5)?;
        self.work = self.work.checked_sub(area)?;
        // One that is as large as the drawing is common (of all that lottie draws).
        let all = clips
            .iter()
            .any(|c| c.sp.valid() && canvas::covers(&c.path, c.sp.t, at, size));
        let mask = match all {
            true => None,
            false => Some(self.clip_mask(clips, at, size)?),
        };
        let mut layer = self.canvas(size.0, size.1)?;
        sp.t = sp.t.post_translate(-at.0 as f32, -at.1 as f32);
        self.content(&mut layer, n, s, sp, instance)?;
        self.layers = before;
        if let Some(mask) = &mask {
            layer.cut(mask);
        }
        pix.paste(&layer, at, opacity, None);
        self.spare(layer);
        Some(())
    }
    /// The content of `n` through its filter on an image of its own, and where that image goes on
    /// the one of `canvas` px; `None` in it is nothing. Out of line, as elements nest.
    #[inline(never)]
    fn layer(
        &mut self,
        filter: Option<filter::Filter>,
        n: N<'a>,
        s: &Style<'a>,
        mut sp: Space,
        canvas: (u32, u32),
        instance: bool,
    ) -> Option<Option<(Canvas, (i32, i32))>> {
        let (at, (w, h)) = filter.as_ref().map_or(((0, 0), canvas), |f| (f.at, f.size));
        if w == 0 || h == 0 {
            return Some(None);
        }
        let area = u64::from(w) * u64::from(h);
        self.layers = self.layers.checked_sub(area * 4)?;
        self.work = self.work.checked_sub(area)?;
        let mut layer = self.canvas(w, h)?;
        sp.t = sp.t.post_translate(-at.0 as f32, -at.1 as f32);
        self.content(&mut layer, n, s, sp, instance)?;
        let layer = match filter {
            Some(f) => f
                .apply(layer.into_pixmap(), self.layers + area * 4)
                .map(Canvas::of),
            None => Some(layer),
        };
        Some(layer.map(|l| (l, at)))
    }
    /// The coordinates `target` has in the `<use>` element `n`.
    fn shown(n: N<'_>, target: N<'_>, mut sp: Space) -> Space {
        let (w, h) = sp.size;
        sp.t = sp.t.pre_translate(attr(n, "x", w), attr(n, "y", h));
        if target.has_tag_name("symbol") {
            sp = sp.view(
                target,
                (
                    n.attribute("width").and_then(|v| length(v, w)).unwrap_or(w),
                    n.attribute("height")
                        .and_then(|v| length(v, h))
                        .unwrap_or(h),
                ),
            );
        }
        sp
    }
    fn content(
        &mut self,
        pix: &mut Canvas,
        n: N<'a>,
        s: &Style<'a>,
        sp: Space,
        instance: bool,
    ) -> Option<()> {
        match n.tag_name().name() {
            "symbol" if !instance => {}
            "svg" | "g" | "symbol" | "a" => {
                for child in n.children().filter(N::is_element) {
                    self.node(pix, child, s, sp, false)?
                }
            }
            "use" => {
                let Some(target) = href(n).and_then(|k| self.ids.get(k)).copied() else {
                    return Some(());
                };
                self.expansions = self.expansions.checked_sub(1)?;
                self.node(pix, target, s, Self::shown(n, target, sp), true)?;
            }
            "text" => self.text(pix, n, s, sp)?,
            "image" => self.image(pix, n, s, sp)?,
            _ => {
                if let Some(p) = shapes::shape(n, sp.size, &mut self.segments) {
                    self.draw(pix, p, s, sp)?
                }
            }
        }
        Some(())
    }
}
/// A shape of a `<clipPath>`.
struct Clip {
    path: Path,
    rule: FillRule,
    sp: Space,
}

/// The part of a canvas of `size` px that `clips` can show; `None` when there is none.
fn shown_box(clips: &[Clip], size: (u32, u32)) -> Option<((i32, i32), (u32, u32))> {
    let (mut from, mut to) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for b in clips
        .iter()
        .filter_map(|c| c.path.bounds().transform(c.sp.t))
    {
        from = (from.0.min(b.left()), from.1.min(b.top()));
        to = (to.0.max(b.right()), to.1.max(b.bottom()));
    }
    let (left, top) = (from.0.floor().max(0.), from.1.floor().max(0.));
    let right = to.0.ceil().min(size.0 as f32);
    let bottom = to.1.ceil().min(size.1 as f32);
    (left < right && top < bottom).then(|| {
        let at = (left as i32, top as i32);
        (at, ((right - left) as u32, (bottom - top) as u32))
    })
}

/// Whether `n` is a picture, or a shape with a fill or a stroke but not both: its opacity is that
/// of the paint.
fn one_paint(n: N<'_>, s: &Style<'_>) -> bool {
    n.has_tag_name("image")
        || matches!(
            n.tag_name().name(),
            "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
        ) && (s.get("fill") == "none" || matches!(s.get("stroke"), "" | "none"))
}
/// SVG 2 §8.6: a zero viewBox dimension disables rendering of this viewport, even if the outer
/// CSS box has positive area.
fn empty_view(n: N<'_>) -> bool {
    n.attribute("viewBox")
        .and_then(|s| path::numbers(s, 4))
        .is_some_and(|v| v.len() == 4 && (v[2] == 0. || v[3] == 0.))
}
fn rule(s: &str) -> FillRule {
    if s == "evenodd" {
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    }
}
fn svg(n: N<'_>) -> bool {
    matches!(
        n.tag_name().namespace(),
        None | Some("http://www.w3.org/2000/svg")
    )
}

/// An independent SVG image, rasterized to premultiplied RGBA8 at its natural size. It is
/// drawn again for other sizes ([`DecodedImage::drawn_at`]).
pub fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<DecodedImage, ImageError> {
    File {
        bytes: bytes.into(),
        target: "".into(),
        limits: *limits,
    }
    .decode()
}

/// What `image` shows when the fragment of its URL is `target`: an element that its styles know
/// as `:target`, or a `<view>` (SVG 2 §16.3). `None` when that is what it shows anyway.
pub fn decode_target(
    image: &DecodedImage,
    target: &str,
    limits: &ImageLimits,
) -> Option<DecodedImage> {
    let bytes = image.drawing_source()?;
    let has = |what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    if target.is_empty() || target.len() > 1024 || !(has(":target") || has("<view")) {
        return None;
    }
    File {
        bytes: Arc::clone(bytes),
        target: target.into(),
        limits: *limits,
    }
    .decode()
    .ok()
}

/// The source of an image that could be drawn.
struct File {
    bytes: Arc<[u8]>,
    /// The fragment of its URL.
    target: Box<str>,
    limits: ImageLimits,
}
impl File {
    fn decode(self) -> Result<DecodedImage, ImageError> {
        let (bytes, view) = (&self.bytes, View::Natural(&self.target));
        let (image, natural) = render(bytes, view, &self.limits, &mut (64 << 20), None)?;
        Ok(image.with_drawing(Arc::new(self), natural))
    }
}
impl Drawing for File {
    fn draw(&self, size: (f32, f32), pixels: (u32, u32), work: &mut u64) -> Option<DecodedImage> {
        let view = View::Image(size, pixels, &self.target);
        Some(render(&self.bytes, view, &self.limits, work, None).ok()?.0)
    }

    fn source(&self) -> Option<&Arc<[u8]>> {
        Some(&self.bytes)
    }
}

/// Rasterize the snapshot of an inline `<svg>` (see [`inline::painted_source`]) whose box is
/// `size` px, with `scale` pixels to the px. The opacity, transform and visibility of the root
/// are those of the box. A large box gets fewer pixels, within the limits. `work` is the number
/// of pixels that may be touched for this image and the next ones. `pictures` has what the
/// `<image>` elements in it show.
pub fn draw(
    source: &str,
    size: (f32, f32),
    scale: f32,
    limits: &ImageLimits,
    work: &mut u64,
    pictures: Pictures<'_>,
) -> Result<DecodedImage, ImageError> {
    let (w, h) = size;
    if !(w > 0. && h > 0. && w.is_finite() && h.is_finite() && scale > 0. && scale.is_finite()) {
        return Err(ImageError::Empty);
    }
    let (scale, side) = raster_scale(size, scale, limits);
    let px = |v: f32| ((v * scale).ceil() as u32).clamp(1, side);
    let view = View::Inline(size, (px(w), px(h)));
    Ok(render(source.as_bytes(), view, limits, work, Some(pictures))?.0)
}

/// The scale, at most `scale`, at which a drawing of `size` px keeps the limits of a raster, and
/// the longest side of that.
fn raster_scale(size: (f32, f32), scale: f32, limits: &ImageLimits) -> (f32, u32) {
    let side = limits.max_side.min(MAX_SIDE);
    let area = limits.max_pixels.min(MAX_PIXELS).min(limits.max_alloc / 4);
    let scale = scale
        .min(side as f32 / size.0.max(size.1))
        .min((area as f32).sqrt() / size.0.sqrt() / size.1.sqrt() * 0.99);
    (scale, side)
}

/// What is drawn: for the last two the size of the box in px and of the raster in pixels.
#[derive(Clone, Copy)]
enum View<'a> {
    /// An image file in its natural size, or smaller when that is too much. The text is the
    /// fragment of its URL, also for the next one.
    Natural(&'a str),
    /// An image file in a box.
    Image((f32, f32), (u32, u32), &'a str),
    /// The snapshot of an inline element, whose root has its effects from the box.
    Inline((f32, f32), (u32, u32)),
}

fn render(
    bytes: &[u8],
    view: View<'_>,
    limits: &ImageLimits,
    work: &mut u64,
    given: Option<Pictures<'_>>,
) -> Result<(DecodedImage, NaturalSize), ImageError> {
    let limit = limits.max_encoded_bytes.min(MAX_INPUT);
    if bytes.len() as u64 > limit {
        return Err(ImageError::EncodedTooLarge { limit });
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let text = without_doctype(text).ok_or_else(invalid)?;
    let doc = Document::parse_with_options(
        &text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES,
            ..Default::default()
        },
    )
    .map_err(|_| invalid())?;
    let root = doc.root_element();
    if !root.has_tag_name("svg") || !svg(root) {
        return Err(ImageError::UnsupportedFormat);
    }
    let target = match view {
        View::Natural(target) | View::Image(_, _, target) => Some(target),
        View::Inline(..) => None,
    };
    let rules = style::rules(root, target).ok_or_else(invalid)?;
    let mut budget = MAX_STYLE_WORK;
    let outer = Style::default()
        .cascade(root, &rules, &mut budget)
        .ok_or_else(invalid)?;
    let frame = target
        .filter(|id| !id.is_empty())
        .and_then(|id| {
            let mut views = root
                .descendants()
                .filter(|n| n.has_tag_name("view") && svg(*n));
            views.find(|n| n.attribute("id") == Some(id) && viewbox(*n).is_some())
        })
        .unwrap_or(root);
    let natural = natural(root, frame);
    let (size, (width, height)) = match view {
        View::Image(size, px, _) | View::Inline(size, px) => (size, px),
        View::Natural(_) => {
            // An image without an area is an empty one, not a broken one.
            let (w, h) = natural.concrete(None, None, DEFAULT_SIZE);
            let size = (w.max(1e-3), h.max(1e-3));
            let px = |v: f32| (v.round() as u32).max(1);
            let whole = (px(w), px(h));
            let (scale, side) = raster_scale(size, 1., limits);
            let area = u64::from(whole.0) * u64::from(whole.1);
            let fits = whole.0.max(whole.1) <= side
                && area <= limits.max_pixels.min(MAX_PIXELS).min(limits.max_alloc / 4);
            if fits || side == 0 || !size.0.is_finite() || !size.1.is_finite() {
                (size, whole)
            } else {
                // A large one is there in a smaller raster until it is drawn for its box.
                let px = |v: f32| ((v * scale) as u32).clamp(1, side);
                (size, (px(size.0), px(size.1)))
            }
        }
    };
    let pixels = u64::from(width) * u64::from(height);
    if width > limits.max_side.min(MAX_SIDE)
        || height > limits.max_side.min(MAX_SIDE)
        || pixels > limits.max_pixels.min(MAX_PIXELS)
        || pixels * 4 > limits.max_alloc
    {
        return Err(ImageError::TooLarge { width, height });
    }
    let mut ids = HashMap::new();
    for (i, n) in root.descendants().filter(N::is_element).enumerate() {
        if i >= MAX_ELEMENTS
            || n.ancestors().take(MAX_DEPTH + 1).count() > MAX_DEPTH
            || n.attributes().len() > 128
        {
            return Err(invalid());
        }
        if let Some(id) = n.attribute("id").filter(|s| s.len() <= 1024) {
            ids.entry(id).or_insert(n);
        }
    }
    let mut scene = Scene::new(
        ids,
        rules,
        (*work).min(64 << 20),
        (limits.max_alloc - pixels * 4).min(32 * 1024 * 1024),
    );
    scene.given = given;
    scene.limits = *limits;
    scene.picture_bytes = image::MAX_BYTES;
    let mut pix = Canvas::new(width, height, None).ok_or_else(invalid)?;
    let sp = Space {
        t: Transform::from_scale(width as f32 / size.0, height as f32 / size.1),
        size,
        depth: 0,
    };
    let before = scene.work;
    let done = match view {
        _ if empty_view(frame) => Some(()),
        View::Inline(..) => {
            let sp = Space {
                depth: 1,
                ..sp.view(root, size)
            };
            scene.content(&mut pix, root, &outer, sp, false)
        }
        _ => {
            let sp = sp.image(frame, size, natural);
            scene.node(&mut pix, root, &Style::default(), sp, false)
        }
    };
    // A drawing that was stopped has used what it had.
    *work -= if done.is_some() {
        before - scene.work
    } else {
        before
    };
    done.ok_or_else(invalid)?;
    let image = DecodedImage::from_premultiplied(width, height, pix.into_pixmap().take())
        .ok_or_else(invalid)?;
    Ok((image, natural))
}

#[cfg(test)]
mod tests;
