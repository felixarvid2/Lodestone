//! CSS Logical Properties 1: flow-relative names mapped to the physical longhands.
//!
//! Both the block and the inline axis map through the element's computed `writing-mode` and
//! `direction` (CSS Writing Modes 4 §7.2):
//!
//! - `horizontal-tb`: block-start/-end are top/bottom; inline-start/-end are left/right under
//!   `ltr` and right/left under `rtl`.
//! - `vertical-rl`: block-start/-end are right/left; inline-start/-end are top/bottom under
//!   `ltr` and bottom/top under `rtl`.
//! - `vertical-lr`: block-start/-end are left/right; inline-start/-end are top/bottom under
//!   `ltr` and bottom/top under `rtl`.
//!
//! The parser keeps one physical reading per `(writing mode, direction)` flow
//! ([`crate::properties::DeclKind::Logical`]) and the cascade picks one in cascade order
//! against the element's computed values, see `cascade_declarations`.
//!
//! This module only rewrites a logical declaration into per-side physical declarations
//! ([`Sub`]); the physical names are then parsed by the ordinary property parser, so value
//! syntax, CSS-wide keywords and `var()` behave as for the physical property.
//!
//! Handled: `margin-*`, `padding-*`, `inset-*`, `scroll-{margin,padding}-*`,
//! `border-{inline,block}[-start|-end][-width|-style|-color]`,
//! `border-{start,end}-{start,end}-radius`, `overflow-{inline,block}`,
//! `overscroll-behavior-{inline,block}` and
//! `[min-|max-]{inline,block}-size` and `contain-intrinsic-{inline,block}-size`. A two-value
//! shorthand that depends on a substitution keeps its entire token list until computed-value
//! time. Both components must then pass the same physical longhand grammar.
//!
//! A corner names one position on each axis (`border-start-start-radius` is the corner at the
//! block-start and the inline-start side), so it is one physical `border-*-radius` per flow.
//! Its value (the horizontal and the vertical radius of the corner) is physical either way and is
//! kept as written. `overflow-inline` / `overflow-block` name the axes, so they map to
//! `overflow-x` / `overflow-y` under horizontal writing modes and the reverse under vertical
//! ones; the same holds for `overscroll-behavior-inline` / `overscroll-behavior-block`.

use crate::tokenizer::Token;
use crate::values::components;
use crate::{Direction, WritingMode};

/// Every name [`expand`] takes.
pub(crate) const NAMES: &[&str] = &[
    "block-size",
    "border-block",
    "border-block-color",
    "border-block-end",
    "border-block-end-color",
    "border-block-end-style",
    "border-block-end-width",
    "border-block-start",
    "border-block-start-color",
    "border-block-start-style",
    "border-block-start-width",
    "border-block-style",
    "border-block-width",
    "border-end-end-radius",
    "border-end-start-radius",
    "border-inline",
    "border-inline-color",
    "border-inline-end",
    "border-inline-end-color",
    "border-inline-end-style",
    "border-inline-end-width",
    "border-inline-start",
    "border-inline-start-color",
    "border-inline-start-style",
    "border-inline-start-width",
    "border-inline-style",
    "border-inline-width",
    "border-start-end-radius",
    "border-start-start-radius",
    "contain-intrinsic-block-size",
    "contain-intrinsic-inline-size",
    "corner-block-end",
    "corner-block-end-shape",
    "corner-block-start",
    "corner-block-start-shape",
    "corner-end-end",
    "corner-end-end-shape",
    "corner-end-start",
    "corner-end-start-shape",
    "corner-inline-end",
    "corner-inline-end-shape",
    "corner-inline-start",
    "corner-inline-start-shape",
    "corner-start-end",
    "corner-start-end-shape",
    "corner-start-start",
    "corner-start-start-shape",
    "inline-size",
    "inset-block",
    "inset-block-end",
    "inset-block-start",
    "inset-inline",
    "inset-inline-end",
    "inset-inline-start",
    "margin-block",
    "margin-block-end",
    "margin-block-start",
    "margin-inline",
    "margin-inline-end",
    "margin-inline-start",
    "max-block-size",
    "max-inline-size",
    "min-block-size",
    "min-inline-size",
    "overflow-block",
    "overflow-inline",
    "overscroll-behavior-block",
    "overscroll-behavior-inline",
    "padding-block",
    "padding-block-end",
    "padding-block-start",
    "padding-inline",
    "padding-inline-end",
    "padding-inline-start",
    "scroll-margin-block",
    "scroll-margin-block-end",
    "scroll-margin-block-start",
    "scroll-margin-inline",
    "scroll-margin-inline-end",
    "scroll-margin-inline-start",
    "scroll-padding-block",
    "scroll-padding-block-end",
    "scroll-padding-block-start",
    "scroll-padding-inline",
    "scroll-padding-inline-end",
    "scroll-padding-inline-start",
];

/// The physical properties `name` stands for in a box of this flow: one, or those of the start
/// and the end. `None` if it is not a logical property.
pub(crate) fn physical_names(name: &str, mode: WritingMode, dir: Direction) -> Option<Vec<String>> {
    let subs = expand(name, &[Token::Ident(String::new())])?.ok()?;
    let flow = flow_index(mode, dir);
    let names = subs
        .into_iter()
        .map(|mut s| std::mem::take(&mut s.names[flow]));
    Some(names.collect())
}

/// The number of `(writing mode, direction)` flows a logical declaration can resolve under.
pub(crate) const FLOWS: usize = 6;

/// The flows in [`flow_index`] order.
const FLOW_ORDER: [(WritingMode, Direction); FLOWS] = [
    (WritingMode::HorizontalTb, Direction::Ltr),
    (WritingMode::HorizontalTb, Direction::Rtl),
    (WritingMode::VerticalRl, Direction::Ltr),
    (WritingMode::VerticalRl, Direction::Rtl),
    (WritingMode::VerticalLr, Direction::Ltr),
    (WritingMode::VerticalLr, Direction::Rtl),
];

/// Index of `(mode, dir)` in [`Sub::names`] and [`crate::properties::DeclKind::Logical`].
pub(crate) fn flow_index(mode: WritingMode, dir: Direction) -> usize {
    let m = match mode {
        WritingMode::HorizontalTb => 0,
        WritingMode::VerticalRl => 1,
        WritingMode::VerticalLr => 2,
    };
    m * 2 + usize::from(dir == Direction::Rtl)
}

/// One physical declaration a logical declaration stands for: `names` holds the property name
/// under each `(writing mode, direction)` flow, in [`flow_index`] order.
pub(crate) struct Sub {
    pub names: [String; FLOWS],
    pub toks: Vec<Token>,
    pub pair_end: Option<bool>,
}

fn map<F: Fn(WritingMode, Direction) -> String>(f: F, toks: &[Token]) -> Sub {
    Sub {
        names: FLOW_ORDER.map(|(m, d)| f(m, d)),
        toks: toks.to_vec(),
        pair_end: None,
    }
}

/// The physical side name of an inline (`inline`) or block (`!inline`) side, `end` for
/// block-end / inline-end and `!end` for block-start / inline-start.
fn side_name(mode: WritingMode, dir: Direction, inline: bool, end: bool) -> &'static str {
    if inline {
        match (mode.is_vertical(), dir == Direction::Rtl, end) {
            (false, false, false) => "left",
            (false, false, true) => "right",
            (false, true, false) => "right",
            (false, true, true) => "left",
            (true, false, false) => "top",
            (true, false, true) => "bottom",
            (true, true, false) => "bottom",
            (true, true, true) => "top",
        }
    } else {
        match (mode, end) {
            (WritingMode::HorizontalTb, false) => "top",
            (WritingMode::HorizontalTb, true) => "bottom",
            (WritingMode::VerticalRl, false) => "right",
            (WritingMode::VerticalRl, true) => "left",
            (WritingMode::VerticalLr, false) => "left",
            (WritingMode::VerticalLr, true) => "right",
        }
    }
}

/// `physical(base, side, suffix)`: `margin` + `left` -> `margin-left`, `inset` -> `left`,
/// `border` + `-width` -> `border-left-width`.
fn physical(base: &str, side: &str, suffix: &str) -> String {
    match base {
        "inset" => side.to_string(),
        "border" => format!("border-{side}{suffix}"),
        _ => format!("{base}-{side}"),
    }
}

/// The physical corner (`border-top-left` style) of the corner at the block and inline sides
/// `block_end` / `inline_end` of a box in this flow.
fn corner_physical(mode: WritingMode, dir: Direction, block_end: bool, inline_end: bool) -> String {
    let block = side_name(mode, dir, false, block_end);
    let inline = side_name(mode, dir, true, inline_end);
    let (vertical, horizontal) = if mode.is_vertical() {
        (inline, block)
    } else {
        (block, inline)
    };
    format!("{vertical}-{horizontal}")
}

/// The physical shape longhand name of a logical corner.
fn corner_shape_name(
    mode: WritingMode,
    dir: Direction,
    block_end: bool,
    inline_end: bool,
) -> String {
    format!(
        "corner-{}-shape",
        corner_physical(mode, dir, block_end, inline_end)
    )
}

/// The physical radius longhand name of a logical corner.
fn corner_radius_name(
    mode: WritingMode,
    dir: Direction,
    block_end: bool,
    inline_end: bool,
) -> String {
    format!(
        "border-{}-radius",
        corner_physical(mode, dir, block_end, inline_end)
    )
}

/// The physical side shorthand name (`corner-top`, ...) of a logical side.
fn corner_side_name(mode: WritingMode, dir: Direction, name: &str) -> &'static str {
    match (name, mode, dir == Direction::Rtl) {
        ("block-start", WritingMode::HorizontalTb, _) => "corner-top",
        ("block-start", WritingMode::VerticalRl, _) => "corner-right",
        ("block-start", WritingMode::VerticalLr, _) => "corner-left",
        ("block-end", WritingMode::HorizontalTb, _) => "corner-bottom",
        ("block-end", WritingMode::VerticalRl, _) => "corner-left",
        ("block-end", WritingMode::VerticalLr, _) => "corner-right",
        ("inline-start", WritingMode::HorizontalTb, false) => "corner-left",
        ("inline-start", WritingMode::HorizontalTb, true) => "corner-right",
        ("inline-start", WritingMode::VerticalRl, false) => "corner-top",
        ("inline-start", WritingMode::VerticalRl, true) => "corner-bottom",
        ("inline-start", WritingMode::VerticalLr, false) => "corner-top",
        ("inline-start", WritingMode::VerticalLr, true) => "corner-bottom",
        ("inline-end", WritingMode::HorizontalTb, false) => "corner-right",
        ("inline-end", WritingMode::HorizontalTb, true) => "corner-left",
        ("inline-end", WritingMode::VerticalRl, false) => "corner-bottom",
        ("inline-end", WritingMode::VerticalRl, true) => "corner-top",
        ("inline-end", WritingMode::VerticalLr, false) => "corner-bottom",
        ("inline-end", WritingMode::VerticalLr, true) => "corner-top",
        _ => "corner-top",
    }
}

/// The first and second logical corners (block side, inline side) of a logical side shorthand.
fn corner_side_corners(name: &str) -> ((bool, bool), (bool, bool)) {
    match name {
        "corner-block-start-shape" | "corner-block-start" => ((false, false), (false, true)),
        "corner-block-end-shape" | "corner-block-end" => ((true, false), (true, true)),
        "corner-inline-start-shape" | "corner-inline-start" => ((false, false), (true, false)),
        _ => ((false, true), (true, true)),
    }
}

/// Expands a logical property declaration. `None`: `name` is not a logical property.
/// `Some(Err)`: it is, but the value is malformed.
pub(crate) fn expand(name: &str, toks: &[Token]) -> Option<Result<Vec<Sub>, String>> {
    // Sizes use the inline and block axes: `inline-size` is the width in a horizontal writing
    // mode and the height in a vertical one; `block-size` is the reverse.
    let physical_size = match name {
        "inline-size" => Some(("", true)),
        "block-size" => Some(("", false)),
        "contain-intrinsic-inline-size" => Some(("contain-intrinsic-", true)),
        "contain-intrinsic-block-size" => Some(("contain-intrinsic-", false)),
        "min-inline-size" => Some(("min-", true)),
        "min-block-size" => Some(("min-", false)),
        "max-inline-size" => Some(("max-", true)),
        "max-block-size" => Some(("max-", false)),
        _ => None,
    };
    if let Some((prefix, inline)) = physical_size {
        return Some(Ok(vec![map(
            |mode, _| {
                let axis = if inline != mode.is_vertical() {
                    "width"
                } else {
                    "height"
                };
                format!("{prefix}{axis}")
            },
            toks,
        )]));
    }
    // `overflow-inline` / `overflow-block` name the axes: x/y under a horizontal writing mode
    // and the reverse under a vertical one.
    let physical_overflow = match name {
        "overflow-inline" => Some(true),
        "overflow-block" => Some(false),
        _ => None,
    };
    if let Some(inline) = physical_overflow {
        return Some(Ok(vec![map(
            |mode, _| {
                let axis = if inline != mode.is_vertical() {
                    "x"
                } else {
                    "y"
                };
                format!("overflow-{axis}")
            },
            toks,
        )]));
    }
    // `overscroll-behavior-inline` / `overscroll-behavior-block` name the axes like
    // `overflow-inline` / `overflow-block`.
    let physical_overscroll = match name {
        "overscroll-behavior-inline" => Some(true),
        "overscroll-behavior-block" => Some(false),
        _ => None,
    };
    if let Some(inline) = physical_overscroll {
        return Some(Ok(vec![map(
            |mode, _| {
                let axis = if inline != mode.is_vertical() {
                    "x"
                } else {
                    "y"
                };
                format!("overscroll-behavior-{axis}")
            },
            toks,
        )]));
    }
    // A corner (`border-start-start-radius`, ...): the first keyword is the block side and the
    // second the inline side. The value is the corner's horizontal and vertical radius, which is
    // physical under every flow.
    let corner = match name {
        "border-start-start-radius" => Some((false, false)),
        "border-start-end-radius" => Some((false, true)),
        "border-end-start-radius" => Some((true, false)),
        "border-end-end-radius" => Some((true, true)),
        _ => None,
    };
    if let Some((block_end, inline_end)) = corner {
        return Some(Ok(vec![map(
            |mode, dir| {
                // The physical name is `border-<top|bottom>-<left|right>-radius`: the
                // vertical side first and the horizontal side second.
                let block = side_name(mode, dir, false, block_end);
                let inline = side_name(mode, dir, true, inline_end);
                let (vertical, horizontal) = if mode.is_vertical() {
                    (inline, block)
                } else {
                    (block, inline)
                };
                format!("border-{vertical}-{horizontal}-radius")
            },
            toks,
        )]));
    }
    if let Some(rest) = name.strip_prefix("corner-") {
        // Logical corner-shape longhands map to the physical longhand of the same corner.
        let longhand = match rest {
            "start-start-shape" => Some((false, false)),
            "start-end-shape" => Some((false, true)),
            "end-start-shape" => Some((true, false)),
            "end-end-shape" => Some((true, true)),
            _ => None,
        };
        if let Some((block_end, inline_end)) = longhand {
            return Some(Ok(vec![map(
                |mode, dir| corner_shape_name(mode, dir, block_end, inline_end),
                toks,
            )]));
        }
        // Logical single-corner sizing shorthands map to a physical single-corner shorthand.
        let single = match rest {
            "start-start" => Some((false, false)),
            "start-end" => Some((false, true)),
            "end-start" => Some((true, false)),
            "end-end" => Some((true, true)),
            _ => None,
        };
        if let Some((block_end, inline_end)) = single {
            return Some(Ok(vec![map(
                |mode, dir| {
                    format!(
                        "corner-{}",
                        corner_physical(mode, dir, block_end, inline_end)
                    )
                },
                toks,
            )]));
        }
        // Logical side shape shorthands set the two physical shape longhands of the side.
        let side_shape = match rest {
            "block-start-shape" => Some("corner-block-start-shape"),
            "block-end-shape" => Some("corner-block-end-shape"),
            "inline-start-shape" => Some("corner-inline-start-shape"),
            "inline-end-shape" => Some("corner-inline-end-shape"),
            _ => None,
        };
        if let Some(full) = side_shape {
            let (c0, c1) = corner_side_corners(full);
            if crate::custom::contains_substitution(toks) {
                let mut start = map(|m, d| corner_shape_name(m, d, c0.0, c0.1), toks);
                let mut end = map(|m, d| corner_shape_name(m, d, c1.0, c1.1), toks);
                start.pair_end = Some(false);
                end.pair_end = Some(true);
                return Some(Ok(vec![start, end]));
            }
            let (t0, t1) = match crate::properties::corner_side_shapes(toks) {
                Some([t0, t1]) => (t0, t1),
                // When the value cannot be split (for instance the dummy token of
                // `physical_names`), each physical longhand parses it on its own.
                None => (toks.to_vec(), toks.to_vec()),
            };
            return Some(Ok(vec![
                map(|m, d| corner_shape_name(m, d, c0.0, c0.1), &t0),
                map(|m, d| corner_shape_name(m, d, c1.0, c1.1), &t1),
            ]));
        }
        // Logical side sizing shorthands set both corners' shapes and radii.
        let side = match rest {
            "block-start" => Some("corner-block-start"),
            "block-end" => Some("corner-block-end"),
            "inline-start" => Some("corner-inline-start"),
            "inline-end" => Some("corner-inline-end"),
            _ => None,
        };
        if let Some(full) = side {
            if crate::custom::contains_substitution(toks) {
                // The substituted value is parsed as the physical side shorthand at
                // computed-value time; a non-uniform value in a reflected flow is a known limit.
                return Some(Ok(vec![map(
                    |m, d| corner_side_name(m, d, rest).to_string(),
                    toks,
                )]));
            }
            let pieces = crate::properties::corner_side_pieces(toks);
            let (c0, c1) = corner_side_corners(full);
            let zero = Token::Dimension {
                value: 0.0,
                is_int: false,
                unit: "px".into(),
            };
            let round = Token::Ident("round".into());
            let mut subs = Vec::with_capacity(4);
            for (i, (block_end, inline_end)) in [c0, c1].into_iter().enumerate() {
                let shape = pieces
                    .as_ref()
                    .and_then(|p| p.shapes.as_ref().map(|s| s[i].clone()))
                    .unwrap_or_else(|| match pieces.is_some() {
                        true => vec![round.clone()],
                        false => toks.to_vec(),
                    });
                subs.push(map(
                    |m, d| corner_shape_name(m, d, block_end, inline_end),
                    &shape,
                ));
            }
            for (i, (block_end, inline_end)) in [c0, c1].into_iter().enumerate() {
                let radius = match pieces.as_ref() {
                    Some(p) => match (&p.horizontal, &p.vertical) {
                        (Some(h), Some(v)) => {
                            let mut t = h[i].clone();
                            if h[i] != v[i] {
                                t.extend(v[i].iter().cloned());
                            }
                            t
                        }
                        _ => vec![zero.clone()],
                    },
                    None => toks.to_vec(),
                };
                subs.push(map(
                    |m, d| corner_radius_name(m, d, block_end, inline_end),
                    &radius,
                ));
            }
            return Some(Ok(subs));
        }
    }
    let (base, rest) = [
        "margin",
        "padding",
        "inset",
        "border",
        "scroll-margin",
        "scroll-padding",
    ]
    .iter()
    .find_map(|b| Some((*b, name.strip_prefix(b)?.strip_prefix('-')?)))?;
    let (inline, rest) = if let Some(r) = rest.strip_prefix("inline") {
        (true, r)
    } else {
        (false, rest.strip_prefix("block")?)
    };
    let (pos, rest) = if let Some(r) = rest.strip_prefix("-start") {
        (Some(false), r)
    } else if let Some(r) = rest.strip_prefix("-end") {
        (Some(true), r)
    } else {
        (None, rest)
    };
    // What is left: `` or, for `border`, `-width` / `-style` / `-color`.
    let suffix = match (base, rest) {
        (_, "") => "",
        ("border", "-width" | "-style" | "-color") => rest,
        _ => return None,
    };
    let side_sub = |end: bool, toks: &[Token]| {
        map(
            |mode, dir| {
                let side = side_name(mode, dir, inline, end);
                // The `border` shorthand (no suffix) is `border-left`, not `border-left-`.
                physical(base, side, suffix)
            },
            toks,
        )
    };
    if let Some(end) = pos {
        return Some(Ok(vec![side_sub(end, toks)]));
    }
    // Both sides. `border-inline` / `border-block` repeat the whole value; the others take one
    // or two values (start, end).
    if base == "border" && suffix.is_empty() {
        return Some(Ok(vec![side_sub(false, toks), side_sub(true, toks)]));
    }
    if crate::custom::contains_substitution(toks) {
        let mut start = side_sub(false, toks);
        let mut end = side_sub(true, toks);
        start.pair_end = Some(false);
        end.pair_end = Some(true);
        return Some(Ok(vec![start, end]));
    }
    let Some(parts) = components(toks) else {
        return Some(Err(format!("invalid value for `{name}`")));
    };
    Some(match parts.as_slice() {
        [a] => Ok(vec![side_sub(false, a), side_sub(true, a)]),
        [a, b] => Ok(vec![side_sub(false, a), side_sub(true, b)]),
        _ => Err(format!("invalid value for `{name}`")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_a_logical_property() {
        assert!(NAMES.is_sorted());
        for name in NAMES {
            let names = physical_names(name, WritingMode::VerticalRl, Direction::Rtl);
            for n in names.expect(name) {
                assert!(crate::properties::longhands_of(&n).is_some(), "{name}: {n}");
            }
        }
    }
}
