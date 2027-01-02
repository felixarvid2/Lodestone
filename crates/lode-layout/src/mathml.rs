//! MathML layout support (MathML Core): the box classification used by box generation and
//! layout, and the definition of space-like elements (MathML Core §3.2.5.1).
//!
//! Implemented here: the `mspace` element with its `width`, `height` and `depth` attributes
//! (via presentational hints in `lode-css` and the requested line-ascent), `mrow` layout with
//! alphabetic baselines for the grouping elements, unknown MathML elements, and the inline
//! preferred widths of those rows. The other layout algorithms of MathML Core (fractions,
//! radicals, scripts, stretchy operators, tables and operator spacing) are not implemented yet:
//! their elements lay out as rows, with rows of the children placed on one baseline.

use lode_css::{ComputedStyle, StyledDocument};
use lode_dom::{Document, NodeData, NodeId};

/// How a MathML element with `display: block math` or `display: inline math` is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MathRole {
    /// An `mrow`-like element: children in a row on one alphabetic baseline. Grouping
    /// elements, the `math` root, unknown MathML elements and the elements whose layout is not
    /// implemented yet (fractions, radicals, scripts) all use this.
    Row,
    /// An `mi`, `mn`, `mo`, `mtext` or `ms` token: its text/inline content laid out as text.
    Token,
    /// An `mspace` empty box sized by its CSS `width`/`height` properties and its requested
    /// line-ascent.
    Space,
}

/// The math layout role of `element` when its computed display is `block math` or
/// `inline math` (MathML Core §3.2, §4.1). `None` for non-MathML elements and elements whose
/// display the author overrode to a CSS value, which are laid out by CSS.
pub(crate) fn role(element: &lode_dom::ElementData, style: &ComputedStyle) -> Option<MathRole> {
    if element.namespace != lode_dom::Namespace::MathMl || !style.display.is_math() {
        return None;
    }
    Some(match element.name.as_str() {
        "mspace" => MathRole::Space,
        "mi" | "mn" | "mo" | "mtext" | "ms" => MathRole::Token,
        _ => MathRole::Row,
    })
}

/// The grouping elements of MathML Core §2.1: `maction`, `math`, `merror`, `mphantom`,
/// `mprescripts`, `mrow`, `mstyle`, `semantics`, and unknown MathML elements (and anonymous
/// `mrow` boxes, which callers represent as `None`).
fn is_grouping(name: &str) -> bool {
    matches!(
        name,
        "maction"
            | "math"
            | "merror"
            | "mphantom"
            | "mprescripts"
            | "mrow"
            | "mstyle"
            | "semantics"
    ) || !matches!(
        name,
        "annotation"
            | "annotation-xml"
            | "mfrac"
            | "mi"
            | "mmultiscripts"
            | "mn"
            | "mo"
            | "mover"
            | "mpadded"
            | "mroot"
            | "ms"
            | "mspace"
            | "msqrt"
            | "msub"
            | "msubsup"
            | "msup"
            | "mtable"
            | "mtd"
            | "mtext"
            | "mtr"
            | "munder"
            | "munderover"
    )
}

/// Whether `node` is a space-like element (MathML Core §3.2.5.1): an `mtext` or `mspace`, or a
/// grouping element or `mpadded` all of whose in-flow children are space-like. An anonymous
/// `mrow` box (a text node or an element without its own element box) counts as space-like
/// when its content is all space-like; a text node with non-whitespace content is not.
/// Out-of-flow and `display: none` children do not take part; a queried node that is itself
/// out of flow or `display: none` generates no box in flow and counts as space-like.
///
/// The walk is bounded by depth and a node budget, and never panics on any tree.
pub fn is_space_like(doc: &Document, styles: &StyledDocument, node: NodeId) -> bool {
    let mut budget = 65_536usize;
    space_like(doc, styles, node, 0, &mut budget)
}

fn out_of_flow_or_hidden(styles: &StyledDocument, node: NodeId) -> bool {
    styles.get(node).is_some_and(|s| {
        s.display == lode_css::Display::None
            || matches!(
                s.position,
                lode_css::Position::Absolute | lode_css::Position::Fixed
            )
    })
}

fn space_like(
    doc: &Document,
    styles: &StyledDocument,
    node: NodeId,
    depth: usize,
    budget: &mut usize,
) -> bool {
    if depth > 256 || *budget == 0 {
        return false;
    }
    *budget -= 1;
    match doc.data(node) {
        NodeData::Element(e) => {
            if e.namespace != lode_dom::Namespace::MathMl {
                return false;
            }
            if matches!(e.name.as_str(), "mtext" | "mspace") {
                return true;
            }
            if !is_grouping(&e.name) && e.name != "mpadded" {
                return false;
            }
            if out_of_flow_or_hidden(styles, node) {
                return true;
            }
            for c in doc.flat_children(node) {
                if out_of_flow_or_hidden(styles, c) {
                    continue;
                }
                if !space_like(doc, styles, c, depth + 1, budget) {
                    return false;
                }
            }
            true
        }
        NodeData::Text(text) => text
            .chars()
            .all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_css::ComputedStyle;
    use lode_dom::{Attribute, Namespace};

    struct Doc {
        doc: Document,
        styles: StyledDocument,
    }

    impl Doc {
        fn new() -> Self {
            Doc {
                doc: Document::new(),
                styles: StyledDocument::default(),
            }
        }

        fn el(&mut self, parent: NodeId, name: &str) -> NodeId {
            let n = self
                .doc
                .create_element_in(name, Namespace::MathMl, Vec::<Attribute>::new());
            self.doc.append_child(parent, n).expect("append");
            n
        }

        fn html(&mut self, parent: NodeId, name: &str) -> NodeId {
            let n = self.doc.create_element(name, Vec::new());
            self.doc.append_child(parent, n).expect("append");
            n
        }

        fn text(&mut self, parent: NodeId, s: &str) -> NodeId {
            let t = self.doc.create_text(s);
            self.doc.append_child(parent, t).expect("append");
            t
        }

        fn space_like(&self, n: NodeId) -> bool {
            is_space_like(&self.doc, &self.styles, n)
        }
    }

    #[test]
    fn tokens_are_space_like() {
        let mut d = Doc::new();
        let root = d.el(d.doc.root(), "math");
        let mtext = d.el(root, "mtext");
        let mspace = d.el(root, "mspace");
        let mi = d.el(root, "mi");
        assert!(d.space_like(mtext));
        assert!(d.space_like(mspace));
        assert!(!d.space_like(mi));
        let non_ws = d.text(mtext, "x");
        assert!(!d.space_like(non_ws));
        let ws = d.text(mtext, " \t\n");
        assert!(d.space_like(ws));
    }

    #[test]
    fn grouping_and_mpadded_depend_on_their_children() {
        let mut d = Doc::new();
        let root = d.el(d.doc.root(), "math");
        for name in ["mrow", "mpadded", "mstyle", "unknownEl"] {
            let g = d.el(root, name);
            assert!(d.space_like(g), "empty {name}");
            let mspace = d.el(g, "mspace");
            assert!(d.space_like(g), "{name} with mspace");
            let mi = d.el(g, "mi");
            assert!(!d.space_like(g), "{name} with mi");
            d.doc.detach(mi);
            let text = d.text(g, "x");
            assert!(!d.space_like(g), "{name} with text");
            d.doc.detach(text);
            d.doc.detach(mspace);
            assert!(d.space_like(g), "{name} back to empty");
        }
    }

    #[test]
    fn display_contents_looks_through_to_its_children() {
        let mut d = Doc::new();
        let root = d.el(d.doc.root(), "math");
        let row = d.el(root, "mrow");
        let inner = d.el(row, "mrow");
        d.styles.set(
            inner,
            ComputedStyle {
                display: lode_css::Display::Contents,
                ..ComputedStyle::default()
            },
        );
        let mi = d.el(inner, "mi");
        assert!(!d.space_like(row), "contents with mi");
        d.doc.detach(mi);
        d.el(inner, "mspace");
        assert!(d.space_like(row), "contents with mspace");
    }

    #[test]
    fn out_of_flow_and_hidden_children_are_skipped() {
        let mut d = Doc::new();
        let root = d.el(d.doc.root(), "math");
        let row = d.el(root, "mrow");
        let mi = d.el(row, "mi");
        d.styles.set(
            mi,
            ComputedStyle {
                position: lode_css::Position::Absolute,
                ..ComputedStyle::default()
            },
        );
        let hidden = d.el(row, "mtext");
        d.styles.set(
            hidden,
            ComputedStyle {
                display: lode_css::Display::None,
                ..ComputedStyle::default()
            },
        );
        d.el(row, "mspace");
        assert!(d.space_like(row));
        // A queried grouping node that is itself out of flow or hidden counts as space-like.
        let floating = d.el(root, "mrow");
        d.el(floating, "mi");
        d.styles.set(
            floating,
            ComputedStyle {
                position: lode_css::Position::Absolute,
                ..ComputedStyle::default()
            },
        );
        assert!(d.space_like(floating));
        let hidden_row = d.el(root, "mrow");
        d.el(hidden_row, "mi");
        d.styles.set(
            hidden_row,
            ComputedStyle {
                display: lode_css::Display::None,
                ..ComputedStyle::default()
            },
        );
        assert!(d.space_like(hidden_row));
    }

    #[test]
    fn non_mathml_elements_are_not_space_like() {
        let mut d = Doc::new();
        let root = d.el(d.doc.root(), "math");
        let row = d.el(root, "mrow");
        let span = d.html(row, "span");
        d.el(span, "mspace");
        assert!(!d.space_like(span));
    }

    #[test]
    fn space_like_walk_is_bounded() {
        let mut d = Doc::new();
        let root_row = d.el(d.doc.root(), "mrow");
        let mut parent = root_row;
        for _ in 0..1_000 {
            parent = d.el(parent, "mrow");
        }
        d.el(parent, "mspace");
        // Deeper than the 256-level bound: false, and no stack overflow.
        assert!(!d.space_like(root_row));
    }
}
