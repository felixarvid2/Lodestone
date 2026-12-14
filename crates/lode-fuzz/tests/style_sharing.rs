//! Style sharing (an element taking a copy of an earlier element's computed style when every
//! input of its cascade is the same, see `lode-css/src/cascade.rs`) must not change any
//! computed style: the demo pages and the hello fixture are styled with and without it and
//! every element's results are compared.

use std::path::{Path, PathBuf};

use lode_css::{
    ContainerSizes, NoFontMetrics, Origin, PseudoElement, StyledDocument, Viewport,
    compute_styles_unshared, compute_styles_with_fonts, parse_stylesheet, user_agent_stylesheet,
};
use lode_dom::{Document, NodeId};

fn pages() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out: Vec<PathBuf> = std::fs::read_dir(root.join(".github/pages/demo"))
        .expect("demo pages")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "html"))
        .collect();
    out.sort();
    out.push(root.join("tests/fixtures/hello.html"));
    out
}

/// The text of every `<style>` element, in document order.
fn style_texts(doc: &Document) -> Vec<String> {
    doc.descendants(doc.root())
        .filter(|&n| doc.element(n).is_some_and(|e| e.name == "style"))
        .map(|n| doc.text_content(n))
        .collect()
}

fn dump(st: &StyledDocument, n: NodeId) -> String {
    let mut s = format!("{:?}", st.get(n));
    for which in [
        PseudoElement::Before,
        PseudoElement::After,
        PseudoElement::Marker,
    ] {
        s.push_str(&format!("|{which:?} {:?}", st.pseudo(n, which)));
    }
    if let Some(base) = st.get(n) {
        s.push_str(&format!("|letter {:?}", st.first_letter_style(n, base)));
    }
    s.push_str(&format!("|line {:?}", st.first_line(n)));
    s.push_str(&format!("|sel {:?}", st.selection_style(n)));
    s
}

#[test]
fn demo_pages_style_the_same_with_and_without_sharing() {
    let pages = pages();
    assert!(pages.len() >= 22, "{}", pages.len());
    for page in pages {
        let html = std::fs::read_to_string(&page).expect("page");
        let doc = lode_html::parse(&html);
        let author: Vec<_> = style_texts(&doc)
            .iter()
            .map(|t| parse_stylesheet(t, Origin::Author))
            .collect();
        let mut sheets = vec![user_agent_stylesheet()];
        sheets.extend(author.iter());
        let vp = Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let sizes = ContainerSizes::new();
        let shared = compute_styles_with_fonts(&doc, &sheets, vp, &sizes, &NoFontMetrics);
        let plain = compute_styles_unshared(&doc, &sheets, vp, &sizes, &NoFontMetrics);
        let mut elements = 0;
        for n in doc.descendants(doc.root()) {
            if doc.element(n).is_some() {
                elements += 1;
            }
            assert_eq!(
                dump(&shared, n),
                dump(&plain, n),
                "{} {n:?}",
                page.display()
            );
        }
        assert!(elements > 3, "{}", page.display());
    }
}
