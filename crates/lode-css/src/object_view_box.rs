//! `object-view-box` (CSS Images 5 §5.1): parsing of the specified value. The computed form
//! ([`crate::ObjectViewBox`]) lives in the crate root; layout and paint resolve the rectangle
//! against the natural size.
//!
//! Supported: `none` and the `<basic-shape-rect>` functions `inset()` (one to four offsets from
//! the edges), `rect()` (four edge positions, each a length-percentage or `auto`) and `xywh()`
//! (a top-left corner and a non-negative size). Percentages resolve against the natural width
//! or height. An optional `round <border-radius>` is accepted and has no effect on the view box
//! (the view box is a rectangle). The other shapes (`circle()`, `ellipse()`, `polygon()`,
//! `path()`), `<geometry-box>` and the `clip` property's comma-separated `rect()` are invalid.

use crate::properties::border_radius_values;
use crate::tokenizer::Token;
use crate::values::{Lp, components, parse_lp};

/// A specified `<basic-shape-rect>` of `object-view-box`; lengths are not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SpecViewBox {
    /// `inset()`: the offsets from the natural box's top, right, bottom and left edges.
    Inset {
        top: Lp,
        right: Lp,
        bottom: Lp,
        left: Lp,
    },
    /// `rect()`: distances from the top edge (top, bottom) and from the left edge (right,
    /// left); `None` is `auto`.
    Rect {
        top: Option<Lp>,
        right: Option<Lp>,
        bottom: Option<Lp>,
        left: Option<Lp>,
    },
    /// `xywh()`: the top-left corner and the size.
    Xywh { x: Lp, y: Lp, width: Lp, height: Lp },
}

fn is_ident(part: &[Token], name: &str) -> bool {
    matches!(part, [Token::Ident(i)] if i.eq_ignore_ascii_case(name))
}

/// The parts before an optional `round <border-radius>`. The radius is validated (so a bad one
/// makes the declaration invalid) and then ignored: it does not change the view box rectangle.
fn without_round<'a>(inner: &[Token], parts: &'a [&'a [Token]]) -> Option<&'a [&'a [Token]]> {
    let Some(i) = parts.iter().position(|p| is_ident(p, "round")) else {
        return Some(parts);
    };
    let skip: usize = parts[..=i].iter().map(|p| p.len()).sum();
    border_radius_values(inner.get(skip..)?)?;
    Some(&parts[..i])
}

fn parse_inset(inner: &[Token]) -> Option<SpecViewBox> {
    let parts = components(inner)?;
    let offs = without_round(inner, &parts)?;
    if offs.is_empty() || offs.len() > 4 {
        return None;
    }
    let v = offs
        .iter()
        .map(|p| parse_lp(p, true))
        .collect::<Option<Vec<_>>>()?;
    let [top, right, bottom, left] = match v.as_slice() {
        [a] => [a.clone(), a.clone(), a.clone(), a.clone()],
        [a, b] => [a.clone(), b.clone(), a.clone(), b.clone()],
        [a, b, c] => [a.clone(), b.clone(), c.clone(), b.clone()],
        [a, b, c, d] => [a.clone(), b.clone(), c.clone(), d.clone()],
        _ => return None,
    };
    Some(SpecViewBox::Inset {
        top,
        right,
        bottom,
        left,
    })
}

/// One `rect()` edge: a length-percentage, or `auto`.
fn rect_edge(part: &[Token]) -> Option<Option<Lp>> {
    if is_ident(part, "auto") {
        return Some(None);
    }
    Some(Some(parse_lp(part, true)?))
}

fn parse_rect(inner: &[Token]) -> Option<SpecViewBox> {
    let parts = components(inner)?;
    let offs = without_round(inner, &parts)?;
    let [top, right, bottom, left] = offs else {
        return None;
    };
    Some(SpecViewBox::Rect {
        top: rect_edge(top)?,
        right: rect_edge(right)?,
        bottom: rect_edge(bottom)?,
        left: rect_edge(left)?,
    })
}

fn parse_xywh(inner: &[Token]) -> Option<SpecViewBox> {
    let parts = components(inner)?;
    let offs = without_round(inner, &parts)?;
    let [x, y, width, height] = offs else {
        return None;
    };
    Some(SpecViewBox::Xywh {
        x: parse_lp(x, true)?,
        y: parse_lp(y, true)?,
        // The width and height are `<length-percentage [0,∞]>`: a negative one is invalid.
        width: parse_lp(width, false)?,
        height: parse_lp(height, false)?,
    })
}

/// `object-view-box: none | <basic-shape-rect>`. The outer `None` is invalid, the inner one is
/// `none`.
pub(crate) fn parse_view_box(toks: &[Token]) -> Option<Option<SpecViewBox>> {
    if let [Token::Ident(i)] = toks
        && i.eq_ignore_ascii_case("none")
    {
        return Some(None);
    }
    let [Token::Function(name), inner @ .., Token::RParen] = toks else {
        return None;
    };
    let shape = match name.to_ascii_lowercase().as_str() {
        "inset" => parse_inset(inner)?,
        "rect" => parse_rect(inner)?,
        "xywh" => parse_xywh(inner)?,
        _ => return None,
    };
    Some(Some(shape))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;
    use crate::values::Length;

    fn toks(s: &str) -> Vec<Token> {
        tokenize(s)
            .into_iter()
            .filter(|t| *t != Token::Whitespace)
            .collect()
    }

    fn parse(s: &str) -> Option<Option<SpecViewBox>> {
        parse_view_box(&toks(s))
    }

    fn px(v: f32) -> Lp {
        Lp::Len(Length::Px(v))
    }

    #[test]
    fn none_and_inset() {
        assert_eq!(parse("none"), Some(None));
        assert_eq!(parse("NONE"), Some(None));
        assert_eq!(
            parse("inset(10px)"),
            Some(Some(SpecViewBox::Inset {
                top: px(10.0),
                right: px(10.0),
                bottom: px(10.0),
                left: px(10.0),
            }))
        );
        assert_eq!(
            parse("inset(10px 20% 30px 40%)"),
            Some(Some(SpecViewBox::Inset {
                top: px(10.0),
                right: Lp::Percent(20.0),
                bottom: px(30.0),
                left: Lp::Percent(40.0),
            }))
        );
        // Two and three values expand like a margin.
        assert_eq!(
            parse("inset(1px 2px 3px)"),
            Some(Some(SpecViewBox::Inset {
                top: px(1.0),
                right: px(2.0),
                bottom: px(3.0),
                left: px(2.0),
            }))
        );
        // Negative offsets and calc() are valid.
        assert!(parse("inset(-5px)").is_some());
        assert!(parse("inset(calc(1px + 50%))").is_some());
        // `round` is accepted and ignored (and its radius is still validated).
        assert_eq!(parse("inset(1px round 2px 3px / 4px)"), parse("inset(1px)"));
        assert_eq!(parse("inset(1px round -2px)"), None);
    }

    #[test]
    fn rect_positions_and_auto() {
        assert_eq!(
            parse("rect(1px 10% 100px 50%)"),
            Some(Some(SpecViewBox::Rect {
                top: Some(px(1.0)),
                right: Some(Lp::Percent(10.0)),
                bottom: Some(px(100.0)),
                left: Some(Lp::Percent(50.0)),
            }))
        );
        assert_eq!(
            parse("rect(auto 5px auto 10%)"),
            Some(Some(SpecViewBox::Rect {
                top: None,
                right: Some(px(5.0)),
                bottom: None,
                left: Some(Lp::Percent(10.0)),
            }))
        );
        assert!(parse("rect(auto auto auto auto)").is_some());
        assert!(parse("rect(-1px 2px 3px 4px)").is_some());
        assert_eq!(
            parse("rect(1px 2px 3px 4px round 5px)"),
            parse("rect(1px 2px 3px 4px)")
        );
    }

    #[test]
    fn xywh_size_must_be_non_negative() {
        assert_eq!(
            parse("xywh(1px 10% 100px 50%)"),
            Some(Some(SpecViewBox::Xywh {
                x: px(1.0),
                y: Lp::Percent(10.0),
                width: px(100.0),
                height: Lp::Percent(50.0),
            }))
        );
        assert!(parse("xywh(-1px -2px 0 0)").is_some());
        assert!(parse("xywh(0 0 100% 100% round 2px)").is_some());
        assert_eq!(parse("xywh(0 0 -5px 5px)"), None);
        assert_eq!(parse("xywh(0 0 5px -5px)"), None);
        assert_eq!(parse("xywh(0 0 5% -5%)"), None);
        assert_eq!(parse("xywh(0 0 5px 5px round -1px)"), None);
    }

    #[test]
    fn rejected_values() {
        for v in [
            "auto",
            "inset",
            "circle(5px)",
            "ellipse(5px 6px)",
            "polygon(0 0, 10px 10px)",
            "path('M0 0 L10 10')",
            "inset(1px) border-box",
            "border-box",
            "inset(1px) inset(2px)",
            "inset()",
            "inset(1px 2px 3px 4px 5px)",
            "inset(1px, 2px)",
            "inset(red)",
            "inset(1px round)",
            "rect()",
            "rect(1px 2px 3px)",
            "rect(1px 2px 3px 4px 5px)",
            "rect(1px, 2px, 3px, 4px)",
            "rect(auto auto auto)",
            "rect(red 1px 2px 3px)",
            "xywh()",
            "xywh(1px 2px 3px)",
            "xywh(1px 2px 3px 4px 5px)",
            "xywh(1px, 2px, 3px, 4px)",
            "none inset(1px)",
            "inset(1px",
            "rect(1px 2px 3px 4px",
            "xywh(1px 2px 3px 4px",
            "inset(calc(1px + 2px)",
            "none none",
        ] {
            assert_eq!(parse(v), None, "{v}");
        }
        // Raw token lists that do not end in `)` or are empty.
        assert_eq!(parse(""), None);
        assert_eq!(parse("()"), None);
        assert_eq!(parse("inset()), inset(1px)"), None);
    }

    #[test]
    fn robustness_on_long_and_nested_input() {
        // A very long argument list is rejected without unbounded work (the component list is
        // bounded by the tokenizer's token budget).
        let many = "1px ".repeat(20_000);
        for f in ["inset(", "rect(", "xywh("] {
            let v = format!("{f}{many})");
            assert_eq!(parse(&v), None, "{f}");
        }
        // Deeply nested groups inside an argument parse in one go; no panic.
        let nested = format!("inset(calc({}1px{}))", "(".repeat(200), ")".repeat(200));
        let _ = parse(&nested);
        // Huge numbers parse (the cascade clamps lengths; resolution clamps the rest).
        assert!(parse("inset(99999999999999px)").is_some());
        assert!(parse("xywh(-99999999999999px -1e30px 1e30px 1e30px)").is_some());
    }
}
