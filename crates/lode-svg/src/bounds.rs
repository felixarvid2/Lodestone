//! Where the elements of an inline `<svg>` are, for scripts: nothing is drawn.
use crate::inline::MARK;
use crate::{Document, MAX_DEPTH, MAX_ELEMENTS, N, ParsingOptions, Scene, Space, Style};
use crate::{attr, empty_view, href, length, shapes, style, svg};
use std::collections::HashMap;
use tiny_skia::{PathSegment, Point, Transform};

/// Where an element is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The bounding box of its geometry without strokes, markers and clipping, in its own
    /// coordinates: `x`, `y`, width and height.
    pub bbox: [f32; 4],
    /// Its coordinates to px in the box of the `<svg>`, as `matrix(a b c d e f)`.
    pub matrix: [f32; 6],
}

/// Left, top, right and bottom.
type Edges = [f32; 4];

fn union(a: Option<Edges>, b: Edges) -> Option<Edges> {
    Some(a.map_or(b, |a| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    }))
}

fn mapped(t: Transform, [l, u, r, d]: Edges) -> Edges {
    let mut points = [(l, u), (r, u), (r, d), (l, d)].map(|(x, y)| Point::from_xy(x, y));
    t.map_points(&mut points);
    let mut out = [points[0].x, points[0].y, points[0].x, points[0].y];
    for p in points {
        out = [
            out[0].min(p.x),
            out[1].min(p.y),
            out[2].max(p.x),
            out[3].max(p.y),
        ];
    }
    out
}

/// The elements of the snapshot of an inline `<svg>` made by [`crate::inline::marked_source`]
/// whose box is `size` px that are rendered, by their marks.
pub fn places(source: &str, size: (f32, f32)) -> Option<Vec<(usize, Place)>> {
    places_with_strokes(source, size, false)
}

/// Like [`places`], with the strokes of the shapes counted when `strokes` is true.
pub fn places_with_strokes(
    source: &str,
    size: (f32, f32),
    strokes: bool,
) -> Option<Vec<(usize, Place)>> {
    if !(size.0 > 0. && size.1 > 0. && size.0.is_finite() && size.1.is_finite()) {
        return None;
    }
    let doc = Document::parse_with_options(
        source,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: crate::MAX_XML_NODES,
            ..Default::default()
        },
    )
    .ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("svg") || !svg(root) || empty_view(root) {
        return None;
    }
    let mut ids = HashMap::new();
    for (i, n) in root.descendants().filter(N::is_element).enumerate() {
        if i >= MAX_ELEMENTS {
            return None;
        }
        if let Some(id) = n.attribute("id").filter(|s| s.len() <= 1024) {
            ids.entry(id).or_insert(n);
        }
    }
    let mut scene = Scene::new(ids, style::rules(root, None)?, 0, 0);
    scene.strokes = strokes;
    let outer = Style::default().cascade(root, &scene.rules, &mut scene.bytes_left)?;
    let sp = Space {
        depth: 1,
        ..Space {
            t: Transform::identity(),
            size,
            depth: 0,
        }
        .view(root, size)
    };
    let mut out = Vec::new();
    // What is too much ends the walk; the elements before it have their places.
    if let Some(own) = scene.children(root, &outer, sp, &mut Some(&mut out)) {
        record(root, own, sp, &mut Some(&mut out));
    }
    Some(out)
}

/// Where the places go; `None` in what a `<use>` shows, which is not where its elements are.
type Out<'o> = Option<&'o mut Vec<(usize, Place)>>;

impl<'a> Scene<'a> {
    /// The box of what is in `n` (a container, `<use>` or `<text>`), in its own coordinates.
    pub(crate) fn content_box(&mut self, n: N<'a>, s: &Style<'a>, sp: Space) -> Option<[f32; 4]> {
        if n.has_tag_name("text") {
            return self.text_box(n, s, sp, &mut None)?;
        }
        if n.has_tag_name("use") {
            let target = href(n).and_then(|k| self.ids.get(k)).copied()?;
            self.expansions = self.expansions.checked_sub(1)?;
            let shown = Self::shown(n, target, sp);
            let own = self.place_of(target, s, shown, true, &mut None)??;
            return into(sp, shown, own);
        }
        self.children(n, s, sp, &mut None)?
    }

    /// The box of `n`, which is not a shape, in the coordinates `around` it, as if it had no
    /// transform of its own.
    pub(crate) fn untransformed_box(
        &mut self,
        n: N<'a>,
        s: &Style<'a>,
        around: Space,
    ) -> Option<Edges> {
        if n.has_tag_name("image") {
            return Some(image_box(n, around));
        }
        let sp = Space {
            depth: around.depth + 1,
            ..around
        };
        self.content_box(n, s, sp)
    }

    /// The box of the children of `n` in the coordinates `sp`.
    fn children(
        &mut self,
        n: N<'a>,
        s: &Style<'a>,
        sp: Space,
        out: &mut Out<'_>,
    ) -> Option<Option<Edges>> {
        let mut all = None;
        for child in n.children().filter(N::is_element) {
            if let Some(b) = self.place_of(child, s, sp, false, out)? {
                all = union(all, b);
            }
        }
        Some(all)
    }

    /// Records where `n` is and returns its box in the coordinates `around` it.
    fn place_of(
        &mut self,
        n: N<'a>,
        parent: &Style<'a>,
        around: Space,
        instance: bool,
        out: &mut Out<'_>,
    ) -> Option<Option<Edges>> {
        self.visit(n)?;
        if around.depth > MAX_DEPTH {
            return None;
        }
        let name = n.tag_name().name();
        if !svg(n) || (matches!(name, "svg" | "symbol") && empty_view(n)) {
            return Some(None);
        }
        let s = parent.cascade(n, &self.rules, &mut self.bytes_left)?;
        match s.get("display") {
            "none" => return Some(None),
            "contents" => {
                let sp = Space {
                    depth: around.depth + 1,
                    ..around
                };
                return self.children(n, &s, sp, out);
            }
            _ => {}
        }
        let mut sp = self.placed(n, &s, around);
        sp.depth += 1;
        if !sp.valid() {
            return Some(None);
        }
        let own = match name {
            "symbol" if !instance => return Some(None),
            "svg" | "g" | "symbol" | "a" | "switch" => self.children(n, &s, sp, out)?,
            "use" => match href(n).and_then(|k| self.ids.get(k)).copied() {
                Some(target) => {
                    self.expansions = self.expansions.checked_sub(1)?;
                    let shown = Self::shown(n, target, sp);
                    self.place_of(target, &s, shown, true, &mut None)?
                        .and_then(|b| into(sp, shown, b))
                }
                None => None,
            },
            "text" => self.text_box(n, &s, sp, out)?,
            "image" | "rect" => Some(image_box(n, sp)),
            "path" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => {
                shapes::shape(n, sp.size, &mut self.segments)
                    .and_then(|p| p.compute_tight_bounds())
                    .map(|b| [b.left(), b.top(), b.right(), b.bottom()])
            }
            _ => return Some(None),
        };
        let shape = matches!(
            name,
            "rect" | "path" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
        );
        let more = if self.strokes && shape {
            s.stroke_extent() / 2.
        } else {
            0.
        };
        let own = own.map(|[l, t, r, b]| [l - more, t - more, r + more, b + more]);
        if name != "text" {
            record(n, own, sp, out);
        }
        Some(own.and_then(|b| into(around, sp, b)))
    }

    /// The box of the `<text>` element `n`; records it and the elements in it.
    fn text_box(
        &mut self,
        n: N<'a>,
        s: &Style<'a>,
        sp: Space,
        out: &mut Out<'_>,
    ) -> Option<Option<Edges>> {
        let (elements, pieces) = self.lay_out_text(n, s, sp.size)?;
        let scale = (sp.t.sx * sp.t.sy - sp.t.kx * sp.t.ky).abs().sqrt();
        let mut boxes: Vec<Option<Edges>> = vec![None; elements.len()];
        for piece in &pieces {
            let own = boxes.get_mut(piece.element)?;
            *own = union(*own, piece.cell(scale));
        }
        // What is in an element comes after it.
        for (at, e) in elements.iter().enumerate().rev() {
            let own = boxes.get(at).copied().flatten();
            record(e.node, own, sp, out);
            if let (Some(b), true) = (own, at > 0) {
                let around = boxes.get_mut(e.parent)?;
                *around = union(*around, b);
            }
        }
        boxes.first().copied()
    }
}

/// The box that the attributes of an `<image>` or a `<rect>` give.
fn image_box(n: N<'_>, sp: Space) -> Edges {
    let (x, y) = (attr(n, "x", sp.size.0), attr(n, "y", sp.size.1));
    let side = |k, base| {
        n.attribute(k)
            .and_then(|v| length(v, base))
            .unwrap_or(0.)
            .max(0.)
    };
    let (w, h) = (side("width", sp.size.0), side("height", sp.size.1));
    [x, y, x + w, y + h]
}

/// `b`, in the coordinates `from`, in the coordinates `to`.
fn into(to: Space, from: Space, b: Edges) -> Option<Edges> {
    let back = to.t.invert()?;
    Some(mapped(back.pre_concat(from.t), b))
}

fn record(n: N<'_>, own: Option<Edges>, sp: Space, out: &mut Out<'_>) {
    let Some(mark) = n.attribute(MARK).and_then(|m| m.parse().ok()) else {
        return;
    };
    if let Some(out) = out {
        let [l, t, r, b] = own.unwrap_or_default();
        let m = sp.t;
        out.push((
            mark,
            Place {
                bbox: [l, t, r - l, b - t],
                matrix: [m.sx, m.ky, m.kx, m.sy, m.tx, m.ty],
            },
        ));
    }
}

/// The length of a shape in its own coordinates and points on it: see [`Outline::of`].
#[derive(Debug)]
pub struct Outline {
    /// The points of the outline as lines, and how far each is from the start; a point with
    /// `false` starts a part of its own.
    points: Vec<(Point, f32, bool)>,
}

impl Outline {
    /// The outline of the shape in `source` (one element, see [`crate::inline::source`]).
    pub fn of(source: &str, viewport: (f32, f32)) -> Option<Outline> {
        let path = crate::shape_path(source, viewport)?;
        let mut points: Vec<(Point, f32, bool)> = Vec::new();
        let (mut start, mut at, mut len) = (Point::zero(), Point::zero(), 0.0f32);
        let mut to = |points: &mut Vec<(Point, f32, bool)>, at: &mut Point, p: Point| {
            len += (p.x - at.x).hypot(p.y - at.y);
            points.push((p, len, true));
            *at = p;
        };
        const STEPS: u32 = 64;
        for segment in path.segments() {
            let from = at;
            match segment {
                PathSegment::MoveTo(p) => {
                    let so_far = points.last().map_or(0.0, |p| p.1);
                    points.push((p, so_far, false));
                    (start, at) = (p, p);
                }
                PathSegment::LineTo(p) => to(&mut points, &mut at, p),
                PathSegment::QuadTo(a, b) => {
                    for i in 1..=STEPS {
                        let t = i as f32 / STEPS as f32;
                        let u = 1.0 - t;
                        let mix = |f: f32, a: f32, b: f32| u * u * f + 2.0 * u * t * a + t * t * b;
                        let p = Point::from_xy(mix(from.x, a.x, b.x), mix(from.y, a.y, b.y));
                        to(&mut points, &mut at, p);
                    }
                }
                PathSegment::CubicTo(a, b, c) => {
                    for i in 1..=STEPS {
                        let t = i as f32 / STEPS as f32;
                        let u = 1.0 - t;
                        let mix = |f: f32, a: f32, b: f32, c: f32| {
                            u * u * u * f
                                + 3.0 * u * u * t * a
                                + 3.0 * u * t * t * b
                                + t * t * t * c
                        };
                        let p =
                            Point::from_xy(mix(from.x, a.x, b.x, c.x), mix(from.y, a.y, b.y, c.y));
                        to(&mut points, &mut at, p);
                    }
                }
                PathSegment::Close => to(&mut points, &mut at, start),
            }
        }
        Some(Outline { points })
    }

    pub fn length(&self) -> f32 {
        self.points.last().map_or(0.0, |p| p.1)
    }

    /// The point `distance` along the outline, or the nearest end.
    pub fn point(&self, distance: f32) -> Option<(f32, f32)> {
        let i = self.points.partition_point(|p| p.1 < distance);
        let Some(&(p, end, joined)) = self.points.get(i) else {
            return self.points.last().map(|p| (p.0.x, p.0.y));
        };
        if let Some(&(before, start, _)) = i.checked_sub(1).and_then(|i| self.points.get(i))
            && joined
            && end > start
        {
            let t = ((distance - start) / (end - start)).clamp(0.0, 1.0);
            return Some((
                before.x + (p.x - before.x) * t,
                before.y + (p.y - before.y) * t,
            ));
        }
        Some((p.x, p.y))
    }
}
