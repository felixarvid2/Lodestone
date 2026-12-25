//! Native top-layer membership is the authority for hit testing, focus and CSS.
use super::{
    Protos, Shared,
    events::{self, Recv, Tk},
    illegal, lazy, this_element, wrap,
};
use boa_engine::{Context, JsResult, JsValue, object::builtins::JsArray};
use lode_dom::{Document, Layer, NodeId};
pub(super) fn needs_default(s: &Shared, target: &Recv, ty: &str) -> JsResult<bool> {
    if !matches!(ty, "keydown" | "click" | "submit") {
        return Ok(false);
    }
    let d = s.doc()?;
    if !d.top_layer().is_empty() {
        return Ok(true);
    }
    let Recv::Key(Tk::Node(id)) = target else {
        return Ok(false);
    };
    Ok(match ty {
        "click" => d.ancestors(*id).chain([*id]).any(|n| {
            d.element(n).is_some_and(|e| {
                e.attr("popovertarget").is_some() || e.attr("commandfor").is_some()
            })
        }),
        "submit" => d.ancestors(*id).any(|n| d.is_element(n, "dialog")),
        _ => false,
    })
}
/// What a click at `id` activates: the nearest element on the way up that does something of its
/// own when it is clicked. A field or a list inside a label is no click on the label.
pub(super) fn activation_target(d: &Document, id: NodeId, bubbles: bool) -> Option<NodeId> {
    let up = d
        .flat_ancestors(id)
        .take(if bubbles { usize::MAX } else { 0 });
    for n in std::iter::once(id).chain(up) {
        let Some(e) = d.element(n) else { continue };
        let link = matches!(e.name.as_str(), "a" | "area") && e.attr("href").is_some();
        if link || d.is_html_element(n) && matches!(e.name.as_str(), "input" | "button" | "label") {
            return Some(n);
        }
        if d.is_html_element(n) && matches!(e.name.as_str(), "select" | "textarea") {
            return None;
        }
        if d.is_element(n, "summary")
            && let Some(parent) = d.dom_parent(n)
            && d.is_element(parent, "details")
            && d.children(parent).find(|&c| d.is_element(c, "summary")) == Some(n)
        {
            return Some(n);
        }
    }
    None
}
pub(crate) fn pending(ctx: &Context) -> bool {
    ctx.get_data::<events::SharedHandle>()
        .is_some_and(|s| s.0.doc().is_ok_and(|d| d.has_detail_toggles()))
}
fn layer(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if args.first().and_then(JsValue::as_number) == Some(8.) {
        let s = events::shared_of(ctx)?;
        let changes = s.doc_mut()?.take_detail_toggles();
        let mut batch = vec![];
        for (id, old) in changes {
            // A new wrapper pins the node. Release the read borrow first,
            // including when a previously seen wrapper has been collected.
            let open = s.doc()?.element(id).map(|e| e.attr("open").is_some());
            if let Some(new) = open {
                batch.extend([wrap(&s, id)?, old.into(), new.into()]);
            }
        }
        return Ok(JsArray::from_iter(batch, ctx).into());
    }
    if args.is_empty() {
        let s = events::shared_of(ctx)?;
        let layers = s.doc()?.top_layer().to_vec();
        let nodes = layers
            .into_iter()
            .map(|(id, _)| wrap(&s, id))
            .collect::<JsResult<Vec<_>>>()?;
        return Ok(JsArray::from_iter(nodes, ctx).into());
    }
    let (id, s) = this_element(&args[0])?;
    if let Some(action) = args.get(1).and_then(JsValue::as_number) {
        if action == 10. {
            let doc = s.doc()?;
            if !doc.is_html_element(id) || !doc.is_element(id, "dialog") {
                return Err(illegal());
            }
            return Ok(args[0].clone());
        }
        if action == 12. {
            let area = super::forms::focus_area(&s, id, true)?;
            return super::wrap_opt(&s, area);
        }
        if action == 13. {
            let (inner, other) = this_element(args.get(2).ok_or_else(illegal)?)?;
            let doc = s.doc()?;
            let inside = std::rc::Rc::ptr_eq(&s, &other)
                && (inner == id || doc.ancestors(inner).any(|n| n == id));
            return Ok(inside.into());
        }
        if action == 14. {
            let bubbles = args.get(2).is_some_and(JsValue::to_boolean);
            let target = activation_target(&*s.doc()?, id, bubbles);
            return super::wrap_opt(&s, target);
        }
        if action == 15. {
            let doc = s.doc()?;
            let mut group = lode_dom::forms::radio_group(&doc, id).into_iter();
            let on = group.rfind(|&n| lode_dom::forms::checkedness(&doc, n));
            drop(doc);
            return super::wrap_opt(&s, on);
        }
        if action == 16. {
            let control = super::forms::labeled_control(&*s.doc()?, id);
            return super::wrap_opt(&s, control);
        }
        if action == 9. {
            let doc = s.doc()?;
            return Ok(lode_dom::forms::is_disabled(&doc, id).into());
        }
        if action == 7. {
            let path = events::build_path(&s, &Recv::Key(Tk::Node(id)), "formdata", false, None)?;
            return Ok(events::any_listener(&s, &path, "formdata").into());
        }
        if action == 6. {
            return super::navigation::form::edited(args, ctx);
        }
        if action == 4. {
            return Ok(s.doc()?.inert(id).into());
        }
        if s.doc()?.layer(id) == Some(Layer::Fullscreen) {
            return Ok(5.into());
        }
        let kind = match action as i32 {
            1 => Some(Layer::Modal),
            2 => Some(Layer::Auto),
            3 => Some(Layer::Manual),
            _ => None,
        };
        if !s.doc_mut()?.set_layer(id, kind) {
            return Err(s.exc("QuotaExceededError", "Top layer limit"));
        }
    }
    let value = match s.doc()?.layer(id) {
        Some(Layer::Modal) => 1,
        Some(Layer::Auto) => 2,
        Some(Layer::Manual) => 3,
        Some(Layer::Fullscreen) => 5,
        None => 0,
    };
    Ok(value.into())
}
fn invoker(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use lode_dom::InvokerTarget;
    let (id, s) = this_element(args.first().ok_or_else(super::illegal)?)?;
    let kind = if args.get(1).is_some_and(JsValue::to_boolean) {
        InvokerTarget::Popover
    } else {
        InvokerTarget::Command
    };
    {
        let doc = s.doc()?;
        let supported = doc.is_element(id, "button")
            || kind == InvokerTarget::Popover && doc.is_element(id, "input");
        if !doc.is_html_element(id) || !supported {
            return Err(super::illegal());
        }
    }
    if let Some(value) = args.get(2) {
        if value.is_null_or_undefined() {
            s.doc_mut()?.remove_attribute(id, kind.attribute());
        } else {
            let (target, other) = this_element(value)?;
            super::node::set_named_attribute(&s, id, kind.attribute(), "")?;
            if std::rc::Rc::ptr_eq(&s, &other) {
                s.doc_mut()?.remember_invoker_target(id, kind, target);
            }
        }
        // Make the complete reflection visible before running reactions.
        super::observer::after_mutation(ctx)?;
        return Ok(JsValue::undefined());
    }
    let target = s.doc()?.invoker_target(id, kind);
    super::wrap_opt(&s, target)
}

/// Makes an event of this binding one of the browser's (`isTrusted`).
pub(super) fn trust(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let event = args.first().cloned().unwrap_or_default();
    super::event_types::trust(&event)?;
    Ok(event)
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("layers.js"),
    hooks: &[
        layer,
        invoker,
        super::navigation::follow,
        trust,
        crate::event_loop::later,
    ],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy, p: &Protos) -> JsResult<()> {
    use lazy::{ENUMERABLE, HIDDEN, METHOD};
    let global = ctx.global_object();
    let ops = lazy::capture(ctx, include_str!("layers_capture.js"))?;
    let ensure = lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&global, "SubmitEvent", HIDDEN),
            (&global, "ToggleEvent", HIDDEN),
            (&global, "CommandEvent", HIDDEN),
            (&p.html_element, "popover", ENUMERABLE),
            (&p.html_element, "showPopover", METHOD),
            (&p.html_element, "hidePopover", METHOD),
            (&p.html_element, "togglePopover", METHOD),
            (&p.dialog, "closedBy", ENUMERABLE),
            (&p.dialog, "open", ENUMERABLE),
            (&p.dialog, "returnValue", ENUMERABLE),
            (&p.dialog, "show", METHOD),
            (&p.dialog, "showModal", METHOD),
            (&p.dialog, "close", METHOD),
            (&p.dialog, "requestClose", METHOD),
            (&p.form, "submit", METHOD),
            (&p.button, "popoverTargetElement", ENUMERABLE),
            (&p.button, "popoverTargetAction", ENUMERABLE),
            (&p.input, "popoverTargetElement", ENUMERABLE),
            (&p.input, "popoverTargetAction", ENUMERABLE),
            (&p.button, "command", ENUMERABLE),
            (&p.button, "commandForElement", ENUMERABLE),
            (&p.html_element, "click", METHOD),
        ],
        Some(ops),
    )?;
    // Host dispatch also runs for unrelated input and page lifecycle
    // events. Do not initialize the binding for those events.
    lazy::capture(ctx, include_str!("layers_ensure.js"))?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[ensure.into()], ctx)?;
    Ok(())
}
