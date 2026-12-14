//! Which characters `hanging-punctuation` (CSS Text 3 §8.2.1) may hang outside the line box, and
//! what an edge glyph's advance is.
//!
//! # The characters
//!
//! - `first` hangs an opening bracket or quote: the Unicode categories Ps, Pf and Pi, the ASCII
//!   quote marks `'` and `"`, and the ideographic space U+3000.
//! - `last` hangs a closing bracket or quote: the categories Pe, Pf and Pi, and `'` and `"`.
//! - `force-end` / `allow-end` hang a stop or comma: U+002C, U+002E and the list of CSS Text 3
//!   (the Arabic, ideographic, fullwidth and small forms).
//!
//! The general categories are not available in this crate, so the characters are listed. That is a
//! deviation from the categories themselves: the listed characters are the common ones (the ASCII,
//! Latin-1, general punctuation, CJK brackets and fullwidth forms), and a character in one of those
//! categories that is not listed does not hang. At most one character hangs at each line edge.
//!
//! # Widths
//!
//! The advance of a hangable glyph is the sum of the advances of the glyphs of its cluster (its
//! first byte is the cluster), and it is not counted in the line's width, fitting, alignment or
//! justification (CSS Text 3 §8.2.1: it "is not considered when measuring the line's contents").

/// Whether `c` may hang at the start of the first formatted line (`first`).
pub(crate) fn hangs_first(c: char) -> bool {
    matches!(c, '\'' | '"' | '\u{3000}')
        || is_initial_quote(c)
        || is_final_quote(c)
        || is_open_bracket(c)
}

/// Whether `c` may hang at the end of the last formatted line (`last`).
pub(crate) fn hangs_last(c: char) -> bool {
    matches!(c, '\'' | '"') || is_final_quote(c) || is_initial_quote(c) || is_close_bracket(c)
}

/// Whether `c` is a stop or comma that `force-end` / `allow-end` hang at the end of a line.
pub(crate) fn is_stop_or_comma(c: char) -> bool {
    matches!(
        c,
        '\u{2C}'
            | '\u{2E}'
            | '\u{60C}'
            | '\u{6D4}'
            | '\u{3001}'
            | '\u{3002}'
            | '\u{FF0C}'
            | '\u{FF0E}'
            | '\u{FE50}'
            | '\u{FE51}'
            | '\u{FE52}'
            | '\u{FF61}'
            | '\u{FF64}'
    )
}

/// The opening brackets (Unicode category Ps): the ASCII, CJK and fullwidth forms.
fn is_open_bracket(c: char) -> bool {
    matches!(
        c,
        '(' | '['
            | '{'
            | '\u{FF08}'
            | '\u{FF3B}'
            | '\u{FF5B}'
            | '\u{FF5F}'
            | '\u{3008}'
            | '\u{300A}'
            | '\u{300C}'
            | '\u{300E}'
            | '\u{3010}'
            | '\u{3014}'
            | '\u{3016}'
            | '\u{3018}'
            | '\u{301A}'
            | '\u{FE59}'
            | '\u{FE5B}'
            | '\u{FE5D}'
    )
}

/// The closing brackets (Unicode category Pe): the ASCII, CJK and fullwidth forms.
fn is_close_bracket(c: char) -> bool {
    matches!(
        c,
        ')' | ']'
            | '}'
            | '\u{FF09}'
            | '\u{FF3D}'
            | '\u{FF5D}'
            | '\u{FF60}'
            | '\u{3009}'
            | '\u{300B}'
            | '\u{300D}'
            | '\u{300F}'
            | '\u{3011}'
            | '\u{3015}'
            | '\u{3017}'
            | '\u{3019}'
            | '\u{301B}'
            | '\u{FE5A}'
            | '\u{FE5C}'
            | '\u{FE5E}'
    )
}

/// The initial quotes (Unicode category Pi): the angle, single and double quotation marks.
fn is_initial_quote(c: char) -> bool {
    matches!(
        c,
        '\u{AB}'
            | '\u{2018}'
            | '\u{201B}'
            | '\u{201C}'
            | '\u{201F}'
            | '\u{2039}'
            | '\u{2E02}'
            | '\u{2E04}'
            | '\u{2E09}'
            | '\u{2E0C}'
            | '\u{2E1C}'
            | '\u{2E20}'
    )
}

/// The final quotes (Unicode category Pf): the angle, single and double quotation marks.
fn is_final_quote(c: char) -> bool {
    matches!(
        c,
        '\u{BB}'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{203A}'
            | '\u{2E03}'
            | '\u{2E05}'
            | '\u{2E0A}'
            | '\u{2E0D}'
            | '\u{2E1D}'
            | '\u{2E21}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_characters_are_classified() {
        for c in ['(', '[', '{', '\u{300C}', '\u{FF08}'] {
            assert!(hangs_first(c) && !hangs_last(c), "{c:?}");
        }
        for c in [')', ']', '}', '\u{300D}', '\u{FF09}'] {
            assert!(hangs_last(c) && !hangs_first(c), "{c:?}");
        }
        // Brackets, quotes and the ideographic space hang as opening punctuation, and both quote
        // mark categories also hang as closing punctuation.
        for c in ['\'', '"', '\u{3000}'] {
            assert!(hangs_first(c), "{c:?}");
        }
        for c in ['\'', '"'] {
            assert!(hangs_last(c), "{c:?}");
        }
        for c in ['\u{AB}', '\u{2018}', '\u{201C}', '\u{2039}', '\u{201B}'] {
            assert!(hangs_first(c) && hangs_last(c), "{c:?}");
        }
        for c in ['\u{BB}', '\u{2019}', '\u{201D}', '\u{203A}'] {
            assert!(hangs_first(c) && hangs_last(c), "{c:?}");
        }
        for c in [
            '\u{2E}', '\u{2C}', '\u{3001}', '\u{3002}', '\u{FF0C}', '\u{FF61}',
        ] {
            assert!(is_stop_or_comma(c), "{c:?}");
            assert!(!hangs_first(c) && !hangs_last(c), "{c:?}");
        }
        for c in ['a', '1', ' ', '\u{2014}', '-'] {
            assert!(!hangs_first(c) && !hangs_last(c), "{c:?}");
            assert!(!is_stop_or_comma(c), "{c:?}");
        }
    }
}
