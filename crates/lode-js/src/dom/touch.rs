//! Wrap trusted input in a TouchEvent without exposing a trust setter to JS.
use super::{Shared, illegal, wrap};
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

struct Decorate(JsObject);

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let f = super::platform::factory(ctx, include_str!("touch.js"), &[])?;
    ctx.insert_data(Decorate(f.as_callable().ok_or_else(illegal)?));
    Ok(())
}

pub(super) fn populate(
    shared: &Rc<Shared>,
    obj: &JsObject,
    points: &[TouchPoint],
    delta: &TouchPoint,
    ctx: &mut Context,
) -> JsResult<()> {
    let decorate = ctx.get_data::<Decorate>().ok_or_else(illegal)?.0.clone();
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
