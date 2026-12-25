//! Small members of `window`, `document` and the form and table elements that pages use and no
//! other module owns: legacy names, answers that are the same for every page here (there are no
//! browser bars and no way for a page to move the window), `window.open()`, `document.write()`
//! and `innerText`.

use boa_engine::object::ConstructorBuilder;
use boa_engine::property::{PropertyDescriptor, PropertyKey};
use boa_engine::{
    Context, JsNativeError, JsObject, JsResult, JsString, JsSymbol, JsValue, js_string,
};
use lode_dom::{NodeId, forms};

use super::collections::{HtmlList, Source, live_list};
use super::{
    Builder, Shared, accessor, arg_string, cssom, events, getter, illegal, lazy, lookup, markup,
    method, node, read, this_document, this_element, tree, wrap_opt,
};

/// What the scripts of one document may write with `document.write()` in all.
const MAX_WRITTEN: usize = 4 << 20;

/// The parser's insertion point (HTML §8.4): open while the parser waits for a script of its
/// own. `document.write()` does nothing outside one: a document that is loaded is never
/// replaced.
#[derive(Default)]
pub(super) struct InsertionPoint {
    open: Option<String>,
    total: usize,
    /// How many times the document of a blank frame was opened.
    pub(super) opened: u32,
}

impl InsertionPoint {
    /// `document.open()` of a blank frame's document.
    pub(super) fn start(&mut self) {
        self.open = Some(String::new());
        self.opened = self.opened.wrapping_add(1);
    }
    /// `document.close()` of one.
    pub(super) fn finish(&mut self) {
        self.open = None;
    }
}

impl crate::JsContext {
    /// The parser is about to run a script it made: `document.write()` has a place to write.
    pub fn open_insertion_point(&mut self) {
        if let Some(s) = &self.dom {
            s.insertion.borrow_mut().open = Some(String::new());
        }
    }

    /// The script is done. What it wrote is the parser's next input.
    pub fn close_insertion_point(&mut self) -> Option<String> {
        self.dom
            .as_ref()?
            .insertion
            .borrow_mut()
            .open
            .take()
            .filter(|s| !s.is_empty())
    }
}

fn write(this: &JsValue, args: &[JsValue], line: bool, ctx: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_document(this)?;
    if s.xml.get().is_some() {
        return Err(s.exc(
            "InvalidStateError",
            "document.write() needs an HTML document",
        ));
    }
    let mut text = String::new();
    for value in args {
        text += &markup::markup(&s, value, false, Some("Document write"), ctx)?;
    }
    if line {
        text.push('\n');
    }
    let mut point = s.insertion.borrow_mut();
    let frame = s.frame.get().is_some();
    if frame && point.open.is_none() {
        point.start();
    }
    let total = point.total + text.len();
    let Some(open) = &mut point.open else {
        return Ok(JsValue::undefined());
    };
    if total > MAX_WRITTEN {
        return Err(s.exc(
            "QuotaExceededError",
            "too much written with document.write()",
        ));
    }
    open.push_str(&text);
    if frame {
        // Nothing else parses this document: what is written so far is its content.
        let text = open.clone();
        point.total = total;
        drop(point);
        markup::replace_document(&s, &text)?;
        return Ok(JsValue::undefined());
    }
    point.total = total;
    Ok(JsValue::undefined())
}

/// The members of `Document.prototype`.
pub(super) fn document_members(b: &mut Builder<'_>) {
    method(b, "write", 0, |t, a, c| write(t, a, false, c));
    method(b, "writeln", 0, |t, a, c| write(t, a, true, c));
    method(b, "open", 0, |t, _, _| {
        this_document(t)?;
        Ok(t.clone())
    });
    for name in ["close", "clear", "captureEvents", "releaseEvents"] {
        method(b, name, 0, |t, _, _| {
            this_document(t)?;
            Ok(JsValue::undefined())
        });
    }
    // Command support does not grant clipboard access or make a host editable.
    for name in [
        "queryCommandEnabled",
        "queryCommandIndeterm",
        "queryCommandState",
    ] {
        method(b, name, 1, |t, _, _| {
            this_document(t)?;
            Ok(false.into())
        });
    }
    method(b, "queryCommandSupported", 1, |t, args, ctx| {
        this_document(t)?;
        let name = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        Ok(matches!(
            name.as_str(),
            "copy" | "inserttext" | "delete" | "forwarddelete" | "insertparagraph" | "selectall"
        )
        .into())
    });
    method(b, "queryCommandValue", 1, |t, _, _| {
        this_document(t)?;
        Ok(js_string!("").into())
    });
    for name in ["prerendering", "wasDiscarded"] {
        getter(b, name, |t, _, _| {
            this_document(t)?;
            Ok(false.into())
        });
    }
    accessor(
        b,
        "designMode",
        |t, _, _| {
            this_document(t)?;
            Ok(js_string!("off").into())
        },
        |t, _, _| {
            this_document(t)?;
            Ok(JsValue::undefined())
        },
    );
    getter(b, "scrollingElement", |t, _, _| {
        let (id, s) = this_document(t)?;
        let element = read(&s, id, |d| {
            if d.quirks_mode() {
                node::document_body(d)
            } else {
                d.document_element()
            }
        })?;
        wrap_opt(&s, element)
    });
    getter(b, "rootElement", |t, _, _| {
        let (id, s) = this_document(t)?;
        let root = read(&s, id, |d| {
            d.document_element().filter(|&n| {
                d.element(n)
                    .is_some_and(|e| e.namespace == lode_dom::Namespace::Svg && e.name == "svg")
            })
        })?;
        wrap_opt(&s, root)
    });
}

/// The members of `Element.prototype`.
pub(super) fn element_members(b: &mut Builder<'_>) {
    method(b, "webkitMatchesSelector", 1, lookup::matches);
}

/// The control a `label` labels (HTML §4.10.4).
fn html(this: &JsValue, tag: &str) -> JsResult<(NodeId, std::rc::Rc<Shared>)> {
    let (id, s) = this_element(this)?;
    if !read(&s, id, |d| d.is_html_element(id) && d.is_element(id, tag))? {
        return Err(illegal());
    }
    Ok((id, s))
}

fn list(this: &JsValue, tag: &str, kind: HtmlList, ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = html(this, tag)?;
    live_list(ctx, &s, id, Source::Html { kind }, true)
}

/// A dimension attribute of an `input` as a number.
fn dimension(this: &JsValue, name: &str) -> JsResult<JsValue> {
    let (id, s) = html(this, "input")?;
    let value = read(&s, id, |d| {
        d.element(id)
            .and_then(|e| e.attr(name))
            .and_then(|v| v.trim().parse::<u32>().ok())
    })?;
    Ok(value.unwrap_or(0).into())
}

fn set_dimension(
    this: &JsValue,
    name: &str,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let n = args.first().ok_or_else(illegal)?.to_u32(ctx)?;
    let (id, s) = html(this, "input")?;
    node::set_named_attribute(&s, id, name, &n.to_string())?;
    Ok(JsValue::undefined())
}

/// The members of the HTML interface `name` that are not plain reflection (see `idl`).
pub(super) fn html_members(b: &mut ConstructorBuilder<'_>, name: &str) {
    match name {
        "HTMLElement" => {
            accessor(b, "innerText", inner_text, set_inner_text);
            accessor(b, "outerText", inner_text, set_outer_text);
        }
        "HTMLBaseElement" => accessor(
            b,
            "href",
            |t, _, _| {
                let (id, s) = html(t, "base")?;
                let raw = read(&s, id, |d| {
                    d.element(id)
                        .and_then(|e| e.attr("href"))
                        .map(str::to_owned)
                })?
                .unwrap_or_default();
                // Resolved without itself: against the document's own URL.
                let url = match super::navigation::document_url(&s) {
                    Some(document) => document.join(&raw).map_or(raw, String::from),
                    None => raw,
                };
                Ok(JsString::from(url).into())
            },
            |t, args, ctx| {
                let value = args
                    .first()
                    .cloned()
                    .unwrap_or_default()
                    .to_string(ctx)?
                    .to_std_string_lossy();
                let (id, s) = html(t, "base")?;
                node::set_named_attribute(&s, id, "href", &value)?;
                Ok(JsValue::undefined())
            },
        ),
        "HTMLTitleElement" => accessor(
            b,
            "text",
            |t, _, _| {
                let (id, s) = html(t, "title")?;
                let text = read(&s, id, |d| d.text_content(id))?;
                Ok(JsString::from(text).into())
            },
            |t, args, ctx| {
                html(t, "title")?;
                tree::set_text_content(t, args, ctx)
            },
        ),
        "HTMLLabelElement" => {
            getter(b, "control", |t, _, _| {
                let (id, s) = html(t, "label")?;
                let control = read(&s, id, |d| super::forms::labeled_control(d, id))?;
                wrap_opt(&s, control)
            });
            getter(b, "form", |t, _, _| {
                let (id, s) = html(t, "label")?;
                let form = read(&s, id, |d| {
                    super::forms::labeled_control(d, id).and_then(|c| forms::form_owner(d, c))
                })?;
                wrap_opt(&s, form)
            });
        }
        "HTMLLegendElement" => getter(b, "form", |t, _, _| {
            let (id, s) = html(t, "legend")?;
            let form = read(&s, id, |d| {
                d.dom_parent(id)
                    .filter(|&p| d.is_html_element(p) && d.is_element(p, "fieldset"))
                    .and_then(|p| forms::form_owner(d, p))
            })?;
            wrap_opt(&s, form)
        }),
        "HTMLMapElement" => getter(b, "areas", |t, _, c| list(t, "map", HtmlList::Areas, c)),
        "HTMLFieldSetElement" => {
            getter(b, "elements", |t, _, c| {
                list(t, "fieldset", HtmlList::Fieldset, c)
            });
            getter(b, "type", |t, _, _| {
                html(t, "fieldset")?;
                Ok(js_string!("fieldset").into())
            });
        }
        "HTMLOutputElement" => {
            getter(b, "labels", |t, _, c| {
                list(t, "output", HtmlList::Labels, c)
            });
        }
        "HTMLObjectElement" => {
            for name in ["contentDocument", "contentWindow"] {
                getter(b, name, |t, _, _| {
                    html(t, "object")?;
                    Ok(JsValue::null())
                });
            }
        }
        "HTMLInputElement" => {
            accessor(
                b,
                "indeterminate",
                |t, _, _| {
                    let (id, s) = html(t, "input")?;
                    Ok(read(&s, id, |d| d.input_indeterminate(id))?.into())
                },
                |t, args, _| {
                    let (id, s) = html(t, "input")?;
                    let on = args.first().is_some_and(JsValue::to_boolean);
                    s.doc_mut()?.set_input_indeterminate(id, on);
                    Ok(JsValue::undefined())
                },
            );
            getter(b, "list", |t, _, _| {
                let (id, s) = html(t, "input")?;
                let list = read(&s, id, |d| {
                    let name = d.element(id)?.attr("list")?;
                    forms::find_by_id(d, id, name)
                        .filter(|&n| d.is_html_element(n) && d.is_element(n, "datalist"))
                })?;
                wrap_opt(&s, list)
            });
            accessor(
                b,
                "width",
                |t, _, _| dimension(t, "width"),
                |t, a, c| set_dimension(t, "width", a, c),
            );
            accessor(
                b,
                "height",
                |t, _, _| dimension(t, "height"),
                |t, a, c| set_dimension(t, "height", a, c),
            );
        }
        "HTMLScriptElement" => {
            let supports = boa_engine::NativeFunction::from_fn_ptr(|_, args, ctx| {
                let kind = args
                    .first()
                    .ok_or_else(|| JsNativeError::typ().with_message("a script type is required"))?
                    .to_string(ctx)?
                    .to_std_string_lossy();
                Ok(matches!(kind.as_str(), "classic" | "module" | "importmap").into())
            });
            super::shown_static(b, supports, "supports", 1);
        }
        _ => {}
    }
}

/// `innerText` (HTML §3.2.7): the text as rendered. An element that is not rendered gives its
/// `textContent`.
fn inner_text(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(this)?;
    let rendered = cssom::query(&s, |host, doc| host.rendered_text(doc, id))
        .ok()
        .flatten();
    let text = match rendered {
        Some(text) => text,
        None => read(&s, id, |d| d.text_content(id))?,
    };
    Ok(JsString::from(text).into())
}

/// Text with a `br` for every line break. A script keeps its line breaks: they are part of its
/// source.
fn set_inner_text(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(this)?;
    let empty = JsValue::from(js_string!(""));
    let value = args.first().filter(|v| !v.is_null()).unwrap_or(&empty);
    let script = read(&s, id, |d| d.is_element(id, "script"))?;
    if script {
        return tree::set_text_content(this, std::slice::from_ref(value), ctx);
    }
    let text = value.to_string(ctx)?;
    let plain = text.to_std_string_lossy();
    if !plain.contains(['\n', '\r']) {
        return tree::set_text_content(this, &[text.into()], ctx);
    }
    markup::replace_children(this, &lines(&plain))
}

/// `outerText`: the text takes the place of the element.
fn set_outer_text(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(this)?;
    let empty = JsValue::from(js_string!(""));
    let value = args.first().filter(|v| !v.is_null()).unwrap_or(&empty);
    let text = value.to_string(ctx)?.to_std_string_lossy();
    if read(&s, id, |d| d.node(id).parent().is_none())? {
        return Err(s.exc("NoModificationAllowedError", "The element has no parent"));
    }
    markup::replace_element(this, &lines(&text))
}

/// Markup for a text with a `br` for every line break.
fn lines(plain: &str) -> String {
    let mut html = String::with_capacity(plain.len() + 16);
    let mut chars = plain.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => html.push_str("<br>"),
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            c => html.push(c),
        }
    }
    html
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("legacy.js"),
    hooks: &[super::navigation::follow],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy) -> JsResult<()> {
    use lazy::{ENUMERABLE as RW, HIDDEN, READ_ONLY};
    // `window.event`: the event whose listeners are running, but not inside a shadow tree.
    super::windows::global_getter(ctx, "event", true, |s, _| Ok(events::current_event(s)))?;
    let global = ctx.global_object();
    // In the order legacy.js defines them.
    let groups: [(u8, &[&str]); 6] = [
        (
            RW | READ_ONLY,
            &[
                "closed",
                "frameElement",
                "crossOriginIsolated",
                "originAgentCluster",
            ],
        ),
        (
            RW,
            &[
                "opener",
                "origin",
                "clientInformation",
                "offscreenBuffering",
                "screenX",
                "screenY",
                "screenLeft",
                "screenTop",
                "outerWidth",
                "outerHeight",
                "status",
            ],
        ),
        (HIDDEN, &["BarProp", "External"]),
        (
            RW,
            &[
                "locationbar",
                "menubar",
                "personalbar",
                "scrollbars",
                "statusbar",
                "toolbar",
                "external",
                "focus",
                "blur",
                "close",
                "stop",
                "moveTo",
                "moveBy",
                "resizeTo",
                "resizeBy",
                "captureEvents",
                "releaseEvents",
                "find",
                "webkitRequestAnimationFrame",
                "webkitCancelAnimationFrame",
            ],
        ),
        (HIDDEN, &["webkitURL", "WebKitMutationObserver"]),
        (RW, &["open"]),
    ];
    let surface: Vec<_> = groups
        .iter()
        .flat_map(|(flags, names)| names.iter().map(|n| (&global, *n, *flags)))
        .collect();
    let captured = lazy::capture(ctx, include_str!("legacy_capture.js"))?;
    lazy.defer_with(ctx, &BINDING, &surface, Some(captured))?;
    Ok(())
}

/// Gives every interface prototype its `Symbol.toStringTag`, the interface's name (Web IDL
/// §3.7.6): `Object.prototype.toString.call(element)` is how libraries tell platform objects
/// from plain ones. Makes the members of [`CLASSES`] enumerable too (Web IDL §3.7): a class makes
/// its own not, and zone.js wraps an interface by the names a `for`-`in` loop gives. Runs last, before any page script; a lazy binding's classes get theirs in
/// `lazy.js`.
///
/// In Rust: the same loop in JavaScript makes a descriptor object for each of a thousand names,
/// and was 7 percent of what a page costs to start.
pub(super) fn name_prototypes(ctx: &mut Context) -> JsResult<()> {
    fn value(o: &JsObject, key: &PropertyKey, ctx: &mut Context) -> JsResult<Option<JsValue>> {
        let descriptor = o.get_own_property(key.clone(), ctx)?;
        Ok(descriptor.and_then(|d| d.value().cloned()))
    }
    let name = js_string!("name").into();
    let global = ctx.global_object();
    let typed =
        match value(&global, &js_string!("Uint8Array").into(), ctx)?.and_then(|c| c.as_object()) {
            Some(class) => class.get_prototype_of(ctx)?,
            None => None,
        };
    for key in global.own_property_keys(ctx)? {
        let PropertyKey::String(global_name) = &key else {
            continue;
        };
        if !global_name
            .code_unit_at(0)
            .is_some_and(|c| (0x41..=0x5a).contains(&c))
            || LANGUAGE.iter().any(|n| *global_name == *n)
        {
            continue;
        }
        let Some(class) = value(&global, &key, ctx)?.and_then(|c| c.as_object()) else {
            continue;
        };
        // An alias (`webkitURL`, `Image`) is not the interface's name.
        if !class.is_callable()
            || (typed.is_some() && class.get_prototype_of(ctx)? == typed)
            || value(&class, &name, ctx)?
                .and_then(|n| n.as_string())
                .is_none_or(|n| n != *global_name)
        {
            continue;
        }
        if CLASSES.iter().any(|n| *global_name == *n) {
            show_interface(global_name, &class, ctx)?;
        } else {
            tag_interface(global_name, &class, ctx)?;
        }
    }
    Ok(())
}

/// [`name_prototypes`] for the interface `name`, which is defined after it has run, if it is.
pub(super) fn name_late(name: &'static str, ctx: &mut Context) -> JsResult<()> {
    let name = JsString::from(name);
    let class = ctx.global_object().get(name.clone(), ctx)?;
    match class.as_object() {
        Some(class) => show_interface(&name, &class, ctx),
        None => Ok(()),
    }
}

fn show_interface(name: &JsString, class: &JsObject, ctx: &mut Context) -> JsResult<()> {
    show_members(class, ctx)?;
    if let Some(proto) = prototype_of(class, ctx)? {
        show_members(&proto, ctx)?;
    }
    tag_interface(name, class, ctx)
}

fn prototype_of(class: &JsObject, ctx: &mut Context) -> JsResult<Option<JsObject>> {
    let prototype = class.get_own_property(js_string!("prototype"), ctx)?;
    Ok(prototype.and_then(|d| d.value().and_then(JsValue::as_object)))
}

fn tag_interface(name: &JsString, class: &JsObject, ctx: &mut Context) -> JsResult<()> {
    let tag = JsSymbol::to_string_tag();
    let Some(proto) = prototype_of(class, ctx)? else {
        return Ok(());
    };
    if proto.has_own_property(tag.clone(), ctx)? {
        return Ok(());
    }
    let descriptor = PropertyDescriptor::builder()
        .value(name.clone())
        .writable(false)
        .enumerable(false)
        .configurable(true);
    proto.define_property_or_throw(tag, descriptor, ctx)?;
    Ok(())
}

/// The interfaces that a script of ours makes with `class` when the document is attached. (To
/// look through the members of all of them takes 2.5 ms in each document.)
const CLASSES: [&str; 14] = [
    "AbortController",
    "AbortSignal",
    "Blob",
    "BroadcastChannel",
    "Crypto",
    "CustomStateSet",
    "ElementInternals",
    "File",
    "MessagePort",
    "MimeTypeArray",
    "PluginArray",
    "SVGAnimatedString",
    "StorageManager",
    "URL",
];

/// Makes the members of an interface enumerable: `o` is its prototype or its constructor.
fn show_members(o: &JsObject, ctx: &mut Context) -> JsResult<()> {
    for key in o.own_property_keys(ctx)? {
        let PropertyKey::String(name) = &key else {
            continue;
        };
        if *name == "constructor" || (o.is_callable() && (*name == "name" || *name == "length")) {
            continue;
        }
        let hidden = o
            .get_own_property(key.clone(), ctx)?
            .is_some_and(|d| d.enumerable() == Some(false) && d.configurable() == Some(true));
        if hidden {
            let shown = PropertyDescriptor::builder().enumerable(true);
            o.define_property_or_throw(key, shown, ctx)?;
        }
    }
    Ok(())
}

/// The constructors of the language: their members are not enumerable, and they have the
/// `Symbol.toStringTag` they should have.
const LANGUAGE: [&str; 36] = [
    "AggregateError",
    "Array",
    "ArrayBuffer",
    "AsyncDisposableStack",
    "BigInt",
    "Boolean",
    "DataView",
    "Date",
    "DisposableStack",
    "Error",
    "EvalError",
    "FinalizationRegistry",
    "Function",
    "Iterator",
    "Map",
    "Number",
    "Object",
    "Promise",
    "Proxy",
    "RangeError",
    "ReferenceError",
    "RegExp",
    "Set",
    "SharedArrayBuffer",
    "String",
    "SuppressedError",
    "Symbol",
    "SyntaxError",
    "TypeError",
    "URIError",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "Temporal",
    "Intl",
    "InternalError",
];
