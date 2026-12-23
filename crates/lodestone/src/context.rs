//! Context menu information: what is under a point, for an embedder that shows a menu.
//!
//! [`View::context_info`] answers for a viewport point in the same space as pointer input (CSS
//! px, the scroll offset is added here). The view itself shows nothing: a secondary-button press
//! emits [`crate::ViewEvent::ContextMenuRequested`] (see the `pointer` module) and the embedder
//! asks for the info at that point.
//!
//! - `link`: the nearest ancestor-or-self `<a href>`, or the first matching `<area href>` of an
//!   image map under the point, resolved against the base URL and checked like a click (`http`,
//!   `https`, `file`, and same-origin or `data:` downloads; the nearest link decides, so a
//!   `javascript:` or `data:` link gives `None` even inside an outer followable one). `text` is
//!   the link's rendered text (visible text fragments in layout order, white space collapsed), or
//!   the area's `alt`, cut to [`MAX_LINK_TEXT`] chars.
//! - `image`: the `<img>` under the point with its current source (the `srcset` choice, see the
//!   `responsive` module), fragment removed, and its `alt` (empty when absent). The resource
//!   policy is not asked: the URL is the page's own, nothing is fetched for it. A link around an
//!   image gives both.
//! - `selection`: the selected text when the point is on it. In a text field or `textarea` with
//!   a selection that is the field's selection (never for a password); elsewhere it is the
//!   document selection when the point is over text inside it (ends included), of the page's
//!   document or of the innermost frame under the point. A selection the point is not on is not
//!   reported, though it still exists ([`View::selected_text`]). Cut to [`MAX_SELECTION`]
//!   chars (copying has no cap of its own).
//! - `editable`: the point is on an enabled text field or `textarea` that is not `readonly`.
//!   A read-only or disabled field is not editable; `contenteditable` is not supported.
//! - `page_url`: the document URL, `None` without a document.
//!
//! A point outside the viewport or not finite gives only `page_url`.

use lode_dom::NodeId;
use lode_dom::forms as f;

use crate::{Page, Url, View, forms, selection};

/// Longest link text reported, in chars.
pub const MAX_LINK_TEXT: usize = 1000;
/// Longest selection reported, in chars.
pub const MAX_SELECTION: usize = 100_000;

/// A link under the point.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContextLink {
    pub url: Url,
    /// The link's rendered text, white space collapsed, at most [`MAX_LINK_TEXT`] chars.
    pub text: String,
}

/// An image under the point.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContextImage {
    /// The current source, resolved against the base URL.
    pub url: Url,
    /// The `alt` attribute, empty when there is none.
    pub alt: String,
}

/// What is under a point, see [`View::context_info`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ContextInfo {
    pub link: Option<ContextLink>,
    pub image: Option<ContextImage>,
    pub selection: Option<String>,
    pub editable: bool,
    pub page_url: Option<Url>,
}

fn cap(s: String, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => s[..i].to_owned(),
        None => s,
    }
}

impl Page {
    fn is_inside(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if n == ancestor {
                return true;
            }
            cur = self.document.flat_parent(n);
        }
        false
    }

    /// The visible text of the fragments inside `link`, white space collapsed.
    fn link_text(&self, link: NodeId) -> String {
        if let Some(el) = self.document.element(link)
            && el.name == "area"
        {
            return el
                .attr("alt")
                .unwrap_or("")
                .chars()
                .take(MAX_LINK_TEXT)
                .collect();
        }
        let runs = selection::collect_runs(&self.document, &self.styles, &self.layout);
        let mut raw = String::new();
        let mut prev: Option<(usize, usize)> = None;
        for r in runs
            .iter()
            .filter(|r| r.len > 0 && r.frag.visible && self.is_inside(r.node, link))
        {
            if prev.is_some_and(|p| p != (r.block, r.line_no)) {
                raw.push(' ');
            }
            prev = Some((r.block, r.line_no));
            raw.push_str(&r.frag.text);
            if raw.len() > 8 * MAX_LINK_TEXT {
                break;
            }
        }
        let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        cap(collapsed, MAX_LINK_TEXT)
    }
}

impl View {
    /// What is at the viewport point `(x, y)` (see the `context` module documentation).
    pub fn context_info(&self, x: f32, y: f32) -> ContextInfo {
        let mut info = ContextInfo::default();
        let Some(page) = self.page.as_ref() else {
            return info;
        };
        info.page_url = Some(page.url.clone());
        let Some((el, local, text)) = self.locate(x, y) else {
            return info;
        };
        let doc = &page.document;
        if let Some((node, url)) = page.link_of(page.map_area(el, local).unwrap_or(el)) {
            info.link = Some(ContextLink {
                url,
                text: page.link_text(node),
            });
        }
        if let Some(e) = doc.element(el)
            && e.name == "img"
            && let Some(url) = page.images.chosen_url(el)
        {
            info.image = Some(ContextImage {
                url: url.clone(),
                alt: e.attr("alt").unwrap_or("").to_owned(),
            });
        }
        if forms::is_text_control(doc, el) {
            info.editable = f::is_read_write(doc, el);
            let password = doc
                .element(el)
                .is_some_and(|d| f::input_type(d) == Some(f::InputType::Password));
            if !password && let Some((s, e)) = doc.control_selection(el) {
                let text: String = f::current_text(doc, el)
                    .chars()
                    .skip(s)
                    .take(e - s)
                    .collect();
                info.selection = Some(cap(text, MAX_SELECTION));
            }
        } else {
            let inside = page.subframes.inside(el, local);
            let selected = if inside {
                page.subframes.selection_text_under(el, local)
            } else if text && page.selection_contains(self.scroll_y, x, y) {
                Some(page.selection_text())
            } else {
                None
            };
            if let Some(t) = selected.filter(|t| !t.is_empty()) {
                info.selection = Some(cap(t, MAX_SELECTION));
            }
        }
        info
    }
}
