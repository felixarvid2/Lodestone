//! `-webkit-text-stroke-width`, `-webkit-text-stroke-color`, the `-webkit-text-stroke` shorthand
//! and `-webkit-text-fill-color` (the WebKit compatibility properties for stroked text): the
//! parsers and the cap.
//!
//! All four are inherited and paint-only. The stroke width is a non-negative `<length>` (no
//! percentages) or one of `thin` (1px), `medium` (3px) and `thick` (5px), and it computes to px
//! clamped to [`MAX_TEXT_STROKE_WIDTH`]. The two colours default to `currentcolor`; a
//! `currentcolor` computed value stays `None` so that an inheriting element resolves it against
//! its own `color`. `-webkit-text-fill-color` replaces the colour of the glyph fill only:
//! decorations, emphasis marks and `text-shadow` keep using `color`. The stroke is painted
//! around the glyph outlines; it never changes line boxes or advances (see `lode-layout` and
//! `lode-paint`).

use crate::tokenizer::Token;
use crate::values::{ColorValue, Length, Lp, components, parse_color, parse_length_only};

/// Largest `-webkit-text-stroke-width` that paints, in CSS px (a cap against huge lengths;
/// documented in `docs/SECURITY_MODEL.md`). A larger computed width clamps to this value.
pub const MAX_TEXT_STROKE_WIDTH: f32 = 1000.0;

/// `thin | medium | thick | <length>` (lengths only: no percentages), spanning all of `toks`.
pub(crate) fn parse_width(toks: &[Token]) -> Option<Lp> {
    if let [t] = toks
        && let Token::Ident(k) = t
    {
        let px = match k.to_ascii_lowercase().as_str() {
            "thin" => 1.0,
            "medium" => 3.0,
            "thick" => 5.0,
            _ => return parse_length_only(toks, false),
        };
        return Some(Lp::Len(Length::Px(px)));
    }
    parse_length_only(toks, false)
}

/// `<'line-width'> || <color>`: either part may come first. A missing width is `0`, a missing
/// colour `currentcolor`. More than two components, a duplicate part or an invalid part makes
/// the declaration invalid.
pub(crate) fn parse_shorthand(toks: &[Token]) -> Option<(Lp, ColorValue)> {
    let parts = components(toks)?;
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    let (mut width, mut color) = (None, None);
    for part in parts {
        if width.is_none()
            && let Some(w) = parse_width(part)
        {
            width = Some(w);
            continue;
        }
        if color.is_none()
            && let Some((c, n)) = parse_color(part)
            && n == part.len()
        {
            color = Some(c);
            continue;
        }
        return None;
    }
    Some((
        width.unwrap_or(Lp::Len(Length::Px(0.0))),
        color.unwrap_or(ColorValue::CurrentColor),
    ))
}

/// One component of `paint-order` (CSS SVG 2 §4.3, CSS Fill and Stroke): the fill, the stroke
/// or the markers of a shape.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum PaintOrderComponent {
    Fill,
    Stroke,
    Markers,
}

/// A computed `paint-order`: the order in which the fill, the stroke and the markers are
/// painted, first painted first (bottom). The initial value is `normal`, the order fill, stroke,
/// markers. Only text uses the order here: the stroke of a text run is painted before the fill
/// when `stroke` comes before `fill` (`paint-order: stroke`), and after the fill otherwise.
/// `markers` is parsed and kept but has no effect on HTML text.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PaintOrder {
    order: [PaintOrderComponent; 3],
}

impl Default for PaintOrder {
    fn default() -> Self {
        PaintOrder::NORMAL
    }
}

impl PaintOrder {
    /// `normal`: fill, stroke, markers.
    pub const NORMAL: PaintOrder = PaintOrder {
        order: [
            PaintOrderComponent::Fill,
            PaintOrderComponent::Stroke,
            PaintOrderComponent::Markers,
        ],
    };

    /// The three components in paint order (first painted first).
    pub fn components(&self) -> [PaintOrderComponent; 3] {
        self.order
    }

    /// Whether the stroke is painted before the fill, so it lies under the fill.
    pub fn stroke_before_fill(&self) -> bool {
        self.position(PaintOrderComponent::Stroke) < self.position(PaintOrderComponent::Fill)
    }

    fn position(&self, c: PaintOrderComponent) -> usize {
        self.order.iter().position(|&x| x == c).unwrap_or(3)
    }

    /// The shortest serialization: `normal` for the default order, otherwise the shortest
    /// prefix that, with the missing components appended in the default order, gives the
    /// computed order (for example `stroke` for stroke, fill, markers).
    pub fn to_css(&self) -> String {
        let name = |c: PaintOrderComponent| match c {
            PaintOrderComponent::Fill => "fill",
            PaintOrderComponent::Stroke => "stroke",
            PaintOrderComponent::Markers => "markers",
        };
        if self.order == PaintOrder::NORMAL.order {
            return "normal".into();
        }
        let defaults = [
            PaintOrderComponent::Fill,
            PaintOrderComponent::Stroke,
            PaintOrderComponent::Markers,
        ];
        for k in 1..=3 {
            let mut seq: Vec<PaintOrderComponent> = self.order[..k].to_vec();
            for c in defaults {
                if !seq.contains(&c) {
                    seq.push(c);
                }
            }
            if seq.as_slice() == self.order {
                return self.order[..k]
                    .iter()
                    .map(|&c| name(c))
                    .collect::<Vec<_>>()
                    .join(" ");
            }
        }
        "normal".into()
    }
}

/// `normal | [fill || stroke || markers]`: up to three distinct keywords in any order; missing
/// keywords follow in the default order (fill, stroke, markers). More than three tokens are
/// rejected before any keyword is inspected, so the work is constant on adversarial input.
pub(crate) fn parse_paint_order(toks: &[Token]) -> Option<PaintOrder> {
    if toks.is_empty() || toks.len() > 3 {
        return None;
    }
    let keyword = |t: &Token| match t {
        Token::Ident(i) => Some(i.to_ascii_lowercase()),
        _ => None,
    };
    if let [t] = toks
        && keyword(t).as_deref() == Some("normal")
    {
        return Some(PaintOrder::NORMAL);
    }
    use PaintOrderComponent::{Fill, Markers, Stroke};
    let mut order = [Fill, Fill, Fill];
    let mut seen = [false; 3];
    for (i, t) in toks.iter().enumerate() {
        let c = match keyword(t)?.as_str() {
            "fill" => Fill,
            "stroke" => Stroke,
            "markers" => Markers,
            _ => return None,
        };
        if std::mem::replace(&mut seen[c as usize], true) {
            return None;
        }
        order[i] = c;
    }
    let mut next = toks.len();
    for c in [Fill, Stroke, Markers] {
        if !seen[c as usize] {
            order[next] = c;
            next += 1;
        }
    }
    Some(PaintOrder { order })
}
