//! A single-use host input slot. No script source is generated from user data.
use super::{events::shared_of, platform::factory, this_element, wrap_opt};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use lode_dom::NodeId;
use std::cell::RefCell;

#[derive(Default, Debug)]
pub struct Action {
    pub kind: &'static str,
    pub target: Option<NodeId>,
    pub other: Option<NodeId>,
    pub text: String,
    pub files: Vec<super::permissions::PickedFile>,
    pub point: (f64, f64),
    pub extend: bool,
}
struct Slot(RefCell<Option<Action>>);
fn take(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(a) = ctx.get_data::<Slot>().and_then(|s| s.0.take()) else {
        return Ok(JsValue::null());
    };
    if a.kind == "navigation" {
        super::navigation::signal(ctx, &a.text)?;
        return Ok(JsValue::null());
    }
    let s = shared_of(ctx)?;
    let files = if a.files.is_empty() {
        JsValue::null()
    } else {
        super::devices::file_list(&s, a.files, true, ctx)?
    };
    Ok(JsArray::from_iter(
        [
            JsString::from(a.kind).into(),
            wrap_opt(&s, a.target)?,
            wrap_opt(&s, a.other)?,
            JsString::from(a.text).into(),
            a.point.0.into(),
            a.point.1.into(),
            a.extend.into(),
            files,
        ],
        ctx,
    )
    .into())
}
fn mode(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(el) = args.first().filter(|v| v.is_object()) {
        let (id, s) = this_element(el)?;
        let host = s.doc()?.edit_host(id);
        return wrap_opt(&s, host);
    }
    let s = shared_of(ctx)?;
    if let Some(v) = args.first().and_then(JsValue::as_boolean) {
        s.doc_mut()?.set_design_mode(v);
    }
    Ok(s.doc()?.design_mode().into())
}
impl crate::JsContext {
    pub fn input_action(&mut self, cmd: Action) -> Result<crate::Value, crate::JsError> {
        let Some(slot) = self.ctx.get_data::<Slot>() else {
            return Ok(crate::Value::Undefined);
        };
        slot.0.replace(Some(cmd));
        let result = self.eval("__lodeInput()");
        if let Some(slot) = self.ctx.get_data::<Slot>() {
            slot.0.take();
        }
        result
    }
}
pub(super) fn install(ctx: &mut Context, lazy: &super::lazy::Lazy) -> JsResult<JsValue> {
    ctx.insert_data(Slot(RefCell::new(None)));
    let device = super::devices::driver(ctx, lazy)?;
    factory(
        ctx,
        concat!(
            "(function(a,b,blob){return function(device){return (",
            include_str!("interaction.js"),
            "(a,b,",
            include_str!("transfer.js"),
            "(blob),device))}})"
        ),
        &[take, mode, super::web::blob_bytes],
    )?
    .as_callable()
    .ok_or_else(super::illegal)?
    .call(&JsValue::undefined(), &[device], ctx)
}
