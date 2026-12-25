//! `contain` (CSS Containment 2 §2): parsing, computed values, serialization and inheritance.

use lode_css::*;
use lode_dom::{Attribute, Document, NodeId};

fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
    let a = attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect();
    let n = doc.create_element(name, a);
    doc.append_child(parent, n).unwrap();
    n
}

/// html > body > div#c > div#t.
fn tree() -> (Document, NodeId, NodeId) {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let c = el(&mut d, body, "div", &[("id", "c")]);
    let t = el(&mut d, c, "div", &[("id", "t")]);
    (d, c, t)
}

fn style_of(css: &str) -> ComputedStyle {
    let (d, c, _) = tree();
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(&d, &[&s]).get(c).unwrap().clone()
}

fn text(css: &str) -> String {
    computed_property_value(&style_of(css), "contain", None).unwrap()
}

/// The set bits in `[size, inline-size, layout, style, paint]` order.
fn flags(c: Contain) -> [bool; 5] {
    [
        c.has(Contain::SIZE),
        c.has(Contain::INLINE_SIZE),
        c.has(Contain::LAYOUT),
        c.has(Contain::STYLE),
        c.has(Contain::PAINT),
    ]
}

#[test]
fn contain_values_parse_compute_and_serialize() {
    assert_eq!(style_of("#c{}").contain, Contain::NONE);
    assert_eq!(text("#c{}"), "none");
    let cases: &[(&str, [bool; 5], &str)] = &[
        ("none", [false; 5], "none"),
        ("strict", [true, false, true, true, true], "strict"),
        ("content", [false, false, true, true, true], "content"),
        ("size", [true, false, false, false, false], "size"),
        (
            "inline-size",
            [false, true, false, false, false],
            "inline-size",
        ),
        ("layout", [false, false, true, false, false], "layout"),
        ("style", [false, false, false, true, false], "style"),
        ("paint", [false, false, false, false, true], "paint"),
        (
            "paint layout",
            [false, false, true, false, true],
            "layout paint",
        ),
        (
            "layout paint style",
            [false, false, true, true, true],
            "content",
        ),
        (
            "size style",
            [true, false, false, true, false],
            "size style",
        ),
        (
            "paint inline-size layout style",
            [false, true, true, true, true],
            "inline-size layout style paint",
        ),
        (
            "INLINE-SIZE Layout",
            [false, true, true, false, false],
            "inline-size layout",
        ),
    ];
    for &(value, expected_flags, expected) in cases {
        let css = format!("#c{{contain:{value}}}");
        assert_eq!(flags(style_of(&css).contain), expected_flags, "{value}");
        assert_eq!(text(&css), expected, "{value}");
    }
}

#[test]
fn invalid_contain_values_drop_the_declaration() {
    for bad in [
        "size inline-size",
        "inline-size size",
        "layout layout",
        "style style",
        "paint paint",
        "size size layout",
        "none layout",
        "strict layout",
        "content layout",
        "none none",
        "block-size",
        "inline",
        "1px",
        "foo",
        "auto",
        "size, layout",
        "calc(1px)",
    ] {
        let css = format!("#c{{contain:layout;contain:{bad}}}");
        assert!(style_of(&css).contain.has(Contain::LAYOUT), "{bad}");
        assert!(!style_of(&css).contain.has(Contain::PAINT), "{bad}");
    }
}

#[test]
fn hostile_contain_values_do_not_panic_and_are_dropped() {
    let long = format!("#c{{contain:layout;contain:{}}}", "layout ".repeat(4096));
    assert!(style_of(&long).contain.has(Contain::LAYOUT));
    let ident = format!("#c{{contain:layout;contain:{}}}", "a".repeat(65536));
    assert!(style_of(&ident).contain.has(Contain::LAYOUT));
    let nested = format!("#c{{contain:layout;contain:{}", "calc((".repeat(512));
    assert!(style_of(&nested).contain.has(Contain::LAYOUT));
    let many = format!("#c{{contain:layout;contain:{}}}", "size ".repeat(64));
    assert!(style_of(&many).contain.has(Contain::LAYOUT));
}

#[test]
fn contain_is_not_inherited_and_takes_wide_keywords() {
    let (d, c, t) = tree();
    let s = parse_stylesheet("#c{contain:strict}", Origin::Author);
    let st = compute_styles(&d, &[&s]);
    assert_eq!(
        flags(st.get(c).unwrap().contain),
        [true, false, true, true, true]
    );
    assert_eq!(st.get(t).unwrap().contain, Contain::NONE);

    let (d, _, t) = tree();
    let s = parse_stylesheet("#c{contain:paint} #t{contain:inherit}", Origin::Author);
    let st = compute_styles(&d, &[&s]);
    assert!(st.get(t).unwrap().contain.has(Contain::PAINT));
    let (d, c, _) = tree();
    let s = parse_stylesheet("#c{contain:strict;contain:initial}", Origin::Author);
    assert_eq!(
        compute_styles(&d, &[&s]).get(c).unwrap().contain,
        Contain::NONE
    );
}

#[test]
fn containment_helpers_report_the_types() {
    let strict = style_of("#c{display:block;contain:strict}");
    assert!(strict.has_layout_containment());
    assert!(strict.has_paint_containment());
    assert!(strict.has_style_containment());
    assert_eq!(strict.has_size_containment(), (true, true));
    let content = style_of("#c{display:block;contain:content}");
    assert!(content.has_layout_containment());
    assert!(content.has_paint_containment());
    assert!(content.has_style_containment());
    assert_eq!(content.has_size_containment(), (false, false));
    let inline = style_of("#c{display:block;contain:inline-size}");
    assert!(!inline.has_layout_containment());
    assert!(!inline.has_paint_containment());
    assert!(!inline.has_style_containment());
    assert_eq!(inline.has_size_containment(), (true, false));
    let none = style_of("#c{display:block;contain:none}");
    assert!(!none.has_layout_containment());
    assert!(!none.has_paint_containment());
    assert!(!none.has_style_containment());
    assert_eq!(none.has_size_containment(), (false, false));
}

#[test]
fn containment_applies_only_to_principal_boxes_of_eligible_display_types() {
    // CSS Containment 2 §2-3: layout, paint and size containment have no effect on
    // non-atomic inlines or internal table and ruby boxes; size containment also excludes
    // tables and cells. Style containment applies to any element with a principal box,
    // including inline boxes.
    let inline = style_of("#c{display:inline;contain:strict}");
    assert!(!inline.has_layout_containment());
    assert!(!inline.has_paint_containment());
    assert!(inline.has_style_containment());
    assert_eq!(inline.has_size_containment(), (false, false));
    let contents = style_of("#c{display:contents;contain:strict}");
    assert!(!contents.has_layout_containment());
    assert!(!contents.has_style_containment());
    assert_eq!(contents.has_size_containment(), (false, false));
    let cell = style_of("#c{display:table-cell;contain:strict}");
    assert!(cell.has_layout_containment());
    assert_eq!(cell.has_size_containment(), (false, false));
    let table = style_of("#c{display:table;contain:size layout}");
    assert!(table.has_layout_containment());
    assert_eq!(table.has_size_containment(), (false, false));
    let row = style_of("#c{display:table-row;contain:layout}");
    assert!(!row.has_layout_containment());
}

fn style_of_element(tag: &str, css: &str) -> ComputedStyle {
    let mut d = Document::new();
    let root = d.root();
    let html = el(&mut d, root, "html", &[]);
    let body = el(&mut d, html, "body", &[]);
    let c = el(&mut d, body, tag, &[("id", "c")]);
    let s = parse_stylesheet(css, Origin::Author);
    compute_styles(&d, &[&s]).get(c).unwrap().clone()
}

#[test]
fn size_containment_comes_from_contain_and_container_type_on_eligible_boxes() {
    // CSS Containment 2 §3.1 and CSS Containment 3 §2: `contain: size | inline-size` and
    // `container-type: size | inline-size` give the same size containment on the axes they
    // name, for the principal box of a block, inline-block, flex or grid container.
    for display in [
        "block",
        "flow-root",
        "list-item",
        "inline-block",
        "flex",
        "inline-flex",
        "grid",
        "inline-grid",
    ] {
        for (decl, expected) in [
            ("", (false, false)),
            ("contain:size", (true, true)),
            ("contain:inline-size", (true, false)),
            ("container-type:size", (true, true)),
            ("container-type:inline-size", (true, false)),
            ("contain:size;container-type:inline-size", (true, true)),
            ("contain:inline-size;container-type:size", (true, true)),
        ] {
            let style = style_of(&format!("#c{{display:{display};{decl}}}"));
            assert_eq!(
                style.has_size_containment(),
                expected,
                "display:{display};{decl}"
            );
        }
    }
}

#[test]
fn size_containment_excludes_non_atomic_inline_internal_table_and_ruby_boxes() {
    // CSS Containment 2 §3: size containment (from `contain` or `container-type`) does not
    // apply to non-atomic inline boxes or internal table and ruby boxes, tables or cells.
    let excluded = [
        "inline",
        "contents",
        "none",
        "table",
        "inline-table",
        "table-row-group",
        "table-header-group",
        "table-footer-group",
        "table-row",
        "table-column-group",
        "table-column",
        "table-cell",
        "table-caption",
        "ruby",
        "ruby-base",
        "ruby-base-container",
        "ruby-text",
        "ruby-text-container",
    ];
    for display in excluded {
        for decl in [
            "contain:size",
            "contain:inline-size",
            "container-type:size",
            "container-type:inline-size",
            "contain:strict",
        ] {
            let style = style_of(&format!("#c{{display:{display};{decl}}}"));
            assert_eq!(
                style.has_size_containment(),
                (false, false),
                "display:{display};{decl}"
            );
        }
    }
}

#[test]
fn atomic_replaced_inline_boxes_keep_size_containment() {
    // CSS Display 3 §2.2: a replaced box with `display: inline` is an atomic inline-level box,
    // not a non-atomic inline, so containment applies. Form controls compute to inline-block;
    // replaced HTML elements and an outermost SVG keep their containment either way.
    for tag in [
        "img", "canvas", "video", "iframe", "input", "select", "button",
    ] {
        for (decl, expected) in [
            ("contain:size", (true, true)),
            ("contain:inline-size", (true, false)),
            ("container-type:size", (true, true)),
            ("container-type:inline-size", (true, false)),
            ("contain:strict", (true, true)),
        ] {
            let style = style_of_element(tag, &format!("#c{{display:inline;{decl}}}"));
            assert_eq!(style.has_size_containment(), expected, "{tag} {decl}");
        }
    }
    // The same declarations on a non-replaced inline box still do nothing.
    let span = style_of_element(
        "span",
        "#c{display:inline;contain:size;container-type:size}",
    );
    assert_eq!(span.has_size_containment(), (false, false));
    assert!(!span.has_containment(Contain::SIZE));
    let img = style_of_element("img", "#c{display:inline;contain:paint layout}");
    assert!(img.has_paint_containment());
    assert!(img.has_layout_containment());
}
