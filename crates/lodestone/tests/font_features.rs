//! End to end: `font-feature-settings`, `font-variant-ligatures`, `font-variant-numeric`,
//! `font-variant-east-asian`, `font-variant-position` and the `font-variant` shorthand through
//! the HTML parser, the cascade, layout and the real bundled faces. DejaVu Sans ligates "fi" by
//! default (one glyph), and "st" only with `dlig`; it has no `tnum`, `onum` or `zero` (its
//! numerals are tabular already), and no east-asian or position features, so those are accepted
//! and position can fall back to synthetic glyphs.

use lode_layout::{LayoutBox, Size};
use lode_text::FontContext;

fn layout_tree(css: &str, body: &str) -> lode_layout::LayoutTree {
    let doc = lode_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let author = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
    let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &author]);
    let fonts = FontContext::with_bundled_fonts();
    lode_layout::layout(
        &doc,
        &styles,
        &fonts,
        Size {
            width: 800.0,
            height: 600.0,
        },
    )
}

/// `(glyph count, width)` of every text fragment, in tree order.
fn runs(css: &str, body: &str) -> Vec<(usize, f32)> {
    fn walk(b: &LayoutBox, out: &mut Vec<(usize, f32)>) {
        for l in &b.lines {
            for f in &l.fragments {
                out.push((f.glyphs.len(), f.width));
            }
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    if let Some(r) = &layout_tree(css, body).root {
        walk(r, &mut out);
    }
    out
}

fn glyphs(css: &str, text: &str) -> usize {
    runs(
        &format!("p{{margin:0;font:30px DejaVu Sans}}{css}"),
        &format!("<p>{text}"),
    )
    .iter()
    .map(|r| r.0)
    .sum()
}

#[test]
fn common_ligatures_are_on_by_default_and_can_be_turned_off() {
    assert_eq!(glyphs("", "fi"), 1);
    assert_eq!(glyphs("p{font-variant-ligatures:normal}", "fi"), 1);
    assert_eq!(
        glyphs("p{font-variant-ligatures:common-ligatures}", "fi"),
        1
    );
    assert_eq!(
        glyphs("p{font-variant-ligatures:no-common-ligatures}", "fi"),
        2
    );
    assert_eq!(glyphs("p{font-variant-ligatures:none}", "fi"), 2);
    // Another group does not touch the common ones.
    assert_eq!(glyphs("p{font-variant-ligatures:no-contextual}", "fi"), 1);
}

#[test]
fn feature_settings_control_ligatures_and_win_over_the_variants() {
    assert_eq!(glyphs("p{font-feature-settings:'liga' 0}", "fi"), 2);
    assert_eq!(glyphs("p{font-feature-settings:'liga' 1}", "fi"), 1);
    assert_eq!(glyphs("p{font-feature-settings:'liga' off}", "fi"), 2);
    // `font-feature-settings` applies last.
    assert_eq!(
        glyphs(
            "p{font-variant-ligatures:no-common-ligatures;font-feature-settings:'liga' 1,'clig' 1}",
            "fi"
        ),
        1
    );
    assert_eq!(
        glyphs(
            "p{font-variant-ligatures:common-ligatures;font-feature-settings:'liga' 0}",
            "fi"
        ),
        2
    );
    // Invalid (5 characters): the declaration is dropped.
    assert_eq!(glyphs("p{font-feature-settings:'ligas' 0}", "fi"), 1);
}

#[test]
fn discretionary_ligatures_are_opt_in() {
    assert_eq!(glyphs("", "st"), 2);
    assert_eq!(
        glyphs("p{font-variant-ligatures:discretionary-ligatures}", "st"),
        1
    );
    assert_eq!(glyphs("p{font-feature-settings:'dlig'}", "st"), 1);
}

#[test]
fn features_are_inherited_and_apply_per_run() {
    let css = "p{margin:0;font:30px DejaVu Sans;font-variant-ligatures:no-common-ligatures}";
    // The inline element inherits; `normal` brings the ligature back inside it.
    let r = runs(
        &format!("{css}b{{font-variant-ligatures:normal}}"),
        "<p>fi<b>fi</b>fi",
    );
    assert_eq!(r.iter().map(|r| r.0).collect::<Vec<_>>(), [2, 1, 2]);
    let r = runs(
        css,
        "<div style='font-variant-ligatures:none'><p>fi<span>fi</span>",
    );
    assert_eq!(r.iter().map(|r| r.0).sum::<usize>(), 4);
}

#[test]
fn ligatures_change_measured_width_too() {
    // A shrink-to-fit box is as wide as the shaped text, features included.
    let width = |css: &str| {
        let tree = layout_tree(
            &format!("p{{margin:0;font:60px DejaVu Sans;display:inline-block}}{css}"),
            "<p>ffi",
        );
        fn find(b: &LayoutBox) -> Option<f32> {
            for l in &b.lines {
                if let Some(a) = l.atomics.first() {
                    return Some(a.layout.dimensions.content.width);
                }
            }
            b.children.iter().find_map(find)
        }
        find(tree.root.as_ref().unwrap()).unwrap()
    };
    let plain = width("");
    let split = width("p{font-variant-ligatures:no-common-ligatures}");
    assert!(split > plain + 0.5, "{plain} {split}");
}

/// The glyph ids of every text fragment, in tree order.
fn glyph_ids(css: &str, body: &str) -> Vec<Vec<u16>> {
    fn walk(b: &LayoutBox, out: &mut Vec<Vec<u16>>) {
        for l in &b.lines {
            for f in &l.fragments {
                out.push(f.glyphs.iter().map(|g| g.glyph_id).collect());
            }
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    if let Some(r) = &layout_tree(css, body).root {
        walk(r, &mut out);
    }
    out
}

#[test]
fn stylistic_alternates_resolve_for_a_bundled_font_with_salt() {
    // DejaVu Sans has `salt`: 'a' is drawn with another glyph while the feature is on. The
    // @font-feature-values rule gives that index the name `alt-a`.
    let css = "@font-feature-values \"DejaVu Sans\" { @stylistic { alt-a: 1; } }\n\
               p { margin: 0; font-size: 30px; font-family: \"DejaVu Sans\"; }";
    let plain = glyph_ids(css, "<p>a");
    assert_eq!(plain.len(), 1);
    let styled = glyph_ids(
        &format!("{css} p {{ font-variant-alternates: stylistic(alt-a); }}"),
        "<p>a",
    );
    assert_eq!(styled.len(), 1);
    assert_ne!(styled[0], plain[0]);
    // The same through the `font-variant` shorthand.
    let short = glyph_ids(
        &format!("{css} p {{ font-variant: stylistic(alt-a); }}"),
        "<p>a",
    );
    assert_eq!(short, styled);
    // A name that is not defined for the family adds no feature.
    let missing = glyph_ids(
        &format!("{css} p {{ font-variant-alternates: swash(nope) styleset(nope); }}"),
        "<p>a",
    );
    assert_eq!(missing, plain);
    // A generic family never matches the named family's rule.
    let generic = glyph_ids(
        &format!("{css} p {{ font-family: serif; font-variant-alternates: stylistic(alt-a); }}"),
        "<p>a",
    );
    assert_ne!(generic, styled);
    // `font-feature-settings` applies after the property and can turn `salt` off.
    let off = glyph_ids(
        &format!(
            "{css} p {{ font-variant-alternates: stylistic(alt-a); font-feature-settings: 'salt' 0; }}"
        ),
        "<p>a",
    );
    assert_eq!(off, plain);
}

#[test]
fn numeric_features_are_accepted_and_do_not_break_a_face_without_them() {
    // DejaVu Sans has no tnum/onum/lnum/pnum/frac/afrc/ordn/zero: the run is unchanged.
    let base = runs("p{margin:0;font:30px DejaVu Sans}", "<p>0123456789 1/2 1st");
    for v in [
        "tabular-nums",
        "proportional-nums",
        "oldstyle-nums",
        "lining-nums",
        "diagonal-fractions",
        "stacked-fractions",
        "ordinal",
        "slashed-zero",
        "lining-nums tabular-nums diagonal-fractions ordinal slashed-zero",
    ] {
        let r = runs(
            &format!("p{{margin:0;font:30px DejaVu Sans;font-variant-numeric:{v}}}"),
            "<p>0123456789 1/2 1st",
        );
        assert_eq!(r, base, "{v}");
    }
}

#[test]
fn east_asian_and_position_features_do_not_break_a_face_without_them() {
    // DejaVu Sans has no jp78/jp83/jp90/jp04/smpl/trad/fwid/pwid/ruby/subs/sups: the run is
    // unchanged with synthesis disabled.
    let text = "<p>漢字 1/2 0123 大字";
    let base = runs("p{margin:0;font:30px DejaVu Sans}", text);
    for (prop, v) in [
        ("font-variant-east-asian", "jis78"),
        ("font-variant-east-asian", "jis83"),
        ("font-variant-east-asian", "jis90"),
        ("font-variant-east-asian", "jis04"),
        ("font-variant-east-asian", "simplified"),
        ("font-variant-east-asian", "traditional"),
        ("font-variant-east-asian", "full-width"),
        ("font-variant-east-asian", "proportional-width"),
        ("font-variant-east-asian", "ruby"),
        ("font-variant-east-asian", "traditional full-width ruby"),
        ("font-variant-position", "sub"),
        ("font-variant-position", "super"),
        ("font-variant", "small-caps jis78 proportional-width super"),
    ] {
        let r = runs(
            &format!("p{{margin:0;font:30px DejaVu Sans;font-synthesis-position:none;{prop}:{v}}}"),
            text,
        );
        assert_eq!(r, base, "{prop}: {v}");
    }
}

/// `(font, glyph id)` of every glyph in every text fragment, in tree order.
fn glyphs_with_fonts(css: &str, body: &str) -> Vec<(lode_text::FontId, u16)> {
    fn walk(b: &LayoutBox, out: &mut Vec<(lode_text::FontId, u16)>) {
        for l in &b.lines {
            for f in &l.fragments {
                for g in f.glyphs.iter() {
                    out.push((g.font, g.glyph_id));
                }
            }
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    if let Some(r) = &layout_tree(css, body).root {
        walk(r, &mut out);
    }
    out
}

#[test]
fn font_variant_emoji_picks_the_face_for_u2764() {
    use lode_text::FontId;
    // DejaVu Sans Mono (FontId(3)) has U+2764 but no variation selector; DejaVu Sans
    // (FontId(0)) has the base and both selectors, so `text` and `emoji` leave monospace.
    let fonts = |variant: &str, text: &str| -> Vec<FontId> {
        let css = format!(
            "p{{margin:0;font:30px DejaVu Sans;font-family:monospace;font-variant-emoji:{variant}}}"
        );
        glyphs_with_fonts(&css, &format!("<p>{text}"))
            .into_iter()
            .map(|(font, _)| font)
            .collect()
    };
    for variant in ["normal", "unicode"] {
        assert_eq!(fonts(variant, "\u{2764}"), [FontId(3)], "{variant}");
    }
    for variant in ["text", "emoji"] {
        let chosen = fonts(variant, "\u{2764}");
        assert!(!chosen.is_empty(), "{variant}");
        assert!(
            chosen.iter().all(|&f| f == FontId(0)),
            "{variant}: {chosen:?}"
        );
    }
    // An explicit selector in the text wins: `emoji` does not change the shaping then.
    let base = "p{margin:0;font-size:30px;font-family:monospace";
    assert_eq!(
        glyphs_with_fonts(
            &format!("{base};font-variant-emoji:emoji}}"),
            "<p>\u{2764}\u{fe0e}"
        ),
        glyphs_with_fonts(
            &format!("{base};font-variant-emoji:normal}}"),
            "<p>\u{2764}\u{fe0e}"
        )
    );
    // The property inherits.
    let inherited = glyphs_with_fonts(
        "div{font-family:monospace;font-variant-emoji:emoji}p{margin:0;font:30px DejaVu Sans}",
        "<div><p>\u{2764}",
    );
    assert!(!inherited.is_empty());
    assert!(
        inherited.iter().all(|&(font, _)| font == FontId(0)),
        "{inherited:?}"
    );
}

#[test]
fn noto_position_and_numeric_features_select_real_alternates() {
    let ids = |decl: &str| {
        glyph_ids(
            &format!("p{{font:32px system-ui;{decl}}}"),
            "<p>0123456789</p>",
        )
    };
    let normal = ids("");
    for (prop, value, tag) in [
        ("position", "super", "sups"),
        ("position", "sub", "subs"),
        ("numeric", "oldstyle-nums", "onum"),
    ] {
        let variant = ids(&format!("font-variant-{prop}:{value}"));
        assert_ne!(variant, normal, "{tag}");
        assert_eq!(variant, ids(&format!("font-feature-settings:'{tag}' on")));
        assert_eq!(
            normal,
            ids(&format!(
                "font-variant-{prop}:{value};font-feature-settings:'{tag}' off"
            ))
        );
    }
}

#[test]
fn computed_x_height_ratio_matches_manual_for_two_faces() {
    for name in ["'Open Sans'", "system-ui"] {
        let widths = |value| {
            runs(
                &format!("p{{font:32px {name};font-size-adjust:{value}}}"),
                "<p>x-height</p>",
            )
        };
        let adjusted = widths("0.4");
        assert_ne!(widths("none"), adjusted);
        assert_eq!(adjusted, widths("ex-height calc(2 / 5)"));
    }
}

#[test]
fn font_position_fallback_changes_size_and_baseline_only_on_missing_faces() {
    let sample = |family: &str, decl: &str| {
        let t = layout_tree(
            &format!("p{{margin:0;font:30px/50px {family};{decl}}}"),
            "<p>123</p>",
        );
        fn find(b: &LayoutBox) -> Option<(f32, f32)> {
            b.lines
                .iter()
                .flat_map(|l| &l.fragments)
                .next()
                .map(|f| (f.font_size, f.origin.y))
                .or_else(|| b.children.iter().find_map(find))
        }
        find(t.root.as_ref().unwrap()).unwrap()
    };
    let normal = sample("DejaVu Sans", "");
    let up = sample("DejaVu Sans", "font-variant-position:super");
    let down = sample("DejaVu Sans", "font-variant-position:sub");
    assert_eq!(up.0, 21.);
    assert_eq!(down.0, 21.);
    assert!(up.1 < normal.1 && down.1 > normal.1);
    assert_eq!(
        sample(
            "DejaVu Sans",
            "font-variant-position:super;font-synthesis:none"
        ),
        normal
    );
    assert_eq!(
        sample("system-ui", "font-variant-position:super"),
        sample("system-ui", "")
    );
}
