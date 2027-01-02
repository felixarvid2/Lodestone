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
///
/// The walk is bounded by depth and a node budget, and never panics on any tree.
pub fn is_space_like(doc: &Document, styles: &StyledDocument, node: NodeId) -> bool {
    let mut budget = 65_536usize;
    space_like(doc, styles, node, 0, &mut budget)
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
            let style = styles.get(node);
            if style.is_some_and(|s| {
                matches!(
                    s.display,
                    lode_css::Display::None | lode_css::Display::Contents
                ) || matches!(
                    s.position,
                    lode_css::Position::Absolute | lode_css::Position::Fixed
                )
            }) {
                return true;
            }
            for c in doc.flat_children(node) {
                if let Some(s) = styles.get(c)
                    && (matches!(
                        s.display,
                        lode_css::Display::None | lode_css::Display::Contents
                    ) || matches!(
                        s.position,
                        lode_css::Position::Absolute | lode_css::Position::Fixed
                    ))
                {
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
