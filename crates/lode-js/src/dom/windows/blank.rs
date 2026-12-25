//! The documents of blank frames that share no engine with the page: those that run no scripts
//! (`sandbox="allow-same-origin"`), which has the page's own context stand in. The document of any
//! other blank frame is the real one (see [`super::names`]).
//!
//! An `iframe` that has loaded nothing shows `about:blank`, a document of this page's own
//! origin that only this page's scripts can fill: `contentDocument` and
//! `contentWindow.document` give it. It lives in the page's own realm, like the document of a
//! `DOMParser`, so no object of another context is involved. It runs no scripts and has no
//! layout. What is written there reaches the frame as markup, which the frame then loads in a
//! context of its own, as it would a `srcdoc` (see [`crate::JsContext::written_frames`]).

use std::rc::Rc;

use boa_engine::{Context, JsObject, JsResult, JsValue};
use lode_dom::{Document, NodeId};

use super::{WindowId, connected, host_of};
use crate::dom::{Shared, markup, this_document};

/// Blank documents one context keeps at a time; past this `contentDocument` is `null`.
const MAX_BLANK: usize = 64;

/// The document of one blank frame.
pub(in crate::dom) struct Blank {
    iframe: NodeId,
    /// A frame that is taken out and put back in a later task has another window.
    window: WindowId,
    object: JsObject,
    doc: Rc<Shared>,
}

/// What a script made of the document of a blank frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenFrame {
    pub iframe: NodeId,
    pub html: String,
    /// How many times the document was opened for writing.
    pub opened: u32,
}

/// Whether `iframe` asks for no document, and lets this page into the one it has.
fn asks_for_nothing(d: &Document, iframe: NodeId) -> bool {
    let Some(el) = d.element(iframe).filter(|_| d.is_element(iframe, "iframe")) else {
        return false;
    };
    let src = el.attr("src").unwrap_or_default();
    let src = src.trim_matches(|c: char| c.is_ascii_whitespace());
    let same_origin = el.attr("sandbox").is_none_or(|s| {
        s.split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case("allow-same-origin"))
    });
    el.attr("srcdoc").is_none()
        && (src.is_empty() || src.eq_ignore_ascii_case("about:blank"))
        && same_origin
}

/// The document of the frame `iframe` when it is a blank one, else `null`.
pub(in crate::dom) fn document(s: &Shared, iframe: NodeId, ctx: &mut Context) -> JsResult<JsValue> {
    let blank = connected(s, iframe)? && asks_for_nothing(&*s.doc()?, iframe);
    let shows_blank = || {
        let host = host_of(s)?;
        let window = host.content_window(iframe)?;
        let url = host.url_of(window)?;
        (url.scheme() == "about" && url.path() == "blank").then_some(window)
    };
    let Some(window) = (blank && s.scripting()).then(shows_blank).flatten() else {
        return Ok(JsValue::null());
    };
    let known = |s: &Shared| {
        let windows = s.windows.borrow();
        let known = windows.blank.iter().find(|b| b.window == window);
        known.map(|b| b.object.clone())
    };
    if let Some(object) = known(s) {
        return Ok(object.into());
    }
    sweep(s);
    (s.windows.borrow_mut().blank).retain(|b| b.iframe != iframe);
    if s.windows.borrow().blank.len() >= MAX_BLANK {
        return Ok(JsValue::null());
    }
    let mut doc = lode_html::parse_with_options("", Default::default());
    doc.enable_mutation_log();
    doc.take_mutations();
    let value = markup::inert(ctx, doc)?;
    let (_, shared) = this_document(&value)?;
    shared.frame.set(Some(iframe));
    let object = value.as_object().expect("a document").clone();
    s.windows.borrow_mut().blank.push(Blank {
        iframe,
        window,
        object,
        doc: shared,
    });
    Ok(value)
}

/// Forgets the documents of frames that were taken out: put back, a frame starts afresh.
/// Nothing is known while the host has the page's document.
pub(in crate::dom) fn sweep(s: &Shared) {
    if let Ok(mut windows) = s.windows.try_borrow_mut()
        && !windows.blank.is_empty()
        && (s.doc().is_ok_and(|d| d.document_element().is_some()))
    {
        windows
            .blank
            .retain(|b| connected(s, b.iframe).unwrap_or(true));
    }
}

impl crate::JsCtx<'_> {
    /// The blank frames whose documents scripts changed since the last call.
    pub fn written_frames(&self) -> Vec<WrittenFrame> {
        let Some(s) = &self.dom else {
            return Vec::new();
        };
        let windows = s.windows.borrow();
        let changed = windows.blank.iter().filter_map(|b| {
            let mut doc = b.doc.doc_mut().ok()?;
            if !doc.has_pending_mutations() {
                return None;
            }
            doc.take_mutations();
            Some(WrittenFrame {
                iframe: b.iframe,
                html: markup::document_text(&doc)?,
                opened: b.doc.insertion.borrow().opens,
            })
        });
        changed.collect()
    }
}
