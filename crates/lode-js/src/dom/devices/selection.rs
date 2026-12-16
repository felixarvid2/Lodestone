//! Selected files belong to the HTML control, not its short-lived JS wrapper.
//! Store the list in the context (a Boa root), never in a node pin or in
//! Shared. Even a File with an expando pointing at its input cannot keep the
//! files of a discarded context alive. No JS runs while the map is borrowed.
use crate::dom::{Shared, forms::control, illegal};
use boa_engine::{Context, JsObject, JsResult, JsValue};
use lode_dom::{Document, NodeId};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};

// A FileList can be assigned to many inputs without another picker request.
const MAX_SELECTIONS: usize = 1024;

// The weak owner keeps the address unique without keeping the document alive.
// The arena generation in NodeId prevents a reused slot inheriting a selection.
type Key = (*const Shared, NodeId);
struct Selection {
    owner: Weak<Shared>,
    list: JsObject,
}
#[derive(Default)]
struct Selections(RefCell<HashMap<Key, Selection>>);

/// Also handles reset and type changes made through the host.
pub(in crate::dom) fn sweep(ctx: &Context) {
    if let Some(state) = ctx.get_data::<Selections>() {
        state.0.borrow_mut().retain(|(_, id), selection| {
            selection
                .owner
                .upgrade()
                .is_some_and(|s| match s.doc.try_borrow() {
                    Ok(doc) => doc.files_selected(*id),
                    Err(_) => true, // Retry after the host releases the document.
                })
        });
    }
}

/// A genuine FileList for the current selection, without reading any public property.
pub(in crate::dom) fn list(ctx: &Context, s: &Rc<Shared>, doc: &Document, id: NodeId) -> JsValue {
    if doc.files_selected(id)
        && let Some(state) = ctx.get_data::<Selections>()
        && let Some(selection) = state.0.borrow().get(&(Rc::as_ptr(s), id))
    {
        return selection.list.clone().into();
    }
    JsValue::null()
}

/// Read the selected list, clear it with null or install a nonempty one.
/// Only the private picker binding can pass a list, after its brand check.
pub(super) fn access(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = control(&args[1], "input")?;
    let key = (Rc::as_ptr(&s), id);
    let Some(value) = args.get(2) else {
        return Ok(list(ctx, &s, &*s.doc()?, id));
    };
    if value.is_null() {
        s.doc_mut()?.set_files_selected(id, false);
        if let Some(state) = ctx.get_data::<Selections>() {
            state.0.borrow_mut().remove(&key);
        }
        return Ok(JsValue::undefined());
    }
    let list = value.as_object().ok_or_else(illegal)?;
    if !ctx.has_data::<Selections>() {
        ctx.insert_data(Selections::default());
    }
    let state = ctx.get_data::<Selections>().ok_or_else(illegal)?;
    if state.0.borrow().len() >= MAX_SELECTIONS && !state.0.borrow().contains_key(&key) {
        sweep(ctx);
    }
    let mut map = state.0.borrow_mut();
    if map.len() >= MAX_SELECTIONS && !map.contains_key(&key) {
        return Err(s.exc("QuotaExceededError", "Too many selected file inputs"));
    }
    let mut doc = s.doc_mut()?;
    doc.set_files_selected(id, true);
    if !doc.files_selected(id) {
        return Err(illegal());
    }
    // Only a completed host pick counts as interaction. Assigning .files
    // from another control never supplies this private flag.
    if args.get(3).and_then(JsValue::as_boolean) == Some(true) {
        doc.mark_interaction(id, true);
    }
    map.insert(
        key,
        Selection {
            owner: Rc::downgrade(&s),
            list,
        },
    );
    Ok(JsValue::undefined())
}

/// Move only existing selections. Import and clone copy markup alone.
pub(in crate::dom) fn adopt(
    ctx: &Context,
    source: (&Rc<Shared>, &mut Document),
    dest: (&Rc<Shared>, &mut Document),
    nodes: impl Iterator<Item = (NodeId, NodeId)>,
) {
    let Some(state) = ctx.get_data::<Selections>() else {
        return;
    };
    let mut map = state.0.borrow_mut();
    for (old, new) in nodes {
        if source.1.files_selected(old)
            && let Some(mut item) = map.remove(&(Rc::as_ptr(source.0), old))
        {
            source.1.set_files_selected(old, false);
            dest.1.set_files_selected(new, true);
            item.owner = Rc::downgrade(dest.0);
            map.insert((Rc::as_ptr(dest.0), new), item);
        }
    }
}
