use super::*;
fn image(s: &str) -> DecodedImage {
    decode(s.as_bytes(), &ImageLimits::DEFAULT).unwrap()
}
fn px(i: &DecodedImage, x: u32, y: u32) -> [u8; 4] {
    let start = ((i.width() * y + x) * 4) as usize;
    i.rgba()[start..start + 4].try_into().unwrap()
}
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn intrinsic_viewbox_meet_and_stretch() {
    let i = image(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40px" height="20" viewBox="1 1 4 4">
    <rect x="1" y="1" width="100%" height="100%" fill="red"/></svg>"#,
    );
    assert_eq!((i.width(), i.height()), (40, 20));
    assert_eq!(px(&i, 5, 10), [0; 4]);
    assert_eq!(px(&i, 15, 12), RED);
    let i = image(
        r#"<svg viewBox="0 0 2 3" width="20"><rect width="100%" height="100%" fill="blue"/></svg>"#,
    );
    assert_eq!((i.width(), i.height()), (20, 30));
    assert_eq!(px(&i, 15, 25), BLUE);
    let i = image(
        r#"<svg width="30" height="10" viewBox="0 0 1 1" preserveAspectRatio="none">
        <circle cx=".5" cy=".5" r=".5" fill="red"/></svg>"#,
    );
    assert_eq!(px(&i, 4, 5), RED);
}
#[test]
fn style_symbol_transform_and_clip() {
    let i = image(
        r##"<svg viewBox="0 0 32 32"><style>rect{fill:green}.a{fill:red}#b{fill:blue}</style>
    <defs><symbol id="sym" viewBox="0 0 4 4"><rect width="4" height="4" class="a"/></symbol>
    <clipPath id="hole"><circle cx="8" cy="8" r="6"/></clipPath></defs>
    <g transform="translate(2 2)" clip-path="url(#hole)"><use width="16" height="16" href="#sym"/></g>
    <rect x="24" width="8" height="32" fill="red" id="b"/><rect x="24" width="8" height="8" style="fill:red"/>
    </svg>"##,
    );
    assert_eq!(px(&i, 10, 10), RED);
    assert_eq!(px(&i, 2, 2), [0; 4]);
    assert_eq!(px(&i, 28, 21), BLUE);
    assert_eq!(px(&i, 28, 3), RED);
}
#[test]
fn paths_arcs_holes_and_dashed_strokes() {
    let i = image(
        r#"<svg viewBox="0 0 50 32">
        <path d="M2 14a12 12 0 1 1 24 0A12 12 0 1 1 2 14zM10 10h8v8H10V10z" fill="red" fill-rule="evenodd"/>
        <line x1="30" x2="50" y1="8" y2="8" stroke="blue" stroke-width="4" stroke-dasharray="5 5"/>
        <path d="M30 20Q30 16 34 20T38 20C40 20 40 22 42 20S44 16 46 20V28H30Z" fill="blue"/>
        </svg>"#,
    );
    assert_eq!(px(&i, 14, 14), [0; 4]);
    assert_eq!(px(&i, 5, 14), RED);
    assert_eq!(px(&i, 32, 8), BLUE);
    assert_eq!(px(&i, 37, 8), [0; 4]);
    assert_eq!(px(&i, 34, 25), BLUE);
}
#[test]
fn gradients_and_group_opacity() {
    let i = image(
        r##"<svg viewBox="0 0 60 20"><defs>
    <linearGradient id="l"><stop offset="0" stop-color="red"/><stop offset="100%" style="stop-color:blue"/></linearGradient>
    <radialGradient id="r" href="#l"/></defs>
    <rect width="20" height="20" fill="url(#l)"/>
    <ellipse cx="30" cy="10" rx="10" ry="10" fill="url(#r)"/>
    <g fill="red" opacity=".5"><polygon points="40,0 60,0 60,20 40,20"/>
      <polyline points="40,0 60,0 60,20 40,20"/></g></svg>"##,
    );
    assert!(px(&i, 1, 10)[0] > 200 && px(&i, 18, 10)[2] > 200);
    assert!(px(&i, 30, 10)[0] > 200 && px(&i, 38, 10)[2] > 200);
    assert!((127..=128).contains(&px(&i, 48, 14)[3]));
}
#[test]
fn bundled_text_and_tspan_draw_ink() {
    let i = image(
        r#"<svg viewBox="0 0 100 32"><text x="2" y="24" font-size="24" fill="red">A<tspan x="53" fill="blue">B</tspan></text></svg>"#,
    );
    assert!(i.rgba().chunks_exact(4).any(|p| p == RED));
    assert!(i.rgba().chunks_exact(4).any(|p| p == BLUE));
}
#[test]
fn inert_content_and_internal_only_references() {
    let i = image(
        r#"<svg viewBox="0 0 10 10" onload="throw 1"><script>throw 1</script>
        <style>@import url(https://other.invalid/file);</style><image href="https://other.invalid/x"/>
        <foreignObject><rect width="10" height="10"/></foreignObject>
        <use href="other.svg#r"/><defs><rect id="r" width="10" height="10"/></defs></svg>"#,
    );
    assert!(i.rgba().iter().all(|&b| b == 0));
}
#[test]
fn malformed_recursive_and_over_budget_documents_are_bounded() {
    for s in [
        "<not-svg/>",
        "<svg>",
        r#"<svg width="100000" height="1"/>"#,
        r##"<svg><use id="x" href="#x"/></svg>"##,
        r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///missing">]><svg>&x;</svg>"#,
    ] {
        assert!(decode(s.as_bytes(), &ImageLimits::DEFAULT).is_err(), "{s}");
    }
    let deep = format!("<svg>{}{}</svg>", "<g>".repeat(60), "</g>".repeat(60));
    assert!(decode(deep.as_bytes(), &ImageLimits::DEFAULT).is_err());
    let limits = ImageLimits {
        max_pixels: 10,
        ..ImageLimits::DEFAULT
    };
    assert!(decode(b"<svg viewBox='0 0 6 6'/>", &limits).is_err());
    for d in ["M1 1 z5", "M30 2 a1e- 1", "é", "L2 2", "M+ 2", "M0,0X0,1"] {
        assert!(path::parse(d, &mut 10).is_none());
    }
}

#[test]
fn zero_viewbox_does_not_paint_into_a_nonempty_viewport() {
    for size in ["8 0", "0 8"] {
        let i = image(&format!(
            r#"<svg width="8" height="8" viewBox="0 0 {size}"><rect width="100%" height="100%"/></svg>"#
        ));
        assert!(i.rgba().iter().all(|b| *b == 0));
    }
}

#[test]
fn inherited_paint_order_applies_before_fill() {
    for (order, expected) in [
        ("stroke", RED),
        ("markers stroke fill", RED),
        ("stroke stroke", RED),
        ("normal", BLUE),
        ("fill stroke", BLUE),
    ] {
        let i = image(&format!(
            r#"<svg width="30" height="30"><g paint-order="stroke"><rect style="paint-order:{order}" x="5" y="5" width="20" height="20" fill="red" stroke="blue" stroke-width="8"/></g></svg>"#
        ));
        assert_eq!(px(&i, 6, 12), expected, "{order}");
        assert_eq!(px(&i, 3, 12), BLUE);
    }
}

mod snapshot {
    //! `inline::painted_source` and `draw`: an `<svg>` of a document with its computed styles.
    use super::super::inline::{painted_source, uncovered_rules};
    use super::{BLUE, RED, px};
    use lode_css::{Origin, StyledDocument, compute_styles, parse_stylesheet};
    use lode_dom::{Document, NodeId};
    use lode_image::ImageLimits;

    fn page(body: &str, css: &str) -> (Document, StyledDocument) {
        let doc = lode_html::parse(&format!("<!DOCTYPE html>{body}"));
        let sheet = parse_stylesheet(css, Origin::Author);
        let styled = compute_styles(&doc, &[&sheet]);
        (doc, styled)
    }

    fn find(doc: &Document, id: &str) -> Option<NodeId> {
        let has = |n: &NodeId| doc.element(*n).is_some_and(|e| e.attr("id") == Some(id));
        doc.descendants(doc.root()).find(has)
    }

    fn source(body: &str, css: &str, budget: &mut usize) -> Option<String> {
        let (doc, styled) = page(body, css);
        let id = find(&doc, "x").unwrap();
        painted_source(&doc, &styled, id, budget, "", |i| find(&doc, i))
    }

    #[test]
    fn a_reference_comes_along_once_and_a_missing_one_does_not() {
        let body = "<svg><g id=a><use href='#b'/></g><path id=b /></svg>
            <svg id=x><use href='#a'/><use href='#a'/><use href='#none'/><path id=own /><use href='#own'/></svg>";
        let s = source(body, "", &mut 100_000).unwrap();
        for id in ["a", "b", "own"] {
            assert_eq!(s.matches(&format!(" id=\"{id}\"")).count(), 1, "{id}: {s}");
        }
        assert!(s.ends_with("</defs></svg>"), "{s}");
        // Two that refer to each other end.
        let body = "<svg id=y><use id=z href='#x'/></svg><svg id=x><use href='#y'/></svg>";
        assert!(source(body, "", &mut 100_000).is_some());
    }

    #[test]
    fn the_budget_is_spent_and_kept() {
        let mut budget = 100_000;
        let s = source("<svg id=x><path/></svg>", "", &mut budget).unwrap();
        assert_eq!(budget, 100_000 - s.len());
        let mut budget = 20;
        assert!(source("<svg id=x><path/></svg>", "", &mut budget).is_none());
    }

    #[test]
    fn the_document_cannot_write_computed_values() {
        let body = "<svg id=x lode-computed='fill:red'><path lode-computed='fill:red'/></svg>";
        let s = source(body, "", &mut 100_000).unwrap();
        assert!(!s.contains("red"), "{s}");
        let css = "path { fill: url('#a;stroke:red') blue; font-family: 'x;stroke:red' }";
        let s = source("<svg id=x><path/></svg>", css, &mut 100_000).unwrap();
        assert!(!s.contains("red"), "{s}");
    }

    #[test]
    fn it_is_drawn_at_the_size_and_scale_asked_for() {
        let body = "<svg id=x viewBox='0 0 2 1'><path d='M0 0h1v1h-1z'/><path class=b d='M1 0h1v1h-1z'/></svg>";
        let s = source(body, "svg { fill: red } .b { fill: blue }", &mut 100_000).unwrap();
        let mut work = u64::MAX;
        let i =
            super::super::draw(&s, (20.0, 10.0), 2.0, &ImageLimits::DEFAULT, &mut work).unwrap();
        assert_eq!((i.width(), i.height()), (40, 20));
        assert_eq!((px(&i, 19, 10), px(&i, 20, 10)), (RED, BLUE));
        assert!(work < u64::MAX);
        let none = super::super::draw(&s, (20.0, 10.0), 2.0, &ImageLimits::DEFAULT, &mut 0);
        assert!(none.is_err());
    }

    #[test]
    fn only_rules_without_a_computed_value_reach_the_drawing() {
        let css = ".a{fill:red}.b{clip-path:url(#c)}.d{mask:url(#m);fill:red}.e{color:red}";
        assert_eq!(
            uncovered_rules(css),
            ".b{clip-path:url(#c)}.d{mask:url(#m);fill:red}"
        );
    }
}
