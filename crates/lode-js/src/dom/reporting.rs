//! Bound a whole batch of rejection events by one normal evaluation.
//! No pending data is accessible to event handlers during delivery.
use super::{illegal, platform::factory};
use boa_engine::{Context, JsObject, JsResult, JsValue, object::builtins::JsArray};
use std::cell::RefCell;
type Row = (JsObject, JsValue, bool, usize);
struct Pending(RefCell<Vec<Row>>, RefCell<Vec<usize>>);

fn batch(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(p) = ctx.get_data::<Pending>() else {
        return Ok(JsValue::undefined());
    };
    let rows = p.0.take();
    if rows.is_empty() {
        return Ok(JsValue::undefined());
    }
    let mut args = Vec::with_capacity(rows.len() * 4);
    for (promise, reason, handled, index) in rows {
        args.extend([JsValue::from(promise), reason, handled.into(), index.into()]);
    }
    Ok(JsArray::from_iter(args, ctx).into())
}
fn canceled(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let p = ctx.get_data::<Pending>().ok_or_else(illegal)?;
    if let Some(i) = args.first().and_then(JsValue::as_number) {
        p.1.borrow_mut().push(i as usize)
    }
    Ok(JsValue::undefined())
}
impl crate::JsContext {
    pub(crate) fn notify_rejections(&mut self, rows: Vec<Row>) -> Vec<usize> {
        self.ctx
            .insert_data(Pending(RefCell::new(rows), RefCell::default()));
        let _ = self.eval("__lodeRejections()");
        self.ctx
            .remove_data::<Pending>()
            .map(|p| p.1.take())
            .unwrap_or_default()
    }
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    factory(ctx, include_str!("reporting.js"), &[batch, canceled])?;
    Ok(())
}
