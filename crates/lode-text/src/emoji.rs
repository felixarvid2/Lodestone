//! Emoji presentation variation selectors (CSS Fonts 4 §9.3, UTS #51).
//!
//! `font-variant-emoji: text | emoji` renders the Emoji Presentation Participating Code Points
//! as if U+FE0E (VS15) or U+FE0F (VS16) were appended to each: shaping appends the selector
//! after every participating code point that no variation selector already follows, before font
//! fallback, so a face that has the code point and the selector is picked over one that has
//! only the code point. The participating code points are the 371 bases of Unicode 16.0's
//! `emoji-variation-sequences.txt`, stored as 183 sorted inclusive ranges.

use std::borrow::Cow;

use crate::{ShapedRun, is_variation_selector};

/// `font-variant-emoji` (CSS Fonts 4 §9.3): the default presentation of emoji presentation
/// participating code points.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum EmojiVariant {
    /// The initial value: no variation selector is added (the face's own default).
    #[default]
    Normal,
    /// Text presentation: U+FE0E (VS15) is appended.
    Text,
    /// Emoji presentation: U+FE0F (VS16) is appended.
    Emoji,
    /// Unicode's default presentation: no variation selector is added; an explicit one in the
    /// text wins.
    Unicode,
}

impl EmojiVariant {
    /// The variation selector the variant appends, if any.
    pub(crate) fn variation(self) -> Option<char> {
        match self {
            EmojiVariant::Text => Some('\u{fe0e}'),
            EmojiVariant::Emoji => Some('\u{fe0f}'),
            EmojiVariant::Normal | EmojiVariant::Unicode => None,
        }
    }
}

/// The Emoji Presentation Participating Code Points (Unicode 16.0
/// `emoji-variation-sequences.txt`): sorted, disjoint, inclusive ranges.
const PARTICIPATING: &[(u32, u32)] = &[
    (0x0023, 0x0023),
    (0x002a, 0x002a),
    (0x0030, 0x0039),
    (0x00a9, 0x00a9),
    (0x00ae, 0x00ae),
    (0x203c, 0x203c),
    (0x2049, 0x2049),
    (0x2122, 0x2122),
    (0x2139, 0x2139),
    (0x2194, 0x2199),
    (0x21a9, 0x21aa),
    (0x231a, 0x231b),
    (0x2328, 0x2328),
    (0x23cf, 0x23cf),
    (0x23e9, 0x23f3),
    (0x23f8, 0x23fa),
    (0x24c2, 0x24c2),
    (0x25aa, 0x25ab),
    (0x25b6, 0x25b6),
    (0x25c0, 0x25c0),
    (0x25fb, 0x25fe),
    (0x2600, 0x2604),
    (0x260e, 0x260e),
    (0x2611, 0x2611),
    (0x2614, 0x2615),
    (0x2618, 0x2618),
    (0x261d, 0x261d),
    (0x2620, 0x2620),
    (0x2622, 0x2623),
    (0x2626, 0x2626),
    (0x262a, 0x262a),
    (0x262e, 0x262f),
    (0x2638, 0x263a),
    (0x2640, 0x2640),
    (0x2642, 0x2642),
    (0x2648, 0x2653),
    (0x265f, 0x2660),
    (0x2663, 0x2663),
    (0x2665, 0x2666),
    (0x2668, 0x2668),
    (0x267b, 0x267b),
    (0x267e, 0x267f),
    (0x2692, 0x2697),
    (0x2699, 0x2699),
    (0x269b, 0x269c),
    (0x26a0, 0x26a1),
    (0x26a7, 0x26a7),
    (0x26aa, 0x26ab),
    (0x26b0, 0x26b1),
    (0x26bd, 0x26be),
    (0x26c4, 0x26c5),
    (0x26c8, 0x26c8),
    (0x26ce, 0x26cf),
    (0x26d1, 0x26d1),
    (0x26d3, 0x26d4),
    (0x26e9, 0x26ea),
    (0x26f0, 0x26f5),
    (0x26f7, 0x26fa),
    (0x26fd, 0x26fd),
    (0x2702, 0x2702),
    (0x2705, 0x2705),
    (0x2708, 0x270d),
    (0x270f, 0x270f),
    (0x2712, 0x2712),
    (0x2714, 0x2714),
    (0x2716, 0x2716),
    (0x271d, 0x271d),
    (0x2721, 0x2721),
    (0x2728, 0x2728),
    (0x2733, 0x2734),
    (0x2744, 0x2744),
    (0x2747, 0x2747),
    (0x274c, 0x274c),
    (0x274e, 0x274e),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2763, 0x2764),
    (0x2795, 0x2797),
    (0x27a1, 0x27a1),
    (0x27b0, 0x27b0),
    (0x27bf, 0x27bf),
    (0x2934, 0x2935),
    (0x2b05, 0x2b07),
    (0x2b1b, 0x2b1c),
    (0x2b50, 0x2b50),
    (0x2b55, 0x2b55),
    (0x3030, 0x3030),
    (0x303d, 0x303d),
    (0x3297, 0x3297),
    (0x3299, 0x3299),
    (0x1f004, 0x1f004),
    (0x1f170, 0x1f171),
    (0x1f17e, 0x1f17f),
    (0x1f202, 0x1f202),
    (0x1f21a, 0x1f21a),
    (0x1f22f, 0x1f22f),
    (0x1f237, 0x1f237),
    (0x1f30d, 0x1f30f),
    (0x1f315, 0x1f315),
    (0x1f31c, 0x1f31c),
    (0x1f321, 0x1f321),
    (0x1f324, 0x1f32c),
    (0x1f336, 0x1f336),
    (0x1f378, 0x1f378),
    (0x1f37d, 0x1f37d),
    (0x1f393, 0x1f393),
    (0x1f396, 0x1f397),
    (0x1f399, 0x1f39b),
    (0x1f39e, 0x1f39f),
    (0x1f3a7, 0x1f3a7),
    (0x1f3ac, 0x1f3ae),
    (0x1f3c2, 0x1f3c2),
    (0x1f3c4, 0x1f3c4),
    (0x1f3c6, 0x1f3c6),
    (0x1f3ca, 0x1f3ce),
    (0x1f3d4, 0x1f3e0),
    (0x1f3ed, 0x1f3ed),
    (0x1f3f3, 0x1f3f3),
    (0x1f3f5, 0x1f3f5),
    (0x1f3f7, 0x1f3f7),
    (0x1f408, 0x1f408),
    (0x1f415, 0x1f415),
    (0x1f41f, 0x1f41f),
    (0x1f426, 0x1f426),
    (0x1f43f, 0x1f43f),
    (0x1f441, 0x1f442),
    (0x1f446, 0x1f449),
    (0x1f44d, 0x1f44e),
    (0x1f453, 0x1f453),
    (0x1f46a, 0x1f46a),
    (0x1f47d, 0x1f47d),
    (0x1f4a3, 0x1f4a3),
    (0x1f4b0, 0x1f4b0),
    (0x1f4b3, 0x1f4b3),
    (0x1f4bb, 0x1f4bb),
    (0x1f4bf, 0x1f4bf),
    (0x1f4cb, 0x1f4cb),
    (0x1f4da, 0x1f4da),
    (0x1f4df, 0x1f4df),
    (0x1f4e4, 0x1f4e6),
    (0x1f4ea, 0x1f4ed),
    (0x1f4f7, 0x1f4f7),
    (0x1f4f9, 0x1f4fb),
    (0x1f4fd, 0x1f4fd),
    (0x1f508, 0x1f508),
    (0x1f50d, 0x1f50d),
    (0x1f512, 0x1f513),
    (0x1f549, 0x1f54a),
    (0x1f550, 0x1f567),
    (0x1f56f, 0x1f570),
    (0x1f573, 0x1f579),
    (0x1f587, 0x1f587),
    (0x1f58a, 0x1f58d),
    (0x1f590, 0x1f590),
    (0x1f5a5, 0x1f5a5),
    (0x1f5a8, 0x1f5a8),
    (0x1f5b1, 0x1f5b2),
    (0x1f5bc, 0x1f5bc),
    (0x1f5c2, 0x1f5c4),
    (0x1f5d1, 0x1f5d3),
    (0x1f5dc, 0x1f5de),
    (0x1f5e1, 0x1f5e1),
    (0x1f5e3, 0x1f5e3),
    (0x1f5e8, 0x1f5e8),
    (0x1f5ef, 0x1f5ef),
    (0x1f5f3, 0x1f5f3),
    (0x1f5fa, 0x1f5fa),
    (0x1f610, 0x1f610),
    (0x1f687, 0x1f687),
    (0x1f68d, 0x1f68d),
    (0x1f691, 0x1f691),
    (0x1f694, 0x1f694),
    (0x1f698, 0x1f698),
    (0x1f6ad, 0x1f6ad),
    (0x1f6b2, 0x1f6b2),
    (0x1f6b9, 0x1f6ba),
    (0x1f6bc, 0x1f6bc),
    (0x1f6cb, 0x1f6cb),
    (0x1f6cd, 0x1f6cf),
    (0x1f6e0, 0x1f6e5),
    (0x1f6e9, 0x1f6e9),
    (0x1f6f0, 0x1f6f0),
    (0x1f6f3, 0x1f6f3),
];

/// Whether `c` is an Emoji Presentation Participating Code Point.
pub(crate) fn is_emoji_presentation_participating(c: char) -> bool {
    let c = c as u32;
    let i = PARTICIPATING.partition_point(|r| r.1 < c);
    PARTICIPATING.get(i).is_some_and(|r| r.0 <= c)
}

/// Code points with `Emoji_Presentation=Yes` (UTS #51, Unicode 16): drawn as emoji unless
/// U+FE0E asks for text.
const EMOJI_PRESENTATION: &[(u32, u32)] = &[
    (0x231a, 0x231b),
    (0x23e9, 0x23ec),
    (0x23f0, 0x23f0),
    (0x23f3, 0x23f3),
    (0x25fd, 0x25fe),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267f, 0x267f),
    (0x2693, 0x2693),
    (0x26a1, 0x26a1),
    (0x26aa, 0x26ab),
    (0x26bd, 0x26be),
    (0x26c4, 0x26c5),
    (0x26ce, 0x26ce),
    (0x26d4, 0x26d4),
    (0x26ea, 0x26ea),
    (0x26f2, 0x26f3),
    (0x26f5, 0x26f5),
    (0x26fa, 0x26fa),
    (0x26fd, 0x26fd),
    (0x2705, 0x2705),
    (0x270a, 0x270b),
    (0x2728, 0x2728),
    (0x274c, 0x274c),
    (0x274e, 0x274e),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27b0, 0x27b0),
    (0x27bf, 0x27bf),
    (0x2b1b, 0x2b1c),
    (0x2b50, 0x2b50),
    (0x2b55, 0x2b55),
    (0x1f004, 0x1f004),
    (0x1f0cf, 0x1f0cf),
    (0x1f18e, 0x1f18e),
    (0x1f191, 0x1f19a),
    (0x1f1e6, 0x1f1ff),
    (0x1f201, 0x1f201),
    (0x1f21a, 0x1f21a),
    (0x1f22f, 0x1f22f),
    (0x1f232, 0x1f236),
    (0x1f238, 0x1f23a),
    (0x1f250, 0x1f251),
    (0x1f300, 0x1f320),
    (0x1f32d, 0x1f335),
    (0x1f337, 0x1f37c),
    (0x1f37e, 0x1f393),
    (0x1f3a0, 0x1f3ca),
    (0x1f3cf, 0x1f3d3),
    (0x1f3e0, 0x1f3f0),
    (0x1f3f4, 0x1f3f4),
    (0x1f3f8, 0x1f43e),
    (0x1f440, 0x1f440),
    (0x1f442, 0x1f4fc),
    (0x1f4ff, 0x1f53d),
    (0x1f54b, 0x1f54e),
    (0x1f550, 0x1f567),
    (0x1f57a, 0x1f57a),
    (0x1f595, 0x1f596),
    (0x1f5a4, 0x1f5a4),
    (0x1f5fb, 0x1f64f),
    (0x1f680, 0x1f6c5),
    (0x1f6cc, 0x1f6cc),
    (0x1f6d0, 0x1f6d2),
    (0x1f6d5, 0x1f6d7),
    (0x1f6dc, 0x1f6df),
    (0x1f6eb, 0x1f6ec),
    (0x1f6f4, 0x1f6fc),
    (0x1f7e0, 0x1f7eb),
    (0x1f7f0, 0x1f7f0),
    (0x1f90c, 0x1f93a),
    (0x1f93c, 0x1f945),
    (0x1f947, 0x1f9ff),
    (0x1fa70, 0x1fa7c),
    (0x1fa80, 0x1fa89),
    (0x1fa8f, 0x1fac6),
    (0x1face, 0x1fadc),
    (0x1fadf, 0x1fae9),
    (0x1faf0, 0x1faf8),
];

fn has_emoji_presentation(c: char) -> bool {
    let c = c as u32;
    let i = EMOJI_PRESENTATION.partition_point(|r| r.1 < c);
    EMOJI_PRESENTATION.get(i).is_some_and(|r| r.0 <= c)
}

/// Whether the grapheme cluster asks for emoji (colour) presentation (UTS #51): no U+FE0E, and
/// either a base with default emoji presentation, U+FE0F after a participating base (also in
/// keycap and ZWJ sequences), or a skin tone modifier after its base.
pub(crate) fn wants_emoji_presentation(cluster: &str) -> bool {
    let mut chars = cluster.chars();
    let Some(base) = chars.next() else {
        return false;
    };
    if cluster.is_ascii() || cluster.contains('\u{fe0e}') {
        return false;
    }
    has_emoji_presentation(base)
        || chars.any(|c| {
            (c == '\u{fe0f}'
                && (is_emoji_presentation_participating(base) || has_emoji_presentation(base)))
                || (('🏻'..='🏿').contains(&c) && u32::from(base) >= 0x261d)
        })
}

// Emoji modifier sequences keep the base and modifier adjacent (UTS #51).
// Injecting a selector between them can split the shaping cluster.
fn keeps_presentation(c: char) -> bool {
    is_variation_selector(c) || ('🏻'..='🏿').contains(&c)
}

/// The text with `vs` appended after every participating code point that no variation selector
/// already follows, and (when something was appended) the map from each byte offset of the new
/// text to the byte offset of the original text it belongs to: a character's own offset maps to
/// itself and an appended selector maps to its base. `None` when nothing is appended (the text
/// is then used as it is, with no allocation).
pub(crate) fn expand(text: &str, vs: char) -> Option<(String, Vec<(u32, u32)>)> {
    let mut needs = false;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if is_emoji_presentation_participating(c)
            && !it.peek().is_some_and(|&n| keeps_presentation(n))
        {
            needs = true;
            break;
        }
    }
    if !needs {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut map: Vec<(u32, u32)> = Vec::with_capacity(text.len() + 1);
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let at = u32::try_from(out.len()).unwrap_or(u32::MAX);
        let orig = u32::try_from(i).unwrap_or(u32::MAX);
        map.push((at, orig));
        out.push(c);
        if is_emoji_presentation_participating(c)
            && !chars.peek().is_some_and(|&(_, n)| keeps_presentation(n))
        {
            map.push((u32::try_from(out.len()).unwrap_or(u32::MAX), orig));
            out.push(vs);
        }
    }
    Some((out, map))
}

/// Maps every glyph's `cluster` in `run` from a byte offset of the expanded text back to the
/// byte offset of the original text it came from.
pub(crate) fn remap_clusters(run: &mut ShapedRun, map: &[(u32, u32)]) {
    for g in &mut run.glyphs {
        let i = map.partition_point(|&(expanded, _)| expanded <= g.cluster);
        g.cluster = i
            .checked_sub(1)
            .and_then(|k| map.get(k))
            .map_or(0, |&(_, orig)| orig);
    }
}

/// The text that `variant` shapes for `text`: [`EmojiVariant::Text`] appends U+FE0E (VS15) and
/// [`EmojiVariant::Emoji`] U+FE0F (VS16) after every Emoji Presentation Participating Code Point
/// that no variation selector already follows; [`EmojiVariant::Normal`] and
/// [`EmojiVariant::Unicode`] leave `text` unchanged. Linear in the length of `text`; the result
/// is at most 4 times as long (each participating code point gains a 3-byte selector).
pub fn emoji_variation(text: &str, variant: EmojiVariant) -> Cow<'_, str> {
    let Some(vs) = variant.variation() else {
        return Cow::Borrowed(text);
    };
    match expand(text, vs) {
        Some((expanded, _)) => Cow::Owned(expanded),
        None => Cow::Borrowed(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FontContext, FontId};

    #[test]
    fn table_is_sorted_and_marks_the_expected_code_points() {
        for w in PARTICIPATING.windows(2) {
            assert!(w[0].1 < w[1].0, "{w:?}");
        }
        for c in [
            '\u{2764}',
            '\u{2665}',
            '#',
            '*',
            '0',
            '9',
            '\u{a9}',
            '\u{203c}',
            '\u{1f6f3}',
        ] {
            assert!(is_emoji_presentation_participating(c), "U+{:04X}", c as u32);
        }
        for c in [
            'a',
            ' ',
            '\u{2026}',
            '\u{2022}',
            '\u{2010}',
            '\u{2765}',
            '\u{1f6f4}',
            '\u{fe0f}',
        ] {
            assert!(
                !is_emoji_presentation_participating(c),
                "U+{:04X}",
                c as u32
            );
        }
    }

    #[test]
    fn text_and_emoji_append_their_selector_and_others_do_not() {
        assert_eq!(
            emoji_variation("\u{2764}", EmojiVariant::Text),
            "\u{2764}\u{fe0e}"
        );
        assert_eq!(
            emoji_variation("\u{2764}", EmojiVariant::Emoji),
            "\u{2764}\u{fe0f}"
        );
        assert_eq!(
            emoji_variation("\u{2764}", EmojiVariant::Normal),
            "\u{2764}"
        );
        assert_eq!(
            emoji_variation("\u{2764}", EmojiVariant::Unicode),
            "\u{2764}"
        );
        // Participating code points include digits and `#`; other characters are untouched.
        assert_eq!(
            emoji_variation("a1\u{2764}\u{2026}", EmojiVariant::Emoji),
            "a1\u{fe0f}\u{2764}\u{fe0f}\u{2026}"
        );
        assert_eq!(emoji_variation("abc", EmojiVariant::Text), "abc");
        assert_eq!(emoji_variation("abc", EmojiVariant::Emoji), "abc");
    }

    #[test]
    fn an_existing_variation_selector_wins() {
        // A selector already in the text is never doubled, whatever the variant asks for.
        for variant in [EmojiVariant::Text, EmojiVariant::Emoji] {
            assert_eq!(
                emoji_variation("\u{2764}\u{fe0e}", variant),
                "\u{2764}\u{fe0e}"
            );
            assert_eq!(
                emoji_variation("\u{2764}\u{fe0f}", variant),
                "\u{2764}\u{fe0f}"
            );
            // Other variation selectors count as one too (they are left as they are).
            assert_eq!(
                emoji_variation("\u{2764}\u{fe00}", variant),
                "\u{2764}\u{fe00}"
            );
        }
        assert_eq!(
            emoji_variation("\u{2764}\u{fe0e}\u{2764}", EmojiVariant::Emoji),
            "\u{2764}\u{fe0e}\u{2764}\u{fe0f}"
        );
    }

    #[test]
    fn the_face_picked_for_u2764_follows_the_variant() {
        let ctx = FontContext::with_bundled_fonts();
        let mono = FontId(3);
        // DejaVu Sans Mono has U+2764 but neither selector; DejaVu Sans has all three. With
        // `text` / `emoji` the selector is appended before fallback, so the sans face (which
        // has the selector) is picked over the requested monospace one.
        for (variant, want) in [
            (EmojiVariant::Normal, mono),
            (EmojiVariant::Unicode, mono),
            (EmojiVariant::Text, FontId(0)),
            (EmojiVariant::Emoji, FontId(0)),
        ] {
            let run = ctx.shape_features_emoji(mono, 20.0, "\u{2764}", false, &[], variant);
            assert!(!run.glyphs.is_empty(), "{variant:?}");
            assert!(
                run.glyphs.iter().all(|g| g.font == want),
                "{variant:?}: {:?}",
                run.glyphs
            );
            assert!(
                run.glyphs.iter().all(|g| g.glyph_id != 0),
                "{variant:?} draws tofu"
            );
            // The cluster offset stays the offset in the original text.
            assert!(
                run.glyphs.iter().all(|g| g.cluster == 0),
                "{variant:?}: {:?}",
                run.glyphs
            );
        }
        // An explicit selector in the text overrides the variant: VS15 is kept under `emoji`.
        let explicit = ctx.shape_features_emoji(
            mono,
            20.0,
            "\u{2764}\u{fe0e}",
            false,
            &[],
            EmojiVariant::Emoji,
        );
        let want = ctx.shape_features(mono, 20.0, "\u{2764}\u{fe0e}", false, &[]);
        assert_eq!(explicit.glyphs, want.glyphs);
    }

    #[test]
    fn shaping_with_a_variant_keeps_width_and_cluster_offsets() {
        let ctx = FontContext::with_bundled_fonts();
        let mono = FontId(3);
        let run =
            ctx.shape_features_emoji(mono, 20.0, "a\u{2764}b", false, &[], EmojiVariant::Emoji);
        let manual = ctx.shape_features(mono, 20.0, "a\u{2764}\u{fe0f}b", false, &[]);
        assert!((run.width - manual.width).abs() < 0.01);
        assert_eq!(run.glyphs.len(), manual.glyphs.len());
        // `a` at 0, U+2764 at 1 (3 bytes), `b` at 4 in the original text (5 in the expanded one).
        let clusters: Vec<u32> = run.glyphs.iter().map(|g| g.cluster).collect();
        assert!(
            clusters.iter().all(|&c| matches!(c, 0 | 1 | 4)),
            "{clusters:?}"
        );
        assert_eq!(
            ctx.shape_features_emoji(mono, 20.0, "", false, &[], EmojiVariant::Text)
                .glyphs
                .len(),
            0
        );
    }

    #[test]
    fn many_emoji_shape_in_linear_time_and_keep_bounded_output() {
        let ctx = FontContext::with_bundled_fonts();
        let text = "\u{2764}".repeat(20_000);
        // Output is at most 4 times the input.
        let expanded = emoji_variation(&text, EmojiVariant::Emoji);
        assert_eq!(expanded.len(), text.len() + 3 * 20_000);
        let start = std::time::Instant::now();
        let run = ctx.shape_features_emoji(FontId(3), 16.0, &text, false, &[], EmojiVariant::Emoji);
        // At most two glyphs per code point of the original text: the base and a zero-width
        // selector glyph.
        assert!(
            run.glyphs.len() >= 20_000 && run.glyphs.len() <= 40_000,
            "{}",
            run.glyphs.len()
        );
        // The selectors add no width: the run is 20 000 single hearts wide.
        let single =
            ctx.shape_features_emoji(FontId(3), 16.0, "\u{2764}", false, &[], EmojiVariant::Emoji);
        assert!(
            (run.width - 20_000.0 * single.width).abs() < 0.5,
            "{} {}",
            run.width,
            20_000.0 * single.width
        );
        assert!(
            run.glyphs
                .iter()
                .all(|g| g.cluster % 3 == 0 && (g.cluster as usize) < text.len()),
            "clusters map back into the original text"
        );
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "{:?}",
            start.elapsed()
        );
    }
}

#[test]
fn explicit_modifier_sequences_keep_their_cluster() {
    for mode in [EmojiVariant::Emoji, EmojiVariant::Text] {
        assert_eq!(emoji_variation("👍🏾☝🏻", mode), "👍🏾☝🏻");
    }
    assert_eq!(emoji_variation("👍🏾❤", EmojiVariant::Emoji), "👍🏾❤️");
}
