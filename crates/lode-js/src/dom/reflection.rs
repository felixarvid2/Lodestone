//! HTML §3.2 and DOM §7. Reflection always reads the live attribute and
//! writes through Document, including changes made through retained lists.
use super::{
    Builder, MAX_ATTR_VALUE_BYTES, accessor, arg_string, illegal, node, read, this_element,
    type_error,
};
use boa_engine::{Context, JsNativeError, JsResult, JsString, JsValue, object::builtins::JsArray};
use lode_dom::{Document, ElementData, NodeId};
use std::cell::RefCell;
use std::collections::HashSet;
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
    reflect_member!(b, "id", "id");
    reflect_member!(b, "className", "class");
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

fn too_many() -> boa_engine::JsError {
    JsNativeError::range()
        .with_message("Class token budget exceeded")
        .into()
}

fn split_tokens(value: &str) -> JsResult<(HashSet<&str>, Vec<&str>)> {
    let mut seen = HashSet::new();
    let names: Vec<_> = value
        .split_ascii_whitespace()
        .filter(|&s| seen.insert(s))
        .take(MAX_TOKENS + 1)
        .collect();
    if names.len() > MAX_TOKENS {
        return Err(too_many());
    }
    Ok((seen, names))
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
        let (_, names) = split_tokens(value)?;
        let names: Rc<[Box<str>]> = names.into_iter().map(Box::from).collect();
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

// Validate every argument before changing the element, and before even
// reading its class: conversion can run script that changes the attribute.
fn tokens(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let attr = match arg_string(args, 0, ctx)?.as_str() {
        "for" => "for",
        "rel" => "rel",
        "sandbox" => "sandbox",
        "sizes" => "sizes",
        _ => "class",
    };
    let op = arg_string(args, 1, ctx)?;
    let args = &args[2..];
    let needed = match op.as_str() {
        "add" | "remove" => args.len(),
        "toggle" | "contains" => 1,
        "replace" => 2,
        _ => 0,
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
        let token = arg.to_string(ctx)?;
        if token.len() > MAX_ATTR_VALUE_BYTES {
            return Err(too_many());
        }
        let token = token.to_std_string_escaped();
        bytes += token.len();
        if bytes > MAX_ATTR_VALUE_BYTES {
            return Err(too_many());
        }
        supplied.push(token);
    }
    let item = if op == "item" {
        Some(args.first().ok_or_else(illegal)?.to_u32(ctx)? as usize)
    } else {
        None
    };
    let (id, shared) = this_element(this)?;
    if matches!(op.as_str(), "length" | "item" | "list" | "contains") {
        let names = read(&shared, id, |doc| shared.tokens.get(doc, id, attr))??;
        return Ok(match op.as_str() {
            "length" => names.len().into(),
            "item" => names
                .get(item.unwrap_or_default())
                .map_or(JsValue::null(), |v| JsString::from(&**v).into()),
            "list" => {
                JsArray::from_iter(names.iter().map(|s| JsString::from(&**s).into()), ctx).into()
            }
            _ => names.iter().any(|name| **name == supplied[0]).into(),
        });
    }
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
    let (mut seen, mut names) = split_tokens(value.as_deref().unwrap_or(""))?;
    let mut result = JsValue::undefined();
    match op.as_str() {
        "add" => {
            for token in &supplied {
                if seen.insert(token) {
                    names.push(token)
                }
            }
        }
        "remove" => {
            let removed: HashSet<_> = supplied.iter().map(String::as_str).collect();
            names.retain(|name| !removed.contains(name));
        }
        "toggle" => {
            let token = supplied[0].as_str();
            let present = seen.contains(token);
            let want = args
                .get(1)
                .filter(|v| !v.is_undefined())
                .map_or(!present, JsValue::to_boolean);
            if present == want {
                return Ok(want.into());
            }
            if want {
                names.push(token)
            } else {
                names.retain(|s| *s != token)
            }
            result = want.into();
        }
        "replace" => {
            let old = supplied[0].as_str();
            let new = supplied[1].as_str();
            if !seen.contains(old) {
                return Ok(false.into());
            }
            let mut placed = false;
            names.retain_mut(|s| {
                if *s != old && *s != new {
                    return true;
                }
                *s = new;
                !std::mem::replace(&mut placed, true)
            });
            result = true.into();
        }
        _ => return Err(illegal()),
    }
    if names.len() > MAX_TOKENS {
        return Err(too_many());
    }
    if value.is_some() || !names.is_empty() {
        node::set_named_attribute(&shared, id, attr, &names.join(" "))?;
        super::observer::after_mutation(ctx)?;
    }
    Ok(result)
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
        _ => el.namespace == lode_dom::Namespace::Html && el.name == tag,
    };
    if !valid {
        return Err(illegal());
    }
    Ok(obj.clone())
}

pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("reflection.js"),
    hooks: &[tokens, data_names, receiver],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
) -> JsResult<()> {
    use super::lazy::{self, ENUMERABLE, HIDDEN, METHOD, READ_ONLY};
    let global = ctx.global_object();
    let mut surface = Vec::new();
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
        (&p.link, "sizes", ENUMERABLE),
        (&p.form, "relList", ENUMERABLE),
        (&p.iframe, "sandbox", ENUMERABLE),
        (&p.output, "htmlFor", ENUMERABLE),
        (&p.element, "classList", ENUMERABLE),
        (&p.html_element, "dataset", READ_ONLY | ENUMERABLE),
        (&p.svg_element, "dataset", READ_ONLY | ENUMERABLE),
        (&global, "DOMTokenList", HIDDEN),
        (&global, "DOMStringMap", HIDDEN),
    ]);
    let ops = lazy::capture(ctx, include_str!("reflection_capture.js"))?;
    lazy.defer_with(ctx, &BINDING, &surface, Some(ops))?;
    Ok(())
}
