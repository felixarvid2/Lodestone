//! Headless simple dialogs. The host checks a shared top-level budget before
//! argument conversion, so suppressed calls cannot run string conversion hooks.
use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction};
use std::rc::Rc;
type Emit = dyn Fn(&'static str, String, Option<String>);
struct Host {
    reserve: Box<dyn Fn() -> bool>,
    emit: Rc<Emit>,
}
impl crate::JsContext {
    pub fn set_dialog_handler(
        &mut self,
        reserve: impl Fn() -> bool + 'static,
        emit: impl Fn(&'static str, String, Option<String>) + 'static,
    ) {
        self.ctx.insert_data(Host {
            reserve: Box::new(reserve),
            emit: Rc::new(emit),
        });
    }
}
fn argument(value: Option<&JsValue>, ctx: &mut Context) -> JsResult<String> {
    let Some(value) = value.filter(|v| !v.is_undefined()) else {
        return Ok(String::new());
    };
    let text = value.to_string(ctx)?;
    Ok(char::decode_utf16(text.iter().take(2048))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect())
}

#[derive(Default)]
struct Printing(std::cell::Cell<bool>);
pub(super) fn printing(ctx: &Context) -> bool {
    ctx.get_data::<Printing>().is_some_and(|p| p.0.get())
}
fn print(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(host) = ctx.get_data::<Host>() else {
        return Ok(false.into());
    };
    let Some(flag) = ctx.get_data::<Printing>() else {
        return Ok(false.into());
    };
    match args.first().and_then(JsValue::as_number) {
        Some(0.) if !flag.0.get() && (host.reserve)() => {
            flag.0.set(true);
            return Ok(true.into());
        }
        Some(1.) if flag.0.get() => (host.emit)("print", String::new(), None),
        Some(2.) => flag.0.set(false),
        _ => {}
    }
    Ok(false.into())
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(Printing::default());
    super::platform::factory(
        ctx,
        r#"(function(op){
        const send=Function.call.bind(EventTarget.prototype.dispatchEvent),E=Event,w=globalThis;
        Object.defineProperty(w,"print",{__proto__:null,configurable:true,writable:true,value:function print(){
            if(!op(0))return;
            try{send(w,new E("beforeprint"));op(1);send(w,new E("afterprint"))}finally{op(2)}
        }})
    })"#,
        &[print],
    )?;
    for kind in ["alert", "confirm", "prompt"] {
        ctx.register_global_builtin_callable(
            JsString::from(kind),
            0,
            NativeFunction::from_copy_closure(move |_, args, ctx| {
                if let Some(host) = ctx.get_data::<Host>().filter(|h| (h.reserve)()) {
                    let emit = host.emit.clone();
                    let msg = argument(args.first(), ctx)?;
                    let default = if kind == "prompt" {
                        Some(argument(args.get(1), ctx)?)
                    } else {
                        None
                    };
                    emit(kind, msg, default)
                }
                Ok(match kind {
                    "confirm" => false.into(),
                    "prompt" => JsValue::null(),
                    _ => JsValue::undefined(),
                })
            }),
        )?;
    }
    Ok(())
}
