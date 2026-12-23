//! The `-webkit-` names of properties (Compatibility Standard §3), as Chromium has them: a
//! name here is only another spelling of the standard property. The ones with a behaviour of
//! their own (`-webkit-line-clamp`, `-webkit-text-stroke`, ...) are in `properties.rs`.

/// Names that only lack the prefix.
const PLAIN: &[&str] = &[
    "align-content",
    "align-items",
    "align-self",
    "animation",
    "animation-delay",
    "animation-direction",
    "animation-duration",
    "animation-fill-mode",
    "animation-iteration-count",
    "animation-name",
    "animation-play-state",
    "animation-timing-function",
    "appearance",
    "backface-visibility",
    "background-clip",
    "background-origin",
    "background-size",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-radius",
    "border-top-left-radius",
    "border-top-right-radius",
    "box-decoration-break",
    "box-shadow",
    "box-sizing",
    "clip-path",
    "column-count",
    "column-gap",
    "column-rule",
    "column-rule-color",
    "column-rule-style",
    "column-rule-width",
    "column-span",
    "column-width",
    "columns",
    "filter",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "font-feature-settings",
    "hyphenate-character",
    "justify-content",
    "line-break",
    "mask",
    "mask-clip",
    "mask-composite",
    "mask-image",
    "mask-origin",
    "mask-position",
    "mask-repeat",
    "mask-size",
    "opacity",
    "order",
    "perspective",
    "perspective-origin",
    "print-color-adjust",
    "shape-image-threshold",
    "shape-margin",
    "shape-outside",
    "text-emphasis",
    "text-emphasis-color",
    "text-emphasis-position",
    "text-emphasis-style",
    "text-orientation",
    "text-size-adjust",
    "transform",
    "transform-origin",
    "transform-style",
    "transition",
    "transition-delay",
    "transition-duration",
    "transition-property",
    "transition-timing-function",
    "user-select",
    "writing-mode",
];

/// Names that also changed otherwise: the prefixed one and the standard one.
const RENAMED: &[(&str, &str)] = &[
    ("-webkit-border-after", "border-block-end"),
    ("-webkit-border-after-color", "border-block-end-color"),
    ("-webkit-border-after-style", "border-block-end-style"),
    ("-webkit-border-after-width", "border-block-end-width"),
    ("-webkit-border-before", "border-block-start"),
    ("-webkit-border-before-color", "border-block-start-color"),
    ("-webkit-border-before-style", "border-block-start-style"),
    ("-webkit-border-before-width", "border-block-start-width"),
    ("-webkit-border-end", "border-inline-end"),
    ("-webkit-border-end-color", "border-inline-end-color"),
    ("-webkit-border-end-style", "border-inline-end-style"),
    ("-webkit-border-end-width", "border-inline-end-width"),
    ("-webkit-border-start", "border-inline-start"),
    ("-webkit-border-start-color", "border-inline-start-color"),
    ("-webkit-border-start-style", "border-inline-start-style"),
    ("-webkit-border-start-width", "border-inline-start-width"),
    ("-webkit-column-break-after", "break-after"),
    ("-webkit-column-break-before", "break-before"),
    ("-webkit-column-break-inside", "break-inside"),
    ("-webkit-logical-height", "block-size"),
    ("-webkit-logical-width", "inline-size"),
    ("-webkit-margin-after", "margin-block-end"),
    ("-webkit-margin-before", "margin-block-start"),
    ("-webkit-margin-end", "margin-inline-end"),
    ("-webkit-margin-start", "margin-inline-start"),
    ("-webkit-max-logical-height", "max-block-size"),
    ("-webkit-max-logical-width", "max-inline-size"),
    ("-webkit-min-logical-height", "min-block-size"),
    ("-webkit-min-logical-width", "min-inline-size"),
    ("-webkit-padding-after", "padding-block-end"),
    ("-webkit-padding-before", "padding-block-start"),
    ("-webkit-padding-end", "padding-inline-end"),
    ("-webkit-padding-start", "padding-inline-start"),
];

/// The standard name of the lower-case property `name`, or `name` itself.
pub fn standard_name(name: &str) -> &str {
    let Some(plain) = name.strip_prefix("-webkit-") else {
        return name;
    };
    if PLAIN.binary_search(&plain).is_ok() {
        return plain;
    }
    RENAMED
        .binary_search_by_key(&name, |(old, _)| old)
        .map_or(name, |i| RENAMED[i].1)
}

/// Every prefixed name that [`standard_name`] translates, with the standard name.
pub fn prefixed_names() -> impl Iterator<Item = (String, &'static str)> {
    let plain = PLAIN.iter().map(|n| (format!("-webkit-{n}"), *n));
    plain.chain(RENAMED.iter().map(|(old, new)| ((*old).to_owned(), *new)))
}

/// The value keyword `k` without a prefix, if it is one of `known`.
pub(crate) fn keyword<'a>(k: &'a str, known: &[&str]) -> &'a str {
    match k.strip_prefix("-webkit-") {
        Some(plain) if known.contains(&plain) => plain,
        _ => k,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_sorted() {
        assert!(PLAIN.is_sorted());
        assert!(RENAMED.is_sorted());
    }

    #[test]
    fn names_of_their_own_are_kept() {
        for (name, standard) in [
            ("-webkit-transform", "transform"),
            ("-webkit-margin-start", "margin-inline-start"),
            ("-webkit-line-clamp", "-webkit-line-clamp"),
            ("-webkit-color", "-webkit-color"),
            ("transform", "transform"),
        ] {
            assert_eq!(standard_name(name), standard);
        }
        assert!(prefixed_names().all(|(old, new)| standard_name(&old) == new));
    }
}
