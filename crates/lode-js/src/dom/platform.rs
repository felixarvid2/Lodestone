//! Trusted Web API bootstrap. The factories keep native hooks private.
use super::{Native, Protos, illegal, lazy};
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

pub(super) static ITERATORS: lazy::Binding = lazy::Binding {
    source: include_str!("iterators.js"),
    hooks: &[super::positions::create, super::positions::access],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy, p: &Protos) -> JsResult<()> {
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
    let nodes = factory(
        ctx,
        include_str!("walk.js"),
        &[super::tree::copy::transfer, super::positions::edit],
    )?;
    let global = ctx.global_object();
    let method = lazy::METHOD | lazy::ENUMERABLE;
    lazy.defer_with(
        ctx,
        &ITERATORS,
        &[
            (&p.document, "createTreeWalker", method),
            (&global, "TreeWalker", lazy::ENUMERABLE),
            (&p.document, "createNodeIterator", method),
            (&global, "NodeIterator", lazy::ENUMERABLE),
            (&global, "NodeFilter", lazy::ENUMERABLE),
        ],
        Some(nodes),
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
            super::positions::caret,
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

#[derive(Default)]
struct Lifecycle {
    name: String,
    modified: Option<i64>,
}
impl crate::JsContext {
    pub fn set_lifecycle(&mut self, name: String, modified: Option<i64>) {
        self.ctx.insert_data(Lifecycle { name, modified });
    }
    pub fn window_name(&self) -> String {
        self.ctx
            .get_data::<Lifecycle>()
            .map(|v| v.name.clone())
            .unwrap_or_default()
    }
}
fn page_meta(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(s) = a.first().and_then(JsValue::as_string) {
        if s.len() > 4096 || s.to_std_string_lossy().len() > 4096 {
            return Err(
                super::events::shared_of(ctx)?.exc("QuotaExceededError", "Window name limit")
            );
        }
        let modified = ctx.get_data::<Lifecycle>().and_then(|v| v.modified);
        ctx.insert_data(Lifecycle {
            name: s.to_std_string_lossy(),
            modified,
        });
    }
    let data = ctx.get_data::<Lifecycle>();
    if a.first().and_then(JsValue::as_boolean) == Some(true) {
        return Ok(data
            .and_then(|v| v.modified)
            .map_or_else(JsValue::null, |n| JsValue::from(n as f64 * 1000.)));
    }
    Ok(JsString::from(data.map(|v| v.name.as_str()).unwrap_or_default()).into())
}
pub(super) fn lifecycle(ctx: &mut Context) -> JsResult<()> {
    factory(ctx, include_str!("lifecycle.js"), &[page_meta])?;
    Ok(())
}
