//! Read-only access to the page's selected resource. No request or pixel access here.
use super::{cssom::query, illegal, platform::factory, this_element};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use std::cell::Cell;

#[derive(Default)]
struct Delivery {
    pending: Cell<bool>,
    ready: Cell<bool>,
}
fn gate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let d = ctx.get_data::<Delivery>().ok_or_else(illegal)?;
    if let Some(b) = args.first().and_then(JsValue::as_boolean) {
        d.pending.set(b);
        return Ok(JsValue::undefined());
    }
    Ok(d.ready.replace(false).into())
}
fn status(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let Some((url, w, h, done)) = query(&s, |host, d| host.image_status(d, id)).ok().flatten()
    else {
        return Ok(JsValue::null());
    };
    Ok(JsArray::from_iter(
        [JsString::from(url).into(), w.into(), h.into(), done.into()],
        ctx,
    )
    .into())
}
impl crate::JsContext {
    pub(super) fn pending_images(&self) -> bool {
        self.ctx
            .get_data::<Delivery>()
            .is_some_and(|s| s.pending.get())
    }
    pub(super) fn deliver_images(&mut self) -> Result<bool, crate::JsError> {
        if !self.pending_images() {
            return Ok(false);
        }
        let s = self.ctx.get_data::<Delivery>().unwrap();
        s.ready.set(true);
        let result = self.eval("__lodeImages()");
        self.ctx.get_data::<Delivery>().unwrap().ready.set(false);
        result.map(|v| matches!(v, crate::Value::Bool(true)))
    }
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(Delivery::default());
    factory(ctx, include_str!("image.js"), &[status, gate])?;
    Ok(())
}
