//! Serializing computed values: the *resolved value* of CSSOM §2.2 / §6.5 that
//! `getComputedStyle()` reports (`lodestone` hosts the binding, `lode-js` the script object).
//!
//! # What this is
//!
//! [`computed_property_value`] turns one property of a [`ComputedStyle`] into the text a script
//! reads (`"16px"`, `"rgb(255, 0, 0)"`, `"flex"`). The properties are the rows of [`PROPERTIES`];
//! **adding one is adding one row** (the name and a function), plus a line in the unit test
//! that checks the defaults. [`computed_property_names`] lists them in table order.
//!
//! # Used values
//!
//! CSSOM says a property that applies to a box with `display` other than `none` or `contents`
//! resolves to its *used* value: `width` and `height` (as the box-sizing says: a border-box
//! element reports its border box), the four margins and paddings, and the insets of a positioned
//! box. The caller passes those as [`UsedValues`] for an element that generated its own box;
//! without one (`display: none`, an inline element, a pseudo-element the page has no layout for)
//! the computed value is serialized: a percentage stays a percentage, `auto` stays `auto`.
//!
//! # Deliberate limits
//!
//! - Only the rows of [`PROPERTIES`] are serialized. A property this crate computes but
//!   [`computed_property_value`] has no row for (`box-shadow`, the `background-*` longhands other
//!   than the colour, `grid-*`, `filter`, `clip-path`, `mask-*`, the font-variant and
//!   font-synthesis longhands, the `text-emphasis-*`, scroll and column properties, `aspect-ratio`,
//!   `content`, counters, ...) answers `None`, which `getPropertyValue` shows as the empty
//!   string. That is a known gap, listed in `docs/features.toml`, not silent support.
//! - Shorthands (`margin`, `border`, `background`, `font`, ...) are not serialized.
//! - `align-items` and `align-content` compute to `stretch` here whether the author wrote
//!   `stretch` or nothing, and are reported as `normal` (what a page that wrote nothing reads);
//!   `letter-spacing` and `word-spacing` report `normal` for 0 (the keyword is not kept).
//! - A `calc()` that mixes units and percentages is serialized as `calc(<px> + <percent>%)`
//!   (min/max/clamp bounds are not shown); with a [`UsedValues`] the used px are shown instead.
//! - `font-family` is the named families then the generic keyword; a generic keyword the
//!   author did not write is shown too.
//!
//! Numbers print with at most six decimals and no trailing zeros; colours as `rgb()` or `rgba()`
//! with the alpha that round-trips to the stored byte in two or three decimals (what browsers
//! print).

use std::fmt::Write as _;

use crate::{
    AlignContent, AlignItems, BlendMode, BorderStyle, Clear, Color, ComputedStyle, Cursor,
    Direction, Display, FlexBasis, FlexDirection, FlexWrap, Float, FontStyle, Gap, GenericFamily,
    Hyphens, JustifyContent, LengthPercentage, LengthPercentageAuto, LineHeight, ListStylePosition,
    ListStyleType, ObjectFit, Overflow, OverflowWrap, PointerEvents, Position, SizeKeyword,
    TabSize, TextAlign, TextDecorationSkipInk, TextDecorationStyle, TextOverflow, TextTransform,
    TransformFunction, UnicodeBidi, UserSelect, VerticalAlign, Visibility, WhiteSpaceCollapse,
    WordBreak,
};

/// The used values of a box (CSSOM §6.5: `width`, `height`, the margins, the paddings and the
/// insets resolve to these when the element has a box), in px, sides in the order top, right,
/// bottom, left.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct UsedValues {
    /// Used `width` and `height`: the content box for `box-sizing: content-box`, the border box
    /// for `border-box`.
    pub width: f32,
    pub height: f32,
    /// The border box's size, which `transform` and `transform-origin` resolve against.
    pub border_box: (f32, f32),
    pub margin: [f32; 4],
    pub padding: [f32; 4],
    /// Used `top`, `right`, `bottom`, `left` of a positioned box; `None` for `position: static`
    /// (the computed values are shown then).
    pub inset: Option<[f32; 4]>,
}

type Serialize = fn(&ComputedStyle, Option<&UsedValues>) -> String;

/// `1.5` and `16` and `-0.333333`: at most six decimals, no trailing zeros, no `-0`.
pub fn number(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let mut s = format!("{v:.6}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_string() } else { s }
}

fn px(v: f32) -> String {
    format!("{}px", number(f64::from(v)))
}

fn percent(v: f32) -> String {
    format!("{}%", number(f64::from(v)))
}

/// `rgb(r, g, b)` or `rgba(r, g, b, a)`.
pub fn color(c: Color) -> String {
    if c.a == 255 {
        return format!("rgb({}, {}, {})", c.r, c.g, c.b);
    }
    // The shortest of two or three decimals that gives the stored byte back.
    let a = f64::from(c.a) / 255.0;
    let alpha = [100.0, 1000.0]
        .iter()
        .map(|k| (a * k).round() / k)
        .find(|v| (v * 255.0).round() as i64 == i64::from(c.a))
        .unwrap_or(a);
    format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, number(alpha))
}

fn calc_text(c: &crate::Calc) -> String {
    let v = c.value;
    let mut s = String::from("calc(");
    match (v.px != 0.0, v.percent != 0.0) {
        (true, true) => {
            let _ = write!(
                s,
                "{} {} {}",
                px(v.px),
                if v.percent < 0.0 { '-' } else { '+' },
                percent(v.percent.abs())
            );
        }
        (_, true) => s.push_str(&percent(v.percent)),
        _ => s.push_str(&px(v.px)),
    }
    s.push(')');
    s
}

fn lp(v: LengthPercentage) -> String {
    match v {
        LengthPercentage::Px(p) => px(p),
        LengthPercentage::Percent(p) => percent(p),
        LengthPercentage::Calc(c) => calc_text(&c),
    }
}

fn lpa(v: LengthPercentageAuto) -> String {
    match v {
        LengthPercentageAuto::Px(p) => px(p),
        LengthPercentageAuto::Percent(p) => percent(p),
        LengthPercentageAuto::Calc(c) => calc_text(&c),
        LengthPercentageAuto::Auto => "auto".into(),
    }
}

fn display(d: Display) -> &'static str {
    match d {
        Display::Block => "block",
        Display::FlowRoot => "flow-root",
        Display::Inline => "inline",
        Display::InlineBlock => "inline-block",
        Display::Table => "table",
        Display::InlineTable => "inline-table",
        Display::TableRowGroup => "table-row-group",
        Display::TableHeaderGroup => "table-header-group",
        Display::TableFooterGroup => "table-footer-group",
        Display::TableRow => "table-row",
        Display::TableColumnGroup => "table-column-group",
        Display::TableColumn => "table-column",
        Display::TableCell => "table-cell",
        Display::TableCaption => "table-caption",
        Display::Flex => "flex",
        Display::InlineFlex => "inline-flex",
        Display::Grid => "grid",
        Display::InlineGrid => "inline-grid",
        Display::GridLanes => "grid-lanes",
        Display::InlineGridLanes => "inline-grid-lanes",
        Display::ListItem => "list-item",
        Display::FlowRootListItem => "flow-root list-item",
        Display::Contents => "contents",
        Display::RunIn => "run-in",
        Display::None => "none",
    }
}

fn border_style(b: BorderStyle) -> &'static str {
    match b {
        BorderStyle::None => "none",
        BorderStyle::Hidden => "hidden",
        BorderStyle::Solid => "solid",
        BorderStyle::Dashed => "dashed",
        BorderStyle::Dotted => "dotted",
        BorderStyle::Double => "double",
        BorderStyle::Groove => "groove",
        BorderStyle::Ridge => "ridge",
        BorderStyle::Inset => "inset",
        BorderStyle::Outset => "outset",
    }
}

fn overflow(o: Overflow) -> &'static str {
    match o {
        Overflow::Visible => "visible",
        Overflow::Hidden => "hidden",
        Overflow::Clip => "clip",
        Overflow::Scroll => "scroll",
        Overflow::Auto => "auto",
    }
}

fn align_items(a: AlignItems) -> &'static str {
    match a {
        AlignItems::Stretch => "stretch",
        AlignItems::FlexStart => "flex-start",
        AlignItems::FlexEnd => "flex-end",
        AlignItems::Center => "center",
        AlignItems::Baseline => "baseline",
        AlignItems::Start => "start",
        AlignItems::End => "end",
        AlignItems::FlowStart => "flow-start",
        AlignItems::FlowEnd => "flow-end",
    }
}

fn cursor(c: Cursor) -> &'static str {
    match c {
        Cursor::Auto => "auto",
        Cursor::Default => "default",
        Cursor::None => "none",
        Cursor::ContextMenu => "context-menu",
        Cursor::Help => "help",
        Cursor::Pointer => "pointer",
        Cursor::Progress => "progress",
        Cursor::Wait => "wait",
        Cursor::Cell => "cell",
        Cursor::Crosshair => "crosshair",
        Cursor::Text => "text",
        Cursor::VerticalText => "vertical-text",
        Cursor::Alias => "alias",
        Cursor::Copy => "copy",
        Cursor::Move => "move",
        Cursor::NoDrop => "no-drop",
        Cursor::NotAllowed => "not-allowed",
        Cursor::Grab => "grab",
        Cursor::Grabbing => "grabbing",
        Cursor::AllScroll => "all-scroll",
        Cursor::ColResize => "col-resize",
        Cursor::RowResize => "row-resize",
        Cursor::EwResize => "ew-resize",
        Cursor::NsResize => "ns-resize",
        Cursor::ZoomIn => "zoom-in",
        Cursor::ZoomOut => "zoom-out",
    }
}

fn blend(b: BlendMode) -> &'static str {
    match b {
        BlendMode::Normal => "normal",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    }
}

/// A CSS string or identifier list item: a name with anything but letters, digits, `-` and `_`
/// is quoted.
fn family_name(n: &str) -> String {
    if !n.is_empty()
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !n.starts_with(|c: char| c.is_ascii_digit())
    {
        n.to_string()
    } else {
        format!("\"{}\"", n.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

fn font_family(s: &ComputedStyle) -> String {
    let mut out: Vec<String> = s.font_family_names.iter().map(|n| family_name(n)).collect();
    out.push(
        match s.font_family {
            GenericFamily::SansSerif => "sans-serif",
            GenericFamily::Serif => "serif",
            GenericFamily::Monospace => "monospace",
        }
        .into(),
    );
    out.join(", ")
}

/// The matrix of the transform list for a border box of `w` x `h` px, as `matrix(a, b, c, d, e, f)`
/// (CSS Transforms 1 §7.1 resolved value); `none` for an empty list.
fn transform(s: &ComputedStyle, used: Option<&UsedValues>) -> String {
    if s.transform.is_empty() {
        return "none".into();
    }
    let (w, h) = used.map_or((0.0, 0.0), |u| u.border_box);
    let resolve = |v: &LengthPercentage, base: f32| -> f64 {
        f64::from(match *v {
            LengthPercentage::Px(p) => p,
            LengthPercentage::Percent(p) => p / 100.0 * base,
            LengthPercentage::Calc(ref c) => c.resolve(base),
        })
    };
    // [a, b, c, d, e, f]: x' = a x + c y + e, y' = b x + d y + f.
    let mul = |m: [f64; 6], o: [f64; 6]| -> [f64; 6] {
        [
            m[0] * o[0] + m[2] * o[1],
            m[1] * o[0] + m[3] * o[1],
            m[0] * o[2] + m[2] * o[3],
            m[1] * o[2] + m[3] * o[3],
            m[0] * o[4] + m[2] * o[5] + m[4],
            m[1] * o[4] + m[3] * o[5] + m[5],
        ]
    };
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for f in &s.transform {
        let g = match *f {
            TransformFunction::Matrix(v) => v.map(f64::from),
            TransformFunction::Translate(ref x, ref y) => {
                [1.0, 0.0, 0.0, 1.0, resolve(x, w), resolve(y, h)]
            }
            TransformFunction::Scale(x, y) => [f64::from(x), 0.0, 0.0, f64::from(y), 0.0, 0.0],
            TransformFunction::Rotate(deg) => {
                let (sin, cos) = f64::from(deg).rem_euclid(360.0).to_radians().sin_cos();
                [cos, sin, -sin, cos, 0.0, 0.0]
            }
            TransformFunction::Skew(x, y) => [
                1.0,
                f64::from(y).rem_euclid(360.0).to_radians().tan(),
                f64::from(x).rem_euclid(360.0).to_radians().tan(),
                1.0,
                0.0,
                0.0,
            ],
        };
        m = mul(m, g);
    }
    let parts: Vec<String> = m.iter().map(|v| number(*v)).collect();
    format!("matrix({})", parts.join(", "))
}

fn transform_origin(s: &ComputedStyle, used: Option<&UsedValues>) -> String {
    let (w, h) = used.map_or((0.0, 0.0), |u| u.border_box);
    let one = |v: LengthPercentage, base: f32| match (used, v) {
        (Some(_), LengthPercentage::Percent(p)) => px(p / 100.0 * base),
        (Some(_), LengthPercentage::Calc(c)) => px(c.resolve(base)),
        (_, v) => lp(v),
    };
    format!(
        "{} {}",
        one(s.transform_origin.x.clone(), w),
        one(s.transform_origin.y.clone(), h)
    )
}

fn list_style_type(t: &ListStyleType) -> String {
    match t {
        ListStyleType::None => "none".into(),
        ListStyleType::Disc => "disc".into(),
        ListStyleType::Circle => "circle".into(),
        ListStyleType::Square => "square".into(),
        ListStyleType::Decimal => "decimal".into(),
        ListStyleType::DecimalLeadingZero => "decimal-leading-zero".into(),
        ListStyleType::LowerAlpha => "lower-alpha".into(),
        ListStyleType::UpperAlpha => "upper-alpha".into(),
        ListStyleType::LowerRoman => "lower-roman".into(),
        ListStyleType::UpperRoman => "upper-roman".into(),
        ListStyleType::Named(n) => family_name(n),
        ListStyleType::Str(s) => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")),
    }
}

fn gap(g: Gap) -> String {
    match g {
        Gap::Normal => "normal".into(),
        Gap::Size(v) => lp(v),
    }
}

fn contain_intrinsic(ci: crate::ContainIntrinsicSize) -> String {
    let mut parts = Vec::new();
    if ci.auto {
        parts.push("auto".to_string());
    }
    match ci.length {
        Some(l) => parts.push(px(l)),
        None => parts.push("none".to_string()),
    }
    parts.join(" ")
}

fn spacing(v: f32) -> String {
    if v == 0.0 { "normal".into() } else { px(v) }
}

/// `width` / `min-width` / `max-width`: the keyword, or the length-percentage.
fn size_keyword(k: SizeKeyword) -> Option<String> {
    match k {
        SizeKeyword::None => None,
        SizeKeyword::MinContent => Some("min-content".into()),
        SizeKeyword::MaxContent => Some("max-content".into()),
        SizeKeyword::FitContent => Some("fit-content".into()),
        SizeKeyword::FitContentLp(v) => Some(format!("fit-content({})", lp(v))),
        SizeKeyword::Stretch => Some("stretch".into()),
        SizeKeyword::StretchLp(v) => Some(format!("stretch({})", lp(v))),
    }
}

fn side_index(side: usize) -> usize {
    side.min(3)
}

fn margin(s: &ComputedStyle, u: Option<&UsedValues>, side: usize) -> String {
    let side = side_index(side);
    match u {
        Some(u) => px(u.margin[side]),
        None => lpa(match side {
            0 => s.margin.top.clone(),
            1 => s.margin.right.clone(),
            2 => s.margin.bottom.clone(),
            _ => s.margin.left.clone(),
        }),
    }
}

fn padding(s: &ComputedStyle, u: Option<&UsedValues>, side: usize) -> String {
    let side = side_index(side);
    match u {
        Some(u) => px(u.padding[side]),
        None => lp(match side {
            0 => s.padding.top.clone(),
            1 => s.padding.right.clone(),
            2 => s.padding.bottom.clone(),
            _ => s.padding.left.clone(),
        }),
    }
}

fn inset(s: &ComputedStyle, u: Option<&UsedValues>, side: usize) -> String {
    let side = side_index(side);
    if let Some([t, r, b, l]) = u.and_then(|u| u.inset) {
        return px([t, r, b, l][side]);
    }
    lpa(match side {
        0 => s.inset.top.clone(),
        1 => s.inset.right.clone(),
        2 => s.inset.bottom.clone(),
        _ => s.inset.left.clone(),
    })
}

fn radius(c: crate::CornerRadius, u: Option<&UsedValues>) -> String {
    let (w, h) = u.map_or((0.0, 0.0), |u| u.border_box);
    let one = |v: LengthPercentage, base: f32| match (u, v) {
        (Some(_), LengthPercentage::Percent(p)) => px(p / 100.0 * base),
        (Some(_), LengthPercentage::Calc(c)) => px(c.resolve(base)),
        (_, v) => lp(v),
    };
    let (a, b) = (one(c.horizontal, w), one(c.vertical, h));
    if a == b { a } else { format!("{a} {b}") }
}

fn flex_basis(b: FlexBasis) -> String {
    match b {
        FlexBasis::Auto => "auto".into(),
        FlexBasis::Content => "content".into(),
        FlexBasis::Size(v) => lp(v),
    }
}

fn vertical_align(v: VerticalAlign) -> String {
    match v {
        VerticalAlign::Baseline => "baseline".into(),
        VerticalAlign::Sub => "sub".into(),
        VerticalAlign::Super => "super".into(),
        VerticalAlign::TextTop => "text-top".into(),
        VerticalAlign::TextBottom => "text-bottom".into(),
        VerticalAlign::Middle => "middle".into(),
        VerticalAlign::Top => "top".into(),
        VerticalAlign::Bottom => "bottom".into(),
        VerticalAlign::Length(l) => lp(l),
    }
}

/// The serialized properties. One row per property: the name (a longhand, lower case) and the
/// function that writes its resolved value. [`UsedValues`] is `Some` only for an element with a
/// box of its own.
pub static PROPERTIES: &[(&str, Serialize)] = &[
    ("align-content", |s, _| {
        match s.align_content {
            AlignContent::Stretch => "normal",
            AlignContent::FlexStart => "flex-start",
            AlignContent::FlexEnd => "flex-end",
            AlignContent::Center => "center",
            AlignContent::SpaceBetween => "space-between",
            AlignContent::SpaceAround => "space-around",
            AlignContent::SpaceEvenly => "space-evenly",
            AlignContent::Start => "start",
            AlignContent::End => "end",
        }
        .into()
    }),
    ("align-items", |s, _| match s.align_items {
        AlignItems::Stretch => "normal".into(),
        a => align_items(a).into(),
    }),
    ("align-self", |s, _| {
        s.align_self.map_or("auto", align_items).into()
    }),
    ("background-color", |s, _| color(s.background_color)),
    ("border-bottom-color", |s, _| color(s.border_color.bottom)),
    ("border-bottom-left-radius", |s, u| {
        radius(s.border_radius.bottom_left.clone(), u)
    }),
    ("border-bottom-right-radius", |s, u| {
        radius(s.border_radius.bottom_right.clone(), u)
    }),
    ("border-bottom-style", |s, _| {
        border_style(s.border_style.bottom).into()
    }),
    ("border-bottom-width", |s, _| px(s.border_width.bottom)),
    ("border-collapse", |s, _| {
        match s.border_collapse {
            crate::BorderCollapse::Separate => "separate",
            crate::BorderCollapse::Collapse => "collapse",
        }
        .into()
    }),
    ("border-left-color", |s, _| color(s.border_color.left)),
    ("border-left-style", |s, _| {
        border_style(s.border_style.left).into()
    }),
    ("border-left-width", |s, _| px(s.border_width.left)),
    ("border-right-color", |s, _| color(s.border_color.right)),
    ("border-right-style", |s, _| {
        border_style(s.border_style.right).into()
    }),
    ("border-right-width", |s, _| px(s.border_width.right)),
    ("border-spacing", |s, _| {
        format!("{} {}", px(s.border_spacing.0), px(s.border_spacing.1))
    }),
    ("border-top-color", |s, _| color(s.border_color.top)),
    ("border-top-left-radius", |s, u| {
        radius(s.border_radius.top_left.clone(), u)
    }),
    ("border-top-right-radius", |s, u| {
        radius(s.border_radius.top_right.clone(), u)
    }),
    ("border-top-style", |s, _| {
        border_style(s.border_style.top).into()
    }),
    ("border-top-width", |s, _| px(s.border_width.top)),
    ("bottom", |s, u| inset(s, u, 2)),
    ("box-sizing", |s, _| {
        match s.box_sizing {
            crate::BoxSizing::ContentBox => "content-box",
            crate::BoxSizing::BorderBox => "border-box",
        }
        .into()
    }),
    ("caption-side", |s, _| {
        match s.caption_side {
            crate::CaptionSide::Top => "top",
            crate::CaptionSide::Bottom => "bottom",
        }
        .into()
    }),
    ("clear", |s, _| {
        match s.clear {
            Clear::None => "none",
            Clear::Left => "left",
            Clear::Right => "right",
            Clear::Both => "both",
        }
        .into()
    }),
    ("color", |s, _| color(s.color)),
    ("column-gap", |s, _| gap(s.column_gap.clone())),
    ("contain-intrinsic-height", |s, _| {
        contain_intrinsic(s.contain_intrinsic_height)
    }),
    ("contain-intrinsic-width", |s, _| {
        contain_intrinsic(s.contain_intrinsic_width)
    }),
    ("content-visibility", |s, _| {
        match s.content_visibility {
            crate::ContentVisibility::Visible => "visible",
            crate::ContentVisibility::Auto => "auto",
            crate::ContentVisibility::Hidden => "hidden",
        }
        .into()
    }),
    ("cursor", |s, _| cursor(s.cursor).into()),
    ("direction", |s, _| {
        match s.direction {
            Direction::Ltr => "ltr",
            Direction::Rtl => "rtl",
        }
        .into()
    }),
    ("display", |s, _| display(s.display).into()),
    ("empty-cells", |s, _| {
        match s.empty_cells {
            crate::EmptyCells::Show => "show",
            crate::EmptyCells::Hide => "hide",
        }
        .into()
    }),
    ("flex-basis", |s, _| flex_basis(s.flex_basis.clone())),
    ("flex-direction", |s, _| {
        match s.flex_direction {
            FlexDirection::Row => "row",
            FlexDirection::RowReverse => "row-reverse",
            FlexDirection::Column => "column",
            FlexDirection::ColumnReverse => "column-reverse",
        }
        .into()
    }),
    ("flex-grow", |s, _| number(f64::from(s.flex_grow))),
    ("flex-shrink", |s, _| number(f64::from(s.flex_shrink))),
    ("flex-wrap", |s, _| {
        match s.flex_wrap {
            FlexWrap::NoWrap => "nowrap",
            FlexWrap::Wrap => "wrap",
            FlexWrap::WrapReverse => "wrap-reverse",
        }
        .into()
    }),
    ("float", |s, _| {
        match s.float {
            Float::None => "none",
            Float::Left => "left",
            Float::Right => "right",
        }
        .into()
    }),
    ("font-family", |s, _| font_family(s)),
    ("font-palette", |s, _| s.font_palette.as_str().to_owned()),
    ("font-size", |s, _| px(s.font_size)),
    ("font-style", |s, _| match s.font_style {
        FontStyle::Normal => "normal".into(),
        FontStyle::Italic => "italic".into(),
        FontStyle::Oblique(d) if (d - FontStyle::DEFAULT_OBLIQUE_DEG).abs() < f32::EPSILON => {
            "oblique".into()
        }
        FontStyle::Oblique(d) => format!("oblique {}deg", number(f64::from(d))),
    }),
    ("font-weight", |s, _| s.font_weight.to_string()),
    ("height", |s, u| match u {
        Some(u) => px(u.height),
        None => {
            size_keyword(s.size_keywords.height.clone()).unwrap_or_else(|| lpa(s.height.clone()))
        }
    }),
    ("hyphens", |s, _| {
        match s.hyphens {
            Hyphens::Manual => "manual",
            Hyphens::None => "none",
        }
        .into()
    }),
    ("isolation", |s, _| {
        if s.isolate { "isolate" } else { "auto" }.into()
    }),
    ("justify-content", |s, _| {
        match s.justify_content {
            JustifyContent::Normal => "normal",
            JustifyContent::Stretch => "stretch",
            JustifyContent::FlexStart => "flex-start",
            JustifyContent::FlexEnd => "flex-end",
            JustifyContent::Center => "center",
            JustifyContent::SpaceBetween => "space-between",
            JustifyContent::SpaceAround => "space-around",
            JustifyContent::SpaceEvenly => "space-evenly",
            JustifyContent::Start => "start",
            JustifyContent::End => "end",
        }
        .into()
    }),
    ("left", |s, u| inset(s, u, 3)),
    ("letter-spacing", |s, _| spacing(s.letter_spacing)),
    ("line-height", |s, _| match s.line_height {
        LineHeight::Normal => "normal".into(),
        LineHeight::Px(v) => px(v),
    }),
    ("list-style-position", |s, _| {
        match s.list_style_position {
            ListStylePosition::Outside => "outside",
            ListStylePosition::Inside => "inside",
        }
        .into()
    }),
    ("list-style-image", |s, _| {
        s.list_style_image
            .as_ref()
            .map_or_else(|| "none".into(), |u| format!("url({u:?})"))
    }),
    ("list-style-type", |s, _| {
        list_style_type(&s.list_style_type)
    }),
    ("margin-bottom", |s, u| margin(s, u, 2)),
    ("margin-left", |s, u| margin(s, u, 3)),
    ("margin-right", |s, u| margin(s, u, 1)),
    ("margin-top", |s, u| margin(s, u, 0)),
    ("max-height", |s, _| {
        size_keyword(s.size_keywords.max_height.clone()).unwrap_or_else(|| {
            match s.max_height.clone() {
                LengthPercentageAuto::Auto => "none".into(),
                v => lpa(v),
            }
        })
    }),
    ("max-width", |s, _| {
        size_keyword(s.size_keywords.max_width.clone()).unwrap_or_else(|| {
            match s.max_width.clone() {
                LengthPercentageAuto::Auto => "none".into(),
                v => lpa(v),
            }
        })
    }),
    ("min-height", |s, _| {
        size_keyword(s.size_keywords.min_height.clone())
            .unwrap_or_else(|| lpa(s.min_height.clone()))
    }),
    ("min-width", |s, _| {
        size_keyword(s.size_keywords.min_width.clone()).unwrap_or_else(|| lpa(s.min_width.clone()))
    }),
    ("mix-blend-mode", |s, _| blend(s.mix_blend_mode).into()),
    ("object-fit", |s, _| {
        match s.object_fit {
            ObjectFit::Fill => "fill",
            ObjectFit::Contain => "contain",
            ObjectFit::Cover => "cover",
            ObjectFit::None => "none",
            ObjectFit::ScaleDown => "scale-down",
        }
        .into()
    }),
    ("opacity", |s, _| number(f64::from(s.opacity))),
    ("order", |s, _| s.order.to_string()),
    ("outline-color", |s, _| color(s.outline_color)),
    ("outline-offset", |s, _| px(s.outline_offset)),
    ("outline-style", |s, _| border_style(s.outline_style).into()),
    ("outline-width", |s, _| px(s.outline_width)),
    ("overflow-wrap", |s, _| {
        match s.overflow_wrap {
            OverflowWrap::Normal => "normal",
            OverflowWrap::BreakWord => "break-word",
            OverflowWrap::Anywhere => "anywhere",
        }
        .into()
    }),
    ("overflow-x", |s, _| overflow(s.overflow_x).into()),
    ("overflow-y", |s, _| overflow(s.overflow_y).into()),
    ("padding-bottom", |s, u| padding(s, u, 2)),
    ("padding-left", |s, u| padding(s, u, 3)),
    ("padding-right", |s, u| padding(s, u, 1)),
    ("padding-top", |s, u| padding(s, u, 0)),
    ("touch-action", |s, _| {
        if s.touch_none { "none" } else { "auto" }.into()
    }),
    ("scroll-behavior", |s, _| {
        if s.smooth_scroll { "smooth" } else { "auto" }.into()
    }),
    ("pointer-events", |s, _| {
        match s.pointer_events {
            PointerEvents::Auto => "auto",
            PointerEvents::None => "none",
        }
        .into()
    }),
    ("position", |s, _| {
        match s.position {
            Position::Static => "static",
            Position::Relative => "relative",
            Position::Sticky => "sticky",
            Position::Absolute => "absolute",
            Position::Fixed => "fixed",
        }
        .into()
    }),
    ("right", |s, u| inset(s, u, 1)),
    ("row-gap", |s, _| gap(s.row_gap.clone())),
    ("table-layout", |s, _| {
        match s.table_layout {
            crate::TableLayout::Auto => "auto",
            crate::TableLayout::Fixed => "fixed",
        }
        .into()
    }),
    ("tab-size", |s, _| match s.tab_size {
        TabSize::Count(n) => number(f64::from(n)),
        TabSize::Length(l) => px(l),
    }),
    ("text-align", |s, _| {
        match s.text_align {
            TextAlign::Left => "left",
            TextAlign::Right => "right",
            TextAlign::Start => "start",
            TextAlign::End => "end",
            TextAlign::Center => "center",
            TextAlign::Justify => "justify",
        }
        .into()
    }),
    ("text-decoration-color", |s, _| {
        color(s.text_decoration_color)
    }),
    ("text-decoration-line", |s, _| {
        let l = s.text_decoration_line;
        let mut v = Vec::new();
        if l.underline {
            v.push("underline");
        }
        if l.overline {
            v.push("overline");
        }
        if l.line_through {
            v.push("line-through");
        }
        if v.is_empty() {
            "none".into()
        } else {
            v.join(" ")
        }
    }),
    ("text-decoration-style", |s, _| {
        match s.text_decoration_style {
            TextDecorationStyle::Solid => "solid",
            TextDecorationStyle::Double => "double",
            TextDecorationStyle::Dotted => "dotted",
            TextDecorationStyle::Dashed => "dashed",
            TextDecorationStyle::Wavy => "wavy",
        }
        .into()
    }),
    ("text-decoration-skip-ink", |s, _| {
        match s.text_decoration_skip_ink {
            TextDecorationSkipInk::Auto => "auto",
            TextDecorationSkipInk::None => "none",
            TextDecorationSkipInk::All => "all",
        }
        .into()
    }),
    ("hanging-punctuation", |s, _| {
        let h = s.hanging_punctuation;
        let mut parts: Vec<&str> = Vec::new();
        if h.first {
            parts.push("first");
        }
        match h.end {
            crate::HangingEnd::Force => parts.push("force-end"),
            crate::HangingEnd::Allow => parts.push("allow-end"),
            crate::HangingEnd::None => {}
        }
        if h.last {
            parts.push("last");
        }
        if parts.is_empty() {
            "none".into()
        } else {
            parts.join(" ")
        }
    }),
    ("text-indent", |s, _| lp(s.text_indent.clone())),
    ("text-overflow", |s, _| {
        match s.text_overflow {
            TextOverflow::Clip => "clip",
            TextOverflow::Ellipsis => "ellipsis",
        }
        .into()
    }),
    ("text-transform", |s, _| {
        match s.text_transform {
            TextTransform::None => "none",
            TextTransform::Uppercase => "uppercase",
            TextTransform::Lowercase => "lowercase",
            TextTransform::Capitalize => "capitalize",
        }
        .into()
    }),
    ("text-wrap-mode", |s, _| {
        if s.wraps() { "wrap" } else { "nowrap" }.into()
    }),
    ("top", |s, u| inset(s, u, 0)),
    ("transform", |s, u| transform(s, u)),
    ("transform-origin", |s, u| transform_origin(s, u)),
    ("transition-behavior", |s, _| {
        crate::transition::serialize(s, 4)
    }),
    ("transition-delay", |s, _| {
        crate::transition::serialize(s, 3)
    }),
    ("transition-duration", |s, _| {
        crate::transition::serialize(s, 1)
    }),
    ("transition-property", |s, _| {
        crate::transition::serialize(s, 0)
    }),
    ("transition-timing-function", |s, _| {
        crate::transition::serialize(s, 2)
    }),
    ("unicode-bidi", |s, _| {
        match s.unicode_bidi {
            UnicodeBidi::Normal => "normal",
            UnicodeBidi::Embed => "embed",
            UnicodeBidi::Isolate => "isolate",
            UnicodeBidi::BidiOverride => "bidi-override",
            UnicodeBidi::IsolateOverride => "isolate-override",
            UnicodeBidi::Plaintext => "plaintext",
        }
        .into()
    }),
    ("user-select", |s, _| {
        match s.user_select {
            UserSelect::Auto => "auto",
            UserSelect::None => "none",
            UserSelect::Text => "text",
        }
        .into()
    }),
    ("vertical-align", |s, _| {
        vertical_align(s.vertical_align.clone())
    }),
    ("visibility", |s, _| {
        match s.visibility {
            Visibility::Visible => "visible",
            Visibility::Hidden => "hidden",
            Visibility::Collapse => "collapse",
        }
        .into()
    }),
    ("white-space-collapse", |s, _| {
        match s.white_space_collapse {
            WhiteSpaceCollapse::Collapse => "collapse",
            WhiteSpaceCollapse::Preserve => "preserve",
            WhiteSpaceCollapse::PreserveBreaks => "preserve-breaks",
            WhiteSpaceCollapse::PreserveSpaces => "preserve-spaces",
            WhiteSpaceCollapse::BreakSpaces => "break-spaces",
        }
        .into()
    }),
    ("width", |s, u| match u {
        Some(u) => px(u.width),
        None => size_keyword(s.size_keywords.width.clone()).unwrap_or_else(|| lpa(s.width.clone())),
    }),
    ("word-break", |s, _| {
        match s.word_break {
            WordBreak::Normal => "normal",
            WordBreak::BreakAll => "break-all",
            WordBreak::KeepAll => "keep-all",
            WordBreak::BreakWord => "break-word",
        }
        .into()
    }),
    ("word-spacing", |s, _| spacing(s.word_spacing)),
    ("z-index", |s, _| {
        s.z_index.map_or("auto".into(), |z| z.to_string())
    }),
];

/// The names [`computed_property_value`] serializes (longhands; custom properties are looked up
/// by name and not listed), in table order.
pub fn computed_property_names() -> impl Iterator<Item = &'static str> {
    PROPERTIES.iter().map(|(n, _)| *n)
}

/// The resolved value of the longhand `name` (lower case) of `style`, or `None` when `name` is
/// not a property this module serializes (see the module documentation for the gaps).
pub fn computed_property_value(
    style: &ComputedStyle,
    name: &str,
    used: Option<&UsedValues>,
) -> Option<String> {
    PROPERTIES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, f)| f(style, used))
}

/// Whether the display of `style` generates no box (`none` or `contents`): its values are the
/// computed ones.
pub fn has_no_box(style: &ComputedStyle) -> bool {
    matches!(style.display, Display::None | Display::Contents)
}

/// `margin-top` to `marginTop`, `float` to `cssFloat`: how script spells `name`.
pub fn camel_case(name: &str) -> String {
    if name == "float" {
        return "cssFloat".into();
    }
    let mut out = String::with_capacity(name.len());
    let mut up = false;
    for c in name.chars() {
        if c == '-' {
            up = true;
        } else if up {
            out.push(c.to_ascii_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// A custom property's token sequence as CSS text (CSSOM: `getPropertyValue("--x")`): tokens
/// joined as written, whitespace runs one space, trimmed.
pub(crate) fn tokens_text(tokens: &[crate::tokenizer::Token]) -> String {
    use crate::tokenizer::Token;
    let mut s = String::new();
    for t in tokens {
        match t {
            Token::Ident(v) => s.push_str(v),
            Token::Function(v) => {
                s.push_str(v);
                s.push('(');
            }
            Token::AtKeyword(v) => {
                s.push('@');
                s.push_str(v);
            }
            Token::Hash { value, .. } => {
                s.push('#');
                s.push_str(value);
            }
            Token::String(v) => {
                s.push('"');
                s.push_str(&v.replace('\\', "\\\\").replace('"', "\\\""));
                s.push('"');
            }
            Token::Url(v) => {
                s.push_str("url(");
                s.push_str(v);
                s.push(')');
            }
            Token::BadString | Token::BadUrl => {}
            Token::Delim(c) => s.push(*c),
            Token::Number { value, .. } => s.push_str(&number(*value)),
            Token::Percentage(v) => {
                s.push_str(&number(*v));
                s.push('%');
            }
            Token::Dimension { value, unit, .. } => {
                s.push_str(&number(*value));
                s.push_str(unit);
            }
            Token::Whitespace => {
                if !s.ends_with(' ') {
                    s.push(' ');
                }
            }
            Token::Cdo => s.push_str("<!--"),
            Token::Cdc => s.push_str("-->"),
            Token::Colon => s.push(':'),
            Token::Semicolon => s.push(';'),
            Token::Comma => s.push(','),
            Token::LBracket => s.push('['),
            Token::RBracket => s.push(']'),
            Token::LParen => s.push('('),
            Token::RParen => s.push(')'),
            Token::LBrace => s.push('{'),
            Token::RBrace => s.push('}'),
        }
    }
    s.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Edges;

    fn get(s: &ComputedStyle, name: &str) -> String {
        computed_property_value(s, name, None).unwrap_or_else(|| panic!("{name} is not serialized"))
    }

    #[test]
    fn numbers_and_colours() {
        assert_eq!(number(16.0), "16");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(1.0 / 3.0), "0.333333");
        assert_eq!(number(f64::NAN), "0");
        assert_eq!(number(1e12), "1000000000000");
        assert_eq!(color(Color::rgb(1, 2, 3)), "rgb(1, 2, 3)");
        assert_eq!(color(Color::TRANSPARENT), "rgba(0, 0, 0, 0)");
        let half = Color {
            r: 10,
            g: 20,
            b: 30,
            a: 128,
        };
        assert_eq!(color(half), "rgba(10, 20, 30, 0.5)");
        let third = Color {
            r: 0,
            g: 0,
            b: 0,
            a: 85,
        };
        assert_eq!(color(third), "rgba(0, 0, 0, 0.333)");
        let odd = Color {
            r: 0,
            g: 0,
            b: 0,
            a: 1,
        };
        assert_eq!(color(odd), "rgba(0, 0, 0, 0.004)");
    }

    #[test]
    fn every_listed_property_serializes_and_names_are_unique_and_lower_case() {
        let s = ComputedStyle::default();
        let mut seen = std::collections::HashSet::new();
        for name in computed_property_names() {
            assert!(seen.insert(name), "{name} is listed twice");
            assert_eq!(name, name.to_ascii_lowercase());
            assert!(computed_property_value(&s, name, None).is_some(), "{name}");
        }
        assert!(computed_property_names().count() > 90);
        assert!(computed_property_value(&s, "box-shadow", None).is_none());
        assert!(computed_property_value(&s, "margin", None).is_none());
        assert!(computed_property_value(&s, "nonsense", None).is_none());
    }

    #[test]
    fn defaults() {
        let s = ComputedStyle::default();
        for (name, want) in [
            ("display", "inline"),
            ("position", "static"),
            ("visibility", "visible"),
            ("color", "rgb(0, 0, 0)"),
            ("background-color", "rgba(0, 0, 0, 0)"),
            ("opacity", "1"),
            ("width", "auto"),
            ("height", "auto"),
            ("min-width", "auto"),
            ("max-width", "none"),
            ("margin-top", "0px"),
            ("padding-left", "0px"),
            ("border-top-width", "0px"),
            ("border-top-style", "none"),
            ("border-top-color", "rgb(0, 0, 0)"),
            ("box-sizing", "content-box"),
            ("top", "auto"),
            ("z-index", "auto"),
            ("overflow-x", "visible"),
            ("overflow-y", "visible"),
            ("font-size", "16px"),
            ("font-weight", "400"),
            ("font-style", "normal"),
            ("line-height", "normal"),
            ("text-align", "start"),
            ("transform", "none"),
            ("transition-property", "all"),
            ("transition-duration", "0s"),
            ("transition-timing-function", "ease"),
            ("transition-delay", "0s"),
            ("transition-behavior", "normal"),
            ("flex-direction", "row"),
            ("flex-grow", "0"),
            ("flex-shrink", "1"),
            ("justify-content", "normal"),
            ("align-items", "normal"),
            ("pointer-events", "auto"),
            ("cursor", "auto"),
            ("letter-spacing", "normal"),
            ("text-decoration-line", "none"),
            ("float", "none"),
            ("row-gap", "normal"),
        ] {
            assert_eq!(get(&s, name), want, "{name}");
        }
    }

    #[test]
    fn values_of_each_kind() {
        let s = ComputedStyle {
            display: Display::Flex,
            position: Position::Absolute,
            visibility: Visibility::Hidden,
            color: Color::rgb(255, 0, 0),
            opacity: 0.25,
            width: LengthPercentageAuto::Percent(50.0),
            height: LengthPercentageAuto::Px(10.5),
            margin: Edges {
                top: LengthPercentageAuto::Px(1.0),
                right: LengthPercentageAuto::Auto,
                bottom: LengthPercentageAuto::Percent(10.0),
                left: LengthPercentageAuto::Px(-4.0),
            },
            inset: Edges::all(LengthPercentageAuto::Px(2.0)),
            z_index: Some(-3),
            overflow_x: Overflow::Hidden,
            font_size: 24.0,
            font_weight: 700,
            font_style: FontStyle::Italic,
            line_height: LineHeight::Px(30.0),
            text_align: TextAlign::Center,
            flex_direction: FlexDirection::ColumnReverse,
            flex_grow: 1.5,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            pointer_events: PointerEvents::None,
            cursor: Cursor::NotAllowed,
            box_sizing: crate::BoxSizing::BorderBox,
            ..ComputedStyle::default()
        };
        for (name, want) in [
            ("display", "flex"),
            ("position", "absolute"),
            ("visibility", "hidden"),
            ("color", "rgb(255, 0, 0)"),
            ("opacity", "0.25"),
            ("width", "50%"),
            ("height", "10.5px"),
            ("margin-top", "1px"),
            ("margin-right", "auto"),
            ("margin-bottom", "10%"),
            ("margin-left", "-4px"),
            ("top", "2px"),
            ("left", "2px"),
            ("z-index", "-3"),
            ("overflow-x", "hidden"),
            ("font-size", "24px"),
            ("font-weight", "700"),
            ("font-style", "italic"),
            ("line-height", "30px"),
            ("text-align", "center"),
            ("flex-direction", "column-reverse"),
            ("flex-grow", "1.5"),
            ("justify-content", "space-between"),
            ("align-items", "center"),
            ("pointer-events", "none"),
            ("cursor", "not-allowed"),
            ("box-sizing", "border-box"),
        ] {
            assert_eq!(get(&s, name), want, "{name}");
        }
    }

    #[test]
    fn used_values_win_when_given() {
        let s = ComputedStyle {
            width: LengthPercentageAuto::Percent(50.0),
            margin: Edges::all(LengthPercentageAuto::Auto),
            position: Position::Absolute,
            ..ComputedStyle::default()
        };
        let u = UsedValues {
            width: 400.0,
            height: 20.0,
            border_box: (400.0, 20.0),
            margin: [1.0, 2.0, 3.0, 4.0],
            padding: [5.0, 6.0, 7.0, 8.0],
            inset: Some([10.0, 20.0, 30.0, 40.0]),
        };
        let g = |n: &str| computed_property_value(&s, n, Some(&u)).unwrap();
        assert_eq!(g("width"), "400px");
        assert_eq!(g("height"), "20px");
        assert_eq!(g("margin-top"), "1px");
        assert_eq!(g("margin-left"), "4px");
        assert_eq!(g("padding-bottom"), "7px");
        assert_eq!(g("top"), "10px");
        assert_eq!(g("right"), "20px");
        assert_eq!(g("bottom"), "30px");
        assert_eq!(g("left"), "40px");
        // Without the used values the computed ones show.
        assert_eq!(get(&s, "width"), "50%");
        assert_eq!(get(&s, "margin-top"), "auto");
    }

    #[test]
    fn transforms_resolve_against_the_box() {
        let s = ComputedStyle {
            transform: vec![
                TransformFunction::Translate(
                    LengthPercentage::Percent(50.0),
                    LengthPercentage::Px(5.0),
                ),
                TransformFunction::Scale(2.0, 3.0),
            ],
            ..ComputedStyle::default()
        };
        let u = UsedValues {
            border_box: (100.0, 40.0),
            ..UsedValues::default()
        };
        assert_eq!(
            computed_property_value(&s, "transform", Some(&u)).unwrap(),
            "matrix(2, 0, 0, 3, 50, 5)"
        );
        assert_eq!(
            computed_property_value(&s, "transform-origin", Some(&u)).unwrap(),
            "50px 20px"
        );
        let r = ComputedStyle {
            transform: vec![TransformFunction::Rotate(90.0)],
            ..ComputedStyle::default()
        };
        assert_eq!(get(&r, "transform"), "matrix(0, 1, -1, 0, 0, 0)");
    }

    #[test]
    fn font_family_and_lists() {
        let s = ComputedStyle {
            font_family_names: std::sync::Arc::from(vec![
                "Arial".to_string(),
                "Times New Roman".to_string(),
            ]),
            font_family: GenericFamily::Serif,
            list_style_type: ListStyleType::UpperRoman,
            text_decoration_line: crate::TextDecorationLine {
                underline: true,
                overline: false,
                line_through: true,
            },
            ..ComputedStyle::default()
        };
        assert_eq!(get(&s, "font-family"), "Arial, \"Times New Roman\", serif");
        assert_eq!(get(&s, "list-style-type"), "upper-roman");
        assert_eq!(get(&s, "text-decoration-line"), "underline line-through");
    }

    #[test]
    fn camel_case_names() {
        assert_eq!(camel_case("margin-top"), "marginTop");
        assert_eq!(camel_case("border-top-left-radius"), "borderTopLeftRadius");
        assert_eq!(camel_case("float"), "cssFloat");
        assert_eq!(camel_case("color"), "color");
    }

    #[test]
    fn custom_property_text() {
        let toks = crate::tokenizer::tokenize(" 10px  solid red ");
        assert_eq!(tokens_text(&toks), "10px solid red");
    }
}
