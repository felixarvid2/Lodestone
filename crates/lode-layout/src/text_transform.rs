//! The character mappings of `text-transform` beyond the Unicode case mappings of `char`: the
//! `full-width` and `full-size-kana` keywords (CSS Text 3 §2.1) and the language tailorings that
//! are implemented (Greek upper-casing without tonos, CLDR `el-Upper`; titlecase of the ligature
//! and digraph letters that `char::to_uppercase` would upper-case as a whole).

/// Halfwidth and other narrow forms and the wide characters they become (`<narrow>`
/// decompositions of the Halfwidth and Fullwidth Forms block: halfwidth katakana, punctuation,
/// Hangul and symbols).
const NARROW_TO_WIDE: &[(char, char)] = &[
    ('\u{FF61}', '\u{3002}'),
    ('\u{FF62}', '\u{300C}'),
    ('\u{FF63}', '\u{300D}'),
    ('\u{FF64}', '\u{3001}'),
    ('\u{FF65}', '\u{30FB}'),
    ('\u{FF66}', '\u{30F2}'),
    ('\u{FF67}', '\u{30A1}'),
    ('\u{FF68}', '\u{30A3}'),
    ('\u{FF69}', '\u{30A5}'),
    ('\u{FF6A}', '\u{30A7}'),
    ('\u{FF6B}', '\u{30A9}'),
    ('\u{FF6C}', '\u{30E3}'),
    ('\u{FF6D}', '\u{30E5}'),
    ('\u{FF6E}', '\u{30E7}'),
    ('\u{FF6F}', '\u{30C3}'),
    ('\u{FF70}', '\u{30FC}'),
    ('\u{FF71}', '\u{30A2}'),
    ('\u{FF72}', '\u{30A4}'),
    ('\u{FF73}', '\u{30A6}'),
    ('\u{FF74}', '\u{30A8}'),
    ('\u{FF75}', '\u{30AA}'),
    ('\u{FF76}', '\u{30AB}'),
    ('\u{FF77}', '\u{30AD}'),
    ('\u{FF78}', '\u{30AF}'),
    ('\u{FF79}', '\u{30B1}'),
    ('\u{FF7A}', '\u{30B3}'),
    ('\u{FF7B}', '\u{30B5}'),
    ('\u{FF7C}', '\u{30B7}'),
    ('\u{FF7D}', '\u{30B9}'),
    ('\u{FF7E}', '\u{30BB}'),
    ('\u{FF7F}', '\u{30BD}'),
    ('\u{FF80}', '\u{30BF}'),
    ('\u{FF81}', '\u{30C1}'),
    ('\u{FF82}', '\u{30C4}'),
    ('\u{FF83}', '\u{30C6}'),
    ('\u{FF84}', '\u{30C8}'),
    ('\u{FF85}', '\u{30CA}'),
    ('\u{FF86}', '\u{30CB}'),
    ('\u{FF87}', '\u{30CC}'),
    ('\u{FF88}', '\u{30CD}'),
    ('\u{FF89}', '\u{30CE}'),
    ('\u{FF8A}', '\u{30CF}'),
    ('\u{FF8B}', '\u{30D2}'),
    ('\u{FF8C}', '\u{30D5}'),
    ('\u{FF8D}', '\u{30D8}'),
    ('\u{FF8E}', '\u{30DB}'),
    ('\u{FF8F}', '\u{30DE}'),
    ('\u{FF90}', '\u{30DF}'),
    ('\u{FF91}', '\u{30E0}'),
    ('\u{FF92}', '\u{30E1}'),
    ('\u{FF93}', '\u{30E2}'),
    ('\u{FF94}', '\u{30E4}'),
    ('\u{FF95}', '\u{30E6}'),
    ('\u{FF96}', '\u{30E8}'),
    ('\u{FF97}', '\u{30E9}'),
    ('\u{FF98}', '\u{30EA}'),
    ('\u{FF99}', '\u{30EB}'),
    ('\u{FF9A}', '\u{30EC}'),
    ('\u{FF9B}', '\u{30ED}'),
    ('\u{FF9C}', '\u{30EF}'),
    ('\u{FF9D}', '\u{30F3}'),
    ('\u{FF9E}', '\u{3099}'),
    ('\u{FF9F}', '\u{309A}'),
    ('\u{FFA0}', '\u{3164}'),
    ('\u{FFA1}', '\u{3131}'),
    ('\u{FFA2}', '\u{3132}'),
    ('\u{FFA3}', '\u{3133}'),
    ('\u{FFA4}', '\u{3134}'),
    ('\u{FFA5}', '\u{3135}'),
    ('\u{FFA6}', '\u{3136}'),
    ('\u{FFA7}', '\u{3137}'),
    ('\u{FFA8}', '\u{3138}'),
    ('\u{FFA9}', '\u{3139}'),
    ('\u{FFAA}', '\u{313A}'),
    ('\u{FFAB}', '\u{313B}'),
    ('\u{FFAC}', '\u{313C}'),
    ('\u{FFAD}', '\u{313D}'),
    ('\u{FFAE}', '\u{313E}'),
    ('\u{FFAF}', '\u{313F}'),
    ('\u{FFB0}', '\u{3140}'),
    ('\u{FFB1}', '\u{3141}'),
    ('\u{FFB2}', '\u{3142}'),
    ('\u{FFB3}', '\u{3143}'),
    ('\u{FFB4}', '\u{3144}'),
    ('\u{FFB5}', '\u{3145}'),
    ('\u{FFB6}', '\u{3146}'),
    ('\u{FFB7}', '\u{3147}'),
    ('\u{FFB8}', '\u{3148}'),
    ('\u{FFB9}', '\u{3149}'),
    ('\u{FFBA}', '\u{314A}'),
    ('\u{FFBB}', '\u{314B}'),
    ('\u{FFBC}', '\u{314C}'),
    ('\u{FFBD}', '\u{314D}'),
    ('\u{FFBE}', '\u{314E}'),
    ('\u{FFC2}', '\u{314F}'),
    ('\u{FFC3}', '\u{3150}'),
    ('\u{FFC4}', '\u{3151}'),
    ('\u{FFC5}', '\u{3152}'),
    ('\u{FFC6}', '\u{3153}'),
    ('\u{FFC7}', '\u{3154}'),
    ('\u{FFCA}', '\u{3155}'),
    ('\u{FFCB}', '\u{3156}'),
    ('\u{FFCC}', '\u{3157}'),
    ('\u{FFCD}', '\u{3158}'),
    ('\u{FFCE}', '\u{3159}'),
    ('\u{FFCF}', '\u{315A}'),
    ('\u{FFD2}', '\u{315B}'),
    ('\u{FFD3}', '\u{315C}'),
    ('\u{FFD4}', '\u{315D}'),
    ('\u{FFD5}', '\u{315E}'),
    ('\u{FFD6}', '\u{315F}'),
    ('\u{FFD7}', '\u{3160}'),
    ('\u{FFDA}', '\u{3161}'),
    ('\u{FFDB}', '\u{3162}'),
    ('\u{FFDC}', '\u{3163}'),
    ('\u{FFE8}', '\u{2502}'),
    ('\u{FFE9}', '\u{2190}'),
    ('\u{FFEA}', '\u{2191}'),
    ('\u{FFEB}', '\u{2192}'),
    ('\u{FFEC}', '\u{2193}'),
    ('\u{FFED}', '\u{25A0}'),
    ('\u{FFEE}', '\u{25CB}'),
];

/// Small kana and the full-size kana they become (hiragana, katakana, katakana phonetic
/// extensions and halfwidth katakana).
const SMALL_KANA: &[(char, char)] = &[
    ('\u{3041}', '\u{3042}'),
    ('\u{3043}', '\u{3044}'),
    ('\u{3045}', '\u{3046}'),
    ('\u{3047}', '\u{3048}'),
    ('\u{3049}', '\u{304A}'),
    ('\u{3063}', '\u{3064}'),
    ('\u{3083}', '\u{3084}'),
    ('\u{3085}', '\u{3086}'),
    ('\u{3087}', '\u{3088}'),
    ('\u{308E}', '\u{308F}'),
    ('\u{3095}', '\u{304B}'),
    ('\u{3096}', '\u{3051}'),
    ('\u{30A1}', '\u{30A2}'),
    ('\u{30A3}', '\u{30A4}'),
    ('\u{30A5}', '\u{30A6}'),
    ('\u{30A7}', '\u{30A8}'),
    ('\u{30A9}', '\u{30AA}'),
    ('\u{30C3}', '\u{30C4}'),
    ('\u{30E3}', '\u{30E4}'),
    ('\u{30E5}', '\u{30E6}'),
    ('\u{30E7}', '\u{30E8}'),
    ('\u{30EE}', '\u{30EF}'),
    ('\u{30F5}', '\u{30AB}'),
    ('\u{30F6}', '\u{30B1}'),
    ('\u{31F0}', '\u{30AF}'),
    ('\u{31F1}', '\u{30B7}'),
    ('\u{31F2}', '\u{30B9}'),
    ('\u{31F3}', '\u{30C8}'),
    ('\u{31F4}', '\u{30CC}'),
    ('\u{31F5}', '\u{30CF}'),
    ('\u{31F6}', '\u{30D2}'),
    ('\u{31F7}', '\u{30D5}'),
    ('\u{31F8}', '\u{30D8}'),
    ('\u{31F9}', '\u{30DB}'),
    ('\u{31FA}', '\u{30E0}'),
    ('\u{31FB}', '\u{30E9}'),
    ('\u{31FC}', '\u{30EA}'),
    ('\u{31FD}', '\u{30EB}'),
    ('\u{31FE}', '\u{30EC}'),
    ('\u{31FF}', '\u{30ED}'),
    ('\u{FF67}', '\u{FF71}'),
    ('\u{FF68}', '\u{FF72}'),
    ('\u{FF69}', '\u{FF73}'),
    ('\u{FF6A}', '\u{FF74}'),
    ('\u{FF6B}', '\u{FF75}'),
    ('\u{FF6C}', '\u{FF94}'),
    ('\u{FF6D}', '\u{FF95}'),
    ('\u{FF6E}', '\u{FF96}'),
    ('\u{FF6F}', '\u{FF82}'),
];

/// `text-transform: full-width`: ASCII `!`..`~` become the fullwidth forms U+FF01..U+FF5E, the
/// space becomes U+3000, the cent, pound, yen, not, macron and broken bar signs their fullwidth
/// forms and narrow forms their wide counterparts. Everything else is unchanged.
pub(crate) fn full_width(c: char) -> char {
    match c {
        ' ' => '\u{3000}',
        '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
        '\u{A2}' => '\u{FFE0}',
        '\u{A3}' => '\u{FFE1}',
        '\u{AC}' => '\u{FFE2}',
        '\u{AF}' => '\u{FFE3}',
        '\u{A6}' => '\u{FFE4}',
        '\u{A5}' => '\u{FFE5}',
        '\u{FF61}'..='\u{FFEE}' => lookup(NARROW_TO_WIDE, c),
        _ => c,
    }
}

/// `text-transform: full-size-kana`: small kana become the full-size kana.
pub(crate) fn full_size_kana(c: char) -> char {
    match c {
        '\u{3041}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF67}'..='\u{FF6F}' => {
            lookup(SMALL_KANA, c)
        }
        _ => c,
    }
}

fn lookup(table: &[(char, char)], c: char) -> char {
    table
        .binary_search_by_key(&c, |&(from, _)| from)
        .map_or(c, |i| table[i].1)
}

/// The titlecase mapping of `c` where it differs from the uppercase one (UnicodeData and
/// SpecialCasing): the digraph letters (`ǆ` becomes `ǅ`), the Latin and Armenian ligatures (`ﬁ`
/// becomes `Fi`) and the German sharp s (`Ss`). `None` when the uppercase mapping is the
/// titlecase one.
pub(crate) fn titlecase_special(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{1C4}'..='\u{1C6}' => "\u{1C5}",
        '\u{1C7}'..='\u{1C9}' => "\u{1C8}",
        '\u{1CA}'..='\u{1CC}' => "\u{1CB}",
        '\u{1F1}'..='\u{1F3}' => "\u{1F2}",
        '\u{DF}' => "Ss",
        '\u{FB00}' => "Ff",
        '\u{FB01}' => "Fi",
        '\u{FB02}' => "Fl",
        '\u{FB03}' => "Ffi",
        '\u{FB04}' => "Ffl",
        '\u{FB05}' | '\u{FB06}' => "St",
        '\u{FB13}' => "\u{544}\u{576}",
        '\u{FB14}' => "\u{544}\u{565}",
        '\u{FB15}' => "\u{544}\u{56B}",
        '\u{FB16}' => "\u{54E}\u{576}",
        '\u{FB17}' => "\u{544}\u{56D}",
        '\u{587}' => "\u{535}\u{582}",
        _ => return None,
    })
}

/// The Greek upper-casing of `c` with the tonos removed, as the CLDR `el-Upper` rules do, for text
/// in Greek: `None` when `c` has no such mapping. `ΐ` and `ΰ` keep their dialytika (`Ϊ`, `Ϋ`).
pub(crate) fn greek_upper(c: char) -> Option<char> {
    Some(match c {
        '\u{386}' | '\u{3AC}' => '\u{391}',
        '\u{388}' | '\u{3AD}' => '\u{395}',
        '\u{389}' | '\u{3AE}' => '\u{397}',
        '\u{38A}' | '\u{3AF}' => '\u{399}',
        '\u{38C}' | '\u{3CC}' => '\u{39F}',
        '\u{38E}' | '\u{3CD}' => '\u{3A5}',
        '\u{38F}' | '\u{3CE}' => '\u{3A9}',
        '\u{390}' => '\u{3AA}',
        '\u{3B0}' => '\u{3AB}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted_for_binary_search() {
        for table in [NARROW_TO_WIDE, SMALL_KANA] {
            assert!(table.windows(2).all(|w| w[0].0 < w[1].0));
        }
    }

    #[test]
    fn full_width_maps_ascii_symbols_and_narrow_forms() {
        assert_eq!(full_width('A'), '\u{FF21}');
        assert_eq!(full_width('~'), '\u{FF5E}');
        assert_eq!(full_width(' '), '\u{3000}');
        assert_eq!(full_width('\u{A5}'), '\u{FFE5}');
        assert_eq!(full_width('\u{FF71}'), '\u{30A2}');
        assert_eq!(full_width('\u{FFA1}'), '\u{3131}');
        assert_eq!(full_width('\u{FFE9}'), '\u{2190}');
        // Already wide, other scripts and controls are left alone.
        assert_eq!(full_width('\u{FF21}'), '\u{FF21}');
        assert_eq!(full_width('\u{E9}'), '\u{E9}');
        assert_eq!(full_width('\u{7F}'), '\u{7F}');
    }

    #[test]
    fn full_size_kana_maps_small_kana_only() {
        assert_eq!(full_size_kana('\u{3041}'), '\u{3042}');
        assert_eq!(full_size_kana('\u{3063}'), '\u{3064}');
        assert_eq!(full_size_kana('\u{3095}'), '\u{304B}');
        assert_eq!(full_size_kana('\u{30F6}'), '\u{30B1}');
        assert_eq!(full_size_kana('\u{31F0}'), '\u{30AF}');
        assert_eq!(full_size_kana('\u{FF6F}'), '\u{FF82}');
        assert_eq!(full_size_kana('\u{3042}'), '\u{3042}');
        assert_eq!(full_size_kana('a'), 'a');
    }

    #[test]
    fn titlecase_differs_from_uppercase_for_ligatures_and_digraphs() {
        assert_eq!(titlecase_special('\u{FB01}'), Some("Fi"));
        assert_eq!(titlecase_special('\u{1C6}'), Some("\u{1C5}"));
        assert_eq!(titlecase_special('\u{DF}'), Some("Ss"));
        assert_eq!(titlecase_special('a'), None);
    }

    #[test]
    fn greek_upper_removes_tonos() {
        assert_eq!(greek_upper('\u{3AC}'), Some('\u{391}'));
        assert_eq!(greek_upper('\u{386}'), Some('\u{391}'));
        assert_eq!(greek_upper('\u{390}'), Some('\u{3AA}'));
        assert_eq!(greek_upper('\u{3B1}'), None);
    }
}
