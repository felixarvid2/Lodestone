//! Font features, emphasis, generated content and counters.
use super::{ident, list_style_type, scalar, string, url};
use crate::{
    ComputedStyle, ContentItem, CounterOp, EastAsianVariant, EastAsianWidth, EmphasisShape,
    FontVariantAlternates, FontVariantEastAsian, FontVariantLigatures, FontVariantNumeric,
    FontVariantPosition, ListStyleType, NumericFigure, NumericFraction, NumericSpacing, Quotes,
    TextEmphasisStyle,
};

fn normal(parts: &[&str]) -> String {
    if parts.is_empty() {
        "normal".into()
    } else {
        parts.join(" ")
    }
}
pub(super) fn ligatures(l: FontVariantLigatures) -> String {
    let mut parts = Vec::new();
    for (state, on, off) in [
        (l.common, "common-ligatures", "no-common-ligatures"),
        (
            l.discretionary,
            "discretionary-ligatures",
            "no-discretionary-ligatures",
        ),
        (
            l.historical,
            "historical-ligatures",
            "no-historical-ligatures",
        ),
        (l.contextual, "contextual", "no-contextual"),
    ] {
        if let Some(enabled) = state {
            parts.push(if enabled { on } else { off })
        }
    }
    if [l.common, l.discretionary, l.historical, l.contextual] == [Some(false); 4] {
        "none".into()
    } else {
        normal(&parts)
    }
}
pub(super) fn numeric(n: FontVariantNumeric) -> String {
    let mut parts = Vec::new();
    if let Some(v) = n.figure {
        parts.push(match v {
            NumericFigure::Lining => "lining-nums",
            NumericFigure::Oldstyle => "oldstyle-nums",
        })
    }
    if let Some(v) = n.spacing {
        parts.push(match v {
            NumericSpacing::Proportional => "proportional-nums",
            NumericSpacing::Tabular => "tabular-nums",
        })
    }
    if let Some(v) = n.fraction {
        parts.push(match v {
            NumericFraction::Diagonal => "diagonal-fractions",
            NumericFraction::Stacked => "stacked-fractions",
        })
    }
    if n.ordinal {
        parts.push("ordinal")
    }
    if n.slashed_zero {
        parts.push("slashed-zero")
    }
    normal(&parts)
}
/// `font-variant-alternates` in canonical order: `stylistic()`, `historical-forms`,
/// `styleset()`, `character-variant()`, `swash()`, `ornaments()`, `annotation()`.
pub(super) fn alternates(a: &FontVariantAlternates) -> String {
    let names =
        |list: &[std::sync::Arc<str>]| list.iter().map(|n| ident(n)).collect::<Vec<_>>().join(", ");
    let mut parts: Vec<String> = Vec::new();
    if let Some(n) = &a.stylistic {
        parts.push(format!("stylistic({})", ident(n)));
    }
    if a.historical_forms {
        parts.push("historical-forms".into());
    }
    if !a.styleset.is_empty() {
        parts.push(format!("styleset({})", names(&a.styleset)));
    }
    if !a.character_variant.is_empty() {
        parts.push(format!(
            "character-variant({})",
            names(&a.character_variant)
        ));
    }
    if let Some(n) = &a.swash {
        parts.push(format!("swash({})", ident(n)));
    }
    if let Some(n) = &a.ornaments {
        parts.push(format!("ornaments({})", ident(n)));
    }
    if let Some(n) = &a.annotation {
        parts.push(format!("annotation({})", ident(n)));
    }
    if parts.is_empty() {
        "normal".into()
    } else {
        parts.join(" ")
    }
}
pub(super) fn east_asian(e: FontVariantEastAsian) -> String {
    let mut parts = Vec::new();
    if let Some(v) = e.variant {
        parts.push(match v {
            EastAsianVariant::Jis78 => "jis78",
            EastAsianVariant::Jis83 => "jis83",
            EastAsianVariant::Jis90 => "jis90",
            EastAsianVariant::Jis04 => "jis04",
            EastAsianVariant::Simplified => "simplified",
            EastAsianVariant::Traditional => "traditional",
        })
    }
    if let Some(w) = e.width {
        parts.push(match w {
            EastAsianWidth::FullWidth => "full-width",
            EastAsianWidth::ProportionalWidth => "proportional-width",
        })
    }
    if e.ruby {
        parts.push("ruby")
    }
    normal(&parts)
}
pub(super) fn position(p: FontVariantPosition) -> String {
    match p {
        FontVariantPosition::Normal => "normal",
        FontVariantPosition::Sub => "sub",
        FontVariantPosition::Super => "super",
    }
    .into()
}
pub(super) fn features(s: &ComputedStyle) -> String {
    if s.font_feature_settings.is_empty() {
        return "normal".into();
    }
    s.font_feature_settings
        .iter()
        .map(|f| {
            let tag = string(&String::from_utf8_lossy(&f.tag));
            match f.range {
                None if f.value == 1 => tag,
                None => format!("{tag} {}", f.value),
                Some((start, end)) if f.value == 1 => format!("{tag} {start} {end}"),
                Some((start, end)) => format!("{tag} {} {start} {end}", f.value),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn variations(s: &ComputedStyle) -> String {
    if s.font_variation_settings.is_empty() {
        return "normal".into();
    }
    s.font_variation_settings
        .iter()
        .map(|v| {
            let tag = string(&String::from_utf8_lossy(&v.tag));
            format!("{tag} {}", scalar(v.value))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn synthesis(s: &ComputedStyle) -> String {
    let mut values = Vec::new();
    if s.font_synthesis_weight {
        values.push("weight")
    }
    if s.font_synthesis_style {
        values.push("style")
    }
    if s.font_synthesis_small_caps {
        values.push("small-caps")
    }
    if s.font_synthesis_position {
        values.push("position")
    }
    if values.is_empty() {
        "none".into()
    } else {
        values.join(" ")
    }
}

pub(super) fn emphasis(s: &ComputedStyle) -> String {
    match &s.text_emphasis_style {
        TextEmphasisStyle::None => "none".into(),
        TextEmphasisStyle::Text(t) => string(t),
        TextEmphasisStyle::Shape { filled, shape } => {
            let shape = match shape {
                EmphasisShape::Dot => "dot",
                EmphasisShape::Circle => "circle",
                EmphasisShape::DoubleCircle => "double-circle",
                EmphasisShape::Triangle => "triangle",
                EmphasisShape::Sesame => "sesame",
            };
            format!("{} {shape}", if *filled { "filled" } else { "open" })
        }
    }
}

fn counter_style(style: &ListStyleType) -> String {
    if matches!(style, ListStyleType::Decimal) {
        String::new()
    } else {
        format!(", {}", list_style_type(style))
    }
}
pub(super) fn content(s: &ComputedStyle) -> String {
    let Some(items) = &s.content else {
        return "normal".into();
    };
    if items.is_empty() {
        return "none".into();
    }
    items
        .iter()
        .map(|item| match item {
            ContentItem::Text(t) => string(t),
            ContentItem::Image(u) => url(u),
            ContentItem::ImageSet(set) => super::images::image_set(set),
            ContentItem::Gradient(g) => super::images::gradient(g),
            ContentItem::Counter { name, style } => {
                format!("counter({}{})", ident(name), counter_style(style))
            }
            ContentItem::Counters {
                name,
                separator,
                style,
            } => format!(
                "counters({}, {}{})",
                ident(name),
                string(separator),
                counter_style(style)
            ),
            ContentItem::Attr(n) => format!("attr({})", ident(n)),
            ContentItem::OpenQuote => "open-quote".into(),
            ContentItem::CloseQuote => "close-quote".into(),
            ContentItem::NoOpenQuote => "no-open-quote".into(),
            ContentItem::NoCloseQuote => "no-close-quote".into(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}
pub(super) fn counters(list: &[CounterOp]) -> String {
    if list.is_empty() {
        return "none".into();
    }
    list.iter()
        .map(|op| {
            if op.reversed {
                match op.value {
                    Some(v) => format!("reversed({}) {v}", ident(&op.name)),
                    None => format!("reversed({})", ident(&op.name)),
                }
            } else {
                format!("{} {}", ident(&op.name), op.value.unwrap_or(0))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
pub(super) fn quotes(s: &ComputedStyle) -> String {
    match &s.quotes {
        Quotes::Auto => "auto".into(),
        Quotes::None => "none".into(),
        Quotes::Pairs(p) => p
            .iter()
            .map(|(a, b)| format!("{} {}", string(a), string(b)))
            .collect::<Vec<_>>()
            .join(" "),
    }
}
pub(super) fn ratio(s: &ComputedStyle) -> String {
    let Some(r) = s.aspect_ratio else {
        return "auto".into();
    };
    let [a, b] = s.aspect_ratio_terms;
    let (a, b) = if a / b == r { (a, b) } else { (r, 1.0) };
    let prefix = if s.aspect_ratio_auto { "auto " } else { "" };
    format!("{prefix}{} / {}", scalar(a), scalar(b))
}
