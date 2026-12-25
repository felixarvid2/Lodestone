//! CSS Counter Styles 3: the algorithms, the predefined styles and the `@counter-style` rule.

use lode_css::{
    CounterStyles, ListStyleType, MAX_COUNTER_STYLE_RULES, MAX_COUNTER_SYMBOLS, MAX_PAD, Origin,
    Viewport, builtin_counter_style_names, builtin_counter_style_rules, parse_stylesheet,
};

/// The counter styles of one author sheet (over the predefined ones).
fn styles(css: &str) -> CounterStyles {
    let sheet = parse_stylesheet(css, Origin::Author);
    CounterStyles::from_sheets(&[&sheet], Viewport::default())
}

fn f(s: &CounterStyles, name: &str, n: i32) -> String {
    s.format(name, n)
}

fn builtin() -> CounterStyles {
    CounterStyles::default()
}

#[test]
fn the_predefined_styles_cover_the_spec_list() {
    let names = builtin_counter_style_names();
    for n in [
        "decimal",
        "decimal-leading-zero",
        "arabic-indic",
        "armenian",
        "upper-armenian",
        "lower-armenian",
        "bengali",
        "cambodian",
        "khmer",
        "cjk-decimal",
        "ethiopic-numeric",
        "devanagari",
        "georgian",
        "gujarati",
        "gurmukhi",
        "hebrew",
        "kannada",
        "lao",
        "malayalam",
        "mongolian",
        "myanmar",
        "oriya",
        "persian",
        "lower-roman",
        "upper-roman",
        "tamil",
        "telugu",
        "thai",
        "tibetan",
        "lower-alpha",
        "lower-latin",
        "upper-alpha",
        "upper-latin",
        "lower-greek",
        "hiragana",
        "hiragana-iroha",
        "katakana",
        "katakana-iroha",
        "disc",
        "circle",
        "square",
        "disclosure-open",
        "disclosure-closed",
        "cjk-earthly-branch",
        "cjk-heavenly-stem",
        "japanese-informal",
        "japanese-formal",
        "korean-hangul-formal",
        "korean-hanja-informal",
        "korean-hanja-formal",
        "simp-chinese-informal",
        "simp-chinese-formal",
        "trad-chinese-informal",
        "trad-chinese-formal",
        "japanese",
        "korean-hangul",
        "korean-hanja",
        "simp-chinese",
        "trad-chinese",
        "cjk-ideographic",
    ] {
        assert!(names.iter().any(|x| &**x == n), "{n} is predefined");
    }
    assert_eq!(names.len(), builtin_counter_style_rules().len());
    let b = builtin();
    assert!(b.is_defined("ethiopic-numeric"));
    assert_eq!(f(&b, "ethiopic-numeric", 12), "፲፪");
}

#[test]
fn ethiopic_numeric_style() {
    let b = builtin();
    // Across 1, 10, 100 and 10000, including the spec's own examples (§7.2) and the group
    // separators of zero groups.
    for (n, want) in [
        (1, "፩"),
        (2, "፪"),
        (9, "፱"),
        (10, "፲"),
        (11, "፲፩"),
        (19, "፲፱"),
        (20, "፳"),
        (21, "፳፩"),
        (99, "፺፱"),
        (100, "፻"),
        (101, "፻፩"),
        (110, "፻፲"),
        (111, "፻፲፩"),
        (199, "፻፺፱"),
        (200, "፪፻"),
        (1000, "፲፻"),
        (1001, "፲፻፩"),
        (1010, "፲፻፲"),
        (1011, "፲፻፲፩"),
        (1999, "፲፱፻፺፱"),
        (2000, "፳፻"),
        (9999, "፺፱፻፺፱"),
        (10000, "፼"),
        (10001, "፼፩"),
        (10010, "፼፲"),
        (10100, "፼፻"),
        (11000, "፼፲፻"),
        (100000, "፲፼"),
        (1000000, "፻፼"),
        (999999999, "፱፼፺፱፻፺፱፼፺፱፻፺፱"),
        (78010092, "፸፰፻፩፼፺፪"),
        (i32::MAX, "፳፩፼፵፯፻፵፰፼፴፮፻፵፯"),
        // The range is 1 to infinity: zero and negatives use the decimal fallback.
        (0, "0"),
        (-1, "-1"),
        (-10000, "-10000"),
        (i32::MIN, "-2147483648"),
    ] {
        assert_eq!(f(&b, "ethiopic-numeric", n), want, "ethiopic {n}");
    }
    // The suffix is "/ " (U+002F SPACE); counter() shows only the representation.
    let m = |n| b.marker_text(&ListStyleType::Named("ethiopic-numeric".into()), n);
    assert_eq!(m(1), "፩/ ");
    assert_eq!(m(100), "፻/ ");
    assert_eq!(
        b.counter_text(&ListStyleType::Named("ethiopic-numeric".into()), 12),
        "፲፪"
    );
    // An author rule can extend it and inherit its algorithm.
    let s = styles(
        "@counter-style mine { system: extends ethiopic-numeric; prefix: '('; suffix: ')' }",
    );
    assert_eq!(
        s.marker_text(&ListStyleType::Named("mine".into()), 12),
        "(፲፪)"
    );
    // The output is bounded for every value.
    for n in [
        i32::MIN,
        -1,
        0,
        1,
        2,
        99,
        100,
        9999,
        10000,
        99_999_999,
        i32::MAX,
    ] {
        assert!(f(&b, "ethiopic-numeric", n).chars().count() <= 15);
    }
    // Author rules cannot select the custom algorithm.
    let sheet = parse_stylesheet(
        "@counter-style x { system: ethiopic-numeric; symbols: x }",
        Origin::Author,
    );
    let s = CounterStyles::from_sheets(&[&sheet], Viewport::default());
    assert_eq!(f(&s, "x", 2), "xx");
}

#[test]
fn predefined_digit_sets_start_at_the_right_code_points() {
    let b = builtin();
    for (name, zero) in [
        ("decimal", 0x30u32),
        ("arabic-indic", 0x660),
        ("persian", 0x6F0),
        ("bengali", 0x9E6),
        ("devanagari", 0x966),
        ("gujarati", 0xAE6),
        ("gurmukhi", 0xA66),
        ("kannada", 0xCE6),
        ("malayalam", 0xD66),
        ("oriya", 0xB66),
        ("tamil", 0xBE6),
        ("telugu", 0xC66),
        ("thai", 0xE50),
        ("lao", 0xED0),
        ("tibetan", 0xF20),
        ("myanmar", 0x1040),
        ("khmer", 0x17E0),
        ("cambodian", 0x17E0),
        ("mongolian", 0x1810),
    ] {
        let want: String = (0..10).map(|d| char::from_u32(zero + d).unwrap()).collect();
        let got: String = (0..10).map(|d| f(&b, name, d)).collect();
        assert_eq!(got, want, "{name}");
        // Positional: 10 is "1" then the zero digit.
        let ten: Vec<char> = f(&b, name, 10).chars().collect();
        assert_eq!(
            ten,
            vec![
                char::from_u32(zero + 1).unwrap(),
                char::from_u32(zero).unwrap()
            ],
            "{name}"
        );
    }
    assert_eq!(f(&b, "cjk-decimal", 105), "一〇五");
    assert_eq!(f(&b, "cjk-decimal", 0), "〇");
    // `cjk-decimal` starts at 0: negative numbers use the decimal fallback.
    assert_eq!(f(&b, "cjk-decimal", -3), "-3");
}

#[test]
fn alphabetic_styles() {
    let b = builtin();
    assert_eq!(f(&b, "lower-alpha", 1), "a");
    assert_eq!(f(&b, "lower-alpha", 26), "z");
    assert_eq!(f(&b, "lower-alpha", 27), "aa");
    assert_eq!(f(&b, "lower-alpha", 702), "zz");
    assert_eq!(f(&b, "lower-alpha", 703), "aaa");
    assert_eq!(f(&b, "lower-latin", 28), "ab");
    assert_eq!(f(&b, "upper-latin", 28), "AB");
    // Outside 1..: the fallback, decimal.
    assert_eq!(f(&b, "lower-alpha", 0), "0");
    assert_eq!(f(&b, "upper-alpha", -4), "-4");
    assert_eq!(f(&b, "lower-greek", 1), "α");
    assert_eq!(f(&b, "lower-greek", 24), "ω");
    assert_eq!(f(&b, "lower-greek", 25), "αα");
    assert_eq!(f(&b, "hiragana", 1), "あ");
    assert_eq!(f(&b, "hiragana", 48), "ん");
    assert_eq!(f(&b, "hiragana", 49), "ああ");
    assert_eq!(f(&b, "katakana", 2), "イ");
    assert_eq!(f(&b, "hiragana-iroha", 1), "い");
    assert_eq!(f(&b, "katakana-iroha", 47), "ス");
    assert_eq!(f(&b, "katakana-iroha", 48), "イイ");
    // The symbol sets have the sizes the spec gives.
    let rules = builtin_counter_style_rules();
    let n = |name: &str| {
        rules
            .iter()
            .find(|r| &*r.name == name)
            .and_then(|r| r.symbols.as_ref())
            .map(Vec::len)
    };
    assert_eq!(n("hiragana"), Some(48));
    assert_eq!(n("katakana"), Some(48));
    assert_eq!(n("hiragana-iroha"), Some(47));
    assert_eq!(n("katakana-iroha"), Some(47));
    assert_eq!(n("lower-greek"), Some(24));
}

#[test]
fn additive_predefined_styles() {
    let b = builtin();
    assert_eq!(f(&b, "lower-roman", 1999), "mcmxcix");
    assert_eq!(f(&b, "upper-roman", 1999), "MCMXCIX");
    assert_eq!(f(&b, "upper-roman", 3999), "MMMCMXCIX");
    assert_eq!(f(&b, "upper-roman", 4), "IV");
    // Range 1..3999.
    assert_eq!(f(&b, "upper-roman", 0), "0");
    assert_eq!(f(&b, "upper-roman", 4000), "4000");
    assert_eq!(f(&b, "lower-roman", -5), "-5");
    assert_eq!(f(&b, "lower-roman", i32::MAX), i32::MAX.to_string());
    // Armenian: 1..9999.
    assert_eq!(f(&b, "armenian", 1), "Ա");
    assert_eq!(f(&b, "armenian", 14), "ԺԴ");
    assert_eq!(f(&b, "upper-armenian", 1994), "ՌՋՂԴ");
    assert_eq!(f(&b, "lower-armenian", 14), "ժդ");
    assert_eq!(f(&b, "armenian", 10000), "10000");
    // Georgian: 1..19999.
    assert_eq!(f(&b, "georgian", 1), "ა");
    assert_eq!(f(&b, "georgian", 10000), "ჵ");
    assert_eq!(f(&b, "georgian", 20000), "20000");
    // Hebrew: 15 is 9 + 6 written as טו (no gershayim), thousands carry a geresh.
    assert_eq!(f(&b, "hebrew", 1), "א");
    assert_eq!(f(&b, "hebrew", 15), "טו");
    assert_eq!(f(&b, "hebrew", 16), "טז");
    assert_eq!(f(&b, "hebrew", 400), "ת");
    assert_eq!(f(&b, "hebrew", 5784), "ה׳תשפד");
    assert_eq!(f(&b, "hebrew", 11000), "11000");
}

#[test]
fn complex_japanese_styles() {
    let b = builtin();
    let informal = [
        (0, "〇"),
        (10, "十"),
        (11, "十一"),
        (19, "十九"),
        (100, "百"),
        (110, "百十"),
        (1000, "千"),
        (1010, "千十"),
        (1100, "千百"),
        (9999, "九千九百九十九"),
        (10000, "一万"),
        (10001, "一万一"),
        (10010, "一万十"),
        (10100, "一万百"),
        (11000, "一万千"),
        (12345, "一万二千三百四十五"),
        (99999, "九万九千九百九十九"),
        (1_000_000, "百万"),
        (100_000_000, "一億"),
        (100_000_001, "一億一"),
        (100_100_000, "一億十万"),
        (110_000_000, "一億千万"),
        (123_456_789, "一億二千三百四十五万六千七百八十九"),
        (1_000_000_000, "十億"),
        (i32::MAX, "二十一億四千七百四十八万三千六百四十七"),
        (-1, "マイナス一"),
        (-12345, "マイナス一万二千三百四十五"),
        (i32::MIN, "マイナス二十一億四千七百四十八万三千六百四十八"),
    ];
    for (n, want) in informal {
        assert_eq!(f(&b, "japanese-informal", n), want, "informal {n}");
        assert_eq!(f(&b, "japanese", n), want, "japanese {n}");
    }
    let formal = [
        (0, "零"),
        (10, "壱拾"),
        (11, "壱拾壱"),
        (19, "壱拾九"),
        (100, "壱百"),
        (110, "壱百壱拾"),
        (1000, "壱阡"),
        (1100, "壱阡壱百"),
        (9999, "九阡九百九拾九"),
        (10000, "壱萬"),
        (12345, "壱萬弐阡参百四拾伍"),
        (1_000_000_000, "壱拾億"),
        (-12345, "マイナス壱萬弐阡参百四拾伍"),
    ];
    for (n, want) in formal {
        assert_eq!(f(&b, "japanese-formal", n), want, "formal {n}");
    }
}

#[test]
fn complex_korean_styles() {
    let b = builtin();
    for (n, want) in [
        (0, "영"),
        (10, "일십"),
        (11, "일십일"),
        (100, "일백"),
        (1000, "일천"),
        (9999, "구천구백구십구"),
        (10000, "일만"),
        (10001, "일만 일"),
        (12345, "일만 이천삼백사십오"),
        (99_999, "구만 구천구백구십구"),
        (100_000_000, "일억"),
        (100_000_001, "일억 일"),
        (123_456_789, "일억 이천삼백사십오만 육천칠백팔십구"),
        (1_000_000_000, "일십억"),
        (-1, "마이너스 일"),
        (-12345, "마이너스 일만 이천삼백사십오"),
    ] {
        assert_eq!(f(&b, "korean-hangul-formal", n), want, "hangul {n}");
        assert_eq!(f(&b, "korean-hangul", n), want, "korean-hangul {n}");
    }
    for (n, want) in [
        (0, "零"),
        (10, "十"),
        (100, "百"),
        (1100, "千百"),
        (9999, "九千九百九十九"),
        (10000, "萬"),
        (10001, "萬 一"),
        (12345, "萬 二千三百四十五"),
        (99_999, "九萬 九千九百九十九"),
        (100_000_000, "一億"),
        (100_000_001, "一億 一"),
        (100_010_000, "一億 萬"),
        (123_456_789, "一億 二千三百四十五萬 六千七百八十九"),
        (1_000_000_000, "十億"),
        (-10000, "마이너스 萬"),
        (-12345, "마이너스 萬 二千三百四十五"),
    ] {
        assert_eq!(f(&b, "korean-hanja-informal", n), want, "hanja {n}");
        assert_eq!(f(&b, "korean-hanja", n), want, "korean-hanja {n}");
    }
    for (n, want) in [
        (0, "零"),
        (10, "壹拾"),
        (110, "壹百壹拾"),
        (1100, "壹仟壹百"),
        (9999, "九仟九百九拾九"),
        (10000, "壹萬"),
        (10001, "壹萬 壹"),
        (12345, "壹萬 貳仟參百四拾五"),
        (123_456_789, "壹億 貳仟參百四拾五萬 六仟七百八拾九"),
        (1_000_000_000, "壹拾億"),
        (-12345, "마이너스 壹萬 貳仟參百四拾五"),
    ] {
        assert_eq!(f(&b, "korean-hanja-formal", n), want, "formal {n}");
    }
}

#[test]
fn complex_chinese_styles() {
    let b = builtin();
    for (n, want) in [
        (0, "零"),
        (10, "十"),
        (11, "十一"),
        (19, "十九"),
        (20, "二十"),
        (100, "一百"),
        (101, "一百零一"),
        (110, "一百一十"),
        (1000, "一千"),
        (1001, "一千零一"),
        (1010, "一千零一十"),
        (1100, "一千一百"),
        (6001, "六千零一"),
        (9999, "九千九百九十九"),
        (10000, "一万"),
        (10001, "一万零一"),
        (10010, "一万零十"),
        (10100, "一万零一百"),
        (11000, "一万一千"),
        (12345, "一万二千三百四十五"),
        (1_000_000, "一百万"),
        (100_000_000, "一亿"),
        (100_000_001, "一亿零一"),
        (100_100_000, "一亿零十万"),
        (110_000_000, "一亿一千万"),
        (1_000_000_000, "十亿"),
        (-1, "负一"),
        (-12345, "负一万二千三百四十五"),
    ] {
        assert_eq!(f(&b, "simp-chinese-informal", n), want, "simp {n}");
        assert_eq!(f(&b, "simp-chinese", n), want, "simp alias {n}");
    }
    for (n, want) in [
        (10, "壹拾"),
        (11, "壹拾壹"),
        (19, "壹拾玖"),
        (100, "壹佰"),
        (101, "壹佰零壹"),
        (1010, "壹仟零壹拾"),
        (6001, "陆仟零壹"),
        (9999, "玖仟玖佰玖拾玖"),
        (10000, "壹万"),
        (10001, "壹万零壹"),
        (10010, "壹万零壹拾"),
        (100_100_000, "壹亿零壹拾万"),
        (123_456_789, "壹亿贰仟叁佰肆拾伍万陆仟柒佰捌拾玖"),
        (1_000_000_000, "壹拾亿"),
        (-1, "负壹"),
    ] {
        assert_eq!(f(&b, "simp-chinese-formal", n), want, "simp formal {n}");
    }
    for (n, want) in [
        (0, "零"),
        (10, "十"),
        (101, "一百零一"),
        (1010, "一千零一十"),
        (6001, "六千零一"),
        (10000, "一萬"),
        (10001, "一萬零一"),
        (10010, "一萬零十"),
        (100_000_000, "一億"),
        (100_000_001, "一億零一"),
        (100_100_000, "一億零十萬"),
        (110_000_000, "一億一千萬"),
        (1_000_000_000, "十億"),
        (-1, "負一"),
    ] {
        assert_eq!(f(&b, "trad-chinese-informal", n), want, "trad {n}");
        assert_eq!(f(&b, "trad-chinese", n), want, "trad alias {n}");
        assert_eq!(f(&b, "cjk-ideographic", n), want, "ideographic {n}");
    }
    for (n, want) in [
        (10, "壹拾"),
        (6001, "陸仟零壹"),
        (9999, "玖仟玖佰玖拾玖"),
        (10000, "壹萬"),
        (10001, "壹萬零壹"),
        (10010, "壹萬零壹拾"),
        (12345, "壹萬貳仟參佰肆拾伍"),
        (100_100_000, "壹億零壹拾萬"),
        (1_000_000_000, "壹拾億"),
        (-1, "負壹"),
    ] {
        assert_eq!(f(&b, "trad-chinese-formal", n), want, "trad formal {n}");
    }
}

#[test]
fn complex_styles_markers_extends_and_aliases() {
    let b = builtin();
    let m = |name: &str, n| b.marker_text(&ListStyleType::Named(name.into()), n);
    // The suffix is the style's own: `、` for Japanese and Chinese, `, ` for Korean.
    assert_eq!(m("japanese-informal", 10), "十、");
    assert_eq!(m("japanese-formal", 10), "壱拾、");
    assert_eq!(m("simp-chinese-informal", 10), "十、");
    assert_eq!(m("trad-chinese-formal", 10), "壹拾、");
    assert_eq!(m("korean-hangul-formal", 10), "일십, ");
    assert_eq!(m("korean-hanja-informal", 10000), "萬, ");
    assert_eq!(m("korean-hanja-formal", 10), "壹拾, ");
    assert_eq!(
        b.counter_text(&ListStyleType::Named("simp-chinese-informal".into()), 10),
        "十"
    );
    // An author rule can extend a complex style, keeping its algorithm and descriptors.
    let s = styles(
        "@counter-style mine { system: extends japanese-informal; suffix: '!'; }
         @counter-style small { system: extends simp-chinese-informal; range: -5 5;
             negative: '<' '>'; }",
    );
    assert_eq!(f(&s, "mine", 1100), "千百");
    assert_eq!(
        s.marker_text(&ListStyleType::Named("mine".into()), 1100),
        "千百!"
    );
    assert_eq!(f(&s, "small", 4), "四");
    assert_eq!(f(&s, "small", -3), "<三>");
    // Outside the extended range the style's fallback is cjk-decimal.
    assert_eq!(f(&s, "small", 6), "六");
    assert_eq!(f(&s, "small", -6), "-6");
    // Author rules cannot select the complex system itself: the descriptor is dropped and the
    // rule keeps the default symbolic system.
    let sheet = parse_stylesheet(
        "@counter-style x { system: complex; symbols: x }",
        Origin::Author,
    );
    assert_eq!(sheet.counter_style_count(), 1);
    let s = CounterStyles::from_sheets(&[&sheet], Viewport::default());
    assert_eq!(f(&s, "x", 2), "xx");
    // Every complex style and alias is bounded for extreme i32 values.
    for name in [
        "japanese-informal",
        "japanese-formal",
        "korean-hangul-formal",
        "korean-hanja-informal",
        "korean-hanja-formal",
        "simp-chinese-informal",
        "simp-chinese-formal",
        "trad-chinese-informal",
        "trad-chinese-formal",
        "japanese",
        "korean-hangul",
        "korean-hanja",
        "simp-chinese",
        "trad-chinese",
        "cjk-ideographic",
    ] {
        for n in [i32::MIN, -1, 0, 1, 9999, 10000, i32::MAX] {
            let s = f(&b, name, n);
            assert!(!s.is_empty(), "{name} {n}");
            assert!(s.chars().count() < 64, "{name} {n}: {s}");
        }
    }
}

#[test]
fn fixed_and_cyclic_predefined_styles() {
    let b = builtin();
    assert_eq!(f(&b, "cjk-earthly-branch", 1), "子");
    assert_eq!(f(&b, "cjk-earthly-branch", 12), "亥");
    // Out of the 12 symbols: the default fallback, decimal (§6.4 names none).
    assert_eq!(f(&b, "cjk-earthly-branch", 13), "13");
    assert_eq!(f(&b, "cjk-heavenly-stem", 10), "癸");
    assert_eq!(f(&b, "cjk-heavenly-stem", 0), "0");
    assert_eq!(f(&b, "disc", 7), "\u{2022}");
    assert_eq!(f(&b, "circle", -2), "\u{25E6}");
    assert_eq!(f(&b, "square", 0), "\u{25AA}");
    assert_eq!(f(&b, "disclosure-open", 3), "\u{25BE}");
    assert_eq!(f(&b, "disclosure-closed", 3), "\u{25B8}");
    assert_eq!(f(&b, "decimal-leading-zero", 5), "05");
    assert_eq!(f(&b, "decimal-leading-zero", 105), "105");
    assert_eq!(f(&b, "decimal-leading-zero", -5), "-05");
}

#[test]
fn marker_texts_use_prefix_and_suffix() {
    let b = builtin();
    let m = |ty: ListStyleType, n| b.marker_text(&ty, n);
    assert_eq!(m(ListStyleType::Decimal, 3), "3. ");
    assert_eq!(m(ListStyleType::Disc, 3), "\u{2022} ");
    assert_eq!(m(ListStyleType::Named("lower-greek".into()), 2), "β. ");
    assert_eq!(m(ListStyleType::Named("hiragana".into()), 1), "あ\u{3001}");
    assert_eq!(
        m(ListStyleType::Named("disclosure-open".into()), 1),
        "\u{25BE} "
    );
    // The suffix of the style, not of the fallback.
    assert_eq!(
        m(ListStyleType::Named("cjk-earthly-branch".into()), 13),
        "13\u{3001}"
    );
    // Strings are the marker as is; none has no text; unknown names are decimal.
    assert_eq!(m(ListStyleType::Str("→ ".into()), 4), "→ ");
    assert_eq!(m(ListStyleType::None, 4), "");
    assert_eq!(m(ListStyleType::Named("nope".into()), 4), "4. ");
    assert_eq!(b.counter_text(&ListStyleType::Named("nope".into()), 4), "4");
}

#[test]
fn cyclic_fixed_symbolic_numeric() {
    let s = styles(
        "@counter-style c { system: cyclic; symbols: a b c }
         @counter-style fx { system: fixed 5; symbols: 'x' 'y' }
         @counter-style fd { system: fixed; symbols: 'x' 'y' }
         @counter-style sy { system: symbolic; symbols: '*' '†' }
         @counter-style bin { system: numeric; symbols: '0' '1' }
         @counter-style al { system: alphabetic; symbols: 'x' 'y' 'z' }",
    );
    // Cyclic repeats, also for zero and negative values (identifiers are symbols).
    assert_eq!(f(&s, "c", 1), "a");
    assert_eq!(f(&s, "c", 3), "c");
    assert_eq!(f(&s, "c", 4), "a");
    assert_eq!(f(&s, "c", 0), "c");
    assert_eq!(f(&s, "c", -1), "b");
    // Fixed: the first symbol stands for the given value, others fall back.
    assert_eq!(f(&s, "fx", 5), "x");
    assert_eq!(f(&s, "fx", 6), "y");
    assert_eq!(f(&s, "fx", 7), "7");
    assert_eq!(f(&s, "fx", 4), "4");
    assert_eq!(f(&s, "fd", 1), "x");
    assert_eq!(f(&s, "fd", 2), "y");
    assert_eq!(f(&s, "fd", 0), "0");
    // Symbolic: 1.. only.
    assert_eq!(f(&s, "sy", 1), "*");
    assert_eq!(f(&s, "sy", 2), "†");
    assert_eq!(f(&s, "sy", 3), "**");
    assert_eq!(f(&s, "sy", 4), "††");
    assert_eq!(f(&s, "sy", 0), "0");
    assert_eq!(f(&s, "sy", -1), "-1");
    // Numeric.
    assert_eq!(f(&s, "bin", 0), "0");
    assert_eq!(f(&s, "bin", 5), "101");
    assert_eq!(f(&s, "bin", -5), "-101");
    // Alphabetic is bijective: with three symbols 3 is z, 4 is xx and 12 is zz.
    assert_eq!(f(&s, "al", 1), "x");
    assert_eq!(f(&s, "al", 3), "z");
    assert_eq!(f(&s, "al", 4), "xx");
    assert_eq!(f(&s, "al", 12), "zz");
    assert_eq!(f(&s, "al", 13), "xxx");
    assert_eq!(f(&s, "al", 0), "0");
}

#[test]
fn additive_with_zero_and_missing_units() {
    let s = styles(
        "@counter-style z { system: additive; additive-symbols: 5 'V', 1 'I', 0 'nil' }
         @counter-style nz { system: additive; additive-symbols: 5 'V', 2 'II' }
         @counter-style ones { system: additive; additive-symbols: 1 'i' }",
    );
    assert_eq!(f(&s, "z", 0), "nil");
    assert_eq!(f(&s, "z", 7), "VII");
    // No zero tuple: 0 cannot be represented, so decimal.
    assert_eq!(f(&s, "nz", 0), "0");
    // 3 = 2 + 1 cannot be made of 5 and 2: fallback.
    assert_eq!(f(&s, "nz", 3), "3");
    assert_eq!(f(&s, "nz", 9), "VIIII");
    // Output length is capped: 1000 symbols are too many, 500 are fine.
    assert_eq!(f(&s, "ones", 1000), "1000");
    assert_eq!(f(&s, "ones", 500).len(), 500);
    assert_eq!(f(&s, "ones", i32::MAX), i32::MAX.to_string());
}

#[test]
fn negative_prefix_suffix_range_pad_fallback() {
    let s = styles(
        "@counter-style n { system: numeric; symbols: '0' '1' '2' '3' '4' '5' '6' '7' '8' '9';
            negative: '(' ')' }
         @counter-style m { system: numeric; symbols: '0' '1' '2' '3' '4' '5' '6' '7' '8' '9';
            negative: minus }
         @counter-style ps { system: cyclic; symbols: x; prefix: '[' ; suffix: ']' }
         @counter-style r { system: numeric; symbols: '0' '1' '2' '3' '4' '5' '6' '7' '8' '9';
            range: 2 4, 10 infinite; fallback: upper-roman }
         @counter-style p { system: numeric; symbols: '0' '1' '2' '3' '4' '5' '6' '7' '8' '9';
            pad: 4 '0' }
         @counter-style fb1 { system: symbolic; symbols: a; range: 1 2; fallback: fb2 }
         @counter-style fb2 { system: symbolic; symbols: b; range: 1 3; fallback: fb1 }",
    );
    assert_eq!(f(&s, "n", -42), "(42)");
    assert_eq!(f(&s, "n", 42), "42");
    assert_eq!(f(&s, "m", -7), "minus7");
    // prefix and suffix are part of the marker only.
    let ps = ListStyleType::Named("ps".into());
    assert_eq!(f(&s, "ps", 1), "x");
    assert_eq!(s.marker_text(&ps, 1), "[x]");
    // Ranges: inside the listed ranges the style, outside the fallback.
    assert_eq!(f(&s, "r", 3), "3");
    assert_eq!(f(&s, "r", 1), "I");
    assert_eq!(f(&s, "r", 5), "V");
    assert_eq!(f(&s, "r", 12), "12");
    assert_eq!(f(&s, "r", i32::MAX), i32::MAX.to_string());
    // Padding is added to the digits, the negative sign outside it.
    assert_eq!(f(&s, "p", 7), "0007");
    assert_eq!(f(&s, "p", 12345), "12345");
    assert_eq!(f(&s, "p", -7), "-0007");
    // A fallback loop ends in decimal; no panic and no hang.
    assert_eq!(f(&s, "fb1", 1), "a");
    assert_eq!(f(&s, "fb1", 3), "bbb");
    assert_eq!(f(&s, "fb1", 4), "4");
    assert_eq!(f(&s, "fb2", 4), "4");
}

#[test]
fn extends_inherits_and_cycles_fall_back_to_decimal() {
    let s = styles(
        "@counter-style base { system: alphabetic; symbols: 'x' 'y'; suffix: ') ' }
         @counter-style child { system: extends base; prefix: '(' }
         @counter-style grand { system: extends child; negative: 'n' }
         @counter-style a { system: extends b; prefix: 'A' }
         @counter-style b { system: extends a; prefix: 'B' }
         @counter-style lost { system: extends nowhere; prefix: 'L' }
         @counter-style over { system: extends decimal; pad: 3 '0' }",
    );
    // The extending style takes the algorithm and symbols of the base, and its other
    // descriptors unless it sets them.
    assert_eq!(f(&s, "child", 3), "xx");
    let m = |name: &str, n| s.marker_text(&ListStyleType::Named(name.into()), n);
    assert_eq!(m("base", 1), "x) ");
    assert_eq!(m("child", 1), "(x) ");
    assert_eq!(m("grand", 2), "(y) ");
    // `range: auto` is the base's: alphabetic starts at 1.
    assert_eq!(f(&s, "child", 0), "0");
    // A cycle: both extend decimal, each with its own descriptors.
    assert_eq!(f(&s, "a", 5), "5");
    assert_eq!(m("a", 5), "A5. ");
    assert_eq!(m("b", 5), "B5. ");
    // An unknown target is decimal too.
    assert_eq!(m("lost", 5), "L5. ");
    assert_eq!(f(&s, "over", 5), "005");
}

#[test]
fn deep_extends_chains_are_cut() {
    let mut css = String::new();
    for i in 0..40 {
        css.push_str(&format!(
            "@counter-style c{i} {{ system: extends c{}; }}\n",
            i + 1
        ));
    }
    css.push_str("@counter-style c40 { system: cyclic; symbols: z }");
    let s = styles(&css);
    // Deep chains stop at the depth cap and extend decimal; no recursion blow-up.
    assert_eq!(f(&s, "c0", 5), "5");
    // A short chain works.
    assert_eq!(f(&s, "c39", 5), "z");
    assert_eq!(f(&s, "c30", 5), "z");
}

#[test]
fn author_rules_cascade_by_source_order() {
    let s = styles(
        "@counter-style x { system: cyclic; symbols: a }
         @counter-style x { system: cyclic; symbols: b }",
    );
    assert_eq!(f(&s, "x", 1), "b");
    // Later sheets win over earlier ones.
    let one = parse_stylesheet(
        "@counter-style x { system: cyclic; symbols: a }",
        Origin::UserAgent,
    );
    let two = parse_stylesheet(
        "@counter-style x { system: cyclic; symbols: c }",
        Origin::Author,
    );
    let s = CounterStyles::from_sheets(&[&one, &two], Viewport::default());
    assert_eq!(f(&s, "x", 1), "c");
    // A rule may replace a predefined style that is not protected, case-insensitively named.
    let s = styles("@counter-style LOWER-ROMAN { system: cyclic; symbols: R }");
    assert_eq!(f(&s, "lower-roman", 9), "R");
    assert_eq!(f(&s, "Lower-Roman", 9), "R");
    // Author names are case-sensitive.
    let s = styles("@counter-style Mine { system: cyclic; symbols: m }");
    assert_eq!(f(&s, "Mine", 1), "m");
    assert_eq!(f(&s, "mine", 1), "1");
}

#[test]
fn protected_and_invalid_names_are_ignored() {
    for name in [
        "decimal",
        "DECIMAL",
        "disc",
        "square",
        "circle",
        "disclosure-open",
        "disclosure-closed",
        "none",
        "inherit",
        "initial",
        "unset",
        "default",
        "'str'",
        "a b",
        "",
    ] {
        let sheet = parse_stylesheet(
            &format!("@counter-style {name} {{ system: cyclic; symbols: X }}"),
            Origin::Author,
        );
        assert_eq!(sheet.counter_style_count(), 0, "{name}");
        assert!(!sheet.diagnostics().is_empty(), "{name}");
    }
    let s = styles(
        "@counter-style decimal { system: cyclic; symbols: X }
         @counter-style disc { system: cyclic; symbols: X }",
    );
    assert_eq!(f(&s, "decimal", 5), "5");
    assert_eq!(f(&s, "disc", 5), "\u{2022}");
}

#[test]
fn invalid_descriptors_and_rules() {
    let count = |css: &str| parse_stylesheet(css, Origin::Author).counter_style_count();
    // A rule needs the symbols its system uses.
    assert_eq!(count("@counter-style a { system: cyclic }"), 0);
    assert_eq!(count("@counter-style a { }"), 0);
    assert_eq!(count("@counter-style a { system: numeric; symbols: x }"), 0);
    assert_eq!(
        count("@counter-style a { system: alphabetic; symbols: x }"),
        0
    );
    assert_eq!(
        count("@counter-style a { system: additive; symbols: x y }"),
        0
    );
    assert_eq!(
        count("@counter-style a { system: extends decimal; symbols: x }"),
        0
    );
    assert_eq!(
        count("@counter-style a { system: extends decimal; additive-symbols: 1 x }"),
        0
    );
    assert_eq!(count("@counter-style a { system: cyclic; symbols: x }"), 1);
    // Symbolic is the default system.
    let s = styles("@counter-style a { symbols: x y }");
    assert_eq!(f(&s, "a", 3), "xx");
    // Images are not supported: a `url()` symbol makes the descriptor invalid.
    assert_eq!(
        count("@counter-style a { system: cyclic; symbols: url(a.png) }"),
        0
    );
    assert_eq!(
        count("@counter-style a { system: cyclic; symbols: x; prefix: url(a.png) }"),
        1
    );
    let s =
        styles("@counter-style a { system: cyclic; symbols: x; prefix: url(a.png); suffix: '!' }");
    assert_eq!(s.marker_text(&ListStyleType::Named("a".into()), 1), "x!");
    // An invalid descriptor is dropped, the rule keeps the others.
    let s = styles(
        "@counter-style a { system: cyclic; symbols: x; pad: -1 '0'; range: 5 1; negative: ;
            fallback: none; prefix: 1; bogus: 3; system: nonsense }",
    );
    assert_eq!(f(&s, "a", 2), "x");
    assert_eq!(s.marker_text(&ListStyleType::Named("a".into()), 2), "x. ");
    // Additive weights must be strictly descending and non-negative.
    assert_eq!(
        count("@counter-style a { system: additive; additive-symbols: 1 a, 5 b }"),
        0
    );
    assert_eq!(
        count("@counter-style a { system: additive; additive-symbols: 5 a, 5 b }"),
        0
    );
    assert_eq!(
        count("@counter-style a { system: additive; additive-symbols: -1 a }"),
        0
    );
    assert_eq!(
        count("@counter-style a { system: additive; additive-symbols: a 5, 'b' 1 }"),
        1
    );
    // `speak-as` is parsed and ignored.
    assert_eq!(
        count("@counter-style a { system: cyclic; symbols: x; speak-as: bullets }"),
        1
    );
    // No block, or a missing name.
    assert_eq!(count("@counter-style a;"), 0);
    assert_eq!(count("@counter-style { system: cyclic; symbols: x }"), 0);
    assert_eq!(count("@counter-style a"), 0);
}

#[test]
fn media_conditions_apply() {
    let sheet = parse_stylesheet(
        "@counter-style x { system: cyclic; symbols: a }
         @media (min-width: 5000px) { @counter-style x { system: cyclic; symbols: b } }",
        Origin::Author,
    );
    let s = CounterStyles::from_sheets(&[&sheet], Viewport::default());
    assert_eq!(f(&s, "x", 1), "a");
    let wide = Viewport {
        width: 6000.0,
        height: 600.0,
        device_pixel_ratio: 1.0,
    };
    let s = CounterStyles::from_sheets(&[&sheet], wide);
    assert_eq!(f(&s, "x", 1), "b");
}

#[test]
fn limits() {
    // Symbols per rule.
    let many = "'x' ".repeat(MAX_COUNTER_SYMBOLS + 1);
    let sheet = parse_stylesheet(
        &format!("@counter-style a {{ system: cyclic; symbols: {many} }}"),
        Origin::Author,
    );
    assert_eq!(sheet.counter_style_count(), 0);
    let ok = "'x' ".repeat(MAX_COUNTER_SYMBOLS);
    let sheet = parse_stylesheet(
        &format!("@counter-style a {{ system: cyclic; symbols: {ok} }}"),
        Origin::Author,
    );
    assert_eq!(sheet.counter_style_count(), 1);
    // Symbol length, pad length.
    let long = "y".repeat(200);
    assert_eq!(
        parse_stylesheet(
            &format!("@counter-style a {{ system: cyclic; symbols: '{long}' }}"),
            Origin::Author
        )
        .counter_style_count(),
        0
    );
    let s = styles(&format!(
        "@counter-style a {{ system: numeric; symbols: '0' '1'; pad: {} '0' }}
         @counter-style b {{ system: numeric; symbols: '0' '1'; pad: {} '0' }}",
        MAX_PAD + 1,
        MAX_PAD
    ));
    assert_eq!(f(&s, "a", 1), "1");
    assert_eq!(f(&s, "b", 1).len(), MAX_PAD as usize);
    // Rules per sheet.
    let mut css = String::new();
    for i in 0..MAX_COUNTER_STYLE_RULES + 20 {
        css.push_str(&format!(
            "@counter-style s{i} {{ system: cyclic; symbols: x }}\n"
        ));
    }
    let sheet = parse_stylesheet(&css, Origin::Author);
    assert_eq!(sheet.counter_style_count(), MAX_COUNTER_STYLE_RULES);
    assert!(
        sheet
            .diagnostics()
            .iter()
            .any(|d| d.contains("@counter-style"))
    );
    // Huge values: symbolic repetition beyond the cap, additive with tiny units.
    let s = styles("@counter-style a { system: symbolic; symbols: x }");
    assert_eq!(f(&s, "a", i32::MAX), i32::MAX.to_string());
    assert_eq!(f(&s, "a", 512).len(), 512);
    assert_eq!(f(&s, "a", 513), "513");
    // Extreme values of every builtin do not panic and are never empty for non-`none`.
    let b = builtin();
    for name in builtin_counter_style_names() {
        for n in [i32::MIN, -1, 0, 1, 2, 3999, 4000, 20000, i32::MAX] {
            assert!(!f(&b, &name, n).is_empty(), "{name} {n}");
        }
    }
}

#[test]
fn list_style_values_parse_names_and_strings() {
    let sheet = parse_stylesheet(
        "a { list-style-type: lower-greek } b { list-style: Mine inside } c { list-style-type: 'x' }",
        Origin::Author,
    );
    assert_eq!(sheet.rule_count(), 3);
    assert!(sheet.diagnostics().is_empty(), "{:?}", sheet.diagnostics());
}

/// Every predefined style gives the same text as the normative rule in the spec text, parsed by
/// the `@counter-style` code (tests/data/counter_styles_spec.css).
/// Over the limited range −9999..9999 the complex algorithm agrees with the normative additive
/// `@counter-style` rules the spec gives for the Japanese and Korean styles (§7.1.1–7.1.2).
#[test]
fn complex_japanese_and_korean_match_the_spec_additive_rules() {
    let s = styles(include_str!("data/counter_styles_spec.css"));
    let mut mismatches = Vec::new();
    for name in [
        "japanese-informal",
        "japanese-formal",
        "korean-hangul-formal",
        "korean-hanja-informal",
        "korean-hanja-formal",
    ] {
        let spec = format!("zz-{name}");
        assert!(
            s.is_defined(&spec),
            "the spec rule for {name} did not parse"
        );
        for n in -9999..=9999 {
            let (ours, theirs) = (f(&s, name, n), f(&s, &spec, n));
            if ours != theirs {
                mismatches.push(format!("{name} {n}: {ours:?} != {theirs:?}"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches, e.g. {:?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(10)]
    );
}

#[test]
fn the_predefined_styles_match_the_spec_rules() {
    let s = styles(include_str!("data/counter_styles_spec.css"));
    let mut values: Vec<i32> = (-5..=300).collect();
    values.extend([
        999, 1000, 1999, 3999, 4000, 4999, 9999, 10000, 10999, 11000, 19999, 20000,
    ]);
    values.extend([12345, 123456, i32::MAX, i32::MIN]);
    let mut mismatches = Vec::new();
    for name in [
        "decimal",
        "decimal-leading-zero",
        "arabic-indic",
        "armenian",
        "upper-armenian",
        "lower-armenian",
        "bengali",
        "cambodian",
        "khmer",
        "cjk-decimal",
        "devanagari",
        "georgian",
        "gujarati",
        "gurmukhi",
        "hebrew",
        "kannada",
        "lao",
        "malayalam",
        "mongolian",
        "myanmar",
        "oriya",
        "persian",
        "lower-roman",
        "upper-roman",
        "tamil",
        "telugu",
        "thai",
        "tibetan",
        "lower-alpha",
        "lower-latin",
        "upper-alpha",
        "upper-latin",
        "lower-greek",
        "hiragana",
        "hiragana-iroha",
        "katakana",
        "katakana-iroha",
        "disc",
        "circle",
        "square",
        "cjk-earthly-branch",
        "cjk-heavenly-stem",
    ] {
        let spec = format!("zz-{name}");
        assert!(
            s.is_defined(&spec),
            "the spec rule for {name} did not parse"
        );
        for &n in &values {
            let (ours, theirs) = (f(&s, name, n), f(&s, &spec, n));
            if ours != theirs {
                mismatches.push(format!("{name} {n}: {ours:?} != {theirs:?}"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches, e.g. {:?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(10)]
    );
}
