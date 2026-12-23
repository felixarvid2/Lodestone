//! Page descriptors are separate from screen style rules. Palettes participate in the font
//! cascade and resolve against the matching `@font-palette-values` rule.
use lode_css::*;
use lode_dom::Document;

#[test]
fn page_selectors_size_margins_and_boxes() {
    let s = parse_stylesheet(
        r#"
        @page Cover:first:left, :blank:right {
            size: landscape A4 !important; size: 2in;
            margin: 1cm 2cm; margin-top: 5mm !important;
            @top-center { content:"Title"; color:red }
            @unknown { margin: 0 }
            @bottom-right-corner { content:counter(page) }
        }
        @page {size: 21cm 297mm;}
        @media print { @page :first {size: letter} }
    "#,
        Origin::Author,
    );
    let rules = s.page_rules();
    assert_eq!(rules.len(), 3, "{:?}", s.diagnostics());
    let a = &rules[0];
    assert_eq!(a.selectors.len(), 2);
    assert_eq!(a.selectors[0].name.as_deref(), Some("Cover"));
    assert_eq!(
        a.selectors[0].pseudos,
        [PagePseudo::First, PagePseudo::Left]
    );
    assert_eq!(
        a.selectors[1].pseudos,
        [PagePseudo::Blank, PagePseudo::Right]
    );
    assert!(a.size_important);
    assert_eq!(
        a.size,
        Some(PageSize::Paper {
            name: Some("a4".into()),
            orientation: Some(PageOrientation::Landscape)
        })
    );
    assert_eq!(
        a.margins,
        parse_declaration_list("margin:1cm 2cm; margin-top:5mm !important").declarations
    );
    assert_eq!(a.boxes.len(), 2);
    assert_eq!(a.boxes[0].name, "top-center");
    assert_eq!(
        a.boxes[0].declarations,
        parse_declaration_list("content:'Title';color:red").declarations
    );
    assert_eq!(a.boxes[1].name, "bottom-right-corner");
    assert!(rules[1].selectors.is_empty());
    assert_eq!(
        rules[1].size,
        Some(PageSize::Dimensions {
            width: PageLength {
                value: 21.,
                unit: "cm".into()
            },
            height: PageLength {
                value: 297.,
                unit: "mm".into()
            }
        })
    );
    assert_eq!(s.matching_page_rules(Viewport::default()).len(), 2);
}

#[test]
fn malformed_pages_recover_and_the_sheet_is_bounded() {
    let s = parse_stylesheet(
        "@page :unknown{} @page abc, {} @page foo :first {} @page {size: -10px; margin: wrong; size: A5 legal;} @page {size: 4in}",
        Origin::Author,
    );
    assert_eq!(s.page_rules().len(), 2);
    assert!(s.page_rules()[0].size.is_none());
    assert!(s.page_rules()[0].margins.is_empty());
    assert!(
        matches!(&s.page_rules()[1].size,Some(PageSize::Dimensions{width,height}) if width==height)
    );
    let s = parse_stylesheet(
        &"@page {size:auto}".repeat(MAX_PAGE_RULES + 2),
        Origin::Author,
    );
    assert_eq!(s.page_rules().len(), MAX_PAGE_RULES);
}

#[test]
fn named_palettes_keep_family_index_and_absolute_overrides() {
    let s = parse_stylesheet(
        r#"
        @font-palette-values invalid {font-family: Demo}
        @font-palette-values --missing {base-palette: light}
        @font-palette-values --Box {
            font-family: Demo Font, "Other";
            base-palette: 2; base-palette: -1;
            override-colors: 0 #f00, 5 rgb(0,0,255);
            override-colors: 3 currentColor;
        }
        @media (min-width:1000px) { @font-palette-values --wide {font-family:A; base-palette: dark} }
    "#,
        Origin::Author,
    );
    let vp = Viewport {
        width: 400.0,
        ..Viewport::default()
    };
    let p = s.font_palette_values(vp);
    assert_eq!(p.len(), 1, "{:?}", s.diagnostics());
    assert_eq!(p[0].name.as_ref(), "--Box");
    assert_eq!(p[0].families, ["Demo Font", "Other"]);
    assert_eq!(p[0].base, BasePalette::Index(2));
    assert_eq!(
        p[0].overrides,
        [(0, Color::rgb(255, 0, 0)), (5, Color::rgb(0, 0, 255))]
    );
    assert_eq!(
        s.font_palette_values(Viewport { width: 1200., ..vp })[1].base,
        BasePalette::Dark
    );
}

#[test]
fn palette_computes_inherits_and_serializes() {
    let mut doc = Document::new();
    let root = doc.create_element("html", vec![]);
    let p = doc.create_element("p", vec![]);
    doc.append_child(doc.root(), root).unwrap();
    doc.append_child(root, p).unwrap();
    for (decl, expected) in [
        ("", "--AbC"),
        ("font-palette:DARK", "dark"),
        ("font-palette:light", "light"),
        ("font-palette:bogus", "--AbC"),
        ("font-palette:initial", "normal"),
        ("font-palette:var(--p)", "--Custom"),
        ("font:14px serif", "normal"),
    ] {
        let css = format!("html {{font-palette:--AbC; --p:--Custom}} p{{{decl}}}");
        let s = parse_stylesheet(&css, Origin::Author);
        let style = compute_styles(&doc, &[&s]);
        let child = style.get(p).unwrap();
        assert_eq!(
            computed_property_value(child, "font-palette", None).as_deref(),
            Some(expected),
            "{css}"
        );
    }
}

#[test]
fn palette_rules_resolve_by_family_media_and_overrides() {
    let mut doc = Document::new();
    let root = doc.create_element("html", vec![]);
    let a = doc.create_element("p", vec![lode_dom::Attribute::new("class", "a")]);
    let child = doc.create_element("span", vec![]);
    let b = doc.create_element("p", vec![lode_dom::Attribute::new("class", "b")]);
    let c = doc.create_element("p", vec![lode_dom::Attribute::new("class", "c")]);
    let d = doc.create_element("p", vec![lode_dom::Attribute::new("class", "d")]);
    let e = doc.create_element("p", vec![lode_dom::Attribute::new("class", "e")]);
    let f = doc.create_element("p", vec![lode_dom::Attribute::new("class", "f")]);
    let g = doc.create_element("p", vec![lode_dom::Attribute::new("class", "g")]);
    doc.append_child(doc.root(), root).unwrap();
    for n in [a, child, b, c, d, e, f, g] {
        doc.append_child(root, n).unwrap();
    }
    doc.append_child(a, child).unwrap();
    let s = parse_stylesheet(
        r#"
        @font-palette-values --A { font-family: Demo; base-palette: 1; override-colors: 0 #0f0 }
        @font-palette-values --A { font-family: Demo; base-palette: 2; override-colors: 0 #00f }
        @font-palette-values --C {
            font-family: "Demo Font", Demo;
            base-palette: light;
            override-colors: 0 #123456, 2 #abcdef;
        }
        @media (min-width: 1000px) {
            @font-palette-values --Wide { font-family: Demo; base-palette: dark }
        }
        html { font-family: sans-serif }
        .a { font-family: Demo, serif; font-palette: --A }
        .a span { font-family: Other }
        .b { font-family: Other; font-palette: --A }
        .c { font-family: demo; font-palette: light }
        .d { font-family: DEMO; font-palette: dark }
        .e { font-family: Demo; font-palette: --C }
        .f { font-family: Demo; font-palette: --Wide }
        .g { font-family: Another, demo; font-palette: --C }
    "#,
        Origin::Author,
    );
    let small = Viewport {
        width: 400.0,
        ..Viewport::default()
    };
    let style = compute_styles_with_viewport(&doc, &[&s], small);
    let res = |n| style.get(n).unwrap().font_palette_resolved.clone();
    // The last matching rule wins; its overrides are kept in declaration order.
    let ra = res(a);
    assert_eq!(ra.base, BasePalette::Index(2));
    assert_eq!(ra.overrides.as_ref(), [(0, Color::rgb(0, 0, 255))]);
    // The child inherits `font-palette: --A` but its own family does not match the rule, so
    // it uses the normal palette.
    assert_eq!(
        style.get(child).unwrap().font_palette,
        FontPalette::Named("--A".into())
    );
    assert_eq!(res(child), ResolvedFontPalette::default());
    // A named palette with no matching rule (or no family match) is the normal palette.
    assert_eq!(res(b), ResolvedFontPalette::default());
    assert_eq!(res(c).base, BasePalette::Light);
    assert_eq!(res(c).overrides.as_ref(), []);
    assert_eq!(res(d).base, BasePalette::Dark);
    // Any family named in the rule's `font-family` list matches, ignoring ASCII case.
    let re = res(e);
    assert_eq!(re.base, BasePalette::Light);
    assert_eq!(
        re.overrides.as_ref(),
        [
            (0, Color::rgb(0x12, 0x34, 0x56)),
            (2, Color::rgb(0xab, 0xcd, 0xef)),
        ]
    );
    assert_eq!(res(g), re);
    // A rule inside a non-matching `@media` block does not apply; at a wider viewport it does.
    assert_eq!(res(f), ResolvedFontPalette::default());
    let wide = Viewport {
        width: 1200.0,
        ..small
    };
    let style = compute_styles_with_viewport(&doc, &[&s], wide);
    assert_eq!(
        style.get(f).unwrap().font_palette_resolved.base,
        BasePalette::Dark
    );
}

#[test]
fn page_rotation_and_printer_marks_are_independent_descriptors() {
    let s = parse_stylesheet(
        "@page :left { size: landscape A4; page-orientation: rotate-left !important; page-orientation: upright; marks: cross crop; marks: crop crop; bleed: 2mm; bleed: 10% } @page { marks:none; bleed:auto; page-orientation: landscape; }",
        Origin::Author,
    );
    let [a, b] = s.page_rules() else {
        panic!("expected two page rules")
    };
    assert_eq!(
        a.orientation,
        Some(PageDescriptor {
            value: PageRotation::RotateLeft,
            important: true
        })
    );
    assert_eq!(
        a.marks.as_ref().unwrap().value,
        PageMarks {
            crop: true,
            cross: true
        }
    );
    assert_eq!(
        a.bleed.as_ref().unwrap().value,
        PageBleed::Length(PageLength {
            value: 2.,
            unit: "mm".into()
        })
    );
    assert_eq!(
        b.marks.as_ref().unwrap().value,
        PageMarks {
            crop: false,
            cross: false
        }
    );
    assert_eq!(b.bleed.as_ref().unwrap().value, PageBleed::Auto);
    assert!(b.orientation.is_none());
}
