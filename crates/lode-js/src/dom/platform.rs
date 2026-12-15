//! Trusted Web API bootstrap. The factories keep native hooks private.
use super::{Native, illegal};
use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction, Script, Source};
struct Agent(&'static str);
struct Connection(bool);
pub(super) struct ViewInfo {
    pub hidden: bool,
    touches: u8,
}
impl crate::JsContext {
    pub(crate) fn configure_view(&mut self, hidden: bool, touches: u8) {
        self.ctx.insert_data(ViewInfo { hidden, touches });
    }
}

impl crate::JsContext {
    pub fn set_online(&mut self, online: bool) {
        self.ctx.insert_data(Connection(online));
    }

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
        &[
            |_, _, ctx| {
                let ua = ctx.get_data::<Agent>().map_or("Lodestone", |a| a.0);
                Ok(JsString::from(ua).into())
            },
            |_, _, ctx| Ok(u32::from(ctx.get_data::<ViewInfo>().map_or(0, |v| v.touches)).into()),
            |_, _, ctx| Ok(ctx.get_data::<Connection>().is_none_or(|v| v.0).into()),
            super::storage::estimate,
        ],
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
            super::positions::highlights,
        ],
    )?;
    factory(
        ctx,
        include_str!("elements.js"),
        &[
            super::forms::collection,
            super::forms::owner,
            super::collections::alias,
        ],
    )?;
    super::image::install(ctx)?;
    super::idle::install(ctx)?;
    factory(ctx, include_str!("reader.js"), &[super::web::data_url])?;
    Ok(())
}
