//! A single-use host input slot. No script source is generated from user data.
use super::{events::shared_of, platform::factory, this_element, wrap_opt};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, object::builtins::JsArray};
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
pub(super) static TRANSFER: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("transfer.js"),
    hooks: &[super::web::blob_bytes, super::lazy::later],
};

pub(super) static EDITOR: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("interaction.js"),
    hooks: &[mode],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    ranges: &JsObject,
) -> JsResult<JsValue> {
    use super::{
        illegal,
        lazy::{self, HIDDEN},
    };
    use boa_engine::js_string;
    ctx.insert_data(Slot(RefCell::new(None)));
    let device = super::devices::driver(ctx, lazy)?;
    let global = ctx.global_object();
    let ops = lazy::capture(
        ctx,
        r#"(function(device){
        const getter=(p,k)=>Function.call.bind(Object.getOwnPropertyDescriptor(p,k).get);
        return Object.freeze({__proto__:null,html:HTMLElement.prototype,MouseEvent,construct:Reflect.construct,
            fileList:files=>device("fileList",files),fileName:getter(File.prototype,"name"),
            size:getter(Blob.prototype,"size"),fileType:getter(Blob.prototype,"type"),
            local:getter(Element.prototype,"localName"),connected:getter(Node.prototype,"isConnected"),
            body:getter(Document.prototype,"body"),contains:Function.call.bind(String.prototype.includes)});
    })"#,
    )?.as_callable().ok_or_else(illegal)?.call(&JsValue::undefined(),std::slice::from_ref(&device),ctx)?;
    let html = ops
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("html"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let transfer = lazy.defer_with(
        ctx,
        &TRANSFER,
        &[
            (&global, "DataTransfer", HIDDEN),
            (&global, "DataTransferItem", HIDDEN),
            (&global, "DataTransferItemList", HIDDEN),
            (&global, "DragEvent", HIDDEN),
            (&global, "ClipboardEvent", HIDDEN),
            (&html, "draggable", HIDDEN),
        ],
        Some(ops),
    )?;
    let ops = factory(ctx, include_str!("interaction_capture.js"), &[take, mode])?
        .as_callable()
        .ok_or_else(illegal)?
        .call(
            &JsValue::undefined(),
            &[transfer.into(), device, ranges.clone().into()],
            ctx,
        )?;
    let doc = global
        .get(js_string!("document"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let ensure = lazy.defer_with(
        ctx,
        &EDITOR,
        &[
            (&html, "contentEditable", HIDDEN),
            (&html, "isContentEditable", lazy::READ_ONLY),
            (&doc, "designMode", HIDDEN),
            (&global, "CompositionEvent", HIDDEN),
        ],
        Some(ops.clone()),
    )?;
    ops.as_object()
        .ok_or_else(illegal)?
        .get(js_string!("connect"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[ensure.into()], ctx)?;
    Ok(ops)
}

// The layer driver needs the permissions binding, which uses the editing
// operations. Save the original click stand-in once the three are present.
pub(super) fn connect_click(ctx: &mut Context, ops: &JsValue) -> JsResult<()> {
    ops.as_object()
        .ok_or_else(super::illegal)?
        .get(boa_engine::js_string!("connectClick"), ctx)?
        .as_callable()
        .ok_or_else(super::illegal)?
        .call(&JsValue::undefined(), &[], ctx)?;
    Ok(())
}
