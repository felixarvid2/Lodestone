//! Computed shorthands have named getters but do not add indexed entries.
//! Combine computed components, including used pixel values when available.
//! Return an empty string if no single shorthand can express the components.
use super::{
    ComputedStyle, Serialize, UsedValues, grid, images, inset, margin, padding, pair, quad, text,
};
use crate::{BorderImage, GridAutoFlow, GridLine, GridPlacement, TrackSize};

fn get(s: &ComputedStyle, name: &str) -> String {
    super::longhand(s, name, None).unwrap_or_default()
}
/// The bidirectional `rule-width` / `rule-style` / `rule-color` shorthand (CSS Gaps 1 §4.1–4.3):
/// the value when both axis longhands serialize alike, otherwise the empty string.
fn same_axes(s: &ComputedStyle, axis: &str) -> String {
    let column = get(s, &format!("column-rule-{axis}"));
    if column == get(s, &format!("row-rule-{axis}")) {
        column
    } else {
        String::new()
    }
}
fn parts(s: &ComputedStyle, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| get(s, name))
        .collect::<Vec<_>>()
        .join(" ")
}
fn edges(s: &ComputedStyle, name: &str) -> [String; 4] {
    ["top", "right", "bottom", "left"].map(|side| get(s, &format!("border-{side}-{name}")))
}
fn border_side(s: &ComputedStyle, side: &str) -> String {
    ["width", "style", "color"]
        .map(|name| get(s, &format!("border-{side}-{name}")))
        .join(" ")
}
fn border(s: &ComputedStyle) -> String {
    if *s.border_image != BorderImage::default() {
        return String::new();
    }
    let t = border_side(s, "top");
    if ["right", "bottom", "left"]
        .iter()
        .all(|side| border_side(s, side) == t)
    {
        t
    } else {
        String::new()
    }
}
fn font(s: &ComputedStyle) -> String {
    let mut fields = Vec::new();
    if get(s, "font-variant-numeric") != "normal"
        || get(s, "font-variant-ligatures") != "normal"
        || get(s, "font-variant-alternates") != "normal"
        || get(s, "font-variant-east-asian") != "normal"
        || get(s, "font-variant-position") != "normal"
        || get(s, "font-variant-caps") == "all-small-caps"
        || get(s, "font-variant-emoji") != "normal"
        || get(s, "font-size-adjust") != "none"
        || get(s, "font-kerning") != "auto"
        || get(s, "font-feature-settings") != "normal"
    {
        return String::new();
    }
    for (name, initial) in [
        ("font-style", "normal"),
        ("font-variant-caps", "normal"),
        ("font-weight", "400"),
    ] {
        let v = get(s, name);
        if v != initial {
            fields.push(v)
        }
    }
    fields.push(get(s, "font-size"));
    let height = get(s, "line-height");
    if height != "normal" {
        fields.push("/".into());
        fields.push(height)
    }
    fields.push(get(s, "font-family"));
    fields.join(" ")
}
fn variant(s: &ComputedStyle) -> String {
    let mut fields = Vec::new();
    for name in [
        "font-variant-ligatures",
        "font-variant-caps",
        "font-variant-alternates",
        "font-variant-numeric",
        "font-variant-east-asian",
        "font-variant-position",
        "font-variant-emoji",
    ] {
        let v = get(s, name);
        if v != "normal" {
            fields.push(v)
        }
    }
    if fields.is_empty() {
        return "normal".into();
    }
    if fields.len() > 1 && fields[0] == "none" {
        fields[0] =
            "no-common-ligatures no-discretionary-ligatures no-historical-ligatures no-contextual"
                .into();
    }
    fields.join(" ")
}
fn white_space(s: &ComputedStyle) -> String {
    let collapse = get(s, "white-space-collapse");
    let mode = get(s, "text-wrap-mode");
    let trim = get(s, "white-space-trim");
    if trim != "none" {
        // The legacy single keywords reset `white-space-trim`, so the combined value uses
        // the components (omitting the initial ones).
        let mut parts = Vec::new();
        if collapse != "collapse" {
            parts.push(collapse);
        }
        if mode != "wrap" {
            parts.push(mode);
        }
        parts.push(trim);
        return parts.join(" ");
    }
    match (collapse.as_str(), mode.as_str()) {
        ("collapse", "wrap") => "normal".into(),
        ("collapse", "nowrap") => "nowrap".into(),
        ("preserve", "nowrap") => "pre".into(),
        ("preserve", "wrap") => "pre-wrap".into(),
        ("preserve-breaks", "wrap") => "pre-line".into(),
        (v, "wrap") => v.into(),
        _ => format!("{collapse} {mode}"),
    }
}

// Grid placement defaults depend on the kind of the first component.
fn implicit(start: &GridLine, end: &GridLine) -> bool {
    if matches!(start, GridLine::Ident(_)) {
        start == end
    } else {
        *end == GridLine::Auto
    }
}
fn placement(p: &GridPlacement) -> String {
    let start = grid::line(&p.start);
    if implicit(&p.start, &p.end) {
        start
    } else {
        format!("{start} / {}", grid::line(&p.end))
    }
}
fn area(s: &ComputedStyle) -> String {
    let r = &s.grid_row;
    let c = &s.grid_column;
    let mut values = vec![grid::line(&r.start)];
    let last = !implicit(&c.start, &c.end);
    let third = last || !implicit(&r.start, &r.end);
    if third || !implicit(&r.start, &c.start) {
        values.push(grid::line(&c.start))
    }
    if third {
        values.push(grid::line(&r.end))
    }
    if last {
        values.push(grid::line(&c.end))
    }
    values.join(" / ")
}
fn grid(s: &ComputedStyle) -> String {
    let auto = |list: &[TrackSize]| list.is_empty() || list == [TrackSize::AUTO];
    let (rows, cols) = (&s.grid_auto_rows, &s.grid_auto_columns);
    if auto(rows) && auto(cols) && s.grid_auto_flow == GridAutoFlow::Row {
        return grid::template_shorthand(s);
    }
    if s.grid_template_areas.is_some() {
        return String::new();
    }
    let mut flow = if s.grid_auto_flow.is_dense() {
        "auto-flow dense"
    } else {
        "auto-flow"
    }
    .to_owned();
    if s.grid_auto_flow.is_column() {
        if !auto(rows) || grid::columns(s) != "none" {
            return String::new();
        }
        if !auto(cols) {
            flow.push(' ');
            flow.push_str(&grid::automatic(cols))
        }
        let template = grid::rows(s);
        if template.is_empty() {
            return String::new();
        }
        format!("{template} / {flow}")
    } else {
        if !auto(cols) || grid::rows(s) != "none" {
            return String::new();
        }
        if !auto(rows) {
            flow.push(' ');
            flow.push_str(&grid::automatic(rows))
        }
        let template = grid::columns(s);
        if template.is_empty() {
            return String::new();
        }
        format!("{flow} / {template}")
    }
}
fn transition(s: &ComputedStyle) -> String {
    use crate::transition::{TransitionStyle, TransitionTarget};
    let d = TransitionStyle::default();
    let t = s.transition.as_deref().unwrap_or(&d);
    let n = t.property.len();
    if [
        t.duration.len(),
        t.timing.len(),
        t.delay.len(),
        t.allow_discrete.len(),
    ]
    .iter()
    .any(|len| *len != n)
    {
        return String::new();
    }
    t.property
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let name = match p {
                TransitionTarget::All => "all".into(),
                TransitionTarget::None => "none".into(),
                TransitionTarget::Unknown(n) | TransitionTarget::Props(n, _) => super::ident(n),
            };
            // Only what is not the initial value; a delay needs the duration before it.
            let mut out: Vec<String> = Vec::new();
            if t.duration[i] != 0.0 || t.delay[i] != 0.0 {
                out.push(format!("{}s", super::scalar(t.duration[i])));
            }
            let timing = t.timing[i].to_css();
            if timing != "ease" {
                out.push(timing);
            }
            if t.delay[i] != 0.0 {
                out.push(format!("{}s", super::scalar(t.delay[i])));
            }
            if t.allow_discrete[i] {
                out.push("allow-discrete".into());
            }
            if out.is_empty() || !matches!(p, TransitionTarget::All) {
                out.insert(0, name);
            }
            out.join(" ")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

type EdgeValue = fn(&ComputedStyle, Option<&UsedValues>, usize) -> String;
fn sides(s: &ComputedStyle, u: Option<&UsedValues>, f: EdgeValue) -> String {
    quad([0, 1, 2, 3].map(|i| f(s, u, i)))
}
pub(super) static SHORTHANDS: &[(&str, Serialize)] = &[
    ("animation", |s, _| crate::animation::shorthand(s)),
    ("margin", |s, u| sides(s, u, margin)),
    ("animation-range", |s, _| {
        crate::animation::serialize_animation_range_shorthand(s)
    }),
    ("scroll-timeline", |s, _| {
        crate::animation::serialize_scroll_timeline_shorthand(s)
    }),
    ("view-timeline", |s, _| {
        crate::animation::serialize_view_timeline_shorthand(s)
    }),
    ("padding", |s, u| sides(s, u, padding)),
    ("inset", |s, u| sides(s, u, inset)),
    ("border", |s, _| border(s)),
    ("border-top", |s, _| border_side(s, "top")),
    ("border-right", |s, _| border_side(s, "right")),
    ("border-bottom", |s, _| border_side(s, "bottom")),
    ("border-left", |s, _| border_side(s, "left")),
    ("border-width", |s, _| quad(edges(s, "width"))),
    ("border-color", |s, _| quad(edges(s, "color"))),
    ("border-style", |s, _| quad(edges(s, "style"))),
    ("border-radius", |s, u| images::radii(&s.border_radius, u)),
    ("corner-shape", |s, _| super::corner_shape_shorthand(s)),
    ("corner-top-shape", |s, _| {
        super::corner_shape_side(s, ["corner-top-left-shape", "corner-top-right-shape"])
    }),
    ("corner-right-shape", |s, _| {
        super::corner_shape_side(s, ["corner-top-right-shape", "corner-bottom-right-shape"])
    }),
    ("corner-bottom-shape", |s, _| {
        super::corner_shape_side(s, ["corner-bottom-left-shape", "corner-bottom-right-shape"])
    }),
    ("corner-left-shape", |s, _| {
        super::corner_shape_side(s, ["corner-top-left-shape", "corner-bottom-left-shape"])
    }),
    ("corner-top-left", |s, _| {
        super::corner_sizing_text(&[s.corner_shape.top_left], &[&s.border_radius.top_left])
    }),
    ("corner-top-right", |s, _| {
        super::corner_sizing_text(&[s.corner_shape.top_right], &[&s.border_radius.top_right])
    }),
    ("corner-bottom-right", |s, _| {
        super::corner_sizing_text(
            &[s.corner_shape.bottom_right],
            &[&s.border_radius.bottom_right],
        )
    }),
    ("corner-bottom-left", |s, _| {
        super::corner_sizing_text(
            &[s.corner_shape.bottom_left],
            &[&s.border_radius.bottom_left],
        )
    }),
    ("corner-top", |s, _| {
        super::corner_sizing_text(
            &[s.corner_shape.top_left, s.corner_shape.top_right],
            &[&s.border_radius.top_left, &s.border_radius.top_right],
        )
    }),
    ("corner-right", |s, _| {
        super::corner_sizing_text(
            &[s.corner_shape.top_right, s.corner_shape.bottom_right],
            &[&s.border_radius.top_right, &s.border_radius.bottom_right],
        )
    }),
    ("corner-bottom", |s, _| {
        super::corner_sizing_text(
            &[s.corner_shape.bottom_left, s.corner_shape.bottom_right],
            &[&s.border_radius.bottom_left, &s.border_radius.bottom_right],
        )
    }),
    ("corner-left", |s, _| {
        super::corner_sizing_text(
            &[s.corner_shape.top_left, s.corner_shape.bottom_left],
            &[&s.border_radius.top_left, &s.border_radius.bottom_left],
        )
    }),
    ("corner", |s, _| {
        let c = s.corner_shape;
        let r = &s.border_radius;
        super::corner_sizing_text(
            &[c.top_left, c.top_right, c.bottom_right, c.bottom_left],
            &[&r.top_left, &r.top_right, &r.bottom_right, &r.bottom_left],
        )
    }),
    ("border-image", |s, _| {
        let source = images::border_source(s);
        if source == "none" {
            return source;
        }
        format!(
            "{} {} / {} / {} {}",
            source,
            images::border_slice(s),
            images::border_width(s),
            images::border_outset(s),
            images::border_repeat(s)
        )
    }),
    ("outline", |s, _| {
        parts(s, &["outline-color", "outline-style", "outline-width"])
    }),
    ("background", |s, _| {
        images::background(s, images::Layer::All)
    }),
    ("mask", |s, _| images::mask(s, images::Layer::All)),
    ("mask-border", |s, _| images::mask_border_all(s)),
    ("-webkit-mask-box-image", |s, _| images::mask_border_all(s)),
    ("font", |s, _| font(s)),
    ("font-synthesis", |s, _| text::synthesis(s)),
    ("font-variant", |s, _| variant(s)),
    ("text-emphasis", |s, _| {
        parts(s, &["text-emphasis-style", "text-emphasis-color"])
    }),
    ("-webkit-text-stroke", |s, _| {
        parts(
            s,
            &["-webkit-text-stroke-width", "-webkit-text-stroke-color"],
        )
    }),
    ("text-decoration", |s, _| {
        // Only what is not the initial value.
        let mut out: Vec<String> = Vec::new();
        for (name, initial) in [
            ("text-decoration-line", "none"),
            ("text-decoration-thickness", "auto"),
            ("text-decoration-style", "solid"),
            ("text-decoration-color", ""),
        ] {
            let v = get(s, name);
            let initial = if initial.is_empty() {
                v == get(s, "color")
            } else {
                v == initial
            };
            if !initial {
                out.push(v);
            }
        }
        if out.is_empty() {
            "none".into()
        } else {
            out.join(" ")
        }
    }),
    ("text-box", |s, _| {
        let trim = get(s, "text-box-trim");
        let edge = get(s, "text-box-edge");
        if trim == "none" && edge == "auto" {
            "normal".into()
        } else if edge == "auto" {
            trim
        } else if trim == "trim-both" {
            edge
        } else {
            format!("{trim} {edge}")
        }
    }),
    ("text-wrap", |s, _| {
        let mode = get(s, "text-wrap-mode");
        let style = get(s, "text-wrap-style");
        if style == "auto" {
            mode
        } else if mode == "wrap" {
            style
        } else {
            format!("{mode} {style}")
        }
    }),
    ("white-space", |s, _| white_space(s)),
    ("list-style", |s, _| {
        parts(
            s,
            &["list-style-position", "list-style-image", "list-style-type"],
        )
    }),
    ("overflow", |s, _| {
        pair(get(s, "overflow-x"), get(s, "overflow-y"))
    }),
    ("overscroll-behavior", |s, _| {
        pair(
            get(s, "overscroll-behavior-x"),
            get(s, "overscroll-behavior-y"),
        )
    }),
    ("scroll-padding", |s, _| {
        quad(
            ["top", "right", "bottom", "left"]
                .map(|side| get(s, &format!("scroll-padding-{side}"))),
        )
    }),
    ("scroll-margin", |s, _| {
        quad(
            ["top", "right", "bottom", "left"].map(|side| get(s, &format!("scroll-margin-{side}"))),
        )
    }),
    ("columns", |s, _| {
        let w = get(s, "column-width");
        let n = get(s, "column-count");
        if n == "auto" {
            w
        } else if w == "auto" {
            n
        } else {
            format!("{w} {n}")
        }
    }),
    ("column-rule", |s, _| {
        parts(
            s,
            &[
                "column-rule-width",
                "column-rule-style",
                "column-rule-color",
            ],
        )
    }),
    ("rule-width", |s, _| same_axes(s, "width")),
    ("rule-style", |s, _| same_axes(s, "style")),
    ("rule-color", |s, _| same_axes(s, "color")),
    ("flex", |s, _| {
        parts(s, &["flex-grow", "flex-shrink", "flex-basis"])
    }),
    ("flex-flow", |s, _| {
        parts(s, &["flex-direction", "flex-wrap"])
    }),
    ("gap", |s, _| pair(get(s, "row-gap"), get(s, "column-gap"))),
    ("contain-intrinsic-size", |s, _| {
        pair(
            get(s, "contain-intrinsic-width"),
            get(s, "contain-intrinsic-height"),
        )
    }),
    ("place-items", |s, _| {
        pair(get(s, "align-items"), get(s, "justify-items"))
    }),
    ("place-self", |s, _| {
        pair(get(s, "align-self"), get(s, "justify-self"))
    }),
    ("place-content", |s, _| {
        pair(get(s, "align-content"), get(s, "justify-content"))
    }),
    ("grid-template", |s, _| grid::template_shorthand(s)),
    ("grid", |s, _| grid(s)),
    ("grid-column", |s, _| placement(&s.grid_column)),
    ("grid-row", |s, _| placement(&s.grid_row)),
    ("grid-area", |s, _| area(s)),
    ("transition", |s, _| transition(s)),
    ("container", |s, _| {
        let name = get(s, "container-name");
        let ty = get(s, "container-type");
        if ty == "normal" {
            name
        } else {
            format!("{name} / {ty}")
        }
    }),
];
