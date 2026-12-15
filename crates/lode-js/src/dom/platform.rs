//! Trusted Web API bootstrap. The factories keep native hooks private.
use super::{Native, illegal};
use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction, Script, Source};
struct Agent(&'static str);

impl crate::JsContext {
    /// Set the fixed network identity before attaching a document.
    pub fn set_user_agent(&mut self, ua: &'static str) {
        self.ctx.insert_data(Agent(ua));
    }
}

pub(super) fn factory(ctx: &mut Context, src: &str, hooks: &[Native]) -> JsResult<JsValue> {
    let f = Script::parse(Source::from_bytes(src), None, ctx)?.evaluate(ctx)?;
    let args: Vec<_> = hooks
        .iter()
        .map(|&f| {
            NativeFunction::from_fn_ptr(f)
                .to_js_function(ctx.realm())
                .into()
        })
        .collect();
    f.as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &args, ctx)
}

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    factory(
        ctx,
        include_str!("navigator.js"),
        &[|_, _, ctx| {
            let ua = ctx.get_data::<Agent>().map_or("Lodestone", |a| a.0);
            Ok(JsString::from(ua).into())
        }],
    )?;
    factory(
        ctx,
        include_str!("walk.js"),
        &[
            super::tree::copy::transfer,
            super::positions::create,
            super::positions::access,
            super::positions::edit,
        ],
    )?;
    factory(
        ctx,
        include_str!("ranges.js"),
        &[
            super::positions::create,
            super::positions::access,
            super::positions::rects,
            super::positions::selection,
        ],
    )?;
    super::idle::install(ctx)?;
    factory(ctx, include_str!("reader.js"), &[super::web::data_url])?;
    Ok(())
}
