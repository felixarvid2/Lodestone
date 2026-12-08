//! Lookup: `getElementById`, `getElementsByTagName`, `getElementsByClassName`, `querySelector`
//! and `querySelectorAll`.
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
    Builder, MAX_ID_SCAN, MAX_SELECTOR_BYTES, Shared, arg_string, arg_string_required, collections,
    method, read, this_document, this_parent_node, wrap_opt,
};
use std::rc::Rc;

fn get_element_by_id(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_document(this)?;
    let wanted = arg_string(args, 0, ctx)?;
    if wanted.is_empty() {
        return Ok(JsValue::null());
    }
    let found = read(&shared, id, |d| {
        d.descendants(id).take(MAX_ID_SCAN).find(|&n| {
            d.element(n)
                .is_some_and(|e| e.id() == Some(wanted.as_str()))
                && !d.in_template_contents(n)
        })
    })?;
    wrap_opt(&shared, found)
}

fn get_elements_by_tag_name(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (id, shared) = this_parent_node(this)?;
    let name = arg_string_required(args, 0, ctx, "getElementsByTagName")?;
    collections::new_by_tag_name(ctx, &shared, id, &name)
}

fn get_elements_by_class_name(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (id, shared) = this_parent_node(this)?;
    let names = arg_string_required(args, 0, ctx, "getElementsByClassName")?;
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
    let (id, shared) = this_parent_node(this)?;
    let text = arg_string_required(args, 0, ctx, name)?;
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
    let list = SelectorList::parse(&text).map_err(|why| syntax(&why))?;
    let found = read(&shared, id, |d: &Document| list.select(d, id, first_only))?
        .map_err(|e| shared.exc("QuotaExceededError", e.to_string()))?;
    Ok((shared, found))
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
}

/// `Document.prototype`: `getElementById` and the lookup methods.
pub(super) fn document_members(b: &mut Builder<'_>) {
    method(b, "getElementById", 1, get_element_by_id);
    parent_node_members(b);
}
