//! The `font` of a Canvas 2D context: the CSS shorthand, computed and serialized (HTML, "text
//! styles"). Relative sizes and weights refer to the initial `10px sans-serif` at weight 400,
//! `rem` to 16px: the style of the canvas element is not consulted.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::properties::{DeclValue, FontSizeValue, FontWeightValue, Value, parse_font_shorthand};
use crate::values::Ctx;
use crate::{FontStyle, FontVariantCaps, GenericFamily, Viewport, sizes, tokenizer};

/// The size `em`, `%` and `smaller` refer to: that of a context's initial font.
const INITIAL_SIZE: f32 = 10.0;

/// A parsed `ctx.font`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasFont {
    /// In px, finite and not negative.
    pub size: f32,
    pub weight: u16,
    pub style: FontStyle,
    /// The preferred width, in percent.
    pub stretch: f32,
    pub small_caps: bool,
    /// What the list falls back to.
    pub family: GenericFamily,
    /// The named families before the first generic one.
    pub names: Arc<[String]>,
    list: Arc<str>,
}

/// Parses the text assigned to `ctx.font`; `None` when it is not a `font` shorthand.
pub fn canvas_font(text: &str) -> Option<CanvasFont> {
    canvas_font_in(text, INITIAL_SIZE, 16.0)
}

/// [`canvas_font`] of a canvas element: its font has the size `parent`, that of the document `root`.
pub fn canvas_font_in(text: &str, parent: f32, root: f32) -> Option<CanvasFont> {
    if text.len() > 1024 {
        return None;
    }
    let mut out = Vec::new();
    let toks = sizes::without_ws(&tokenizer::tokenize(text));
    parse_font_shorthand(&toks, &mut out)?;
    let ctx = Ctx::new(parent, root, Viewport::default());
    let mut font = CanvasFont {
        size: INITIAL_SIZE,
        weight: 400,
        style: FontStyle::Normal,
        stretch: 100.0,
        small_caps: false,
        family: GenericFamily::SansSerif,
        names: Arc::from([]),
        list: Arc::from("sans-serif"),
    };
    for (prop, value) in out {
        let DeclValue::Specified(value) = value else {
            return None;
        };
        match value {
            Value::FontStyle(s) => font.style = s,
            Value::FontWeight(w) => {
                font.weight = match w {
                    FontWeightValue::Absolute(w) => w,
                    FontWeightValue::Bolder => 700,
                    FontWeightValue::Lighter => 100,
                }
            }
            Value::FontSize(s) => {
                font.size = match s {
                    FontSizeValue::Length(l) => l.resolve(&ctx),
                    FontSizeValue::Percent(p) => p / 100.0 * parent,
                    FontSizeValue::Calc(c) => crate::cascade::calc_px(&c, &ctx, parent),
                    FontSizeValue::Absolute(px) => px,
                    FontSizeValue::Smaller => parent / 1.2,
                    FontSizeValue::Larger => parent * 1.2,
                    FontSizeValue::Math => parent,
                }
            }
            Value::FontVariantCaps(c) => font.small_caps = c == FontVariantCaps::SmallCaps,
            Value::FontFamily(family, names, list) => {
                (font.family, font.names, font.list) = (family, names, list);
            }
            Value::Number(n) if prop == crate::properties::Prop::FontStretch => font.stretch = n,
            _ => {}
        }
    }
    (font.size.is_finite() && font.size >= 0.0).then_some(font)
}

impl std::fmt::Display for CanvasFont {
    /// The serialization `ctx.font` gives back: only what differs from the initial values, the
    /// size in px, no line height.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.style != FontStyle::Normal {
            f.write_str("italic ")?;
        }
        if self.small_caps {
            f.write_str("small-caps ")?;
        }
        match self.weight {
            400 => {}
            700 => f.write_str("bold ")?,
            w => write!(f, "{w} ")?,
        }
        let stretch = [
            (50.0, "ultra-condensed "),
            (62.5, "extra-condensed "),
            (75.0, "condensed "),
            (87.5, "semi-condensed "),
            (112.5, "semi-expanded "),
            (125.0, "expanded "),
            (150.0, "extra-expanded "),
            (200.0, "ultra-expanded "),
        ];
        if let Some((_, name)) = stretch.iter().find(|(s, _)| *s == self.stretch) {
            f.write_str(name)?;
        }
        // Six significant digits, as every number of a serialized style.
        let mut size = String::new();
        write!(size, "{:.4}", self.size)?;
        let size = size.trim_end_matches('0').trim_end_matches('.');
        write!(f, "{size}px {}", self.list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_are_parsed_and_serialized_as_in_a_browser() {
        for (text, expected) in [
            ("bold 12px Arial", "bold 12px Arial"),
            (
                "700 12px/14px \"Open Sans\", Arial,sans-serif",
                "bold 12px \"Open Sans\", Arial, sans-serif",
            ),
            ("600 italic 12PX Arial", "italic 600 12px Arial"),
            ("small-caps 14px monospace", "small-caps 14px monospace"),
            ("2rem  Foo Bar", "32px \"Foo Bar\""),
            ("12pt serif", "16px serif"),
            ("1.5em X", "15px X"),
            ("oblique 10px X", "italic 10px X"),
            ("calc(10px + 2px) \"a b\", 'c'", "12px \"a b\", c"),
            ("normal 12.50px  system-ui", "12.5px system-ui"),
            ("100 0px X", "100 0px X"),
            (
                "italic bold .8rem/1.2 Fira Sans, sans-serif",
                "italic bold 12.8px \"Fira Sans\", sans-serif",
            ),
            (" 12px Arial ", "12px Arial"),
            ("xx-large X", "32px X"),
        ] {
            let font = canvas_font(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(font.to_string(), expected, "{text}");
            // What it gives back is a font again, the same one.
            assert_eq!(
                canvas_font(expected).map(|f| f.to_string()).as_deref(),
                Some(expected)
            );
        }
        for bad in [
            "",
            "12px",
            "px Arial",
            "inherit",
            "-1px X",
            "12px 3a",
            "12px Arial !important",
        ] {
            assert_eq!(canvas_font(bad), None, "{bad}");
        }
        assert_eq!(canvas_font(&format!("12px {}", "a".repeat(1024))), None);
        let font = canvas_font("12px Icons, 'Open Sans', monospace, Late").unwrap();
        assert_eq!(*font.names, ["Icons".to_owned(), "Open Sans".to_owned()]);
        assert_eq!(font.family, GenericFamily::Monospace);
    }
}
