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
use lode_layout::{BulletShape, ControlMark, Dimensions, LayoutBox, Point, Rect};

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

/// The face of a field in the dark color scheme.
const DARK_FACE: Color = rgb(59, 59, 59);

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
    let q = Radius {
        x: r,
        y: r,
        ..Radius::default()
    };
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
        let square = Radius::default();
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
    style: &ComputedStyle,
) -> Vec<(DisplayItem, Rect)> {
    let accent_color = style.accent_color;
    let mut out = Vec::new();
    let rect = mark_area(mark, content);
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
        ControlMark::Picker { .. } => {}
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
            // Lay out the slider in logical coordinates, then transpose only
            // this mark. CSS zoom is already in the physical content box.
            let vertical = style.writing_mode.is_vertical();
            let rtl = style.direction == lode_css::Direction::Rtl;
            let rect = if vertical {
                Rect {
                    x: content.y,
                    y: content.x,
                    width: content.height,
                    height: content.width,
                }
            } else {
                content
            };
            let permille = if rtl {
                1000u16.saturating_sub(permille)
            } else {
                permille
            };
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
            let amount = (cx - track.x).clamp(0.0, track.width);
            let part = if rtl {
                (amount, track.width - amount)
            } else {
                (0.0, amount)
            };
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
            if vertical {
                for (item, area) in &mut out {
                    std::mem::swap(&mut area.x, &mut area.y);
                    std::mem::swap(&mut area.width, &mut area.height);
                    match item {
                        DisplayItem::RoundedRect { rect, radii, .. }
                        | DisplayItem::RoundedBorder { rect, radii, .. } => {
                            *rect = *area;
                            std::mem::swap(&mut radii.bottom_left, &mut radii.top_right);
                        }
                        DisplayItem::Bullet { rect, .. } => *rect = *area,
                        _ => {}
                    }
                }
            }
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
        // See [`legend`].
        ControlMark::Fieldset => {}
    }
    out
}

/// Whether the mark of `b` is there instead of its background: that of a checkbox or a radio
/// button is, as in browsers.
pub(crate) fn covers_background(b: &LayoutBox) -> bool {
    let mark = b.replaced.as_ref().and_then(|r| r.control);
    matches!(
        mark,
        Some(ControlMark::Checkbox { .. } | ControlMark::Radio { .. })
    ) && b.style.appearance.draws_native()
}

/// The part of the content box `content` that `mark` takes: a square in the middle for a checkbox
/// or a radio button.
fn mark_area(mark: ControlMark, content: Rect) -> Rect {
    if !matches!(
        mark,
        ControlMark::Checkbox { .. } | ControlMark::Radio { .. }
    ) {
        return content;
    }
    let side = content.width.min(content.height);
    Rect {
        x: content.x + (content.width - side) / 2.0,
        y: content.y + (content.height - side) / 2.0,
        width: side,
        height: side,
    }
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
            let content = mark_area(mark, content);
            let at = |x: f32, y: f32| Point {
                x: content.x + content.width * x,
                y: content.y + content.height * y,
            };
            let line = [at(0.2, 0.5), at(0.4, 0.7), at(0.8, 0.2)];
            Some((stroke(line, content.height * 0.16), FACE))
        }
        ControlMark::Picker { clock } => Some((picker(clock, content, style), style.color)),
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

/// How far down the background and border of `b` (whose box model in document px is `d`) start
/// when it is a `fieldset` with a rendered legend, at the middle of that, and the border box of
/// the legend, behind which there is no border (HTML §15.3.13).
pub(crate) fn legend(b: &LayoutBox, d: &Dimensions) -> Option<(f32, Rect)> {
    if b.replaced.as_ref()?.control != Some(ControlMark::Fieldset) {
        return None;
    }
    let content = Point {
        x: d.content.x,
        y: d.content.y,
    };
    let gap = lode_layout::placed_border_box(b.children.first()?, content);
    let down = ((gap.height - d.border.top) / 2.0).max(0.0);
    Some((down.min(d.border_box().height), gap))
}

/// What is in and just around the rectangle `r`, without `gap`.
pub(crate) fn all_but(r: Rect, gap: Rect) -> crate::ClipShape {
    let corners = |r: Rect| {
        let (x, y) = (r.x + r.width, r.y + r.height);
        [(r.x, r.y), (x, r.y), (x, y), (r.x, y), (r.x, r.y)].map(|(x, y)| Point { x, y })
    };
    // The gap reaches over the edge of `r`, where a border may round to.
    let up = (r.y - gap.y).max(0.0) + 2.0;
    let around = Rect {
        x: r.x - 2.0,
        y: r.y - up,
        width: r.width + 4.0,
        height: r.height + up + 2.0,
    };
    let (outer, inner) = (corners(around), corners(gap));
    // There and back again between the two, which adds no area.
    let points = outer.into_iter().chain(inner).chain([outer[0]]);
    crate::ClipShape::Polygon {
        points: points.collect(),
        evenodd: true,
    }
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
    let line = style.border_style.top;
    let (edge, face) = (style.border_color.top, style.background_color);
    let tone = |c: Color| (c.r, c.g, c.b, c.a);
    // Each pair of an edge and a face in the user agent style sheet, and how they look: enabled
    // and disabled in the light scheme, then in the dark one.
    let (width, edge, face) = match (line, tone(edge), tone(face)) {
        (BorderStyle::Outset, (0, 0, 0, 255), (239, 239, 239, 255)) => (2.0, BORDER, face),
        (BorderStyle::Outset, (118, 118, 118, 77), (239, 239, 239, 77)) => {
            (2.0, edge, rgb(238, 238, 238))
        }
        (BorderStyle::Outset, (255, 255, 255, 255), (107, 107, 107, 255)) => (2.0, face, face),
        (BorderStyle::Outset, (195, 195, 195, 77), (19, 1, 1, 77)) => {
            (2.0, rgb(54, 54, 54), rgb(54, 54, 54))
        }
        (BorderStyle::Inset | BorderStyle::Solid, (118 | 133, _, _, _), face_tone)
            if edge.r == edge.g && edge.g == edge.b =>
        {
            let width = if line == BorderStyle::Inset { 2.0 } else { 1.0 };
            let face = match face_tone {
                (255, 255, 255, 255) | (59, 59, 59, 255) | (239, 239, 239, 77) => face,
                (59, 59, 59, 77) => DARK_FACE,
                // A drop-down looks like a field, whatever its background color is.
                (239, 239, 239, 255) if width == 1.0 => FACE,
                (107, 107, 107, 255) if width == 1.0 => DARK_FACE,
                _ => return None,
            };
            (width, edge, face)
        }
        _ => return None,
    };
    if style.border_radius != BorderRadius::ZERO
        || style.border_style != Edges::all(line)
        || style.border_color != Edges::all(style.border_color.top)
        || style.border_width != Edges::all(width * zoom)
        || !style.background_image.is_empty()
        || style.background_urls.iter().any(Option::is_some)
    {
        return None;
    }
    Some(NativeLook {
        face,
        border: edge,
        width: zoom,
        radius: if line == BorderStyle::Outset {
            2.5
        } else {
            2.0
        } * zoom,
    })
}

/// The sign of a date or time input with the content box `content`, near its end side: one line
/// around the filled areas and, the other way, their holes.
fn picker(clock: bool, content: Rect, style: &ComputedStyle) -> Vec<Point> {
    let zoom = style.effective_zoom;
    let (size, room) = if clock {
        (14.0 * zoom, 3.0 * zoom)
    } else {
        (style.font_size, 2.0 * zoom)
    };
    let x = if style.direction == lode_css::Direction::Rtl {
        content.x + room
    } else {
        content.x + content.width - room - size
    };
    let y = content.y + (content.height - size) / 2.0;
    // In a square of 24 units.
    let at = |(px, py): (f32, f32)| Point {
        x: x + px * size / 24.0,
        y: y + py * size / 24.0,
    };
    let shape: Vec<(f32, f32)> = if clock {
        let ring = |r: f32, way: f32| {
            (0..=32).map(move |i| {
                let (s, c) = (way * i as f32 * std::f32::consts::TAU / 32.0).sin_cos();
                (12.0 + r * s, 12.0 - r * c)
            })
        };
        let hands = [
            (12.0, 7.0),
            (12.75, 7.0),
            (12.75, 12.3),
            (17.0, 14.9),
            (16.2, 16.2),
            (11.0, 13.0),
            (11.0, 7.0),
            (12.0, 7.0),
        ];
        (ring(10.0, 1.0).chain(ring(8.0, -1.0)))
            .chain(hands)
            .chain([(12.0, 4.0), (12.0, 2.0)])
            .collect()
    } else {
        vec![
            (2.0, 3.0),
            (5.0, 3.0),
            (5.0, 1.0),
            (7.0, 1.0),
            (7.0, 3.0),
            (17.0, 3.0),
            (17.0, 1.0),
            (19.0, 1.0),
            (19.0, 3.0),
            (22.0, 3.0),
            (22.0, 23.0),
            (2.0, 23.0),
            (2.0, 8.0),
            (4.0, 8.0),
            (4.0, 21.0),
            (20.0, 21.0),
            (20.0, 8.0),
            (2.0, 8.0),
        ]
    };
    shape.into_iter().map(at).collect()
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
