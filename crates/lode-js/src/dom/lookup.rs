//! Lookup: `getElementById`, `getElementsByTagName`, `getElementsByTagNameNS`,
//! `getElementsByClassName`, `querySelector` and `querySelectorAll`.
//!
//! Selectors go through `lode_css::SelectorList`, the parser and matcher of the cascade, run over
//! the bare document (see `lode_css::query` for what that supports: no computed-style
//! pseudo-classes exist to fake, the interaction states come from the document, a selector with a
//! pseudo-element selects nothing, an unsupported selector is a `SyntaxError`). Nothing here
//! enters template contents.

use boa_engine::{Context, JsResult, JsValue};
use lode_css::SelectorList;
use lode_dom::Document;

use super::{
    Builder, MAX_SELECTOR_BYTES, Shared, arg_string, arg_string_required, collections, method,
    read, this_element, this_parent_node, wrap_opt,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

// Conversions can move a fragment or element between document arenas.
// Validate first, then start the lookup from the wrapper after conversion.
fn get_element_by_id(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_parent_node(this)?;
    let wanted = arg_string(args, 0, ctx)?;
    let (id, shared) = this_parent_node(this)?;
    if wanted.is_empty() {
        return Ok(JsValue::null());
    }
    let found = read(&shared, id, |d| d.element_by_id(id, &wanted))?;
    wrap_opt(&shared, found)
}

fn get_elements_by_tag_name(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    this_parent_node(this)?;
    let name = arg_string_required(args, 0, ctx, "getElementsByTagName")?;
    let (id, shared) = this_parent_node(this)?;
    collections::new_by_tag_name(ctx, &shared, id, &name)
}

fn get_elements_by_tag_name_ns(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    document: bool,
) -> JsResult<JsValue> {
    let receiver = if document {
        super::this_document
    } else {
        this_element
    };
    receiver(this)?;
    if args.len() < 2 {
        return Err(super::type_error(
            "getElementsByTagNameNS requires a namespace and a local name",
        ));
    }
    let uri = if args[0].is_null_or_undefined() {
        String::new()
    } else {
        arg_string(args, 0, ctx)?
    };
    let local = arg_string(args, 1, ctx)?;
    let (id, shared) = receiver(this)?;
    collections::live_list(
        ctx,
        &shared,
        id,
        collections::Source::Namespace { uri, local },
        true,
    )
}

fn get_elements_by_class_name(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    this_parent_node(this)?;
    let names = arg_string_required(args, 0, ctx, "getElementsByClassName")?;
    let (id, shared) = this_parent_node(this)?;
    collections::new_by_class_name(ctx, &shared, id, &names)
}

/// Runs the selector in `args[0]` below `this`; the nodes in document order.
fn query(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    first_only: bool,
    name: &str,
) -> JsResult<(Rc<Shared>, Vec<lode_dom::NodeId>)> {
    this_parent_node(this)?;
    let text = arg_string_required(args, 0, ctx, name)?;
    let (id, shared) = this_parent_node(this)?;
    let list = parse(&shared, &text)?;
    let found = read(&shared, id, |d: &Document| list.select(d, id, first_only))?
        .map_err(|e| shared.exc("QuotaExceededError", e.to_string()))?;
    Ok((shared, found))
}

/// The selectors that scripts have asked for: they ask for the same ones again and again.
#[derive(Default)]
pub(super) struct Selectors(RefCell<HashMap<String, Rc<SelectorList>>>);

/// How many selectors [`Selectors`] keeps, and the longest.
const KEPT: usize = 256;
const LONGEST_KEPT: usize = 256;

fn parse(shared: &Shared, text: &str) -> JsResult<Rc<SelectorList>> {
    if let Some(known) = shared.selectors.0.borrow().get(text) {
        return Ok(Rc::clone(known));
    }
    let shown: String = text.chars().take(80).collect();
    let ellipsis = if shown.len() < text.len() { "..." } else { "" };
    let syntax = |why: &str| {
        shared.exc(
            "SyntaxError",
            format!("'{shown}{ellipsis}' is not a valid selector: {why}"),
        )
    };
    if text.len() > MAX_SELECTOR_BYTES {
        return Err(syntax("it is too long"));
    }
    let list = Rc::new(SelectorList::parse(text).map_err(|why| syntax(&why))?);
    if text.len() <= LONGEST_KEPT {
        let mut known = shared.selectors.0.borrow_mut();
        if known.len() >= KEPT {
            known.clear();
        }
        known.insert(text.to_owned(), Rc::clone(&list));
    }
    Ok(list)
}

fn closest(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    ancestors: bool,
) -> JsResult<JsValue> {
    this_element(this)?;
    let name = if ancestors { "closest" } else { "matches" };
    let text = arg_string_required(args, 0, ctx, name)?;
    let (id, shared) = this_element(this)?;
    let list = parse(&shared, &text)?;
    let found = read(&shared, id, |d| list.closest(d, id, ancestors))?
        .map_err(|e| shared.exc("QuotaExceededError", e.to_string()))?;
    if ancestors {
        wrap_opt(&shared, found)
    } else {
        Ok(found.is_some().into())
    }
}

pub(super) fn matches(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    closest(this, args, ctx, false)
}

fn query_selector(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (shared, found) = query(this, args, ctx, true, "querySelector")?;
    wrap_opt(&shared, found.first().copied())
}

fn query_selector_all(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (shared, found) = query(this, args, ctx, false, "querySelectorAll")?;
    collections::new_static_list(ctx, &shared, found)
}

/// The `ParentNode` / `NonElementParentNode` members shared by `Element` and `Document`.
fn parent_node_members(b: &mut Builder<'_>) {
    method(b, "getElementsByTagName", 1, get_elements_by_tag_name);
    method(b, "getElementsByClassName", 1, get_elements_by_class_name);
    method(b, "querySelector", 1, query_selector);
    method(b, "querySelectorAll", 1, query_selector_all);
}

/// `Element.prototype`: the lookup methods.
pub(super) fn element_members(b: &mut Builder<'_>) {
    parent_node_members(b);
    method(b, "getElementsByTagNameNS", 2, |t, a, c| {
        get_elements_by_tag_name_ns(t, a, c, false)
    });
    method(b, "matches", 1, matches);
    method(b, "closest", 1, |t, a, c| closest(t, a, c, true));
}

/// `Document.prototype`: `getElementById` and the lookup methods.
pub(super) fn document_members(b: &mut Builder<'_>) {
    method(b, "getElementById", 1, get_element_by_id);
    parent_node_members(b);
    method(b, "getElementsByTagNameNS", 2, |t, a, c| {
        get_elements_by_tag_name_ns(t, a, c, true)
    });
}

pub(super) fn fragment_members(b: &mut Builder<'_>) {
    method(b, "getElementById", 1, get_element_by_id);
    method(b, "querySelector", 1, query_selector);
    method(b, "querySelectorAll", 1, query_selector_all);
}
