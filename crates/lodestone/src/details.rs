//! `<details>` and `<summary>` (HTML §4.11.1, rendering in §15.5.4).
//!
//! - **Rendering** is in the user-agent sheet (`details > summary:first-of-type` is a
//!   `list-item` with a `disclosure-closed` / `disclosure-open` marker, a `details` without a
//!   summary gets a generated "Details" block) and in box generation (a closed `details` renders
//!   only its first `summary` child, see `lode_layout::box_gen`). Toggling only has to flip the
//!   `open` attribute through the document's mutation API: the mutation log restyles and
//!   regenerates the boxes like any other DOM edit.
//! - **Click**: a primary press and release on the same details-toggling spot toggles. The spot is
//!   the first `summary` child of a `details` or anything inside it that is not interactive content
//!   (links, form controls, `label`, ...), or, for a `details` without a `summary`, its generated
//!   default summary line.
//! - **Keyboard**: the first `summary` of a `details` is focusable (in the Tab order like a link);
//!   Enter and Space on it toggle.
//! - **Exclusivity** ("ensure details exclusivity", HTML §4.11.1): `details` elements of one
//!   document with the same non-empty `name` form a group; opening one closes the others, and at
//!   load only the first open one of a group stays open. Done for the user's toggle and at load;
//!   an `open` set through [`View::mutate`] does not close the others (not done).
//!
//! Not done: the `toggle` event, `::details-content`, `hidden=until-found`, find-in-page opening
//! a closed `details`, animations. The default summary is generated content, so it is not
//! focusable and has no Tab stop.

use std::collections::HashSet;

use lode_dom::{Document, NodeId};

use crate::View;

/// Ancestors a click target is walked up through.
const MAX_ANCESTORS: usize = 256;

/// Whether `node` is the summary of its parent `details` (its first `summary` child).
pub(crate) fn is_summary_widget(doc: &Document, node: NodeId) -> bool {
    doc.node(node)
        .parent()
        .is_some_and(|p| doc.is_details(p) && doc.first_summary(p) == Some(node))
}

/// Interactive content (HTML §3.2.5.2.7) that handles a click itself.
fn interactive(doc: &Document, n: NodeId) -> bool {
    let Some(e) = doc.element(n) else {
        return false;
    };
    if e.namespace != lode_dom::Namespace::Html {
        return false;
    }
    match e.name.as_str() {
        "a" => e.attr("href").is_some(),
        "button" | "select" | "textarea" | "label" | "iframe" | "embed" | "object" => true,
        "input" => !e
            .attr("type")
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("hidden")),
        "audio" | "video" => e.attr("controls").is_some(),
        "img" => e.attr("usemap").is_some(),
        _ => false,
    }
}

/// The `details` that a click on element `t` toggles through a real `summary`: `None` inside
/// interactive content or outside any summary.
fn summary_click(doc: &Document, t: NodeId) -> Option<NodeId> {
    let mut cur = Some(t);
    for _ in 0..MAX_ANCESTORS {
        let n = cur?;
        if interactive(doc, n) {
            return None;
        }
        if is_summary_widget(doc, n) {
            return doc.node(n).parent();
        }
        cur = doc.node(n).parent();
    }
    None
}

/// The border box of the first child of the box of `node` when that child has no element (the
/// generated default summary of a `details` without `summary`).
fn generated_first_child(
    b: &lode_layout::LayoutBox,
    node: NodeId,
    frame: lode_layout::Point,
) -> Option<lode_layout::Rect> {
    let own = lode_layout::content_origin(b, frame);
    if b.node == Some(node) {
        return b
            .children
            .first()
            .filter(|c| c.node.is_none())
            .map(|c| lode_layout::placed_border_box(c, own));
    }
    b.children
        .iter()
        .find_map(|c| generated_first_child(c, node, own))
}

impl View {
    /// The `details` a click at viewport point `(x, y)` would toggle.
    fn details_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let page = self.page.as_ref()?;
        let (target, _, _) = self.locate(x, y)?;
        let doc = &page.document;
        if let Some(d) = summary_click(doc, target) {
            return Some(d);
        }
        // The default summary: a click on the details itself, inside its generated first line.
        if doc.is_details(target) && doc.first_summary(target).is_none() {
            let r = generated_first_child(
                page.layout.root.as_ref()?,
                target,
                lode_layout::Point::default(),
            )?;
            let y = y + self.scroll_y;
            if x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height {
                return Some(target);
            }
        }
        None
    }

    /// A primary press at viewport point `(x, y)`: remembers the details it may toggle.
    pub(crate) fn details_press(&mut self, x: f32, y: f32) {
        self.pointer.details_press = self.details_at(x, y);
    }

    /// A primary release at `(x, y)`: toggles if the press began on the same details.
    pub(crate) fn details_release(&mut self, x: f32, y: f32) {
        let Some(pressed) = self.pointer.details_press.take() else {
            return;
        };
        if self.details_at(x, y) == Some(pressed) {
            self.toggle_details(pressed);
        }
    }

    /// Enter or Space on the focused element: toggles it if it is a summary. True if handled.
    pub(crate) fn details_key(&mut self) -> bool {
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let Some(node) = page.document.focus() else {
            return false;
        };
        if !is_summary_widget(&page.document, node) {
            return false;
        }
        let Some(details) = page.document.node(node).parent() else {
            return false;
        };
        self.toggle_details(details);
        true
    }

    /// Flips `open` on `details` through the mutation API (so dirty tracking restyles and the
    /// boxes are regenerated); opening closes the other open details of its `name` group.
    pub(crate) fn toggle_details(&mut self, details: NodeId) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.document;
        if !doc.is_details(details) {
            return;
        }
        if doc
            .element(details)
            .is_some_and(|e| e.attr("open").is_some())
        {
            doc.remove_attribute(details, "open");
        } else {
            doc.set_attribute(details, "open", "");
            close_others(doc, details);
        }
        self.state_changed();
    }
}

/// The `name` of a details element (`None` when absent or empty).
fn group_name(doc: &Document, n: NodeId) -> Option<&str> {
    doc.element(n)?.attr("name").filter(|s| !s.is_empty())
}

/// Closes every other open `details` with the same `name` as `keep`.
fn close_others(doc: &mut Document, keep: NodeId) {
    let Some(name) = group_name(doc, keep).map(str::to_owned) else {
        return;
    };
    let others: Vec<NodeId> = doc
        .descendants(doc.root())
        .filter(|&n| {
            n != keep
                && doc.is_details(n)
                && doc.element(n).is_some_and(|e| e.attr("open").is_some())
                && group_name(doc, n) == Some(name.as_str())
        })
        .collect();
    for n in others {
        doc.remove_attribute(n, "open");
    }
}

/// At load: of each `name` group keeps only the first open `details` (tree order) open.
pub(crate) fn ensure_exclusivity(doc: &mut Document) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut close: Vec<NodeId> = Vec::new();
    for n in doc.descendants(doc.root()) {
        if !doc.is_details(n) || doc.element(n).is_none_or(|e| e.attr("open").is_none()) {
            continue;
        }
        if let Some(name) = group_name(doc, n)
            && !seen.insert(name.to_owned())
        {
            close.push(n);
        }
    }
    for n in close {
        doc.remove_attribute(n, "open");
    }
}
