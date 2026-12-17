//! Wrap trusted input in a TouchEvent without exposing a trust setter to JS.
use super::{Shared, illegal, lazy, wrap};
use boa_engine::{Context, JsObject, JsResult, JsValue, object::builtins::JsArray};
use lode_dom::NodeId;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct TouchPoint {
    pub id: i32,
    pub target: NodeId,
    pub x: f32,
    pub y: f32,
    pub scroll_y: f32,
    pub force: f32,
}

struct EnsureTouch(JsObject);

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("touch.js"),
    hooks: &[],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy) -> JsResult<()> {
    let global = ctx.global_object();
    let ui = global.get(boa_engine::js_string!("UIEvent"), ctx)?;
    let ensure = lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&global, "Touch", lazy::HIDDEN),
            (&global, "TouchList", lazy::HIDDEN),
            (&global, "TouchEvent", lazy::HIDDEN),
        ],
        Some(ui),
    )?;
    ctx.insert_data(EnsureTouch(ensure));
    Ok(())
}

pub(super) fn populate(
    shared: &Rc<Shared>,
    obj: &JsObject,
    points: &[TouchPoint],
    delta: &TouchPoint,
    ctx: &mut Context,
) -> JsResult<()> {
    let ensure = ctx.get_data::<EnsureTouch>().ok_or_else(illegal)?.0.clone();
    let decorate = ensure
        .call(&JsValue::undefined(), &[], ctx)?
        .as_callable()
        .ok_or_else(illegal)?;
    let row = |p: &TouchPoint, ctx: &mut Context| -> JsResult<JsValue> {
        Ok(JsArray::from_iter(
            [
                p.id.into(),
                wrap(shared, p.target)?,
                p.x.into(),
                p.y.into(),
                p.scroll_y.into(),
                p.force.into(),
            ],
            ctx,
        )
        .into())
    };
    let rows = points
        .iter()
        .take(16)
        .map(|p| row(p, ctx))
        .collect::<JsResult<Vec<_>>>()?;
    let args = [
        obj.clone().into(),
        JsArray::from_iter(rows, ctx).into(),
        row(delta, ctx)?,
    ];
    decorate.call(&JsValue::undefined(), &args, ctx)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{EnsureTouch, TouchPoint};
    use crate::dom::{HostEvent, HostTarget};
    use crate::{JsContext, JsError, Limits};
    use boa_engine::{Script, Source};
    use lode_dom::{Attribute, Document};
    use std::cell::RefCell;
    use std::rc::Rc;

    // The host makes a trusted event's object outside any script, and for touch events that
    // calls the touch binding with the targets' wrappers. Make it throw from a nested frame: the
    // wrapper must not stay on Boa's stack (see `base_frame.rs`), so making the event has to run
    // on the base frame like the listeners do.
    #[test]
    fn a_wrapper_given_to_the_event_object_is_released_after_an_uncaught_throw() {
        let mut d = Document::new();
        let root = d.root();
        let html = d.create_element("html", vec![]);
        d.append_child(root, html).unwrap();
        let p = d.create_element("p", vec![Attribute::new("id", "p")]);
        d.append_child(html, p).unwrap();
        let doc = Rc::new(RefCell::new(d));
        let mut c = JsContext::new(Limits::default());
        c.attach_document(doc.clone()).unwrap();
        c.eval("document.getElementById('p').addEventListener('touchstart', function () {});")
            .unwrap();
        let fake = Script::parse(
            Source::from_bytes(
                "(function () { return function (e, rows) {\
                   (function (r) { throw new Error('decorate'); })(rows); }; })",
            ),
            None,
            &mut c.ctx,
        )
        .unwrap()
        .evaluate(&mut c.ctx)
        .unwrap();
        c.ctx
            .insert_data(EnsureTouch(fake.as_object().unwrap().clone()));
        let point = TouchPoint {
            id: 1,
            target: p,
            x: 1.,
            y: 1.,
            scroll_y: 0.,
            force: 1.,
        };
        let mut event = HostEvent::new("touchstart", true, true);
        event.contacts = Some((vec![point.clone()], point));
        let r = c.dispatch_event(HostTarget::Node(p), &event);
        assert!(
            matches!(&r, Err(JsError::Thrown(m)) if m.starts_with("Error: decorate")),
            "{r:?}"
        );
        c.collect_garbage();
        assert!(!doc.borrow().is_pinned(p));
        assert_eq!(c.eval("1 + 1"), Ok(crate::Value::Number(2.0)));
    }
}
