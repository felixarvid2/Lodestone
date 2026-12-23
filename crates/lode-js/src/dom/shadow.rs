//! Shadow trees for script: `Element.attachShadow`, `ShadowRoot`, slots and `slotchange`.
//!
//! The tree itself, slot assignment and the flat tree are in `lode_dom` (`shadow.rs`): a shadow
//! root is the hidden first child of its host. The bindings hide that link where they hide the
//! link of template contents (`node::parent`, `node::visible_children`). Event retargeting is in
//! `events.rs`, `adoptedStyleSheets` and `styleSheets` of a shadow root in `sheets.js`.
use std::cell::Cell;
use std::rc::Rc;

use boa_engine::{
    Context, JsResult, JsString, JsValue,
    job::{Job, PromiseJob},
    js_string,
    object::builtins::JsArray,
};
use lode_dom::{Document, NodeId, ShadowInit};

use super::{
    Builder, Shared, arg_node, events, getter, illegal, method, read, this_element, this_wrapper,
    type_error, wrap, wrap_opt,
};

/// Whether a `slotchange` job is queued.
#[derive(Default)]
struct Slots(Cell<bool>);

pub(super) fn install(ctx: &mut Context) {
    ctx.insert_data(Slots::default());
}

/// The receiver of a `ShadowRoot` member.
pub(super) fn this_shadow(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>, ShadowInit)> {
    let (id, shared) = this_wrapper(this)?;
    let init = read(&shared, id, |d| d.shadow_init(id))?.ok_or_else(illegal)?;
    Ok((id, shared, init))
}

fn attach(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let options = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(|| type_error("attachShadow requires an init object with a mode"))?;
    let mut flag =
        |key| -> JsResult<bool> { Ok(options.get(JsString::from(key), ctx)?.to_boolean()) };
    let mut init = ShadowInit {
        clonable: flag("clonable")?,
        delegates_focus: flag("delegatesFocus")?,
        serializable: flag("serializable")?,
        ..ShadowInit::default()
    };
    let mut choice = |key, default: Option<&str>, on: &str, off: &str| -> JsResult<bool> {
        let v = options.get(JsString::from(key), ctx)?;
        let v = match default {
            Some(d) if v.is_undefined() => d.to_owned(),
            _ => v.to_string(ctx)?.to_std_string_lossy(),
        };
        if v == on {
            Ok(true)
        } else if v == off {
            Ok(false)
        } else {
            Err(type_error(format!(
                "'{v}' is not a valid shadow root {key}"
            )))
        }
    };
    init.open = choice("mode", None, "open", "closed")?;
    init.manual_slots = choice("slotAssignment", Some("named"), "manual", "named")?;
    // Reading the options can have moved the element to another document.
    let (id, shared) = this_element(this)?;
    let root = {
        let mut doc = shared.doc_mut()?;
        if !doc.can_host_shadow(id) {
            return Err(shared.exc(
                "NotSupportedError",
                "this element cannot have a shadow root",
            ));
        }
        if let Some(old) = doc.shadow_root(id) {
            // A declarative root is taken over, emptied, by the first call with its mode.
            let was = doc.shadow_init(old).unwrap_or_default();
            if !was.declarative || was.open != init.open {
                return Err(shared.exc("NotSupportedError", "the element is a shadow host already"));
            }
            let kids: Vec<_> = doc.children(old).collect();
            for k in kids {
                doc.detach(k);
            }
            doc.set_shadow_init(
                old,
                ShadowInit {
                    declarative: false,
                    ..was
                },
            );
            old
        } else {
            if doc.live_count() >= super::MAX_DOC_NODES {
                return Err(shared.exc("QuotaExceededError", "the document has too many nodes"));
            }
            if doc.ancestors(id).count() + 1 >= super::MAX_TREE_DEPTH {
                return Err(shared.exc("HierarchyRequestError", "the tree would become too deep"));
            }
            doc.attach_shadow(id, init).ok_or_else(illegal)?
        }
    };
    wrap(&shared, root)
}

/// `assignedSlot`: the slot, unless its tree is closed.
fn assigned_slot(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    let slot = read(&shared, id, |d| {
        d.assigned_slot(id).filter(|&s| {
            d.containing_shadow_root(s)
                .and_then(|r| d.shadow_init(r))
                .is_some_and(|i| i.open)
        })
    })?;
    wrap_opt(&shared, slot)
}

pub(super) fn element_members(b: &mut Builder<'_>) {
    method(b, "attachShadow", 1, attach);
    getter(b, "shadowRoot", |this, _, _| {
        let (id, shared) = this_element(this)?;
        let root = read(&shared, id, |d| {
            d.shadow_root(id)
                .filter(|&r| d.shadow_init(r).is_some_and(|i| i.open))
        })?;
        wrap_opt(&shared, root)
    });
    getter(b, "assignedSlot", assigned_slot);
}

pub(super) fn text_members(b: &mut Builder<'_>) {
    getter(b, "assignedSlot", assigned_slot);
}

/// The receiver of an `HTMLSlotElement` member.
fn this_slot(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, shared) = this_element(this)?;
    if read(&shared, id, |d| {
        d.is_html_element(id) && d.is_element(id, "slot")
    })? {
        Ok((id, shared))
    } else {
        Err(illegal())
    }
}

/// DOM "find flattened slottables".
fn flattened(d: &Document, slot: NodeId) -> Vec<NodeId> {
    let list = |s: NodeId| -> Vec<NodeId> {
        let assigned = d.assigned_nodes(s);
        if assigned.is_empty() {
            d.children(s)
                .filter(|&n| {
                    matches!(
                        d.data(n),
                        lode_dom::NodeData::Element(_) | lode_dom::NodeData::Text(_)
                    )
                })
                .collect()
        } else {
            assigned.to_vec()
        }
    };
    if d.containing_shadow_root(slot).is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack = list(slot);
    stack.reverse();
    while let Some(n) = stack.pop() {
        if d.is_html_element(n) && d.is_element(n, "slot") && d.containing_shadow_root(n).is_some()
        {
            stack.extend(list(n).into_iter().rev());
        } else {
            out.push(n);
        }
    }
    out
}

fn assigned(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    elements: bool,
) -> JsResult<JsValue> {
    this_slot(this)?;
    let flatten = match args.first().and_then(JsValue::as_object) {
        Some(o) => o.get(js_string!("flatten"), ctx)?.to_boolean(),
        None if args.first().is_none_or(JsValue::is_null_or_undefined) => false,
        None => return Err(type_error("expected slot assignment options")),
    };
    let (id, shared) = this_slot(this)?;
    let nodes = read(&shared, id, |d| {
        let mut nodes = if flatten {
            flattened(d, id)
        } else {
            d.assigned_nodes(id).to_vec()
        };
        if elements {
            nodes.retain(|&n| d.element(n).is_some());
        }
        nodes
    })?;
    let items = nodes
        .into_iter()
        .map(|n| wrap(&shared, n))
        .collect::<JsResult<Vec<_>>>()?;
    Ok(JsArray::from_iter(items, ctx).into())
}

fn assign(this: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_slot(this)?;
    let mut nodes = Vec::with_capacity(args.len());
    let mut seen = std::collections::HashSet::new();
    for a in args {
        let n = arg_node(&shared, a, "a slot argument")?;
        if !read(&shared, n, |d| {
            matches!(
                d.data(n),
                lode_dom::NodeData::Element(_) | lode_dom::NodeData::Text(_)
            )
        })? {
            return Err(type_error(
                "only elements and text can be assigned to a slot",
            ));
        }
        if seen.insert(n) {
            nodes.push(n);
        }
    }
    shared.doc_mut()?.assign_slot(id, nodes);
    Ok(JsValue::undefined())
}

pub(super) fn slot_members(b: &mut Builder<'_>) {
    super::reflection::name_member(b);
    method(b, "assignedNodes", 0, |t, a, c| assigned(t, a, c, false));
    method(b, "assignedElements", 0, |t, a, c| assigned(t, a, c, true));
    method(b, "assign", 0, assign);
}

pub(super) fn root_members(b: &mut Builder<'_>) {
    getter(b, "mode", |this, _, _| {
        let (_, _, init) = this_shadow(this)?;
        Ok(if init.open {
            js_string!("open")
        } else {
            js_string!("closed")
        }
        .into())
    });
    getter(b, "slotAssignment", |this, _, _| {
        let (_, _, init) = this_shadow(this)?;
        Ok(if init.manual_slots {
            js_string!("manual")
        } else {
            js_string!("named")
        }
        .into())
    });
    getter(b, "delegatesFocus", |this, _, _| {
        Ok(this_shadow(this)?.2.delegates_focus.into())
    });
    getter(b, "clonable", |this, _, _| {
        Ok(this_shadow(this)?.2.clonable.into())
    });
    getter(b, "serializable", |this, _, _| {
        Ok(this_shadow(this)?.2.serializable.into())
    });
    getter(b, "host", |this, _, _| {
        let (id, shared, _) = this_shadow(this)?;
        let host = read(&shared, id, |d| d.node(id).parent())?;
        wrap_opt(&shared, host)
    });
    getter(b, "activeElement", |this, _, _| {
        let (id, shared, _) = this_shadow(this)?;
        let active = read(&shared, id, |d| {
            let focus = d.focus().filter(|&n| d.is_inclusive_ancestor(id, n))?;
            Some(d.retarget(focus, Some(id)))
        })?;
        wrap_opt(&shared, active)
    });
}

/// `inside(element)`: its shadow root, open or closed, for trusted code.
pub(super) fn inside(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let root = shared.doc()?.shadow_root(id);
    wrap_opt(&shared, root)
}

/// `sheetText(number, text)`: the text of a constructed sheet that shadow roots adopt.
pub(super) fn sheet_text(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (Some(number), Some(text)) = (
        args.first().and_then(JsValue::as_number),
        args.get(1).and_then(JsValue::as_string),
    ) else {
        return Err(illegal());
    };
    let shared = events::shared_of(ctx)?;
    let kept = shared
        .doc_mut()?
        .set_shadow_sheet(number as u32, &text.to_std_string_lossy());
    if !kept {
        return Err(shared.exc(
            "QuotaExceededError",
            "too much text in adopted style sheets",
        ));
    }
    Ok(JsValue::undefined())
}

/// `adoptShadow(root, numbers)`: the adopted sheets of a shadow root, by their numbers.
pub(super) fn adopt_sheets(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared, _) = this_shadow(args.first().ok_or_else(illegal)?)?;
    let list = JsArray::from_object(
        args.get(1)
            .and_then(JsValue::as_object)
            .ok_or_else(illegal)?,
    )?;
    let mut sheets = Vec::new();
    for i in 0..list.length(ctx)?.min(64) {
        sheets.push(list.get(i as u32, ctx)?.as_number().ok_or_else(illegal)? as u32);
    }
    shared.doc_mut()?.set_shadow_adopted_sheets(id, sheets);
    Ok(JsValue::undefined())
}

/// Queues the `slotchange` events of the assignments that changed since the last ones, in a
/// microtask (DOM "signal a slot change").
pub(super) fn signal(ctx: &mut Context) -> JsResult<()> {
    let Ok(shared) = events::shared_of(ctx) else {
        return Ok(());
    };
    if !shared
        .doc()
        .is_ok_and(|d| d.has_shadow_roots() && d.slot_changes_pending())
    {
        return Ok(());
    }
    let Some(slots) = ctx.get_data::<Slots>() else {
        return Ok(());
    };
    if !slots.0.replace(true) {
        ctx.enqueue_job(Job::PromiseJob(PromiseJob::new(deliver)));
    }
    Ok(())
}

fn deliver(ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(slots) = ctx.get_data::<Slots>() {
        slots.0.set(false);
    }
    let shared = events::shared_of(ctx)?;
    let changed = shared.doc_mut()?.take_slot_changes();
    for slot in changed {
        if shared.doc()?.get(slot).is_none() {
            continue;
        }
        let event = super::HostEvent::new("slotchange", true, false);
        if events::prepare_host(&shared, ctx, events::HostTarget::Node(slot), &event)? {
            ctx.global_object()
                .get(js_string!(events::HOST_ENTRY), ctx)?
                .as_callable()
                .ok_or_else(illegal)?
                .call(&JsValue::undefined(), &[], ctx)?;
        }
    }
    Ok(JsValue::undefined())
}
