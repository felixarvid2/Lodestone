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
