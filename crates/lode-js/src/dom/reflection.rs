//! HTML §3.2 and DOM §7. Reflection always reads the live attribute and
//! writes through Document, including changes made through retained lists.
use super::{
    Builder, MAX_ATTR_VALUE_BYTES, Native, Shared, accessor, arg_string, illegal, node, part,
    quick_function, read, this_element, this_wrapper, type_error, wrap,
};
use boa_engine::{
    Context, JsData, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
    js_string,
    object::{FunctionObjectBuilder, builtins::JsArray},
    property::{PropertyDescriptor, PropertyKey},
    traps::{Answer, HostTraps, Target},
};
use boa_gc::{Finalize, Trace};
use lode_dom::{Document, ElementData, Namespace, NodeId};
use std::cell::RefCell;
use std::collections::HashSet;
use std::marker::PhantomData;
use std::rc::Rc;

const MAX_TOKENS: usize = 4096;

fn tab_index(e: &ElementData) -> i32 {
    if let Some(raw) = e.attr("tabindex") {
        let s = raw.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let sign = usize::from(s.starts_with(['-', '+']));
        let end = sign + s[sign..].bytes().take_while(u8::is_ascii_digit).count();
        if let Ok(n) = s[..end].parse::<i32>() {
            return n;
        }
    }
    match e.name.as_str() {
        "button" | "input" | "select" | "textarea" | "iframe" | "frame" | "object" | "summary" => 0,
        "a" | "area" if e.attr("href").is_some() => 0,
        "audio" | "video" if e.attr("controls").is_some() => 0,
        _ => -1,
    }
}

fn reflect(this: &JsValue, name: &str) -> JsResult<JsValue> {
    let (id, shared) = this_element(this)?;
    read(&shared, id, |doc| {
        let Some(e) = doc.element(id) else {
            return JsValue::undefined();
        };
        let value = e.attr(name);
        match name {
            "hidden" => match value {
                Some(s) if s.eq_ignore_ascii_case("until-found") => {
                    JsString::from("until-found").into()
                }
                _ => value.is_some().into(),
            },
            "dir" => JsString::from(
                ["ltr", "rtl", "auto"]
                    .into_iter()
                    .find(|keyword| value.is_some_and(|v| v.eq_ignore_ascii_case(keyword)))
                    .unwrap_or(""),
            )
            .into(),
            "tabindex" => tab_index(e).into(),
            _ => JsString::from(value.unwrap_or_default()).into(),
        }
    })
}

fn assign(this: &JsValue, name: &str, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(this)?;
    let v = args.first().cloned().unwrap_or_default();
    let value = match name {
        "tabindex" => v.to_i32(ctx)?.to_string(),
        "hidden" if !v.to_boolean() => {
            shared.doc_mut()?.remove_attribute(id, name);
            return Ok(JsValue::undefined());
        }
        "hidden"
            if v.as_string().is_some_and(|s| {
                s.len() == 11 && s.to_std_string_lossy().eq_ignore_ascii_case("until-found")
            }) =>
        {
            "until-found".to_owned()
        }
        "hidden" => String::new(),
        _ => arg_string(args, 0, ctx)?,
    };
    let (id, shared) = this_element(this)?;
    node::set_named_attribute(&shared, id, name, &value)?;
    Ok(JsValue::undefined())
}

/// [`reflect_member`] of an attribute that is text, read without a script context.
fn text_member(
    b: &mut Builder<'_>,
    member: &'static str,
    name: &'static str,
    get: Native,
    set: Native,
) {
    let get = quick_function(NativeFunction::from_fn_ptr(get), move |node, doc, reply| {
        reply.text(doc.element(node.id)?.attr(name).unwrap_or(""))
    });
    super::accessor_with(b, member, get, set);
}

macro_rules! reflect_member {
    ($b:ident, $member:literal, $name:literal) => {
        accessor(
            $b,
            $member,
            |t, _, _| reflect(t, $name),
            |t, a, c| assign(t, $name, a, c),
        );
    };
}
pub(super) fn element_members(b: &mut Builder<'_>) {
    text_member(
        b,
        "id",
        "id",
        |t, _, _| reflect(t, "id"),
        |t, a, c| assign(t, "id", a, c),
    );
    text_member(
        b,
        "className",
        "class",
        |t, _, _| reflect(t, "class"),
        |t, a, c| assign(t, "class", a, c),
    );
    reflect_member!(b, "slot", "slot");
}
/// A policy inserted by script must reach the same live head scan as one
/// parsed from markup, including writes through the HTML IDL properties.
pub(super) fn meta_members(b: &mut Builder<'_>) {
    reflect_member!(b, "httpEquiv", "http-equiv");
    reflect_member!(b, "content", "content");
    reflect_member!(b, "name", "name");
}
pub(super) fn name_member(b: &mut Builder<'_>) {
    reflect_member!(b, "name", "name");
}
pub(super) fn html_members(b: &mut Builder<'_>) {
    reflect_member!(b, "hidden", "hidden");
    reflect_member!(b, "title", "title");
    reflect_member!(b, "lang", "lang");
    reflect_member!(b, "dir", "dir");
    reflect_member!(b, "tabIndex", "tabindex");
}
/// What `SVGElement` shares with `HTMLElement`, other than `dataset`, `focus` and `blur`.
pub(super) fn svg_members(b: &mut Builder<'_>) {
    reflect_member!(b, "nonce", "nonce");
    reflect_member!(b, "tabIndex", "tabindex");
}

fn too_many() -> boa_engine::JsError {
    JsNativeError::range()
        .with_message("Class token budget exceeded")
        .into()
}

/// Distinct tokens in order.
struct Names<'a> {
    list: Vec<&'a str>,
    /// The tokens, once a walk of the list costs more. Kept by [`Names::insert`] alone.
    set: Option<HashSet<&'a str>>,
}

impl<'a> Names<'a> {
    /// `more` is how many questions or tokens the caller adds.
    fn from_iter(tokens: impl Iterator<Item = &'a str>, more: usize) -> Self {
        let mut names = Names {
            list: Vec::new(),
            set: (more > 16).then(HashSet::new),
        };
        for token in tokens {
            if names.list.len() > MAX_TOKENS {
                break;
            }
            names.insert(token);
        }
        names
    }

    fn contains(&self, token: &str) -> bool {
        match &self.set {
            Some(set) => set.contains(token),
            None => self.list.contains(&token),
        }
    }

    fn insert(&mut self, token: &'a str) {
        if self.contains(token) {
            return;
        }
        self.list.push(token);
        match &mut self.set {
            Some(set) => {
                set.insert(token);
            }
            None if self.list.len() > 16 => self.set = Some(self.list.iter().copied().collect()),
            None => {}
        }
    }
}

/// `more` is how many tokens the caller adds or looks for.
fn split_tokens(value: &str, more: usize) -> JsResult<Names<'_>> {
    let names = Names::from_iter(value.split_ascii_whitespace(), more);
    if names.list.len() > MAX_TOKENS {
        return Err(too_many());
    }
    Ok(names)
}

// Advancing an iterator reads both length and the next index. Retain
// just one tokenization per document and never keep the element alive.
#[derive(Default)]
pub(super) struct TokenCache(RefCell<Option<TokenSet>>);

struct TokenSet {
    id: NodeId,
    revision: u64,
    attr: &'static str,
    names: Rc<[Box<str>]>,
}

impl TokenCache {
    fn get(&self, doc: &Document, id: NodeId, attr: &'static str) -> JsResult<Rc<[Box<str>]>> {
        let revision = doc.tree_revision();
        if let Some(set) = self.0.borrow().as_ref()
            && set.id == id
            && set.attr == attr
            && set.revision == revision
        {
            return Ok(set.names.clone());
        }
        let value = doc.element(id).and_then(|e| e.attr(attr)).unwrap_or("");
        let names = split_tokens(value, 0)?;
        let names: Rc<[Box<str>]> = names.list.into_iter().map(Box::from).collect();
        if value.len() <= MAX_ATTR_VALUE_BYTES {
            *self.0.borrow_mut() = Some(TokenSet {
                id,
                revision,
                attr,
                names: names.clone(),
            });
        }
        Ok(names)
    }
}

/// The attributes that token lists stand for; the first is `classList`'s.
const ATTRIBUTES: [&str; 7] = [
    "class", "for", "rel", "sandbox", "sizes", "blocking", "part",
];

/// The target of a token list's proxy.
#[derive(Trace, Finalize, JsData)]
struct Tokens {
    /// The element's wrapper.
    owner: JsValue,
    #[unsafe_ignore_trace]
    attr: &'static str,
}

/// Per context: what token lists and data maps are made of.
struct Maker<T> {
    prototype: JsObject,
    handler: JsObject,
    kind: PhantomData<T>,
}

impl<T: Trace + JsData + 'static> Maker<T> {
    /// From `(prototype, traps)`: the handler has the `traps` for what `fast` leaves.
    fn prepare(args: &[JsValue], fast: Rc<dyn HostTraps>, ctx: &mut Context) -> JsResult<()> {
        let mut objects = args.iter().filter_map(JsValue::as_object);
        let (Some(prototype), Some(traps)) = (objects.next(), objects.next()) else {
            return Err(illegal());
        };
        let handler = ctx.host_handler(fast)?;
        for name in traps.own_property_keys(ctx)? {
            let trap = traps.get(name.clone(), ctx)?;
            handler.create_data_property_or_throw(name, trap, ctx)?;
        }
        let kind = PhantomData::<T>;
        ctx.insert_data(Rc::new(Self {
            prototype,
            handler,
            kind,
        }));
        Ok(())
    }

    fn make(data: T, ctx: &mut Context) -> JsResult<JsObject> {
        let maker = Rc::clone(ctx.get_data::<Rc<Self>>().ok_or_else(illegal)?);
        let target = JsObject::from_proto_and_data(maker.prototype.clone(), data);
        ctx.host_proxy(&target, &maker.handler)
    }
}

/// The data behind `this`: a proxy of [`Maker`] or its target.
fn behind(this: &JsValue, ctx: &mut Context) -> JsResult<Target> {
    let object = this.as_object().ok_or_else(illegal)?;
    match ctx.host_target(&object) {
        Some(target) => Ok(target),
        None => ctx.host_object(&object),
    }
}

/// The element of the token list `this`, and its attribute.
fn list(this: &JsValue, ctx: &mut Context) -> JsResult<(NodeId, Rc<Shared>, &'static str)> {
    let target = behind(this, ctx)?;
    let tokens = target
        .downcast_ref::<Tokens>()
        .ok_or_else(|| type_error("Expected a DOMTokenList"))?;
    let (id, shared) = this_wrapper(&tokens.owner)?;
    Ok((id, shared, tokens.attr))
}

fn names(id: NodeId, shared: &Shared, attr: &'static str) -> JsResult<Rc<[Box<str>]>> {
    read(shared, id, |doc| shared.tokens.get(doc, id, attr))?
}

fn token_list(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let kind = args.first().and_then(JsValue::as_number).unwrap_or(0.) as usize;
    let attr = *ATTRIBUTES.get(kind).ok_or_else(illegal)?;
    this_element(this)?;
    let owner = this.clone();
    part(
        this,
        ctx,
        |parts| &mut parts.tokens[kind],
        |ctx| Maker::make(Tokens { owner, attr }, ctx),
    )
}

fn class_list(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    token_list(this, &[], ctx)
}

/// What the engine asks for a read or a write on a token list itself.
struct FastTokens;

impl HostTraps for FastTokens {
    fn get(&self, target: &Target, key: &PropertyKey, _: &mut Context) -> JsResult<Answer> {
        let PropertyKey::Index(i) = key else {
            return Ok(Answer::Target);
        };
        let tokens = target.downcast_ref::<Tokens>().ok_or_else(illegal)?;
        let (id, shared) = this_wrapper(&tokens.owner)?;
        let names = names(id, &shared, tokens.attr)?;
        let name = names.get(i.get() as usize);
        Ok(Answer::Value(name.map_or(JsValue::undefined(), |name| {
            JsString::from(&**name).into()
        })))
    }

    fn set(
        &self,
        _: &Target,
        key: &PropertyKey,
        _: &JsValue,
        _: &mut Context,
    ) -> JsResult<Option<bool>> {
        Ok(matches!(key, PropertyKey::Index(_)).then_some(false))
    }
}

/// `(prototype, traps)`: also defines the members of the prototype that are native. Returns the
/// getter of `classList`.
fn prepare_tokens(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    Maker::<Tokens>::prepare(args, Rc::new(FastTokens), ctx)?;
    let prototype = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let methods: [(&str, usize, Native); 6] = [
        ("item", 1, item),
        ("contains", 1, contains),
        ("add", 0, |t, a, c| edit(t, Edit::Add, a, c)),
        ("remove", 0, |t, a, c| edit(t, Edit::Remove, a, c)),
        ("toggle", 1, |t, a, c| edit(t, Edit::Toggle, a, c)),
        ("replace", 2, |t, a, c| edit(t, Edit::Replace, a, c)),
    ];
    let member = PropertyDescriptor::builder().configurable(true);
    for (name, length, method) in methods {
        let method = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(method))
            .name(JsString::from(name))
            .length(length)
            .build();
        let member = member.clone().writable(true).enumerable(false);
        prototype.define_property_or_throw(JsString::from(name), member.value(method), ctx)?;
    }
    let length = FunctionObjectBuilder::new(ctx.realm(), NativeFunction::from_fn_ptr(length))
        .name(js_string!("get length"))
        .length(0)
        .build();
    let member = member.enumerable(false).get(length);
    prototype.define_property_or_throw(js_string!("length"), member, ctx)?;
    let get = quick_function(NativeFunction::from_fn_ptr(class_list), |node, _, reply| {
        reply.object(node.parts.as_ref()?.tokens[0].as_ref()?)
    });
    Ok(get.to_js_function(ctx.realm()).into())
}

fn length(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared, attr) = list(this, ctx)?;
    Ok(names(id, &shared, attr)?.len().into())
}

fn item(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    list(this, ctx)?;
    let index = args.first().ok_or_else(illegal)?.to_u32(ctx)? as usize;
    let (id, shared, attr) = list(this, ctx)?;
    let names = names(id, &shared, attr)?;
    Ok(names
        .get(index)
        .map_or(JsValue::null(), |name| JsString::from(&**name).into()))
}

/// The argument of a token list's method, as text; `bytes` counts all of a call's.
fn token(arg: &JsValue, bytes: &mut usize, ctx: &mut Context) -> JsResult<String> {
    let token = arg.to_string(ctx)?;
    if token.len() > MAX_ATTR_VALUE_BYTES {
        return Err(too_many());
    }
    let token = token.to_std_string_escaped();
    *bytes += token.len();
    if *bytes > MAX_ATTR_VALUE_BYTES {
        return Err(too_many());
    }
    Ok(token)
}

fn contains(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    list(this, ctx)?;
    let missing = || type_error("Missing class token");
    let token = token(args.first().ok_or_else(missing)?, &mut 0, ctx)?;
    let (id, shared, attr) = list(this, ctx)?;
    read(&shared, id, |doc| {
        let value = doc.element(id).and_then(|e| e.attr(attr)).unwrap_or("");
        if value.len() > MAX_TOKENS {
            // Perhaps more tokens than a list may have.
            let names = shared.tokens.get(doc, id, attr)?;
            return Ok(names.iter().any(|name| **name == token).into());
        }
        Ok(value.split_ascii_whitespace().any(|t| t == token).into())
    })?
}

/// The page fetches what a `<link rel=preload>` names, and reports it.
struct Preloads;

impl crate::JsContext {
    /// Lets `link.relList.supports("preload")` say yes.
    pub fn set_preloads(&mut self) {
        self.ctx.insert_data(Preloads);
    }
}

/// `(op, index)`: the rare operations of `reflection.js`.
fn tokens(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let op = arg_string(args, 0, ctx)?;
    match op.as_str() {
        "length" => return length(this, &[], ctx),
        "item" => return item(this, &args[1..], ctx),
        _ => {}
    }
    let (id, shared, attr) = list(this, ctx)?;
    Ok(match op.as_str() {
        "owner" => wrap(&shared, id)?,
        "attribute" => JsString::from(attr).into(),
        "preloads" => ctx.has_data::<Preloads>().into(),
        "value" => read(&shared, id, |doc| {
            JsString::from(doc.element(id).and_then(|e| e.attr(attr)).unwrap_or("")).into()
        })?,
        "list" => {
            let names = names(id, &shared, attr)?;
            JsArray::from_iter(names.iter().map(|s| JsString::from(&**s).into()), ctx).into()
        }
        _ => return Err(illegal()),
    })
}

/// A method of token lists that writes the attribute.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Add,
    Remove,
    Toggle,
    Replace,
}

// Validate every argument before changing the element, and before even
// reading its class: conversion can run script that changes the attribute.
fn edit(this: &JsValue, op: Edit, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    list(this, ctx)?;
    let needed = match op {
        Edit::Add | Edit::Remove => args.len(),
        Edit::Toggle => 1,
        Edit::Replace => 2,
    };
    if args.len() < needed {
        return Err(type_error("Missing class token"));
    }
    if needed > MAX_TOKENS {
        return Err(too_many());
    }
    let mut supplied = Vec::with_capacity(needed);
    let mut bytes = 0;
    for arg in &args[..needed] {
        supplied.push(token(arg, &mut bytes, ctx)?);
    }
    let (id, shared, attr) = list(this, ctx)?;
    for token in &supplied {
        if token.is_empty() {
            return Err(shared.exc("SyntaxError", "Empty class token"));
        }
        if token.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(shared.exc("InvalidCharacterError", "Whitespace in class token"));
        }
    }
    let value = read(&shared, id, |doc| {
        doc.element(id)
            .and_then(|e| e.attr(attr))
            .map(str::to_owned)
    })?;
    let mut names = split_tokens(value.as_deref().unwrap_or(""), supplied.len())?;
    let mut result = JsValue::undefined();
    match op {
        Edit::Add => supplied.iter().for_each(|token| {
            names.insert(token);
        }),
        Edit::Remove => {
            let removed = Names::from_iter(supplied.iter().map(String::as_str), supplied.len());
            names.list.retain(|name| !removed.contains(name));
        }
        Edit::Toggle => {
            let token = supplied[0].as_str();
            let present = names.contains(token);
            let want = args
                .get(1)
                .filter(|v| !v.is_undefined())
                .map_or(!present, JsValue::to_boolean);
            if present == want {
                return Ok(want.into());
            }
            if want {
                names.insert(token);
            } else {
                names.list.retain(|s| *s != token)
            }
            result = want.into();
        }
        Edit::Replace => {
            let old = supplied[0].as_str();
            let new = supplied[1].as_str();
            if !names.contains(old) {
                return Ok(false.into());
            }
            let mut placed = false;
            names.list.retain_mut(|s| {
                if *s != old && *s != new {
                    return true;
                }
                *s = new;
                !std::mem::replace(&mut placed, true)
            });
            result = true.into();
        }
    }
    let names = names.list;
    if names.len() > MAX_TOKENS {
        return Err(too_many());
    }
    if value.is_some() || !names.is_empty() {
        node::set_named_attribute(&shared, id, attr, &names.join(" "))?;
        super::observer::after_mutation(ctx)?;
    }
    Ok(result)
}

/// The target of a data map's proxy.
#[derive(Trace, Finalize, JsData)]
struct Data {
    /// The element's wrapper.
    owner: JsValue,
}

fn dataset(this: &JsValue, namespace: Namespace, ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    if !read(&shared, id, |d| {
        d.element(id).is_some_and(|e| e.namespace == namespace)
    })? {
        return Err(illegal());
    }
    let owner = this.clone();
    part(
        this,
        ctx,
        |parts| &mut parts.dataset,
        |ctx| Maker::make(Data { owner }, ctx),
    )
}

fn html_data(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    dataset(this, Namespace::Html, ctx)
}

fn svg_data(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    dataset(this, Namespace::Svg, ctx)
}

fn math_data(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    dataset(this, Namespace::MathMl, ctx)
}

/// `(prototype, traps)`: returns the getters of `dataset`, for HTML, SVG and MathML elements.
fn prepare_data(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    Maker::<Data>::prepare(args, Rc::new(FastData), ctx)?;
    // An element of one of the interfaces has the map only if it asked for its own.
    let getters = [html_data as Native, svg_data, math_data].map(|get| {
        let get = quick_function(NativeFunction::from_fn_ptr(get), move |node, _, reply| {
            reply.object(node.parts.as_ref()?.dataset.as_ref()?)
        });
        get.to_js_function(ctx.realm()).into()
    });
    Ok(JsArray::from_iter(getters, ctx).into())
}

/// The element of a data map.
fn data_owner(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = behind(args.first().ok_or_else(illegal)?, ctx)?;
    let data = target.downcast_ref::<Data>().ok_or_else(illegal)?;
    Ok(data.owner.clone())
}

/// What the engine asks for a read or a write on a data map itself.
struct FastData;

impl FastData {
    /// The attribute that a key stands for, if it is an ordinary one: of ASCII letters, digits,
    /// `-` and `_`.
    fn attribute(key: &PropertyKey) -> Option<String> {
        let PropertyKey::String(key) = key else {
            return None;
        };
        if key.len() > 1024 {
            return None;
        }
        let key = key.to_std_string_lossy();
        let mut name = String::with_capacity(key.len() + 8);
        name.push_str("data-");
        for (i, b) in key.bytes().enumerate() {
            match b {
                b'a'..=b'z' | b'0'..=b'9' | b'_' => {}
                b'-' if !key
                    .as_bytes()
                    .get(i + 1)
                    .is_some_and(u8::is_ascii_lowercase) => {}
                b'A'..=b'Z' => name.push('-'),
                _ => return None,
            }
            name.push(b.to_ascii_lowercase() as char);
        }
        Some(name)
    }
}

impl HostTraps for FastData {
    fn get(&self, target: &Target, key: &PropertyKey, _: &mut Context) -> JsResult<Answer> {
        let Some(name) = Self::attribute(key) else {
            return Ok(Answer::Trap);
        };
        let data = target.downcast_ref::<Data>().ok_or_else(illegal)?;
        let (id, shared) = this_wrapper(&data.owner)?;
        read(&shared, id, |doc| {
            let value = doc
                .element(id)
                .and_then(|e| e.qualified_attribute(&name))
                .map(|a| JsString::from(a.value.as_str()).into());
            value.map_or(Answer::Target, Answer::Value)
        })
    }

    fn set(
        &self,
        target: &Target,
        key: &PropertyKey,
        value: &JsValue,
        ctx: &mut Context,
    ) -> JsResult<Option<bool>> {
        // Any other value converts by a script's own functions.
        let (Some(name), Some(value)) = (Self::attribute(key), value.as_string()) else {
            return Ok(None);
        };
        {
            let data = target.downcast_ref::<Data>().ok_or_else(illegal)?;
            let (id, shared) = this_wrapper(&data.owner)?;
            node::set_qualified_attribute(&shared, id, &name, &value.to_std_string_escaped())?;
        }
        super::observer::after_mutation(ctx)?;
        Ok(Some(true))
    }
}

fn data_names(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(this)?;
    let names = read(&shared, id, |doc| {
        doc.element(id)
            .into_iter()
            .flat_map(|e| e.attrs.iter())
            .filter(|a| a.is_plain())
            .filter_map(|a| a.name.strip_prefix("data-"))
            .filter(|name| !name.bytes().any(|b| b.is_ascii_uppercase()))
            .map(|name| JsValue::from(JsString::from(name)))
            .collect::<Vec<_>>()
    })?;
    Ok(JsArray::from_iter(names, ctx).into())
}

pub(super) fn receiver(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let obj = args.first().ok_or_else(illegal)?;
    let (id, shared) = this_element(obj)?;
    let tag = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let doc = shared.doc()?;
    let el = doc.element(id).ok_or_else(illegal)?;
    let valid = match tag.as_str() {
        "svg-element" => el.namespace == lode_dom::Namespace::Svg,
        "html-element" => el.namespace == lode_dom::Namespace::Html,
        "svg-a" => el.namespace == lode_dom::Namespace::Svg && el.name == "a",
        "element" => true,
        _ => el.namespace == lode_dom::Namespace::Html && el.name == tag,
    };
    if !valid {
        return Err(illegal());
    }
    Ok(obj.clone())
}

pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("reflection.js"),
    hooks: &[
        tokens,
        token_list,
        prepare_tokens,
        data_names,
        data_owner,
        prepare_data,
        receiver,
    ],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
) -> JsResult<()> {
    use super::lazy::{self, ENUMERABLE, HIDDEN, METHOD, READ_ONLY};
    let global = ctx.global_object();
    let mut surface = Vec::new();
    let svg_a = p.extra_svg["a"].clone();
    for target in [&p.extra_html["a"], &p.extra_html["area"]] {
        for name in [
            "relList", "origin", "protocol", "username", "password", "host", "hostname", "port",
            "pathname", "search", "hash", "text",
        ] {
            surface.push((target, name, ENUMERABLE));
        }
        surface.push((target, "toString", METHOD));
    }
    surface.extend([
        (&p.link, "relList", ENUMERABLE),
        (&p.form, "relList", ENUMERABLE),
        (&svg_a, "relList", ENUMERABLE),
        (&p.iframe, "sandbox", ENUMERABLE),
        (&p.link, "sizes", ENUMERABLE),
        (&p.link, "blocking", ENUMERABLE),
        (&p.script, "blocking", ENUMERABLE),
        (&p.style_element, "blocking", ENUMERABLE),
        (&p.element, "part", ENUMERABLE),
        (&p.output, "htmlFor", ENUMERABLE),
        (&p.element, "classList", ENUMERABLE),
        (&p.html_element, "dataset", READ_ONLY | ENUMERABLE),
        (&p.svg_element, "dataset", READ_ONLY | ENUMERABLE),
        (&p.mathml_element, "dataset", READ_ONLY | ENUMERABLE),
        (&global, "DOMTokenList", HIDDEN),
        (&global, "DOMStringMap", HIDDEN),
    ]);
    let ops = lazy::capture(ctx, include_str!("reflection_capture.js"))?;
    lazy.defer_with(ctx, &BINDING, &surface, Some(ops))?;
    Ok(())
}
