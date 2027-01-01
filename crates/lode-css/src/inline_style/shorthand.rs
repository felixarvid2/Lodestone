//! What a shorthand stands for in a list of specified declarations: the properties it sets, the
//! text each of them has in it, and the text of a shorthand made of its longhands.
use crate::{
    parser,
    properties::{Prop, longhands_of},
    tokenizer::{self, Token},
};

const MARGIN: [&str; 4] = ["margin-top", "margin-right", "margin-bottom", "margin-left"];
const PADDING: [&str; 4] = [
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
];
const INSET: [&str; 4] = ["top", "right", "bottom", "left"];
const WIDTH: [&str; 4] = [
    "border-top-width",
    "border-right-width",
    "border-bottom-width",
    "border-left-width",
];
const STYLE: [&str; 4] = [
    "border-top-style",
    "border-right-style",
    "border-bottom-style",
    "border-left-style",
];
const COLOR: [&str; 4] = [
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
];
const RADIUS: [&str; 4] = [
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
];
const SIDES: [&str; 4] = ["border-top", "border-right", "border-bottom", "border-left"];
const FLEX: [&str; 3] = ["flex-grow", "flex-shrink", "flex-basis"];
/// The longhands of `background` with their initial values, the ones whose values say what they
/// are first.
const BACKGROUND: [(&str, &str); 8] = [
    ("background-color", "transparent"),
    ("background-image", "none"),
    ("background-repeat", "repeat"),
    ("background-attachment", "scroll"),
    ("background-position", "0% 0%"),
    ("background-size", "auto"),
    ("background-origin", "padding-box"),
    ("background-clip", "border-box"),
];

/// The four longhands of a shorthand that gives one value to each side or corner.
fn four(name: &str) -> Option<&'static [&'static str; 4]> {
    Some(match name {
        "margin" => &MARGIN,
        "padding" => &PADDING,
        "inset" => &INSET,
        "border-width" => &WIDTH,
        "border-style" => &STYLE,
        "border-color" => &COLOR,
        "border-radius" => &RADIUS,
        _ => return None,
    })
}

/// The two longhands of a shorthand whose second value is the first when it is not there.
fn two(name: &str) -> Option<[&'static str; 2]> {
    Some(match name {
        "overflow" => ["overflow-x", "overflow-y"],
        "overscroll-behavior" => ["overscroll-behavior-x", "overscroll-behavior-y"],
        "gap" => ["row-gap", "column-gap"],
        _ => return None,
    })
}

/// The axis of the bidirectional `rule-width` / `rule-style` / `rule-color` shorthands
/// (CSS Gaps 1 §4.1–4.3).
fn rule_axis(name: &str) -> Option<&'static str> {
    Some(match name {
        "rule-width" => "width",
        "rule-style" => "style",
        "rule-color" => "color",
        _ => return None,
    })
}

/// The longhands of a shorthand that is written as one value of each in any order.
fn any_order(name: &str) -> Option<Vec<(String, &'static str)>> {
    if name != "outline" && name != "column-rule" && !SIDES.contains(&name) {
        return None;
    }
    let part = |suffix: &str| format!("{name}-{suffix}");
    Some(vec![
        (part("width"), "medium"),
        (part("style"), "none"),
        (part("color"), "currentcolor"),
    ])
}

/// The longhands of `name`; none for a property that this module knows nothing about.
pub(super) fn properties(name: &str) -> Vec<Prop> {
    if name.starts_with("--") {
        return Vec::new();
    }
    if let Some(p) = longhands_of(name) {
        return p;
    }
    // A logical property can land on any physical longhand of its flows.
    let Some(Ok(subs)) = crate::logical::expand(name, &[Token::Ident(String::new())]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for sub in subs {
        for n in sub.names {
            if let Some(props) = longhands_of(&n) {
                for p in props {
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

const CORNER_TL: [&str; 1] = ["corner-top-left-shape"];
const CORNER_TR: [&str; 1] = ["corner-top-right-shape"];
const CORNER_BR: [&str; 1] = ["corner-bottom-right-shape"];
const CORNER_BL: [&str; 1] = ["corner-bottom-left-shape"];
const CORNER_ALL: [&str; 4] = [
    "corner-top-left-shape",
    "corner-top-right-shape",
    "corner-bottom-right-shape",
    "corner-bottom-left-shape",
];
const CORNER_TOP: [&str; 2] = ["corner-top-left-shape", "corner-top-right-shape"];
const CORNER_RIGHT: [&str; 2] = ["corner-top-right-shape", "corner-bottom-right-shape"];
const CORNER_BOTTOM: [&str; 2] = ["corner-bottom-left-shape", "corner-bottom-right-shape"];
const CORNER_LEFT: [&str; 2] = ["corner-top-left-shape", "corner-bottom-left-shape"];
const RADIUS_TL: [&str; 1] = ["border-top-left-radius"];
const RADIUS_TR: [&str; 1] = ["border-top-right-radius"];
const RADIUS_BR: [&str; 1] = ["border-bottom-right-radius"];
const RADIUS_BL: [&str; 1] = ["border-bottom-left-radius"];
const RADIUS_ALL: [&str; 4] = [
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
];
const RADIUS_TOP: [&str; 2] = ["border-top-left-radius", "border-top-right-radius"];
const RADIUS_RIGHT: [&str; 2] = ["border-top-right-radius", "border-bottom-right-radius"];
const RADIUS_BOTTOM: [&str; 2] = ["border-bottom-left-radius", "border-bottom-right-radius"];
const RADIUS_LEFT: [&str; 2] = ["border-top-left-radius", "border-bottom-left-radius"];
const LSHAPE_SS: [&str; 1] = ["corner-start-start-shape"];
const LSHAPE_SE: [&str; 1] = ["corner-start-end-shape"];
const LSHAPE_ES: [&str; 1] = ["corner-end-start-shape"];
const LSHAPE_EE: [&str; 1] = ["corner-end-end-shape"];
const LSHAPE_BS: [&str; 2] = ["corner-start-start-shape", "corner-start-end-shape"];
const LSHAPE_BE: [&str; 2] = ["corner-end-start-shape", "corner-end-end-shape"];
const LSHAPE_IS: [&str; 2] = ["corner-start-start-shape", "corner-end-start-shape"];
const LSHAPE_IE: [&str; 2] = ["corner-start-end-shape", "corner-end-end-shape"];
const LRADIUS_SS: [&str; 1] = ["border-start-start-radius"];
const LRADIUS_SE: [&str; 1] = ["border-start-end-radius"];
const LRADIUS_ES: [&str; 1] = ["border-end-start-radius"];
const LRADIUS_EE: [&str; 1] = ["border-end-end-radius"];
const LRADIUS_BS: [&str; 2] = ["border-start-start-radius", "border-start-end-radius"];
const LRADIUS_BE: [&str; 2] = ["border-end-start-radius", "border-end-end-radius"];
const LRADIUS_IS: [&str; 2] = ["border-start-start-radius", "border-end-start-radius"];
const LRADIUS_IE: [&str; 2] = ["border-start-end-radius", "border-end-end-radius"];

/// The corner longhands of a corner shorthand: whether it is shape-only, its shape longhands
/// and its radius longhands, in corner order.
fn corner_longhands(
    name: &str,
) -> Option<(bool, &'static [&'static str], &'static [&'static str])> {
    Some(match name {
        "corner-shape" => (true, &CORNER_ALL, &[]),
        "corner-top-shape" => (true, &CORNER_TOP, &[]),
        "corner-right-shape" => (true, &CORNER_RIGHT, &[]),
        "corner-bottom-shape" => (true, &CORNER_BOTTOM, &[]),
        "corner-left-shape" => (true, &CORNER_LEFT, &[]),
        "corner" => (false, &CORNER_ALL, &RADIUS_ALL),
        "corner-top" => (false, &CORNER_TOP, &RADIUS_TOP),
        "corner-right" => (false, &CORNER_RIGHT, &RADIUS_RIGHT),
        "corner-bottom" => (false, &CORNER_BOTTOM, &RADIUS_BOTTOM),
        "corner-left" => (false, &CORNER_LEFT, &RADIUS_LEFT),
        "corner-top-left" => (false, &CORNER_TL, &RADIUS_TL),
        "corner-top-right" => (false, &CORNER_TR, &RADIUS_TR),
        "corner-bottom-right" => (false, &CORNER_BR, &RADIUS_BR),
        "corner-bottom-left" => (false, &CORNER_BL, &RADIUS_BL),
        "corner-block-start-shape" => (true, &LSHAPE_BS, &[]),
        "corner-block-end-shape" => (true, &LSHAPE_BE, &[]),
        "corner-inline-start-shape" => (true, &LSHAPE_IS, &[]),
        "corner-inline-end-shape" => (true, &LSHAPE_IE, &[]),
        "corner-block-start" => (false, &LSHAPE_BS, &LRADIUS_BS),
        "corner-block-end" => (false, &LSHAPE_BE, &LRADIUS_BE),
        "corner-inline-start" => (false, &LSHAPE_IS, &LRADIUS_IS),
        "corner-inline-end" => (false, &LSHAPE_IE, &LRADIUS_IE),
        "corner-start-start" => (false, &LSHAPE_SS, &LRADIUS_SS),
        "corner-start-end" => (false, &LSHAPE_SE, &LRADIUS_SE),
        "corner-end-start" => (false, &LSHAPE_ES, &LRADIUS_ES),
        "corner-end-end" => (false, &LSHAPE_EE, &LRADIUS_EE),
        _ => return None,
    })
}

fn corner_shape_part(part: &str) -> bool {
    let lower = part.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "round" | "bevel" | "squircle" | "scoop" | "square" | "notch"
    ) || lower.starts_with("superellipse(")
}

fn expand_corner_values(values: &[String], n: usize) -> Option<Vec<String>> {
    Some(match (n, values) {
        (1, [a]) => vec![a.clone()],
        (2, [a]) => vec![a.clone(), a.clone()],
        (2, [a, b]) => vec![a.clone(), b.clone()],
        (4, [a]) => vec![a.clone(), a.clone(), a.clone(), a.clone()],
        (4, [a, b]) => vec![a.clone(), b.clone(), a.clone(), b.clone()],
        (4, [a, b, c]) => vec![a.clone(), b.clone(), c.clone(), b.clone()],
        (4, [a, b, c, d]) => vec![a.clone(), b.clone(), c.clone(), d.clone()],
        _ => return None,
    })
}

fn split_corner(
    name: &str,
    shape_only: bool,
    shape_names: &[&str],
    radius_names: &[&str],
    value: &str,
) -> Option<Vec<(String, String)>> {
    let wide = matches!(
        value.to_ascii_lowercase().as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    );
    if wide {
        return Some(
            shape_names
                .iter()
                .chain(radius_names)
                .map(|n| ((*n).to_string(), value.to_owned()))
                .collect(),
        );
    }
    let parts = components(value);
    let n = shape_names.len();
    if shape_only {
        let vals = expand_corner_values(&parts, n)?;
        return Some(
            shape_names
                .iter()
                .zip(vals)
                .map(|(n, v)| ((*n).to_string(), v))
                .collect(),
        );
    }
    let _ = name;
    // The stored text is canonical: the shape block, if any, is followed by the radius block.
    let mut shapes = Vec::new();
    let mut h = Vec::new();
    let mut v = Vec::new();
    let mut slash = false;
    for part in &parts {
        if part == "/" {
            if slash || h.is_empty() {
                return None;
            }
            slash = true;
        } else if !slash && corner_shape_part(part) {
            if !h.is_empty() {
                return None;
            }
            shapes.push(part.clone());
        } else if slash {
            v.push(part.clone());
        } else {
            h.push(part.clone());
        }
    }
    if slash && v.is_empty() {
        return None;
    }
    let shape_vals = if shapes.is_empty() {
        vec!["round".to_string(); n]
    } else {
        expand_corner_values(&shapes, n)?
    };
    let one = |h: &str, v: &str| {
        if h == v {
            h.to_owned()
        } else {
            format!("{h} {v}")
        }
    };
    let radius_vals = if h.is_empty() && v.is_empty() {
        vec!["0px".to_string(); n]
    } else if n == 1 {
        if slash {
            if h.len() != 1 || v.len() != 1 {
                return None;
            }
            vec![one(&h[0], &v[0])]
        } else {
            match h.as_slice() {
                [a] => vec![a.clone()],
                [a, b] => vec![one(a, b)],
                _ => return None,
            }
        }
    } else {
        let hs = expand_corner_values(&h, n)?;
        let vs = if slash {
            expand_corner_values(&v, n)?
        } else {
            hs.clone()
        };
        hs.into_iter().zip(vs).map(|(h, v)| one(&h, &v)).collect()
    };
    let mut out = Vec::with_capacity(shape_names.len() + radius_names.len());
    for (n, v) in shape_names.iter().zip(shape_vals) {
        out.push(((*n).to_string(), v));
    }
    for (n, v) in radius_names.iter().zip(radius_vals) {
        out.push(((*n).to_string(), v));
    }
    Some(out)
}

/// The components of a value: what whitespace separates, and each `/` and `,`.
fn components(source: &str) -> Vec<String> {
    let mut ends = Vec::new();
    let (tokens, chars) = tokenizer::tokenize_with_ends(source, |end| ends.push(end));
    let mut parts: Vec<String> = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let text = |from: usize, to: usize| {
        let text = chars[from..to].iter().collect::<String>();
        text.trim_matches(|c: char| c.is_ascii_whitespace())
            .to_owned()
    };
    while i < tokens.len() {
        let end = if parser::opens_block(&tokens[i]) {
            parser::skip_block(&tokens, i).0
        } else {
            i + 1
        };
        let to = ends[end - 1];
        if tokens[i] != Token::Whitespace {
            parts.push(text(start, to));
        }
        start = to;
        i = end;
    }
    parts
}

fn accepts(name: &str, value: &str) -> bool {
    let list = crate::parse_declaration_list(&format!("{name}:{value}"));
    !list.declarations.is_empty()
}

/// The declarations that `name: value` stands for, one step down (`border` gives its sides).
/// `None` when it is a longhand, or its text does not say (`var()`).
fn split(name: &str, value: &str) -> Option<Vec<(String, String)>> {
    let one_each = |names: &[&str], values: &[&str]| {
        let pairs = names.iter().zip(values);
        Some(pairs.map(|(n, v)| (n.to_string(), v.to_string())).collect())
    };
    let parts = components(value);
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let lower = value.to_ascii_lowercase();
    if ["var(", "env(", "attr("].iter().any(|f| lower.contains(f)) {
        return None;
    }
    if let Some((shape_only, shape_names, radius_names)) = corner_longhands(name) {
        return split_corner(name, shape_only, shape_names, radius_names, value);
    }
    if name == "border" {
        return one_each(&SIDES, &[value; 4]);
    }
    if let Some(axis) = rule_axis(name) {
        let names = [format!("column-rule-{axis}"), format!("row-rule-{axis}")];
        return Some(names.into_iter().map(|n| (n, value.to_owned())).collect());
    }
    let wide = matches!(
        lower.as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    );
    if let Some(names) = four(name) {
        return match parts[..] {
            _ if parts.contains(&"/") => None,
            [a] => one_each(names, &[a; 4]),
            [a, b] => one_each(names, &[a, b, a, b]),
            [a, b, c] => one_each(names, &[a, b, c, b]),
            [a, b, c, d] => one_each(names, &[a, b, c, d]),
            _ => None,
        };
    }
    if let Some(names) = two(name) {
        return match parts[..] {
            [a] => one_each(&names, &[a, a]),
            [a, b] => one_each(&names, &[a, b]),
            _ => None,
        };
    }
    if name == "flex" {
        let names = FLEX;
        let number = |v: &str| v.parse::<f32>().is_ok();
        return match parts[..] {
            [a] if wide => one_each(&names, &[a; 3]),
            ["none"] => one_each(&names, &["0", "0", "auto"]),
            [a] if number(a) => one_each(&names, &[a, "1", "0%"]),
            [a] => one_each(&names, &["1", "1", a]),
            [a, b] if number(a) && number(b) => one_each(&names, &[a, b, "0%"]),
            [a, b] if number(a) => one_each(&names, &[a, "1", b]),
            [a, b, c] if number(a) && number(b) => one_each(&names, &[a, b, c]),
            _ => None,
        };
    }
    let mut longhands: Vec<(String, String)> = match any_order(name) {
        Some(all) => all.into_iter().map(|(n, v)| (n, v.to_owned())).collect(),
        None if name == "background" => BACKGROUND.map(|(n, v)| (n.into(), v.into())).into(),
        None => return None,
    };
    if wide {
        longhands.iter_mut().for_each(|(_, v)| *v = value.into());
        return Some(longhands);
    }
    let mut set = vec![false; longhands.len()];
    let mut at = 0;
    while at < parts.len() {
        let part = parts[at];
        at += 1;
        if part == "/" && name == "background" {
            // The size goes on for as long as the parts are one.
            let mut size = String::new();
            while at < parts.len() {
                let longer = format!("{size} {}", parts[at]);
                if !accepts("background-size", &longer) {
                    break;
                }
                size = longer;
                at += 1;
            }
            longhands[5].1 = size.trim_start().to_owned();
            continue;
        }
        let place = longhands.iter().zip(&set).position(|((n, v), set)| {
            let more = matches!(n.as_str(), "background-repeat" | "background-position");
            n != "background-size"
                && if *set {
                    more && accepts(n, &format!("{v} {part}"))
                } else {
                    accepts(n, part)
                }
        })?;
        let text = &mut longhands[place].1;
        *text = match set[place] {
            true => format!("{text} {part}"),
            false => part.to_owned(),
        };
        set[place] = true;
    }
    Some(longhands)
}

/// The longhands that `name: value` stands for, with their texts; `None` when they have none of
/// their own.
pub(super) fn longhands(name: &str, value: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    for (name, value) in split(name, value)? {
        match split(&name, &value) {
            Some(parts) => out.extend(parts),
            None => out.push((name, value)),
        }
    }
    Some(out)
}

/// The names that a shorthand is read from, in the order [`join`] takes them.
pub(super) fn read_from(name: &str) -> Vec<String> {
    let own = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
    if let Some((_, shapes, radii)) = corner_longhands(name) {
        return shapes.iter().chain(radii).map(|n| n.to_string()).collect();
    }
    if let Some(names) = four(name) {
        return own(names);
    }
    if let Some(names) = two(name) {
        return own(&names);
    }
    if name == "flex" {
        return own(&FLEX);
    }
    if name == "border" {
        return own(&SIDES);
    }
    if let Some(axis) = rule_axis(name) {
        return vec![format!("column-rule-{axis}"), format!("row-rule-{axis}")];
    }
    any_order(name).map_or_else(Vec::new, |all| all.into_iter().map(|(n, _)| n).collect())
}

fn collapse_corner_values(values: &[String]) -> String {
    let mut v = values.to_vec();
    if v.len() == 4 && v[1] == v[3] {
        v.pop();
    }
    if v.len() == 3 && v[0] == v[2] {
        v.pop();
    }
    if v.len() == 2 && v[0] == v[1] {
        v.pop();
    }
    v.join(" ")
}

fn join_corner(
    shape_only: bool,
    shape_names: &[&str],
    radius_names: &[&str],
    values: &[String],
) -> String {
    let n = shape_names.len();
    let shape = if values[..n].iter().all(|v| v.eq_ignore_ascii_case("round")) {
        None
    } else {
        Some(collapse_corner_values(&values[..n]))
    };
    if shape_only {
        // Shape-only shorthands always serialize their shapes.
        return collapse_corner_values(&values[..n]);
    }
    let mut h = Vec::with_capacity(n);
    let mut v = Vec::with_capacity(n);
    for value in &values[n..n + radius_names.len()] {
        let parts = components(value);
        match parts.as_slice() {
            [a] => {
                h.push(a.clone());
                v.push(a.clone());
            }
            [a, b] => {
                h.push(a.clone());
                v.push(b.clone());
            }
            _ => {
                h.push(value.clone());
                v.push(value.clone());
            }
        }
    }
    let is_zero = |s: &str| s == "0px" || s == "0";
    let radius = if h.iter().all(|s| is_zero(s)) && v.iter().all(|s| is_zero(s)) {
        None
    } else {
        let ht = collapse_corner_values(&h);
        let vt = collapse_corner_values(&v);
        Some(match n {
            1 => {
                if ht == vt {
                    ht
                } else {
                    format!("{ht} {vt}")
                }
            }
            _ => {
                if ht == vt {
                    ht
                } else {
                    format!("{ht} / {vt}")
                }
            }
        })
    };
    match (shape, radius) {
        (Some(s), Some(r)) => format!("{s} {r}"),
        (Some(s), None) => s,
        (None, Some(r)) => r,
        (None, None) => "0px".into(),
    }
}

/// The text of the shorthand `name` whose longhands have these texts.
pub(super) fn join(name: &str, mut values: Vec<String>) -> String {
    if let Some((shape_only, shapes, radii)) = corner_longhands(name) {
        return join_corner(shape_only, shapes, radii, &values);
    }
    if rule_axis(name).is_some() {
        return match values.as_slice() {
            [a, b] if a == b => a.clone(),
            _ => String::new(),
        };
    }
    if name != "flex" && values.windows(2).all(|v| v[0] == v[1]) {
        return values.swap_remove(0);
    }
    // `border` has no text for sides that differ.
    if name == "border" {
        return String::new();
    }
    if let Some(all) = any_order(name) {
        let said = values
            .iter()
            .zip(&all)
            .filter(|(v, (_, initial))| v != initial);
        let said: Vec<&str> = said.map(|(v, _)| v.as_str()).collect();
        return match said[..] {
            [] => "none".to_owned(),
            _ => said.join(" "),
        };
    }
    if values.len() == 4 && values[1] == values[3] {
        values.pop();
        if values[0] == values[2] {
            values.pop();
        }
    }
    values.join(" ")
}
