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

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    for kind in ["alert", "confirm", "prompt", "print"] {
        ctx.register_global_builtin_callable(
            JsString::from(kind),
            0,
            NativeFunction::from_copy_closure(move |_, args, ctx| {
                if let Some(host) = ctx.get_data::<Host>().filter(|h| (h.reserve)()) {
                    let emit = host.emit.clone();
                    let msg = if kind == "print" {
                        String::new()
                    } else {
                        argument(args.first(), ctx)?
                    };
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
