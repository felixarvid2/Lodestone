//! Trusted Web API bootstrap. The factories keep native hooks private.
use super::{Native, Protos, illegal, lazy};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source};
struct Agent(&'static str);
struct Connection(bool);
pub(super) struct ViewInfo {
    pub hidden: bool,
    touches: u8,
}
impl crate::JsCtx<'_> {
    pub(crate) fn configure_view(&mut self, hidden: bool, touches: u8) {
        self.ctx.insert_data(ViewInfo { hidden, touches });
    }
}

impl crate::JsCtx<'_> {
    pub fn set_online(&mut self, online: bool) {
        self.ctx.insert_data(Connection(online));
    }

    /// Set the fixed network identity before attaching a document.
    pub fn set_user_agent(&mut self, ua: &'static str) {
        self.ctx.insert_data(Agent(ua));
    }
}

/// Whether the view has touch hardware. Pages take the `ontouch…` attributes and
/// `createEvent("TouchEvent")` for a touch screen, so Touch Events has them only there ("expose
/// legacy touch event APIs"); the interfaces are always there. Settled when the document is
/// attached.
pub(super) fn exposes_touch(ctx: &Context) -> bool {
    ctx.get_data::<ViewInfo>().is_some_and(|v| v.touches > 0)
}

/// The identity that the host set.
pub(super) fn user_agent(ctx: &Context) -> Option<&'static str> {
    ctx.get_data::<Agent>().map(|a| a.0)
}

pub(super) fn online(ctx: &Context) -> bool {
    ctx.get_data::<Connection>().is_none_or(|c| c.0)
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

pub(super) static READER: lazy::Binding = lazy::Binding {
    source: include_str!("reader.js"),
    hooks: &[
        super::web::data_url,
        super::web::blob_bytes,
        super::web::binary,
        super::mime::charset,
        super::event_handlers::target_handler,
    ],
};

const READER_CAPTURE: &str = include_str!("reader_capture.js");

fn install_reader(ctx: &mut Context, lazy: &lazy::Lazy) -> JsResult<()> {
    let captured = lazy::capture(ctx, READER_CAPTURE)?;
    let global = ctx.global_object();
    let ensure = lazy.defer_with(
        ctx,
        &READER,
        &[
            (&global, "FileReader", lazy::HIDDEN),
            (&global, "ProgressEvent", lazy::HIDDEN),
        ],
        Some(captured),
    )?;
    // Preserve the non-writable driver that XHR binds before page scripts.
    let progress = lazy::capture(ctx, include_str!("progress_event.js"))?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[ensure.into()], ctx)?;
    ctx.register_global_property(
        boa_engine::js_string!("__lodeProgressEvent"),
        progress,
        boa_engine::property::Attribute::empty(),
    )
}

pub(super) static RANGES: lazy::Binding = lazy::Binding {
    source: include_str!("ranges.js"),
    hooks: &[
        super::positions::create,
        super::positions::access,
        super::positions::rects,
        super::positions::selection,
        super::positions::highlights,
        super::positions::caret,
        super::markup::contextual_fragment,
    ],
};

// Ranges, traversal, ARIA and XPath share these original operations in one realm.
const RANGE_CAPTURE: &str = include_str!("range_capture.js");

/// `navigator`, which the primordials of the DOM hold.
pub(super) fn navigator(ctx: &mut Context) -> JsResult<()> {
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
            super::storage::cookies_work,
        ],
    )?;
    Ok(())
}

pub(super) fn install(
    ctx: &mut Context,
    lazy: &lazy::Lazy,
    p: &Protos,
    view: JsObject,
) -> JsResult<(JsValue, JsObject)> {
    let nodes = lazy::capture(ctx, RANGE_CAPTURE)?;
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
        Some(nodes.clone()),
    )?;
    let css = global
        .get(boa_engine::js_string!("CSS"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    // Ranges use the view binding's private list factory and raw fragments.
    // Installing Range alone does not install CSSOM View.
    let captured =
        boa_engine::object::builtins::JsArray::from_iter([nodes.clone(), view.into()], ctx);
    let ranges = lazy.defer_with(
        ctx,
        &RANGES,
        &[
            (&global, "CaretPosition", lazy::HIDDEN),
            (&p.document, "caretPositionFromPoint", lazy::METHOD),
            (&p.document, "caretRangeFromPoint", lazy::METHOD),
            (&global, "Range", lazy::HIDDEN),
            (&global, "Selection", lazy::HIDDEN),
            (&p.document, "createRange", lazy::METHOD),
            (&p.document, "getSelection", lazy::METHOD),
            (&global, "getSelection", lazy::HIDDEN),
            (&global, "AbstractRange", lazy::HIDDEN),
            (&global, "StaticRange", lazy::HIDDEN),
            (&global, "Highlight", lazy::HIDDEN),
            (&global, "HighlightRegistry", lazy::HIDDEN),
            (&css, "highlights", lazy::READ_ONLY | lazy::ENUMERABLE),
        ],
        Some(captured.into()),
    )?;
    super::elements::install(ctx, lazy, p)?;
    super::image::install(ctx, lazy, p)?;
    super::idle::install(ctx, lazy, &p.document, &p.shadow_root)?;
    install_reader(ctx, lazy)?;
    Ok((nodes, ranges))
}

#[derive(Default)]
struct Lifecycle {
    name: String,
    modified: Option<i64>,
}
impl crate::JsCtx<'_> {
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
