//! Paths and clips of the 2D context. They are native objects: a chart adds and draws thousands
//! of points per frame, and only their handles pass through script.
//!
//! Points are in canvas pixels: each is mapped by the matrix of the moment it is added.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use boa_engine::{Context, JsData, JsObject, JsResult, JsValue};
use boa_gc::{Finalize, Trace};
use tiny_skia::{FillRule, Path, PathBuilder, PathSegment};

use super::{Kit, illegal, kit};
use crate::dom::events;

/// Commands in one path. An arc is up to nine of them, and a grid of dots is thousands of arcs.
const COMMANDS: usize = 262_144;
/// Clips of one drawing state.
const CLIPS: u32 = 32;
/// What all paths and clips of a context may hold together: one unit is a command or a point, of
/// at most 24 bytes with the drawn form of the path.
const UNITS: usize = 4 << 20;

/// The part of [`UNITS`] that one path has.
pub(super) struct Charge {
    used: Rc<Cell<usize>>,
    own: usize,
}

impl Charge {
    fn new(kit: &Kit) -> Self {
        Charge {
            used: kit.used.clone(),
            own: 0,
        }
    }
    fn set(&mut self, own: usize) {
        self.used
            .set((self.used.get() + own).saturating_sub(self.own));
        self.own = own;
    }
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.set(0);
    }
}

type Pair = [f64; 2];
/// `[a, b, c, d, e, f]` of a canvas transform.
pub(super) type Matrix = [f64; 6];

fn map(m: &Matrix, [x, y]: Pair) -> Pair {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

#[derive(Clone, Copy, PartialEq)]
enum Verb {
    Move,
    Line,
    Quad,
    Cubic,
    Close,
}

impl Verb {
    fn points(self) -> usize {
        match self {
            Verb::Move | Verb::Line => 1,
            Verb::Quad => 2,
            Verb::Cubic => 3,
            Verb::Close => 0,
        }
    }
}

struct Track {
    verbs: Vec<Verb>,
    points: Vec<Pair>,
    /// The last point and the first of its subpath, as the page gave them (not mapped).
    at: Option<Pair>,
    first: Option<Pair>,
    /// The path as it is drawn, once it has been. `Some(None)` is a path with nothing to draw.
    built: Option<Option<Rc<Path>>>,
    charge: Charge,
}

/// The path has [`COMMANDS`] commands.
struct Full;

impl Track {
    fn room(&self, commands: usize) -> Result<(), Full> {
        match self.verbs.len() + commands <= COMMANDS {
            true => Ok(()),
            false => Err(Full),
        }
    }

    /// Adds a command. One with a coordinate that is not finite is ignored.
    fn add(&mut self, m: &Matrix, verb: Verb, points: &[Pair]) -> Result<(), Full> {
        self.room(1)?;
        if !points.as_flattened().iter().all(|v| v.is_finite()) {
            return Ok(());
        }
        self.built = None;
        self.verbs.push(verb);
        self.points.extend(points.iter().map(|&p| map(m, p)));
        match points.last() {
            Some(&last) => {
                self.at = Some(last);
                if verb == Verb::Move {
                    self.first = self.at;
                }
            }
            None => self.at = self.first,
        }
        Ok(())
    }

    /// A line to the point, or the start of a path that has none.
    fn line(&mut self, m: &Matrix, p: Pair) -> Result<(), Full> {
        let verb = match self.at {
            Some(_) => Verb::Line,
            None => Verb::Move,
        };
        self.add(m, verb, &[p])
    }

    fn curve(&mut self, m: &Matrix, verb: Verb, points: &[Pair]) -> Result<(), Full> {
        if !points.as_flattened().iter().all(|v| v.is_finite()) {
            return Ok(());
        }
        if self.at.is_none() {
            self.room(2)?;
            self.add(m, Verb::Move, &points[..1])?;
        }
        self.add(m, verb, points)
    }

    fn rect(&mut self, m: &Matrix, [x, y, w, h]: [f64; 4]) -> Result<(), Full> {
        if ![x, y, w, h].iter().all(|v| v.is_finite()) {
            return Ok(());
        }
        self.room(5)?;
        self.add(m, Verb::Move, &[[x, y]])?;
        self.add(m, Verb::Line, &[[x + w, y]])?;
        self.add(m, Verb::Line, &[[x + w, y + h]])?;
        self.add(m, Verb::Line, &[[x, y + h]])?;
        self.add(m, Verb::Close, &[])
    }

    fn ellipse(&mut self, m: &Matrix, a: [f64; 7], counter: bool) -> Result<(), Full> {
        use std::f64::consts::TAU;
        if !a.iter().all(|v| v.is_finite()) {
            return Ok(());
        }
        let [x, y, rx, ry, angle, start, end] = a;
        let (sin, cos) = angle.sin_cos();
        // The other way round from what the angles say, it goes on to the end angle: from 0 to a
        // whole turn, a circle in both directions.
        let delta = match (counter, end - start) {
            (false, d) if d >= TAU => TAU,
            (true, d) if d <= -TAU => -TAU,
            (false, d) if d < 0. => TAU - (-d % TAU),
            (true, d) if d > 0. => (d % TAU) - TAU,
            (_, d) => d,
        };
        // Angles so large that a turn is lost in them.
        let start = start % TAU;
        let at = |t: f64, along: f64| {
            // The point at the angle `t`, moved along the tangent there.
            let (s, c) = t.sin_cos();
            let (a, b) = (rx * (c - along * s), ry * (s + along * c));
            [x + cos * a - sin * b, y + sin * a + cos * b]
        };
        // A curve for an eighth of a turn is within 5e-6 of the radius.
        let count = (delta.abs() / (TAU / 8.) - 1e-9).ceil().max(0.) as usize;
        self.room(count + 1)?;
        self.line(m, at(start, 0.))?;
        let step = delta / count.max(1) as f64;
        let along = 4. / 3. * (step / 4.).tan();
        for i in 0..count {
            let (from, to) = (start + step * i as f64, start + step * (i + 1) as f64);
            let points = [at(from, along), at(to, -along), at(to, 0.)];
            self.add(m, Verb::Cubic, &points)?;
        }
        Ok(())
    }

    /// `arcTo`: a line towards `p` that a circle of radius `r` rounds off towards `to`.
    fn arc_to(&mut self, m: &Matrix, p: Pair, to: Pair, r: f64) -> Result<(), Full> {
        let Some(at) = self.at else {
            return self.add(m, Verb::Move, &[p]);
        };
        let (a, b) = (at[0] - p[0], at[1] - p[1]);
        let (c, d) = (to[0] - p[0], to[1] - p[1]);
        let (n, q) = (a.hypot(b), c.hypot(d));
        let usable = |v: f64| v != 0. && !v.is_nan();
        if !usable(n) || !usable(q) || !usable(r) || (a * d - b * c).abs() < 1e-8 {
            return self.add(m, Verb::Line, &[p]);
        }
        let (a, b, c, d) = (a / n, b / n, c / q, d / q);
        let half = (a * c + b * d).clamp(-1., 1.).acos() / 2.;
        let (t, k) = (r / half.tan(), r / half.sin() / (a + c).hypot(b + d));
        let (u, v) = ((a + c) * k, (b + d) * k);
        self.ellipse(
            m,
            [
                p[0] + u,
                p[1] + v,
                r,
                r,
                0.,
                (b * t - v).atan2(a * t - u),
                (d * t - v).atan2(c * t - u),
            ],
            a * d - b * c > 0.,
        )
    }

    /// Adds the commands of `from`, mapped by `m`.
    fn append(&mut self, m: &Matrix, from: &Track) -> Result<(), Full> {
        self.room(from.verbs.len())?;
        let mut points = &from.points[..];
        for &verb in &from.verbs {
            let (own, rest) = points.split_at(verb.points());
            points = rest;
            let mut mapped = [[0.; 2]; 3];
            for (to, &p) in mapped.iter_mut().zip(own) {
                *to = map(m, p);
            }
            self.add(&IDENTITY, verb, &mapped[..own.len()])?;
        }
        Ok(())
    }

    /// The path as the painter takes it: `None` if there is nothing to draw.
    fn build(&mut self) -> Option<Rc<Path>> {
        if let Some(built) = &self.built {
            return built.clone();
        }
        let mut b = PathBuilder::with_capacity(self.verbs.len(), self.points.len());
        let mut points = self
            .points
            .iter()
            .map(|p| p.map(|v| v.clamp(-1e7, 1e7) as f32));
        let mut next = || points.next().unwrap_or_default();
        for verb in &self.verbs {
            match verb {
                Verb::Move => {
                    let [x, y] = next();
                    b.move_to(x, y)
                }
                Verb::Line => {
                    let [x, y] = next();
                    b.line_to(x, y)
                }
                Verb::Quad => {
                    let ([a, c], [x, y]) = (next(), next());
                    b.quad_to(a, c, x, y)
                }
                Verb::Cubic => {
                    let ([a, c], [d, e], [x, y]) = (next(), next(), next());
                    b.cubic_to(a, c, d, e, x, y)
                }
                Verb::Close => b.close(),
            }
        }
        let built = b.finish().map(Rc::new);
        self.built = Some(built.clone());
        built
    }

    fn units(&self) -> usize {
        self.verbs.len() + self.points.len()
    }
}

const IDENTITY: Matrix = [1., 0., 0., 1., 0., 0.];

/// A path of the page: the current one of a context, or a `Path2D`.
#[derive(Trace, Finalize, JsData)]
pub(super) struct PathData {
    #[unsafe_ignore_trace]
    track: RefCell<Track>,
}

impl PathData {
    fn new(kit: &Kit) -> Self {
        PathData {
            track: RefCell::new(Track {
                verbs: Vec::new(),
                points: Vec::new(),
                at: None,
                first: None,
                built: None,
                charge: Charge::new(kit),
            }),
        }
    }
}

/// One clip and those before it. The painter keeps the mask of the last one it drew with.
pub(super) struct Clip {
    pub(super) before: Option<Rc<Clip>>,
    /// `None` clips everything away.
    pub(super) path: Option<Rc<Path>>,
    pub(super) rule: FillRule,
    count: u32,
    _charge: Charge,
}

#[derive(Trace, Finalize, JsData)]
pub(super) struct ClipData {
    #[unsafe_ignore_trace]
    clip: Rc<Clip>,
}

pub(super) fn clip_of(v: &JsValue) -> Option<Rc<Clip>> {
    Some(v.as_object()?.downcast_ref::<ClipData>()?.clip.clone())
}

/// The drawn form of the path `v`.
pub(super) fn built(v: &JsValue) -> Option<Rc<Path>> {
    let object = v.as_object()?;
    let data = object.downcast_ref::<PathData>()?;
    data.track.borrow_mut().build()
}

pub(super) fn number(a: &[JsValue], i: usize) -> f64 {
    a.get(i).and_then(JsValue::as_number).unwrap_or(f64::NAN)
}

pub(super) fn matrix(a: &[JsValue], from: usize) -> Matrix {
    std::array::from_fn(|i| number(a, from + i))
}

pub(super) fn rule(v: Option<&JsValue>) -> FillRule {
    match v.is_some_and(JsValue::to_boolean) {
        true => FillRule::EvenOdd,
        false => FillRule::Winding,
    }
}

/// Changes the path `a[0]` with `change`, within the budget of the context.
fn with(
    a: &[JsValue],
    ctx: &mut Context,
    change: impl FnOnce(&mut Track) -> Result<(), Full>,
) -> JsResult<JsValue> {
    let object = a.first().and_then(JsValue::as_object).ok_or_else(illegal)?;
    let used = {
        let data = object.downcast_ref::<PathData>().ok_or_else(illegal)?;
        let mut track = data.track.borrow_mut();
        let done = change(&mut track);
        let units = track.units();
        track.charge.set(units);
        if done.is_err() {
            return Err(events::shared_of(ctx)?.exc("QuotaExceededError", "Path limit"));
        }
        track.charge.used.get()
    };
    if used > UNITS {
        make_room(ctx)?;
    }
    Ok(JsValue::undefined())
}

/// Paths that the page dropped count until a collection.
fn make_room(ctx: &mut Context) -> JsResult<()> {
    let used = kit(ctx).used.clone();
    if used.get() > UNITS {
        ctx.collect_garbage();
    }
    if used.get() > UNITS {
        return Err(events::shared_of(ctx)?.exc("QuotaExceededError", "Canvas path budget"));
    }
    Ok(())
}

/// `track()`: a new path.
pub(super) fn create(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let data = PathData::new(&kit(ctx));
    Ok(JsObject::from_proto_and_data(None, data).into())
}

/// `step(path, op, ...matrix, ...coordinates)`: 0 moves, 1 draws a line (or moves, in a path
/// without a point), 2 and 3 are the curves, 4 closes, 5 is a rectangle, 6 an ellipse, 7 `arcTo`
/// and 8 empties the path.
pub(super) fn step(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let op = number(a, 1) as u8;
    let m = matrix(a, 2);
    let n = |i: usize| number(a, 8 + i);
    let pair = |i: usize| [n(2 * i), n(2 * i + 1)];
    with(a, ctx, |track| match op {
        0 => track.add(&m, Verb::Move, &[pair(0)]),
        1 => track.line(&m, pair(0)),
        2 => track.curve(&m, Verb::Quad, &[pair(0), pair(1)]),
        3 => track.curve(&m, Verb::Cubic, &[pair(0), pair(1), pair(2)]),
        4 if track.at.is_some() => track.add(&m, Verb::Close, &[]),
        5 => track.rect(&m, std::array::from_fn(n)),
        6 => track.ellipse(
            &m,
            std::array::from_fn(n),
            a.get(15).is_some_and(JsValue::to_boolean),
        ),
        7 => track.arc_to(&m, pair(0), pair(1), n(4)),
        8 => {
            track.verbs.clear();
            track.points.clear();
            (track.at, track.first, track.built) = (None, None, None);
            Ok(())
        }
        _ => Ok(()),
    })
}

/// `append(path, from, ...matrix)`: adds the commands of another path, mapped by the matrix.
pub(super) fn append(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let m = matrix(a, 2);
    let from = a.get(1).and_then(JsValue::as_object).ok_or_else(illegal)?;
    let copy = {
        let data = from.downcast_ref::<PathData>().ok_or_else(illegal)?;
        let from = data.track.borrow();
        Track {
            verbs: from.verbs.clone(),
            points: from.points.clone(),
            at: None,
            first: None,
            built: None,
            charge: Charge::new(&kit(ctx)),
        }
    };
    with(a, ctx, |track| track.append(&m, &copy))
}

/// `svgPath(path, text)`: adds the commands of an SVG path string.
pub(super) fn svg(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let d = a.get(1).and_then(JsValue::as_string).ok_or_else(illegal)?;
    if d.len() > 65536 {
        return Err(s.exc("QuotaExceededError", "SVG path limit"));
    }
    let path = lode_svg::path_data(&d.to_std_string_lossy(), COMMANDS)
        .ok_or_else(|| s.exc("SyntaxError", "Invalid SVG path"))?;
    let pair = |p: tiny_skia::Point| [f64::from(p.x), f64::from(p.y)];
    with(a, ctx, |track| {
        for segment in path.segments() {
            match segment {
                PathSegment::MoveTo(p) => track.add(&IDENTITY, Verb::Move, &[pair(p)]),
                PathSegment::LineTo(p) => track.add(&IDENTITY, Verb::Line, &[pair(p)]),
                PathSegment::QuadTo(p, q) => track.add(&IDENTITY, Verb::Quad, &[pair(p), pair(q)]),
                PathSegment::CubicTo(p, q, r) => {
                    track.add(&IDENTITY, Verb::Cubic, &[pair(p), pair(q), pair(r)])
                }
                PathSegment::Close => track.add(&IDENTITY, Verb::Close, &[]),
            }?;
        }
        Ok(())
    })
}

/// `clip(before, path, evenodd)`: the clip `before` (or none) and the path on top of it.
pub(super) fn clip(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let before = a.first().and_then(clip_of);
    let count = before.as_ref().map_or(0, |c| c.count) + 1;
    if count > CLIPS {
        return Err(events::shared_of(ctx)?.exc("QuotaExceededError", "Clip limit"));
    }
    let path = built(a.get(1).ok_or_else(illegal)?);
    let mut charge = Charge::new(&kit(ctx));
    charge.set(
        path.as_ref()
            .map_or(1, |p| 1 + p.verbs().len() + p.points().len()),
    );
    make_room(ctx)?;
    let clip = Rc::new(Clip {
        before,
        path,
        rule: rule(a.get(2)),
        count,
        _charge: charge,
    });
    Ok(JsObject::from_proto_and_data(None, ClipData { clip }).into())
}
