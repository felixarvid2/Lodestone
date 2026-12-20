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
