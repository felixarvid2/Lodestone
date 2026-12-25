//! DOMParser creates a separate HTML document without a browsing context.
//! It has no script hook, fetcher, layout slot or connection to the page tree.

use std::{cell::RefCell, rc::Rc};

use boa_engine::{
    Context, JsData, JsObject, JsResult, JsValue, NativeFunction, js_string,
    object::ConstructorBuilder, property::Attribute,
};
use boa_gc::{Finalize, Trace};
use lode_dom::Document;

use crate::dom::{
    MAX_DOC_NODES, MAX_LARGE_PARSED_DOCUMENTS, MAX_PARSED_DOCUMENTS, MAX_TREE_DEPTH, Shared,
    events, illegal, method, navigation, type_error, wrap,
};

#[derive(Trace, Finalize, JsData)]
struct Parser {
    // The parser's realm supplies the URL, even when the method is borrowed
    // from another same-origin frame. Never pin a document or its host.
    #[unsafe_ignore_trace]
    owner: std::rc::Weak<Shared>,
    #[unsafe_ignore_trace]
    initial: Option<url::Url>,
}

fn construct(target: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = target
        .as_object()
        .ok_or_else(|| type_error("DOMParser requires new"))?;
    let proto = target
        .get(js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(|| type_error("DOMParser: bad prototype"))?;
    let page = events::shared_of(ctx)?;
    let parser = Parser {
        owner: Rc::downgrade(&page),
        initial: navigation::shown_url(&page),
    };
    Ok(JsObject::from_proto_and_data(proto, parser).into())
}

fn parse(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let object = this.as_object().ok_or_else(illegal)?;
    if !object.is::<Parser>() {
        return Err(illegal());
    }
    let [input, mime, ..] = args else {
        return Err(type_error("parseFromString requires two arguments"));
    };
    let page = events::shared_of(ctx)?;
    let input = super::markup(&page, input, false, Some("DOMParser parseFromString"), ctx)?;
    let mime = mime.to_string(ctx)?.to_std_string_escaped();
    let address = {
        let parser = object.downcast_ref::<Parser>().ok_or_else(illegal)?;
        let shown = parser
            .owner
            .upgrade()
            .and_then(|owner| navigation::shown_url(&owner));
        super::address::Address::parsed(shown.or_else(|| parser.initial.clone()))
    };
    let document = if mime == "text/html" {
        html_document(ctx, &input, false)?
    } else {
        super::xml::parse(ctx, &input, &mime)?
    };
    address.attach(document)
}

/// `parseDoc(input, unsafe)`: the private HTML document parser of `markup/xml.js`. With
/// `unsafe` it is `Document.parseHTMLUnsafe` (a Trusted Types HTML sink); without, the engine's
/// own markup (`createHTMLDocument`), which no page policy sees.
pub(in crate::dom) fn parse_document(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let input = args.first().cloned().unwrap_or_default();
    let sink = args
        .get(1)
        .is_some_and(JsValue::to_boolean)
        .then_some("Document parseHTMLUnsafe");
    let page = events::shared_of(ctx)?;
    let input = super::markup(&page, &input, false, sink, ctx)?;
    html_document(ctx, &input, sink.is_some())
}

/// `parseResponse(text, mime, html)`: the document of an `XMLHttpRequest` response; `null` when
/// `mime` is no XML type (nor HTML, with `html`) or the XML is not well-formed. The text comes
/// from the network, not from the page: it is no Trusted Types sink, and the document is inert.
pub(in crate::dom) fn response_document(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let page = events::shared_of(ctx)?;
    let text = |i: usize| args.get(i).cloned().unwrap_or_default();
    let mime = text(1)
        .to_string(ctx)?
        .to_std_string_lossy()
        .to_ascii_lowercase();
    let xml = matches!(mime.as_str(), "text/xml" | "application/xml") || mime.ends_with("+xml");
    let html = mime == "text/html" && text(2).to_boolean();
    if !xml && !html {
        return Ok(JsValue::null());
    }
    let input = super::markup(&page, &text(0), false, None, ctx)?;
    if html {
        return html_document(ctx, &input, false);
    }
    super::xml::parse_response(ctx, &input, &mime)
}

fn html_document(ctx: &mut Context, input: &str, shadow_roots: bool) -> JsResult<JsValue> {
    let page = events::shared_of(ctx)?;
    let options = lode_html::ParserOptions {
        scripting: false,
        keep_shadow_templates: !shadow_roots,
        ..Default::default()
    };
    let doc = lode_html::parse_with_options(input, options);
    let root = doc.root();
    super::validate(&page, &doc, root, MAX_TREE_DEPTH, MAX_DOC_NODES - 1)?;
    inert(ctx, doc)
}

pub(in crate::dom) fn inert(ctx: &mut Context, doc: Document) -> JsResult<JsValue> {
    create_document(ctx, doc, None)
}

/// Whether `new` is one document too many beside the `live` ones.
fn full(live: &[std::rc::Weak<Shared>], new: &Document) -> bool {
    if live.len() < MAX_LARGE_PARSED_DOCUMENTS {
        return false;
    }
    let nodes = |d: &std::rc::Weak<Shared>| {
        d.upgrade()
            .map_or(0, |d| d.doc().map_or(MAX_DOC_NODES, |d| d.live_count()))
    };
    live.len() >= MAX_PARSED_DOCUMENTS
        || (live.iter().map(nodes)).fold(new.live_count(), usize::saturating_add) > MAX_DOC_NODES
}

pub(in crate::dom) fn create_document(
    ctx: &mut Context,
    doc: Document,
    mime: Option<&'static str>,
) -> JsResult<JsValue> {
    let page = events::shared_of(ctx)?;
    let root = doc.root();
    let registry = page.parsed.as_ref().ok_or_else(illegal)?;
    registry.borrow_mut().retain(|d| d.strong_count() != 0);
    if full(&registry.borrow(), &doc) {
        // Documents the page dropped live until a collection.
        ctx.collect_garbage();
        registry.borrow_mut().retain(|d| d.strong_count() != 0);
    }
    if full(&registry.borrow(), &doc) {
        return Err(page.exc("QuotaExceededError", "too many live DOMParser documents"));
    }
    let parsed = Shared::new(ctx, Rc::new(RefCell::new(doc)), page.protos.clone(), false);
    parsed.xml.set(mime);
    parsed.attach_layout(super::super::cssom::unrendered());
    let result = wrap(&parsed, root)?;
    registry.borrow_mut().push(Rc::downgrade(&parsed));
    Ok(result)
}

pub(in crate::dom) fn install_parser(ctx: &mut Context) -> JsResult<()> {
    let mut b = ConstructorBuilder::new(ctx, NativeFunction::from_fn_ptr(construct));
    b.name("DOMParser").length(0);
    method(&mut b, "parseFromString", 2, parse);
    let parser = b.build();
    ctx.register_global_property(
        js_string!("DOMParser"),
        parser.constructor(),
        Attribute::WRITABLE | Attribute::CONFIGURABLE,
    )
}
