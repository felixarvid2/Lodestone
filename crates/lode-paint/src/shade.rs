//! The two tones of `inset`, `outset`, `groove` and `ridge` borders (CSS Backgrounds 3 §4.2
//! leaves them open): those of Chromium. They are worked out when the display list is built, so
//! the rasterizers only draw solid sides.

use lode_css::{BorderStyle, Color, Edges};
use lode_layout::{EdgeSizes, Rect};

use crate::{CornerRadii, DisplayItem, Extent, ListBuilder};

/// What a tone is lighter or darker than the colour it comes from, in the largest channel.
const STEP: f32 = 84.0;

fn largest(c: Color) -> f32 {
    f32::from(c.r.max(c.g).max(c.b))
}

fn scaled(c: Color, factor: f32) -> Color {
    let f = |v: u8| (f32::from(v) * factor).round().clamp(0.0, 255.0) as u8;
    Color {
        r: f(c.r),
        g: f(c.g),
        b: f(c.b),
        a: c.a,
    }
}

fn darker(c: Color) -> Color {
    let v = largest(c);
    scaled(c, if v > STEP { (v - STEP) / v } else { 0.0 })
}

fn lighter(c: Color) -> Color {
    let v = largest(c);
    if v == 0.0 {
        let tone = STEP as u8;
        return Color {
            r: tone,
            g: tone,
            b: tone,
            a: c.a,
        };
    }
    scaled(c, (v + STEP).min(255.0) / v)
}

/// The relative luminance (WCAG 2) of `c`, without its alpha.
fn luminance(c: Color) -> f32 {
    let f = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
}

/// The dark and the light tone of `c`. A colour too dark to tell from its darker tone is
/// lightened for both.
fn tones(c: Color) -> (Color, Color) {
    let dark = darker(c);
    if (luminance(c) + 0.05) / (luminance(dark) + 0.05) < 1.3 {
        let l = lighter(c);
        (l, lighter(l))
    } else if largest(c) >= 235.0 {
        (dark, c)
    } else {
        (dark, lighter(c))
    }
}

/// Pushes a border: as one item or, with a `groove` or `ridge` side, as its outer and inner
/// half.
pub(crate) fn push_border(
    out: &mut ListBuilder,
    rect: Rect,
    widths: EdgeSizes,
    colors: Edges<Color>,
    styles: Edges<BorderStyle>,
    radii: CornerRadii,
) {
    use BorderStyle as S;
    // The tone of the outer half of a side and that of the inner one, for a side at the top or
    // left (`first`) or at the bottom or right.
    let tone = |style: S, color: Color, width: f32, first: bool| -> (Color, Color) {
        // The line of an `<hr>`, whose `gray` stands for this lighter one.
        let hr =
            style == S::Inset && width == 1.0 && (color.r, color.g, color.b) == (128, 128, 128);
        let color = if hr {
            Color {
                r: 238,
                g: 238,
                b: 238,
                a: color.a,
            }
        } else {
            color
        };
        let of = |sunk: bool| {
            let (dark, light) = tones(color);
            if sunk == first { dark } else { light }
        };
        match style {
            S::Inset => (of(true), of(true)),
            S::Outset => (of(false), of(false)),
            S::Groove => (of(true), of(false)),
            S::Ridge => (of(false), of(true)),
            _ => (color, color),
        }
    };
    let top = tone(styles.top, colors.top, widths.top, true);
    let right = tone(styles.right, colors.right, widths.right, false);
    let bottom = tone(styles.bottom, colors.bottom, widths.bottom, false);
    let left = tone(styles.left, colors.left, widths.left, true);
    // A half is a whole number of px, the outer one the larger; a line of one is not halved.
    let halved = |style: S| matches!(style, S::Groove | S::Ridge);
    let half = |style: S, w: f32| {
        if halved(style) {
            (w / 2.0).ceil().min(w)
        } else {
            w
        }
    };
    let outer = EdgeSizes {
        top: half(styles.top, widths.top),
        right: half(styles.right, widths.right),
        bottom: half(styles.bottom, widths.bottom),
        left: half(styles.left, widths.left),
    };
    let mut push = |rect: Rect, widths: EdgeSizes, colors: Edges<Color>, radii: CornerRadii| {
        let item = if radii.is_zero() {
            DisplayItem::Border {
                rect,
                widths,
                colors,
                styles,
            }
        } else {
            DisplayItem::RoundedBorder {
                rect,
                widths,
                colors,
                styles,
                radii,
            }
        };
        out.push(item, Extent::of_rect(rect));
    };
    push(
        rect,
        outer,
        Edges {
            top: top.0,
            right: right.0,
            bottom: bottom.0,
            left: left.0,
        },
        radii,
    );
    let inner = EdgeSizes {
        top: widths.top - outer.top,
        right: widths.right - outer.right,
        bottom: widths.bottom - outer.bottom,
        left: widths.left - outer.left,
    };
    if inner.top > 0.0 || inner.right > 0.0 || inner.bottom > 0.0 || inner.left > 0.0 {
        push(
            Rect {
                x: rect.x + outer.left,
                y: rect.y + outer.top,
                width: (rect.width - outer.left - outer.right).max(0.0),
                height: (rect.height - outer.top - outer.bottom).max(0.0),
            },
            inner,
            Edges {
                top: top.1,
                right: right.1,
                bottom: bottom.1,
                left: left.1,
            },
            radii.inset(outer),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tones_are_those_of_chromium() {
        let gray = |v: u8| Color {
            r: v,
            g: v,
            b: v,
            a: 255,
        };
        for (c, dark, light) in [
            (0, 84, 168),
            (32, 116, 200),
            (36, 0, 120),
            (128, 44, 212),
            (192, 108, 255),
            (238, 154, 238),
            (255, 171, 255),
        ] {
            assert_eq!(tones(gray(c)), (gray(dark), gray(light)), "{c}");
        }
        let rgb = |r, g, b| Color { r, g, b, a: 255 };
        assert_eq!(tones(rgb(255, 0, 0)), (rgb(171, 0, 0), rgb(255, 0, 0)));
        assert_eq!(tones(rgb(0, 51, 102)), (rgb(0, 9, 18), rgb(0, 93, 186)));
    }
}
