//! The `sizes` attribute of `<img>` and `<source>` (HTML §4.8.4.3.2 "parse a sizes attribute"):
//! a comma-separated list of `<media-condition>? <source-size-value>`, evaluated against the
//! viewport to the width (in CSS px) the image is laid out at.
//!
//! The first entry whose condition matches (an entry without a condition always matches) gives
//! the size; without a match the size is `100vw`. A malformed entry (a condition that is not a
//! `<media-condition>`, a value that is not a non-negative length) is skipped, as the
//! specification says. A `<source-size-value>` is a `<length>`: `px`, `em`, `rem`, `vw`, `vh`,
//! `vmin`, `vmax`, `ch`, `ex`, the absolute units, or a `calc()`/`min()`/`max()`/`clamp()` that
//! reduces to a length (no percentages; `auto` skips the entry: only the host knows the width of the box). `em`
//! and `rem` are 16px: the sizes are chosen before the cascade. Conditions are evaluated with
//! the `@media` machinery ([`crate::media`]), so they support exactly what it supports.
//!
//! Bounded: at most [`MAX_SIZES_ENTRIES`] entries are looked at (the rest are ignored) and the
//! media condition caps of `@media` apply to each.

use crate::Viewport;
use crate::cascade::{Resolved, resolve_calc};
use crate::media::parse_media_query_list;
use crate::tokenizer::{Token, tokenize};
use crate::values::{Ctx, Lp, parse_calc_lp, parse_length};

/// Entries of a `sizes` list that are evaluated; later ones are ignored.
pub const MAX_SIZES_ENTRIES: usize = 64;

const INITIAL_FONT_SIZE: f32 = 16.0;

/// The source size of a `sizes` attribute value against `viewport`, in CSS px: always finite
/// and not negative.
pub fn source_size(text: &str, viewport: Viewport) -> f32 {
    source_size_with_environment(text, viewport, &crate::Environment::default())
}
/// Evaluate responsive-image source sizes using the document's environment.
pub fn source_size_with_environment(
    text: &str,
    viewport: Viewport,
    env: &crate::Environment,
) -> f32 {
    let toks = tokenize(text);
    let ctx = Ctx::new(INITIAL_FONT_SIZE, INITIAL_FONT_SIZE, viewport);
    for entry in split_entries(&toks).into_iter().take(MAX_SIZES_ENTRIES) {
        if let Some(size) = evaluate_entry(entry, viewport, &ctx, env) {
            return size;
        }
    }
    if viewport.width.is_finite() {
        viewport.width.max(0.0)
    } else {
        0.0
    }
}

/// The top-level comma-separated parts of `toks`.
fn split_entries(toks: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::Function(_) | Token::LParen | Token::LBracket | Token::LBrace => depth += 1,
            Token::RParen | Token::RBracket | Token::RBrace => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                out.push(&toks[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&toks[start..]);
    out
}

fn opens(t: &Token) -> bool {
    matches!(
        t,
        Token::Function(_) | Token::LParen | Token::LBracket | Token::LBrace
    )
}

/// The `[start, end)` ranges of the top-level component values of `toks` (a block or a function
/// call is one component), white space skipped.
fn components(toks: &[Token]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if toks[i] == Token::Whitespace {
            i += 1;
        } else if opens(&toks[i]) {
            let mut depth = 0usize;
            let mut j = i;
            while j < toks.len() {
                if opens(&toks[j]) {
                    depth += 1;
                } else if matches!(toks[j], Token::RParen | Token::RBracket | Token::RBrace) {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            let end = (j + 1).min(toks.len());
            out.push((i, end));
            i = end;
        } else {
            out.push((i, i + 1));
            i += 1;
        }
    }
    out
}

/// The size of one entry if it is valid and its condition matches.
fn evaluate_entry(
    entry: &[Token],
    vp: Viewport,
    ctx: &Ctx,
    env: &crate::Environment,
) -> Option<f32> {
    let comps = components(entry);
    let &(vs, ve) = comps.last()?;
    let size = length_px(&entry[vs..ve], ctx)?;
    if comps.len() == 1 {
        return Some(size);
    }
    // Everything before the value is the condition: `(...)`, or `not (...)` etc.
    let first = &entry[comps[0].0];
    let is_condition = match first {
        Token::LParen => true,
        Token::Ident(i) => {
            i.eq_ignore_ascii_case("not")
                && matches!(comps.get(1).map(|&(s, _)| &entry[s]), Some(Token::LParen))
        }
        _ => false,
    };
    if !is_condition {
        return None;
    }
    let list = parse_media_query_list(&entry[..vs]).ok()?;
    list.matches_with_env(vp, env).then_some(size)
}

pub(crate) fn without_ws(toks: &[Token]) -> Vec<Token> {
    toks.iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect()
}

/// A non-negative, finite length in px.
fn length_px(value: &[Token], ctx: &Ctx) -> Option<f32> {
    let px = match value {
        [t] => parse_length(t)?.resolve(ctx),
        _ => match parse_calc_lp(&without_ws(value), false)? {
            Lp::Len(l) => l.resolve(ctx),
            Lp::Calc(c) => match resolve_calc(&c, ctx) {
                Resolved::Px(p) => p,
                _ => return None,
            },
            Lp::Percent(_) => return None,
        },
    };
    (px.is_finite() && px >= 0.0).then_some(px)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp(w: f32) -> Viewport {
        Viewport {
            width: w,
            height: 600.0,
            device_pixel_ratio: 1.0,
        }
    }

    #[test]
    fn default_is_100vw() {
        assert_eq!(source_size("", vp(640.0)), 640.0);
        assert_eq!(source_size("   ", vp(640.0)), 640.0);
        assert_eq!(source_size("garbage here", vp(640.0)), 640.0);
    }

    #[test]
    fn plain_lengths() {
        assert_eq!(source_size("300px", vp(640.0)), 300.0);
        assert_eq!(source_size("50vw", vp(640.0)), 320.0);
        assert_eq!(source_size("10em", vp(640.0)), 160.0);
        assert_eq!(source_size("2rem", vp(640.0)), 32.0);
        assert_eq!(source_size("0", vp(640.0)), 0.0);
        assert_eq!(source_size("1in", vp(640.0)), 96.0);
    }

    #[test]
    fn calc_and_friends() {
        assert_eq!(source_size("calc(100vw - 40px)", vp(640.0)), 600.0);
        assert_eq!(source_size("calc(50vw + 2em)", vp(640.0)), 352.0);
        assert_eq!(source_size("min(500px, 100vw)", vp(640.0)), 500.0);
        assert_eq!(source_size("clamp(100px, 10vw, 300px)", vp(640.0)), 100.0);
        // A percentage has nothing to refer to: the entry is invalid.
        assert_eq!(source_size("calc(50% + 10px)", vp(640.0)), 640.0);
    }

    #[test]
    fn first_matching_condition_wins() {
        let s = "(min-width: 1000px) 800px, (min-width: 600px) 50vw, 100vw";
        assert_eq!(source_size(s, vp(1200.0)), 800.0);
        assert_eq!(source_size(s, vp(700.0)), 350.0);
        assert_eq!(source_size(s, vp(300.0)), 300.0);
    }

    #[test]
    fn condition_forms() {
        let v = vp(700.0);
        let s = "(min-width: 600px) and (max-width: 800px) 111px, 222px";
        assert_eq!(source_size(s, v), 111.0);
        let s = "(min-width: 600px) and (max-width: 650px) 111px, 222px";
        assert_eq!(source_size(s, v), 222.0);
        assert_eq!(source_size("not (min-width: 600px) 111px, 222px", v), 222.0);
        assert_eq!(source_size("(width >= 600px) 111px, 222px", v), 111.0);
        // Commas inside a function do not split.
        assert_eq!(
            source_size("(min-width: 600px) min(111px, 999px), 222px", v),
            111.0
        );
    }

    #[test]
    fn invalid_entries_are_skipped() {
        let v = vp(700.0);
        // Not a media condition (a media type), negative, unknown unit, percentage, `auto`.
        assert_eq!(source_size("screen 111px, 222px", v), 222.0);
        assert_eq!(source_size("-5px, 222px", v), 222.0);
        assert_eq!(source_size("10zz, 222px", v), 222.0);
        assert_eq!(source_size("50%, 222px", v), 222.0);
        assert_eq!(source_size("auto, 222px", v), 222.0);
        assert_eq!(source_size("(min-width: 600px), 222px", v), 222.0);
        assert_eq!(source_size(",,,", v), 700.0);
    }

    #[test]
    fn entries_are_capped() {
        let mut s = String::new();
        for _ in 0..MAX_SIZES_ENTRIES {
            s.push_str("(max-width: 1px) 1px,");
        }
        // The matching entry is past the cap: the default applies.
        s.push_str("5px");
        assert_eq!(source_size(&s, vp(700.0)), 700.0);
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let v = vp(700.0);
        for s in [
            "(((((((((",
            ")))))",
            "calc(",
            "calc(1px +",
            "(min-width:",
            "\u{0}",
            "((((a)))) 5px",
        ] {
            let r = source_size(s, v);
            assert!(r.is_finite() && r >= 0.0);
        }
        assert!(source_size(&"(".repeat(100_000), v).is_finite());
    }
}
