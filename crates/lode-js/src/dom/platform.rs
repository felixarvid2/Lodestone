//! Trusted Web API bootstrap. The factories keep native hooks private.
use super::{Native, Protos, illegal, lazy};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, NativeFunction, Script, Source};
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

const READER_CAPTURE: &str = r#"(function(){
    "use strict";
    const bind=f=>Function.call.bind(f),getter=k=>bind(Object.getOwnPropertyDescriptor(Blob.prototype,k).get);
    return Object.freeze({__proto__:null,size:getter("size"),mime:getter("type"),
        Decoder:TextDecoder,decode:bind(TextDecoder.prototype.decode),construct:Reflect.construct});
})()"#;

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
    let progress = lazy::capture(
        ctx,
        r#"(function(ensure){
        return function progressEvent(type,loaded=0,total=0){return ensure()(type,loaded,total)};
    })"#,
    )?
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
const RANGE_CAPTURE: &str = r#"(function(){
    "use strict";
    const desc=Object.getOwnPropertyDescriptor, bind=f=>Function.call.bind(f);
    const getter=(p,k)=>bind(desc(p,k).get);
    const N=Node.prototype, D=Document.prototype, C=CharacterData.prototype, E=Element.prototype;
    const M=Map.prototype, S=Set.prototype, L=NodeList.prototype;
    return Object.freeze({
        __proto__:null,call:bind(Function.prototype.call),name:getter(N,"nodeName"),
        cmp:bind(N.compareDocumentPosition),root:bind(N.getRootNode),
        type:getter(N,"nodeType"),parent:getter(N,"parentNode"),next:getter(N,"nextSibling"),
        previous:getter(N,"previousSibling"),owner:getter(N,"ownerDocument"),
        first:getter(N,"firstChild"),last:getter(N,"lastChild"),parentElement:getter(N,"parentElement"),
        closest:bind(E.closest),insertData:bind(C.insertData),
        textNode:bind(D.createTextNode),codePoint:bind(String.prototype.codePointAt),
        lastIndex:bind(String.prototype.lastIndexOf),
        contains:bind(N.contains),children:getter(N,"childNodes"),count:getter(L,"length"),item:bind(L.item),
        data:getter(C,"data"),setData:bind(desc(C,"data").set),text:getter(N,"textContent"),
        deleteData:bind(C.deleteData),split:bind(Text.prototype.splitText),clone:bind(N.cloneNode),
        fragment:bind(D.createDocumentFragment),append:bind(N.appendChild),insert:bind(N.insertBefore),
        remove:bind(N.removeChild),replace:bind(E.replaceChildren),rects:bind(E.getClientRects),
        Rect:DOMRect,rectData:bind(DOMRectReadOnly.prototype.toJSON),min:Math.min,max:Math.max,
        construct:Reflect.construct,Set,eachMap:bind(M.forEach),eachSet:bind(S.forEach),setHas:bind(S.has),setAdd:bind(S.add),
        setDelete:bind(S.delete),setClear:bind(S.clear),setSize:getter(S,"size"),
        setValues:bind(S.values),setEntries:bind(S.entries),mapSize:getter(M,"size"),
        mapEntries:bind(M.entries),mapValues:bind(M.values),mapKeys:bind(M.keys)
    });
})()"#;

pub(super) fn install(
    ctx: &mut Context,
    lazy: &lazy::Lazy,
    p: &Protos,
) -> JsResult<(JsValue, JsObject)> {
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
    let captured = nodes.clone();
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
            (&global, "StaticRange", lazy::HIDDEN),
            (&global, "Highlight", lazy::HIDDEN),
            (&global, "HighlightRegistry", lazy::HIDDEN),
            (&css, "highlights", lazy::READ_ONLY | lazy::ENUMERABLE),
        ],
        Some(captured),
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
