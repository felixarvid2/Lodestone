//! The marks of form controls that paint themselves (HTML §15.5): a checkbox's box and check, a
//! radio button's ring and dot, the arrow of a `select`. They are built from the ordinary display
//! items (rounded rects, discs, rects), so they need no rasterizer support and are clipped,
//! faded and hit-tested like the rest of the box. Colours follow the common browser form
//! controls: a grey border, a white face, a blue accent when checked, grey when disabled. Also
//! the bars of `progress` and `meter`, the track and thumb of a `range` input and the swatch of a
//! `color` input (HTML §15.5.11 to 15.5.14).

use lode_css::Color;
use lode_layout::{BulletShape, ControlMark, Rect};

use crate::{CornerRadii, DisplayItem, Radius};

const BORDER: Color = rgb(118, 118, 118);
const FACE: Color = rgb(255, 255, 255);
const ACCENT: Color = rgb(0, 117, 255);
const BORDER_OFF: Color = rgb(190, 190, 190);
const FACE_OFF: Color = rgb(239, 239, 239);
const ACCENT_OFF: Color = rgb(160, 160, 160);
const ARROW: Color = rgb(0, 0, 0);
const ARROW_OFF: Color = rgb(138, 138, 138);
/// The track of a `progress` bar or `meter` gauge.
const TRACK: Color = rgb(224, 224, 224);
/// The fill of a `progress` bar.
const PROGRESS: Color = rgb(26, 115, 232);
/// The `meter` fills: optimum, suboptimal and even less good.
const METER_GOOD: Color = rgb(30, 160, 60);
const METER_WARN: Color = rgb(245, 190, 0);
const METER_BAD: Color = rgb(220, 50, 47);
/// The unfilled part of a `range` track.
const SLIDER_TRACK: Color = rgb(201, 201, 201);
const SLIDER_TRACK_OFF: Color = rgb(225, 225, 225);
/// The highlight behind a selected option of a list box: `#3390FF` at alpha 0.4, like the
/// default selection highlight.
const SELECTED: Color = Color {
    r: 0x33,
    g: 0x90,
    b: 0xFF,
    a: 0x66,
};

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

fn round(r: f32) -> CornerRadii {
    let q = Radius { x: r, y: r };
    CornerRadii {
        top_left: q,
        top_right: q,
        bottom_right: q,
        bottom_left: q,
    }
}

/// The items that draw `mark`, bottom to top, each with the rectangle it covers. A checkbox or
/// radio button is drawn in its content box `content` (so a border, padding or background that
/// an author gives it stay around the mark); the arrow of a select sits in the border box
/// `border`.
pub(crate) fn items(mark: ControlMark, border: Rect, content: Rect) -> Vec<(DisplayItem, Rect)> {
    let mut out = Vec::new();
    let rect = match mark {
        ControlMark::SelectArrow { .. } => border,
        _ => content,
    };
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
                (BORDER, FACE, ACCENT)
            };
            if checked {
                rounded(rect, accent, 2.0);
            } else {
                rounded(rect, border, 2.0);
                rounded(inset(rect, 1.0), face, 1.0);
            }
            if checked {
                // A check mark made of small squares along two strokes, in a 13 x 13 grid scaled
                // to the box: (3, 6.5) to (5.5, 9.5) to (10, 3.5).
                let s = rect.width.min(rect.height) / 13.0;
                let t = 1.8 * s;
                let (ox, oy) = (
                    rect.x + (rect.width - 13.0 * s) / 2.0,
                    rect.y + (rect.height - 13.0 * s) / 2.0,
                );
                let mut dots = Vec::new();
                let stroke = |dots: &mut Vec<Rect>, a: (f32, f32), b: (f32, f32)| {
                    let n = 6;
                    for i in 0..=n {
                        let f = i as f32 / n as f32;
                        dots.push(Rect {
                            x: ox + (a.0 + (b.0 - a.0) * f) * s - t / 2.0,
                            y: oy + (a.1 + (b.1 - a.1) * f) * s - t / 2.0,
                            width: t,
                            height: t,
                        });
                    }
                };
                stroke(&mut dots, (3.2, 6.6), (5.5, 9.0));
                stroke(&mut dots, (5.5, 9.0), (9.8, 3.8));
                for d in dots {
                    out.push((
                        DisplayItem::SolidRect {
                            rect: d,
                            color: FACE,
                        },
                        d,
                    ));
                }
            }
        }
        ControlMark::Radio { checked, disabled } => {
            let (border, face, accent) = if disabled {
                (BORDER_OFF, FACE_OFF, ACCENT_OFF)
            } else {
                (BORDER, FACE, ACCENT)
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
                disc(inset(rect, rect.width.min(rect.height) * 0.27), accent);
            }
        }
        ControlMark::Progress { permille } => {
            // A pill track; the fill (rounded ends too) grows from the left. Indeterminate: a
            // static partial bar in the middle (no animation).
            let r = rect.height / 2.0;
            rounded(rect, TRACK, r);
            let (x0, w) = match permille {
                Some(p) => (0.0, part(p, rect.width)),
                None => (rect.width * 0.3, rect.width * 0.4),
            };
            if w >= 1.0 {
                let fill = Rect {
                    x: rect.x + x0,
                    y: rect.y,
                    width: w,
                    height: rect.height,
                };
                rounded(fill, PROGRESS, r.min(w / 2.0));
            }
        }
        ControlMark::Meter { permille, region } => {
            let r = rect.height / 2.0;
            rounded(rect, TRACK, r);
            let w = part(permille, rect.width);
            if w >= 1.0 {
                let color = match region {
                    lode_dom::forms::MeterRegion::Optimum => METER_GOOD,
                    lode_dom::forms::MeterRegion::Suboptimal => METER_WARN,
                    lode_dom::forms::MeterRegion::EvenLessGood => METER_BAD,
                };
                let fill = Rect { width: w, ..rect };
                rounded(fill, color, r.min(w / 2.0));
            }
        }
        ControlMark::Range { permille, disabled } => {
            // A 4 px track in the middle, the part up to the thumb in the accent colour, and a
            // disc as high as the box whose centre runs from one radius in to one radius short
            // of the right edge.
            let d = rect.height.min(rect.width);
            let r = d / 2.0;
            let (accent, rest) = if disabled {
                (ACCENT_OFF, SLIDER_TRACK_OFF)
            } else {
                (ACCENT, SLIDER_TRACK)
            };
            let cx = rect.x + r + part(permille, rect.width - d);
            let track = Rect {
                x: rect.x,
                y: rect.y + rect.height / 2.0 - 2.0,
                width: rect.width,
                height: 4.0,
            };
            rounded(track, rest, 2.0);
            let filled = Rect {
                width: (cx - rect.x).max(0.0),
                ..track
            };
            if filled.width >= 1.0 {
                rounded(filled, accent, 2.0f32.min(filled.width / 2.0));
            }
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
            // The swatch: a thin dark frame and the colour inside it.
            let frame = if disabled {
                BORDER_OFF
            } else {
                rgb(70, 70, 70)
            };
            rounded(rect, frame, 1.0);
            rounded(inset(rect, 1.0), rgb(r, g, b), 0.0);
        }
        // The nested document of an `<iframe>` is painted by the display list builder.
        ControlMark::Frame => {}
        ControlMark::SelectArrow { disabled } => {
            let color = if disabled { ARROW_OFF } else { ARROW };
            // A down-pointing triangle of four rows, 8 px from the right edge.
            let cx = rect.x + rect.width - 11.0;
            let top = rect.y + rect.height / 2.0 - 2.0;
            for (i, w) in [8.0f32, 6.0, 4.0, 2.0].into_iter().enumerate() {
                let r = Rect {
                    x: cx - w / 2.0,
                    y: top + i as f32,
                    width: w,
                    height: 1.0,
                };
                out.push((DisplayItem::SolidRect { rect: r, color }, r));
            }
        }
        ControlMark::ListBox {
            rows,
            selected,
            row_height_milli,
        } => {
            // One highlight per selected row that fits in the content box (the rows are
            // `rows` high, at most 1000, and only the first 512 options can be selected).
            let h = row_height_milli as f32 / 1000.0;
            let bottom = rect.y + rect.height;
            let visible = usize::from(rows).min(selected.len() * 64);
            if h > 0.0 && h.is_finite() {
                for i in 0..visible {
                    if selected[i / 64] & (1u64 << (i % 64)) == 0 {
                        continue;
                    }
                    let y = rect.y + i as f32 * h;
                    let end = (y + h).min(bottom);
                    if end > y {
                        let band = Rect {
                            x: rect.x,
                            y,
                            width: rect.width,
                            height: end - y,
                        };
                        out.push((
                            DisplayItem::SolidRect {
                                rect: band,
                                color: SELECTED,
                            },
                            band,
                        ));
                    }
                }
            }
        }
    }
    out
}
