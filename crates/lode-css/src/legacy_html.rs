//! What the presentational attributes of older HTML stand for (HTML "Rendering"): `bgcolor`,
//! `align`, `valign`, `border`, `nowrap`, `<font>`, `<hr>` and the like. They are author
//! declarations below every rule, see `cascade::presentational_hint_css`.
//!
//! A value never gets into the CSS text as it was written: a colour becomes `#rrggbb`, a number
//! its digits, a keyword one of the fixed strings here, and the names of `<font face>` strings
//! of letters, digits, spaces, `-` and `_`.
//!
//! Not mapped: `link` / `vlink` / `alink`, `background`, `bordercolor`, `rules`, `frame`, `char`,
//! `hspace` / `vspace` of anything but images and `align` of `col`.

use std::fmt::Write;

use lode_dom::{Document, ElementData, NodeId};

use crate::cascade::table_length;

/// Adds the declarations of the HTML element `el` to `css`.
pub(crate) fn hints(doc: &Document, el: NodeId, data: &ElementData, css: &mut String) {
    let name = data.name.as_str();
    match name {
        "body" => {
            color(css, "background-color", data.attr("bgcolor"));
            color(css, "color", data.attr("text"));
            for (side, own, other) in [
                ("top", "marginheight", "topmargin"),
                ("bottom", "marginheight", "bottommargin"),
                ("left", "marginwidth", "leftmargin"),
                ("right", "marginwidth", "rightmargin"),
            ] {
                let v = data.attr(own).or_else(|| data.attr(other));
                if let Some(n) = v.and_then(table_length) {
                    let _ = write!(css, "margin-{side}:{n}px;");
                }
            }
        }
        "table" => {
            color(css, "background-color", data.attr("bgcolor"));
            match keyword(data, "align").as_deref() {
                Some("left") => css.push_str("float:left;"),
                Some("right") => css.push_str("float:right;"),
                Some("center") => css.push_str("margin-left:auto;margin-right:auto;"),
                _ => {}
            }
            if let Some(n) = table_border(data) {
                let style = if n == 0 { "none" } else { "outset" };
                let _ = write!(css, "border:{n}px {style};");
            }
        }
        "thead" | "tbody" | "tfoot" | "tr" | "td" | "th" => {
            color(css, "background-color", data.attr("bgcolor"));
            align_children(css, data);
            match keyword(data, "valign").as_deref() {
                Some("top") => css.push_str("vertical-align:top;"),
                Some("middle" | "center") => css.push_str("vertical-align:middle;"),
                Some("bottom") => css.push_str("vertical-align:bottom;"),
                Some("baseline") => css.push_str("vertical-align:baseline;"),
                _ => {}
            }
            if matches!(name, "td" | "th") {
                if data.attr("nowrap").is_some() {
                    css.push_str("white-space:nowrap;");
                }
                if table_of(doc, el)
                    .and_then(table_border)
                    .is_some_and(|n| n > 0)
                {
                    css.push_str("border:1px inset;");
                }
            }
        }
        "caption" => {
            if keyword(data, "align").as_deref() == Some("bottom") {
                css.push_str("caption-side:bottom;");
            }
        }
        "br" => match keyword(data, "clear").as_deref() {
            Some("left") => css.push_str("clear:left;"),
            Some("right") => css.push_str("clear:right;"),
            Some("all" | "both") => css.push_str("clear:both;"),
            _ => {}
        },
        "div" => align_children(css, data),
        "img" | "iframe" | "input" if name != "input" || lode_dom::forms::is_image(data) => {
            match keyword(data, "align").as_deref() {
                Some("left") => css.push_str("float:left;"),
                Some("right") => css.push_str("float:right;"),
                Some("top") => css.push_str("vertical-align:top;"),
                Some("texttop") => css.push_str("vertical-align:text-top;"),
                Some("middle" | "center" | "absmiddle" | "abscenter") => {
                    css.push_str("vertical-align:middle;");
                }
                Some("absbottom") => css.push_str("vertical-align:bottom;"),
                _ => {}
            }
            if name != "iframe" {
                for (attr, a, b) in [("hspace", "left", "right"), ("vspace", "top", "bottom")] {
                    if let Some(n) = data.attr(attr).and_then(table_length) {
                        let _ = write!(css, "margin-{a}:{n}px;margin-{b}:{n}px;");
                    }
                }
                if let Some(n) = data.attr("border").and_then(table_length)
                    && n > 0
                {
                    let _ = write!(css, "border:{n}px solid;");
                }
            } else if data.attr("frameborder").and_then(table_length) == Some(0) {
                css.push_str("border:0 none;");
            }
        }
        "font" => {
            color(css, "color", data.attr("color"));
            if let Some(size) = data.attr("size").and_then(font_size) {
                let _ = write!(css, "font-size:{size};");
            }
            if let Some(face) = data.attr("face") {
                font_family(css, face);
            }
        }
        "hr" => {
            match keyword(data, "align").as_deref() {
                Some("left") => css.push_str("margin-left:0;margin-right:auto;"),
                Some("right") => css.push_str("margin-left:auto;margin-right:0;"),
                _ => {}
            }
            if let Some(v) = data.attr("width").and_then(crate::cascade::html_dimension) {
                let _ = write!(css, "width:{v};");
            }
            let shaded = data.attr("color").is_none() && data.attr("noshade").is_none();
            if !shaded {
                css.push_str("border-style:solid;border-color:gray;background-color:gray;");
            }
            color(css, "border-color", data.attr("color"));
            color(css, "background-color", data.attr("color"));
            // The size counts the two lines of the border.
            match data.attr("size").and_then(table_length) {
                Some(n) if n > 1 => {
                    let _ = write!(css, "height:{}px;", n - 2);
                }
                Some(1) => css.push_str("border-bottom-width:0;"),
                _ => {}
            }
        }
        "ol" | "ul" | "li" => {
            // The types of numbered lists tell capitals from small letters.
            let kind = match data.attr("type").map(str::trim) {
                Some("1") if name != "ul" => "decimal",
                Some("a") if name != "ul" => "lower-alpha",
                Some("A") if name != "ul" => "upper-alpha",
                Some("i") if name != "ul" => "lower-roman",
                Some("I") if name != "ul" => "upper-roman",
                Some(t) if name != "ol" && t.eq_ignore_ascii_case("none") => "none",
                Some(t) if name != "ol" && t.eq_ignore_ascii_case("disc") => "disc",
                Some(t) if name != "ol" && t.eq_ignore_ascii_case("circle") => "circle",
                Some(t) if name != "ol" && t.eq_ignore_ascii_case("square") => "square",
                _ => return,
            };
            let _ = write!(css, "list-style-type:{kind};");
        }
        _ => {}
    }
}

/// Whether the attribute `name` of a `table` counts for its cells too.
pub(crate) fn reaches_cells(name: &str) -> bool {
    matches!(name, "border" | "cellpadding")
}

/// The table that the cell `el` belongs to.
pub(crate) fn table_of(doc: &Document, el: NodeId) -> Option<&ElementData> {
    let mut at = doc.node(el).parent();
    while let Some(id) = at {
        if let Some(t) = doc.element(id)
            && t.name == "table"
            && t.namespace == lode_dom::Namespace::Html
        {
            return Some(t);
        }
        at = doc.node(id).parent();
    }
    None
}

/// `<table border>`: 1 when the value is no number.
fn table_border(table: &ElementData) -> Option<u32> {
    (table.attr("border")).map(|v| table_length(v).unwrap_or(1))
}

fn keyword(data: &ElementData, attr: &str) -> Option<String> {
    // Longer than every keyword.
    (data.attr(attr).map(str::trim))
        .filter(|v| v.len() <= 16)
        .map(str::to_ascii_lowercase)
}

/// `align` where it places blocks and tables too, not only text.
fn align_children(css: &mut String, data: &ElementData) {
    css.push_str(match keyword(data, "align").as_deref() {
        Some("center" | "middle") => "text-align:-webkit-center;",
        Some("left") => "text-align:-webkit-left;",
        Some("right") => "text-align:-webkit-right;",
        Some("justify") => "text-align:justify;",
        _ => return,
    });
}

fn color(css: &mut String, property: &str, value: Option<&str>) {
    if let Some([r, g, b]) = value.and_then(legacy_color) {
        let _ = write!(css, "{property}:#{r:02x}{g:02x}{b:02x};");
    }
}

/// HTML "rules for parsing a legacy colour value".
fn legacy_color(value: &str) -> Option<[u8; 3]> {
    let value = value.trim_matches(|c: char| c.is_ascii_whitespace());
    if value.is_empty() || value.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if let Some(c) = crate::values::named_color(value) {
        return Some([c.r, c.g, c.b]);
    }
    let digit = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    let bytes = value.as_bytes();
    if bytes.len() == 4 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        return Some([1, 2, 3].map(|i| digit(bytes[i]) * 17));
    }
    // What is no digit counts as 0, a character outside the basic plane as two.
    let mut digits: Vec<u8> = Vec::with_capacity(130);
    for c in value.chars().take(128) {
        let d = c.to_digit(16).unwrap_or(0) as u8;
        digits.extend(std::iter::repeat_n(d, c.len_utf16()));
    }
    digits.truncate(128);
    if value.starts_with('#') {
        digits.remove(0);
    }
    while digits.is_empty() || !digits.len().is_multiple_of(3) {
        digits.push(0);
    }
    let len = digits.len() / 3;
    let mut parts: Vec<&[u8]> = digits.chunks(len).collect();
    for p in &mut parts {
        *p = &p[len.saturating_sub(8)..];
    }
    while parts[0].len() > 2 && parts.iter().all(|p| p[0] == 0) {
        for p in &mut parts {
            *p = &p[1..];
        }
    }
    let byte = |p: &[u8]| match p {
        [a, b, ..] => a * 16 + b,
        [a] => *a,
        [] => 0,
    };
    Some([byte(parts[0]), byte(parts[1]), byte(parts[2])])
}

/// HTML "rules for parsing a legacy font size".
fn font_size(value: &str) -> Option<&'static str> {
    let v = value.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (sign, rest) = match v.as_bytes().first()? {
        b'+' => (1, &v[1..]),
        b'-' => (-1, &v[1..]),
        _ => (0, v),
    };
    if !rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let n = i64::from(table_length(rest)?);
    let n = if sign == 0 { n } else { 3 + sign * n };
    let sizes = [
        "x-small",
        "small",
        "medium",
        "large",
        "x-large",
        "xx-large",
        "xxx-large",
    ];
    Some(sizes[(n.clamp(1, 7) - 1) as usize])
}

/// `<font face>`: the first names of the list, or nothing when one is not plain.
fn font_family(css: &mut String, face: &str) {
    let names: Vec<&str> = face
        .split(',')
        .map(|n| n.trim().trim_matches(['"', '\'']).trim())
        .filter(|n| !n.is_empty())
        .take(16)
        .collect();
    let plain = |n: &&str| {
        n.len() <= 64
            && n.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
    };
    if names.is_empty() || !names.iter().all(plain) {
        return;
    }
    css.push_str("font-family:");
    for (i, n) in names.iter().enumerate() {
        let comma = if i == 0 { "" } else { "," };
        let generic = ["serif", "sans-serif", "monospace", "cursive", "fantasy"];
        let _ = match generic.iter().find(|g| g.eq_ignore_ascii_case(n)) {
            Some(g) => write!(css, "{comma}{g}"),
            None => write!(css, "{comma}\"{n}\""),
        };
    }
    css.push(';');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_colours_follow_the_rules_of_html() {
        for (value, want) in [
            ("#ff6600", [255, 102, 0]),
            ("ff6600", [255, 102, 0]),
            (" #F60 ", [255, 102, 0]),
            ("f60", [15, 6, 0]),
            ("RED", [255, 0, 0]),
            ("chucknorris", [0xc0, 0, 0]),
            ("#", [0, 0, 0]),
            ("#ffffffffffff", [255, 255, 255]),
            ("6db6ec49efd278cd0bc92d1e5e072d68", [0x6e, 0xcd, 0xe0]),
            ("zzé\u{1f600}", [0, 0, 0]),
        ] {
            assert_eq!(legacy_color(value), Some(want), "{value}");
        }
        assert_eq!(legacy_color(" "), None);
        assert_eq!(legacy_color("Transparent"), None);
        assert!(legacy_color(&"é".repeat(5000)).is_some());
    }

    #[test]
    fn font_sizes_and_faces() {
        for (value, want) in [
            ("1", "x-small"),
            ("3", "medium"),
            ("+1", "large"),
            ("-2", "x-small"),
            ("-9", "x-small"),
            ("99", "xxx-large"),
            (" 4px", "large"),
        ] {
            assert_eq!(font_size(value), Some(want), "{value}");
        }
        for bad in ["", "+", "x", "- 1"] {
            assert_eq!(font_size(bad), None, "{bad:?}");
        }
        let css = |face: &str| {
            let mut css = String::new();
            font_family(&mut css, face);
            css
        };
        assert_eq!(
            css("Verdana, 'Open Sans',Sans-Serif"),
            "font-family:\"Verdana\",\"Open Sans\",sans-serif;"
        );
        assert_eq!(css("a\";color:red;\""), "");
        assert_eq!(css(" , "), "");
    }
}
