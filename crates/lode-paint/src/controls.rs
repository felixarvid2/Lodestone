//! The marks of form controls that paint themselves (HTML §15.5): a checkbox's box and check, a
//! radio button's ring and dot, the arrow of a `select`. They are built from the ordinary display
//! items (rounded rects, discs, rects), so they need no rasterizer support and are clipped,
//! faded and hit-tested like the rest of the box. Colours follow the common browser form
//! controls: a grey border, a white face, a blue accent when checked, grey when disabled;
//! `accent-color` recolours the accent parts of the checkbox, radio button, `range` slider and
//! `progress` bar (a disabled control stays grey and the `meter` keeps its colours). Also
//! the bars of `progress` and `meter`, the track and thumb of a `range` input and the swatch of a
//! `color` input (HTML §15.5.11 to 15.5.14). `appearance: none` removes the marks of
//! checkboxes, radio buttons, `range`, `progress` and `meter` and the `select` arrow (CSS
//! Basic User Interface 4 §7.2); the swatch of a `color` input is its content and stays.

use lode_css::{BorderRadius, BorderStyle, Color, ComputedStyle, Edges};
use lode_layout::{BulletShape, ControlMark, Point, Rect};

use crate::{CornerRadii, DisplayItem, Radius};

const BORDER: Color = rgb(118, 118, 118);
const FACE: Color = rgb(255, 255, 255);
const ACCENT: Color = rgb(0, 117, 255);
const BORDER_OFF: Color = rgb(190, 190, 190);
const FACE_OFF: Color = rgb(239, 239, 239);
const ACCENT_OFF: Color = rgb(160, 160, 160);
/// The unfilled part of a bar or slider, and the line around it and the filled part.
const TRACK: Color = rgb(239, 239, 239);
const BAR_LINE: Color = Color {
    a: 128,
    ..rgb(118, 118, 118)
};
/// The `meter` fills: optimum, suboptimal and even less good.
const METER_GOOD: Color = rgb(16, 124, 16);
const METER_WARN: Color = rgb(255, 185, 0);
const METER_BAD: Color = rgb(216, 59, 1);
/// The line around a `meter`.
const METER_LINE: Color = rgb(203, 203, 203);

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 255 }
}

fn inset(r: Rect, d: f32) -> Rect {
    Rect {
        x: r.x + d,
        y: r.y + d,
        width: (r.width - 2.0 * d).max(0.0),
        height: (r.height - 2.0 * d).max(0.0),
    }
}

pub(crate) fn round(r: f32) -> CornerRadii {
    let q = Radius { x: r, y: r };
    CornerRadii {
        top_left: q,
        top_right: q,
        bottom_right: q,
        bottom_left: q,
    }
}

/// The middle half of the height of `r`, where bars are.
fn middle(r: Rect) -> Rect {
    Rect {
        y: r.y + r.height / 4.0,
        height: r.height / 2.0,
        ..r
    }
}

/// Draws the bar `r` with round ends: `part` (from its left edge, and the width) in `color`, the
/// rest in [`TRACK`], and `line` around it all.
fn bar(out: &mut Vec<(DisplayItem, Rect)>, r: Rect, part: (f32, f32), color: Color, line: Color) {
    let end = r.height / 2.0;
    let radii = round(end);
    let fill = |rect: Rect, color: Color, radii: CornerRadii| {
        (DisplayItem::RoundedRect { rect, color, radii }, rect)
    };
    out.push(fill(r, TRACK, radii));
    let (from, width) = (part.0, part.1.min(r.width - part.0));
    if width >= 1.0 {
        // Straight where the track goes on.
        let square = Radius { x: 0.0, y: 0.0 };
        let mut ends = round(end.min(width / 2.0));
        if from > 0.0 {
            ends.top_left = square;
            ends.bottom_left = square;
        }
        if from + width < r.width - 0.5 {
            ends.top_right = square;
            ends.bottom_right = square;
        }
        let part = Rect {
            x: r.x + from,
            width,
            ..r
        };
        out.push(fill(part, color, ends));
    }
    let widths = lode_layout::EdgeSizes {
        top: 1.0,
        right: 1.0,
        bottom: 1.0,
        left: 1.0,
    };
    out.push((
        DisplayItem::RoundedBorder {
            rect: r,
            widths,
            colors: Edges::all(line),
            styles: Edges::all(BorderStyle::Solid),
            radii,
        },
        r,
    ));
}

/// The items that draw `mark`, bottom to top, each with the rectangle it covers. A checkbox or
/// radio button is drawn in its content box `content` (so a border, padding or background that
/// an author gives it stay around the mark); the arrow of a select is
/// drawn by [`shape`].
pub(crate) fn items(
    mark: ControlMark,
    content: Rect,
    accent_color: Option<Color>,
) -> Vec<(DisplayItem, Rect)> {
    let mut out = Vec::new();
    let rect = content;
    if !(rect.width > 0.0 && rect.height > 0.0 && rect.width.is_finite() && rect.height.is_finite())
    {
        return out;
    }
    // Fraction in thousandths to px.
    let part = |permille: u16, whole: f32| whole * f32::from(permille.min(1000)) / 1000.0;
    let mut rounded = |r: Rect, color: Color, radius: f32| {
        out.push((
            DisplayItem::RoundedRect {
                rect: r,
                color,
                radii: round(radius),
            },
            r,
        ));
    };
    match mark {
        ControlMark::Checkbox { checked, disabled } => {
            let (border, face, accent) = if disabled {
                (BORDER_OFF, FACE_OFF, ACCENT_OFF)
            } else {
                (BORDER, FACE, accent_color.unwrap_or(ACCENT))
            };
            if checked {
                rounded(rect, accent, 2.0);
            } else {
                rounded(rect, border, 2.0);
                rounded(inset(rect, 1.0), face, 1.0);
            }
            // The check itself is a polygon, see [`shape`].
        }
        ControlMark::Radio { checked, disabled } => {
            let (border, face, accent) = if disabled {
                (BORDER_OFF, FACE_OFF, ACCENT_OFF)
            } else {
                (BORDER, FACE, accent_color.unwrap_or(ACCENT))
            };
            let ring = if checked { accent } else { border };
            let mut disc = |r: Rect, color: Color| {
                out.push((
                    DisplayItem::Bullet {
                        shape: BulletShape::Disc,
                        rect: r,
                        color,
                    },
                    r,
                ));
            };
            disc(rect, ring);
            disc(inset(rect, 1.0), face);
            if checked {
                disc(inset(rect, rect.width.min(rect.height) * 0.19), accent);
            }
        }
        ControlMark::Progress { permille } => {
            // A pill track; the fill (rounded ends too) grows from the left. Indeterminate: a
            // static partial bar in the middle (no animation).
            let accent = accent_color.unwrap_or(ACCENT);
            let part = match permille {
                Some(p) => (0.0, part(p, rect.width)),
                None => (rect.width * 0.3, rect.width * 0.4),
            };
            bar(&mut out, middle(rect), part, accent, BAR_LINE);
        }
        ControlMark::Meter { permille, region } => {
            let color = match region {
                lode_dom::forms::MeterRegion::Optimum => METER_GOOD,
                lode_dom::forms::MeterRegion::Suboptimal => METER_WARN,
                lode_dom::forms::MeterRegion::EvenLessGood => METER_BAD,
            };
            let part = (0.0, part(permille, rect.width));
            bar(&mut out, middle(rect), part, color, METER_LINE);
        }
        ControlMark::Range { permille, disabled } => {
            // The track in the middle, the part up to the thumb in the accent colour, and a disc
            // nearly as high as the box whose centre runs from one radius in to one radius
            // short of the right edge.
            let d = rect.height.min(rect.width);
            let d = if d > 2.0 { d * 15.0 / 16.0 } else { d };
            let r = d / 2.0;
            let accent = if disabled {
                ACCENT_OFF
            } else {
                accent_color.unwrap_or(ACCENT)
            };
            let cx = rect.x + r + part(permille, rect.width - d);
            let track = middle(rect);
            let track = Rect {
                x: track.x + 1.0,
                width: (track.width - 2.0).max(0.0),
                ..track
            };
            let part = (0.0, (cx - track.x).max(0.0));
            bar(&mut out, track, part, accent, BAR_LINE);
            let thumb = Rect {
                x: cx - r,
                y: rect.y + (rect.height - d) / 2.0,
                width: d,
                height: d,
            };
            out.push((
                DisplayItem::Bullet {
                    shape: BulletShape::Disc,
                    rect: thumb,
                    color: accent,
                },
                thumb,
            ));
        }
        ControlMark::Color {
            rgb: [r, g, b],
            disabled,
        } => {
            // The swatch: a thin frame and the colour inside it.
            let frame = if disabled {
                BORDER_OFF
            } else {
                rgb(119, 119, 119)
            };
            let swatch = Rect {
                x: rect.x + 2.0,
                y: rect.y + 1.0,
                width: (rect.width - 4.0).max(0.0),
                height: (rect.height - 2.0).max(0.0),
            };
            rounded(swatch, frame, 0.0);
            rounded(inset(swatch, 1.0), rgb(r, g, b), 0.0);
        }
        // The nested document of an `<iframe>` is painted by the display list builder.
        ControlMark::Frame => {}
        // Drawn as a polygon, see [`shape`].
        ControlMark::SelectArrow { .. } => {}
    }
    out
}

/// What of `mark` is drawn as a polygon over [`items`]: the check of a checkbox with the content
/// box `content`, and the arrow of a drop-down with the border box `border`, which is near its
/// end side. The colour of an arrow is that of the text.
pub(crate) fn shape(
    mark: ControlMark,
    (border, content): (Rect, Rect),
    style: &ComputedStyle,
) -> Option<(Vec<Point>, Color)> {
    let zoom = style.effective_zoom;
    match mark {
        ControlMark::Checkbox { checked: true, .. } => {
            let at = |x: f32, y: f32| Point {
                x: content.x + content.width * x,
                y: content.y + content.height * y,
            };
            let line = [at(0.2, 0.5), at(0.4, 0.7), at(0.8, 0.2)];
            Some((stroke(line, content.height * 0.16), FACE))
        }
        ControlMark::SelectArrow { .. } => {
            let x = if style.direction == lode_css::Direction::Rtl {
                border.x + 8.0 * zoom
            } else {
                border.x + border.width - 9.0 * zoom
            };
            let y = border.y + border.height / 2.0;
            let at = |dx: f32, dy: f32| Point {
                x: x + dx * zoom,
                y: y + dy * zoom,
            };
            let line = [at(-4.0, -2.5), at(0.0, 1.4), at(4.0, -2.5)];
            Some((stroke(line, 2.0 * zoom), style.color))
        }
        _ => None,
    }
}

/// The outline of a line `width` wide through three points, with a mitred corner.
fn stroke([a, b, c]: [Point; 3], width: f32) -> Vec<Point> {
    let normal = |p: Point, q: Point| {
        let (dx, dy) = (q.x - p.x, q.y - p.y);
        let l = dx.hypot(dy).max(f32::MIN_POSITIVE);
        (-dy / l, dx / l)
    };
    let (m, n) = (normal(a, b), normal(b, c));
    let h = width / 2.0;
    let k = h / (1.0 + m.0 * n.0 + m.1 * n.1).max(0.1);
    let moved = |p: Point, d: (f32, f32), by: f32| Point {
        x: p.x + d.0 * by,
        y: p.y + d.1 * by,
    };
    let corner = (m.0 + n.0, m.1 + n.1);
    vec![
        moved(a, m, h),
        moved(b, corner, k),
        moved(c, n, h),
        moved(c, n, -h),
        moved(b, corner, -k),
        moved(a, m, -h),
    ]
}

/// How a control looks that keeps the user agent's look.
pub(crate) struct NativeLook {
    pub face: Color,
    pub border: Color,
    pub width: f32,
    pub radius: f32,
}

/// The look of a button, field or drop-down with the border and background of the user agent
/// style sheet: a thin line with round corners inside the wider border. A page that sets either
/// gets what it asks for, on square corners, and never sees these values. `None` for all other
/// boxes.
pub(crate) fn native_look(style: &ComputedStyle) -> Option<NativeLook> {
    if !style.appearance.draws_native() {
        return None;
    }
    let zoom = style.effective_zoom;
    let border = style.border_style.top;
    let color = style.border_color.top;
    let (width, own_color) = match border {
        BorderStyle::Outset => (2.0, matches!(color.r, 0 | 118 | 255)),
        BorderStyle::Inset => (2.0, color.r == 118),
        BorderStyle::Solid => (1.0, color.r == 118),
        _ => return None,
    };
    let gray = |c: Color| c.r == c.g && c.g == c.b;
    let face = style.background_color;
    let own_face = match border {
        BorderStyle::Outset => matches!(face.r, 239 | 68 | 59),
        BorderStyle::Inset => matches!(face.r, 255 | 37 | 239 | 59),
        _ => matches!(face.r, 255 | 37 | 239 | 68 | 59),
    };
    if !(own_color && own_face && gray(color) && gray(face))
        || face.a == 0
        || style.border_radius != BorderRadius::ZERO
        || style.border_style != Edges::all(border)
        || style.border_color != Edges::all(color)
        || style.border_width != Edges::all(width * zoom)
        || !style.background_image.is_empty()
        || style.background_urls.iter().any(Option::is_some)
    {
        return None;
    }
    let button = border == BorderStyle::Outset;
    Some(NativeLook {
        // A drop-down is lighter than the background it has in its style.
        face: match (border, face.r) {
            (BorderStyle::Solid, 239) if face.a == 255 => FACE,
            (BorderStyle::Solid, 68) => rgb(59, 59, 59),
            _ => face,
        },
        border: Color {
            a: color.a,
            ..BORDER
        },
        width: zoom,
        radius: if button { 2.5 } else { 2.0 } * zoom,
    })
}

/// Whether `appearance: none` removes `mark`: the marks of a checkbox, radio button, `range`,
/// `progress` and `meter` and the `select` arrow. The nested document of an `<iframe>` and the
/// swatch of a `color` input (the value it shows) stay.
pub(crate) fn removed_by_appearance(mark: ControlMark) -> bool {
    matches!(
        mark,
        ControlMark::Checkbox { .. }
            | ControlMark::Radio { .. }
            | ControlMark::Progress { .. }
            | ControlMark::Meter { .. }
            | ControlMark::Range { .. }
            | ControlMark::SelectArrow { .. }
    )
}
