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

/// The longhands of a shorthand that is written as one value of each in any order.
fn any_order(name: &str) -> Option<Vec<(String, &'static str)>> {
    if name != "outline" && !SIDES.contains(&name) {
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
    longhands_of(name).unwrap_or_default()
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
    if name == "border" {
        return one_each(&SIDES, &[value; 4]);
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
    any_order(name).map_or_else(Vec::new, |all| all.into_iter().map(|(n, _)| n).collect())
}

/// The text of the shorthand `name` whose longhands have these texts.
pub(super) fn join(name: &str, mut values: Vec<String>) -> String {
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
