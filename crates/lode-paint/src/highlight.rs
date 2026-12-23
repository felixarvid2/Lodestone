//! Composite backgrounds bottom to top. Split the glyph run into disjoint
//! strips so antialiased glyphs are drawn just once, with selection last.
use super::{
    DisplayItem, Extent, ListBuilder, Point, Rect, fade, push_fragment, push_selected_fragment,
    sane_opacity,
};
use lode_css::TextDecorationThickness;
use lode_layout::{DecorationKind, DecorationLine, HighlightSpan, TextFragment};

pub(super) fn paint(
    out: &mut ListBuilder,
    f: &TextFragment,
    marks: &[HighlightSpan],
    line: Rect,
    at: Point,
) {
    let opacity = sane_opacity(f.opacity);
    if opacity <= 0. {
        return;
    }
    let base = at.x + f.origin.x;
    let mut cuts = vec![0., f.width];
    for mark in marks {
        let left = mark.start.clamp(0., f.width.max(0.));
        let right = mark.end.clamp(0., f.width.max(0.));
        if right <= left {
            continue;
        }
        cuts.extend([left, right]);
        if let Some(bg) = mark.style.background.filter(|c| !c.is_transparent()) {
            let rect = Rect {
                x: base + left,
                y: line.y,
                width: right - left,
                height: line.height,
            };
            out.push(
                DisplayItem::SolidRect {
                    rect,
                    color: fade(bg, opacity),
                },
                Extent::of_rect(rect),
            );
        }
    }
    cuts.sort_by(f32::total_cmp);
    cuts.dedup();
    for pair in cuts.windows(2) {
        let (left, right) = (pair[0], pair[1]);
        let mut part = f.clone();
        for mark in marks.iter().filter(|m| left < m.end && right > m.start) {
            if let Some(c) = mark.style.color {
                part.color = c
            }
            if let Some(s) = &mark.style.shadows {
                part.shadows.clone_from(s)
            }
            if let Some((lines, color, style, thickness)) = mark.style.decoration {
                let thickness = match thickness {
                    TextDecorationThickness::Px(p) => p,
                    TextDecorationThickness::Em(m) => m * f.font_size,
                    _ => f.font_size / 16.,
                }
                .round()
                .max(1.);
                use DecorationKind::*;
                for (active, kind, dy) in [
                    (lines.underline, Underline, 0.1),
                    (lines.overline, Overline, -0.8),
                    (lines.line_through, LineThrough, -0.32),
                ] {
                    if active {
                        part.decorations.push(DecorationLine {
                            kind,
                            color,
                            style,
                            x: 0.,
                            width: f.width,
                            y: (f.origin.y + dy * f.font_size).round(),
                            thickness,
                            second: thickness + 1.0,
                        });
                    }
                }
            }
        }
        let x0 = if left == 0. { -100_000. } else { left };
        let x1 = if right == f.width {
            right + 100_000.
        } else {
            right
        };
        out.push_clip(Rect {
            x: base + x0,
            y: line.y - 100_000.,
            width: x1 - x0,
            height: line.height + 200_000.,
        });
        if let Some(sel) = &f.selection {
            push_selected_fragment(out, &part, sel, line, at);
        } else {
            push_fragment(out, &part, at);
        }
        out.pop_clip();
    }
}
