//! CSSOM receives inline and explicitly constructed source, and the text of an external
//! `<link>` sheet only when the core attests that its fetch result (after redirects) is
//! origin-clean for this document (`LayoutHost::link_sheet_text`). Any other external sheet
//! throws `SecurityError` on `cssRules`, `insertRule` and `deleteRule`.
mod feature_values;
mod rule_source;
use super::{events, illegal, this_document, this_element};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, object::builtins::JsArray};
use std::sync::Arc;

/// Longest text of a sheet or of a part of one, as `cap` in `sheets.js`.
const MAX_TEXT: usize = lode_css::MAX_RULE_LIST_BYTES;
/// Longest text of all the sheets that a document adopts.
const MAX_ADOPTED_TEXT: usize = 8 * 1024 * 1024;

fn quota(ctx: &Context) -> boa_engine::JsError {
    events::shared_of(ctx).map_or_else(
        |e| e,
        |s| s.exc("QuotaExceededError", "Stylesheet limit exceeded"),
    )
}

// A table belongs to a single parsed rule list. Its nested rules refer
// to the same immutable table. Replacing the list does not change it.
#[derive(boa_engine::JsData, boa_gc::Trace, boa_gc::Finalize)]
struct NamespaceTable(#[unsafe_ignore_trace] lode_css::RuleNamespaces);

/// The spelling exposed to scripts. No call here changes the rules held
/// by the document or resolves an external resource.
fn cssom_text(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use lode_css::CssomBlock;
    let read = |index: usize| -> JsResult<String> {
        let s = args
            .get(index)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if s.len() > MAX_TEXT {
            return Err(quota(ctx));
        }
        Ok(s.to_std_string_lossy())
    };
    let kind = read(0)?;
    let source = read(1)?;
    let result = match kind.as_str() {
        "prelude" => match args.get(2).and_then(JsValue::as_object) {
            Some(o) => o
                .downcast_ref::<NamespaceTable>()
                .ok_or_else(illegal)?
                .0
                .selector_text(&source),
            None => lode_css::cssom_prelude(&source),
        },
        "group" | "frames" | "pageRules" => {
            let mut out = source;
            out.push_str(" {");
            let page = kind == "pageRules";
            if page {
                let body = read(3)?;
                if !body.is_empty() {
                    out.push(' ');
                    out.push_str(&body);
                }
            } else if kind == "frames" {
                out.push(' ');
            }
            for child in rule_texts(args.get(2), ctx)? {
                out.push_str(if page { " " } else { "\n  " });
                out.push_str(&child);
                if out.len() > MAX_TEXT {
                    return Err(quota(ctx));
                }
            }
            out.push_str(if page { " }" } else { "\n}" });
            Some(out)
        }
        "nestedprelude" => {
            let result = match args.get(2).and_then(JsValue::as_object) {
                Some(o) => o
                    .downcast_ref::<NamespaceTable>()
                    .ok_or_else(illegal)?
                    .0
                    .nested_selector_text(&source),
                None => lode_css::nested_selector_text(&source),
            };
            // Invalid nested selectors are kept as written, as CSSOM does.
            result.or(Some(source))
        }
        _ => {
            let block = match kind.as_str() {
                "page" => CssomBlock::Page,
                "frame" => CssomBlock::Keyframe,
                "font" => CssomBlock::FontFace,
                "property" => CssomBlock::Property,
                "style" => CssomBlock::Style,
                _ => return Err(illegal()),
            };
            let name = if args.len() > 2 { Some(read(2)?) } else { None };
            let quirks = events::shared_of(ctx)?.doc()?.quirks_mode();
            block.serialize(&source, name.as_deref(), quirks)
        }
    };
    let result = result
        .filter(|s| s.len() <= MAX_TEXT)
        .ok_or_else(|| quota(ctx))?;
    Ok(JsString::from(result).into())
}

/// A dense private array with the serialized list at index zero and
/// one item per query after that. A mutation returns null for a no-op.
fn media_list(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let parse = |index: usize| -> JsResult<Vec<String>> {
        let text = args
            .get(index)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if text.len() > MAX_TEXT {
            return Err(quota(ctx));
        }
        lode_css::MediaCondition::cssom_queries(&text.to_std_string_lossy())
            .ok_or_else(|| quota(ctx))
    };
    let mut queries = parse(0)?;
    if args.len() > 1 {
        let mut item = parse(1)?;
        if item.len() != 1 {
            return Ok(JsValue::null());
        }
        let single = item.pop().ok_or_else(illegal)?;
        if args.get(2).is_some_and(JsValue::to_boolean) {
            let before = queries.len();
            queries.retain(|q| *q != single);
            if queries.len() == before {
                return Err(events::shared_of(ctx)
                    .map_or_else(|e| e, |s| s.exc("NotFoundError", "No matching media query")));
            }
        } else {
            if queries.contains(&single) {
                return Ok(JsValue::null());
            }
            queries.push(single);
        }
    }
    let text = queries.join(", ");
    if text.len() > MAX_TEXT {
        return Err(quota(ctx));
    }
    if args.len() > 1 {
        // Recheck aggregate bounds before calling the sheet's write path.
        lode_css::MediaCondition::cssom_queries(&text).ok_or_else(|| quota(ctx))?;
        return Ok(JsString::from(text).into());
    }
    let values = std::iter::once(text)
        .chain(queries)
        .map(|s| JsValue::from(JsString::from(s)));
    Ok(JsArray::from_iter(values, ctx).into())
}

// A fresh array, kept in the private rule record. Editing a descriptor
// revalidates the full proposal before anything is written to the sheet.
fn counter_fields(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let read = |index: usize| -> JsResult<String> {
        let s = args
            .get(index)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if s.len() > MAX_TEXT {
            return Err(quota(ctx));
        }
        Ok(s.to_std_string_lossy())
    };
    let head = read(0)?;
    let body = read(1)?;
    let edit = if args.len() > 2 {
        Some((read(2)?, read(3)?))
    } else {
        None
    };
    let Some(rule) = lode_css::CounterRuleText::parse(
        &head,
        &body,
        edit.as_ref().map(|(k, v)| (k.as_str(), v.as_str())),
    ) else {
        return Ok(JsValue::null());
    };
    let fields = [rule.head, rule.body, rule.name]
        .into_iter()
        .chain(rule.descriptors)
        .map(|s| JsValue::from(JsString::from(s)));
    Ok(JsArray::from_iter(fields, ctx).into())
}

fn key_text(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let source = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if source.len() > 262_144 {
        return Err(quota(ctx));
    }
    let text = source.to_std_string_lossy();
    let parsed = match args.get(1).and_then(JsValue::as_number) {
        Some(1.) => lode_css::keyframes_name(&text),
        Some(2.) => lode_css::serialize_keyframes_name(&text),
        _ => lode_css::keyframe_selector(&text),
    };
    Ok(parsed.map_or_else(JsValue::null, |s| JsString::from(s).into()))
}

fn import_fields(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if s.len() > MAX_TEXT {
        return Err(quota(ctx));
    }
    let Some(import) = lode_css::ImportText::parse(&s.to_std_string_lossy()) else {
        return Ok(JsValue::null());
    };
    let name = match import.layer {
        None => JsValue::null(),
        Some(lode_css::ImportLayer::Anonymous) => JsString::from("").into(),
        Some(lode_css::ImportLayer::Named(path)) => JsString::from(path.join(".")).into(),
    };
    Ok(JsArray::from_iter(
        [
            JsValue::from(JsString::from(import.href)),
            name,
            JsString::from(import.media).into(),
            JsString::from(import.css_text).into(),
        ],
        ctx,
    )
    .into())
}

/// The rules of a list. The second argument asks for an error when something in the text does
/// not make a rule.
fn split(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if s.len() > MAX_TEXT {
        return Err(quota(ctx));
    }
    let strict = args.get(1).is_some_and(JsValue::to_boolean);
    let (rules, whole) =
        lode_css::split_rule_text(&s.to_std_string_lossy()).ok_or_else(|| quota(ctx))?;
    if strict && !whole {
        return Err(
            events::shared_of(ctx).map_or_else(|e| e, |s| s.exc("SyntaxError", "Not a CSS rule"))
        );
    }
    let inherited = args.get(3).and_then(JsValue::as_object);
    let nested = args.get(4).is_some_and(JsValue::to_boolean);
    let page = args.get(5).is_some_and(JsValue::to_boolean);
    let nesting = args.get(6).is_some_and(JsValue::to_boolean);
    let mut boxes = 0;
    let mut fresh = lode_css::RuleNamespaces::default();
    let mut declared = false;
    // Strict insertion first distinguishes a malformed namespace from
    // a valid one in a forbidden parent. A bulk parse still ignores it.
    let mut allow_namespaces = !nested || strict;
    let mut allow_layer = true;
    let mut list = Vec::with_capacity(rules.len() * 4);
    // Bulk parsing may carry a run of identical style rules across the
    // bridge once. Each still consumes a slot and gets its own CSSRule,
    // style and mutation history in JS. Never combine single-rule parses
    // (insertRule and selectorText) or keyframes.
    let bulk = args.get(2).is_some_and(JsValue::to_boolean);
    let mut rules = rules.into_iter().peekable();
    while let Some(rule) = rules.next() {
        let mut copies = 1u32;
        if bulk && rule.kind.is_empty() {
            while rules
                .next_if(|next| {
                    next.kind.is_empty() && next.prelude == rule.prelude && next.body == rule.body
                })
                .is_some()
            {
                copies += 1;
            }
        }
        let marker: JsValue = match rule.kind.as_str() {
            _ if page => {
                let valid = rule.body.is_some() && lode_css::page_prelude(&rule.prelude, true);
                if valid {
                    boxes += 1;
                    if boxes > lode_css::MAX_PAGE_BOXES {
                        return Err(quota(ctx));
                    }
                }
                valid.into()
            }
            name if lode_css::margin_box(name) => false.into(),
            "page" => {
                allow_namespaces = false;
                (rule.body.is_some() && lode_css::page_prelude(&rule.prelude, false)).into()
            }
            "namespace" => {
                allow_layer = false;
                let fields = if allow_namespaces && rule.body.is_none() {
                    fresh.declare(&rule.prelude)
                } else {
                    None
                };
                if let Some((prefix, uri, text)) = fields {
                    declared = true;
                    JsArray::from_iter(
                        [prefix, uri, text].map(|s| JsValue::from(JsString::from(s))),
                        ctx,
                    )
                    .into()
                } else {
                    false.into()
                }
            }
            "container" => {
                allow_namespaces = false;
                if let Some(conditions) = rule.container_conditions() {
                    let fields = conditions.into_iter().flat_map(|(name, query)| {
                        [name, query].map(|s| JsValue::from(JsString::from(s)))
                    });
                    JsArray::from_iter(fields, ctx).into()
                } else {
                    false.into()
                }
            }
            "charset" => false.into(),
            "import" => {
                allow_layer = false;
                true.into()
            }
            "layer" if allow_layer && rule.body.is_none() => true.into(),
            _ => {
                allow_namespaces = false;
                if !rule.kind.is_empty() {
                    true.into()
                } else if nesting {
                    let valid = if let Some(o) = &inherited {
                        o.downcast_ref::<NamespaceTable>()
                            .ok_or_else(illegal)?
                            .0
                            .valid_nested_selector(&rule.prelude)
                    } else {
                        fresh.valid_nested_selector(&rule.prelude)
                    };
                    if valid {
                        true.into()
                    } else if rule.prelude.contains('&') {
                        JsString::from("keep").into()
                    } else {
                        false.into()
                    }
                } else if let Some(o) = &inherited {
                    o.downcast_ref::<NamespaceTable>()
                        .ok_or_else(illegal)?
                        .0
                        .valid_selector(&rule.prelude)
                        .into()
                } else {
                    fresh.valid_selector(&rule.prelude).into()
                }
            }
        };
        let marker = if copies > 1 && marker.as_boolean() == Some(true) {
            JsValue::from(copies)
        } else {
            marker
        };
        list.extend([
            JsValue::from(JsString::from(rule.kind)),
            JsString::from(rule.prelude).into(),
            rule.body
                .map_or_else(JsValue::null, |b| JsString::from(b).into()),
            marker,
        ]);
    }
    let table = if declared {
        JsObject::from_proto_and_data(None, NamespaceTable(fresh)).into()
    } else {
        inherited.map_or_else(JsValue::null, JsValue::from)
    };
    let parts = JsArray::from_iter(list, ctx);
    Ok(JsArray::from_iter([JsValue::from(parts), table], ctx).into())
}

/// Splits a style rule's (or nested group rule's) block into declaration runs and nested
/// rules: `[whole, flat]` where each item is four entries, either
/// `[0, declarations, null, null]` or `[1, kind, prelude, body-or-null]`.
fn split_nested(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if s.len() > MAX_TEXT {
        return Err(quota(ctx));
    }
    let Some((parts, whole)) = lode_css::split_nested_body(&s.to_std_string_lossy()) else {
        return Err(quota(ctx));
    };
    let mut list = Vec::with_capacity(parts.len() * 4);
    for part in parts {
        match part {
            lode_css::NestedPart::Declarations(text) => {
                list.extend([
                    JsValue::from(0),
                    JsValue::from(JsString::from(text)),
                    JsValue::null(),
                    JsValue::null(),
                ]);
            }
            lode_css::NestedPart::Rule(rule) => {
                list.extend([
                    JsValue::from(1),
                    JsValue::from(JsString::from(rule.kind)),
                    JsValue::from(JsString::from(rule.prelude)),
                    rule.body
                        .map_or_else(JsValue::null, |b| JsValue::from(JsString::from(b))),
                ]);
            }
        }
    }
    let flat = JsArray::from_iter(list, ctx);
    Ok(JsArray::from_iter([JsValue::from(whole), flat.into()], ctx).into())
}

/// Whether the text is a valid nested style-rule selector list.
fn nested_selector(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if s.len() > MAX_TEXT {
        return Err(quota(ctx));
    }
    let text = s.to_std_string_lossy();
    let valid = match args.get(1).and_then(JsValue::as_object) {
        Some(o) => o
            .downcast_ref::<NamespaceTable>()
            .ok_or_else(illegal)?
            .0
            .valid_nested_selector(&text),
        None => lode_css::valid_nested_selector(&text),
    };
    Ok(valid.into())
}

// A page declaration is immutable while a rule points to it. Copy on
// write so a refused edit can restore the old state and source together.
#[derive(boa_engine::JsData, boa_gc::Trace, boa_gc::Finalize)]
struct PageData(#[unsafe_ignore_trace] Arc<lode_css::PageStyle>);

/// The backing text belongs to the rule, never to an element. Argument
/// conversion (and any script it runs) is complete before reading it.
fn page_style(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let read = |index: usize| -> JsResult<String> {
        let s = args
            .get(index)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if s.len() > MAX_TEXT {
            return Err(quota(ctx));
        }
        Ok(s.to_std_string_lossy())
    };
    let op = read(0)?;
    let name = read(1)?;
    let prior = args.get(5).and_then(JsValue::as_object);
    let mut style = match &prior {
        Some(data) if op != "replace" => data
            .downcast_ref::<PageData>()
            .ok_or_else(illegal)?
            .0
            .clone(),
        _ => {
            let source = read(if op == "replace" { 2 } else { 4 })?;
            Arc::new(lode_css::PageStyle::parse(&source).ok_or_else(|| quota(ctx))?)
        }
    };
    let mut result = JsValue::undefined();
    let mut write = false;
    match op.as_str() {
        "length" => result = style.names().len().into(),
        "keys" => {
            result =
                JsArray::from_iter(style.names().map(|n| JsValue::from(JsString::from(n))), ctx)
                    .into()
        }
        "item" => {
            result = JsString::from(
                style
                    .names()
                    .nth(name.parse().unwrap_or(usize::MAX))
                    .unwrap_or(""),
            )
            .into()
        }
        "priority" => {
            result = JsString::from(if style.important(&name) {
                "important"
            } else {
                ""
            })
            .into()
        }
        "get" => result = JsString::from(style.value(&name)).into(),
        "text" => result = JsString::from(style.css_text().ok_or_else(|| quota(ctx))?).into(),
        "remove" => {
            result = JsString::from(style.value(&name)).into();
            write = Arc::make_mut(&mut style).remove(&name);
        }
        "set" => {
            write = Arc::make_mut(&mut style)
                .set(&name, &read(2)?, &read(3)?)
                .ok_or_else(|| quota(ctx))?
        }
        "replace" => write = true,
        _ => return Err(illegal()),
    }
    let body = if write {
        JsValue::from(JsString::from(style.css_text().ok_or_else(|| quota(ctx))?))
    } else {
        JsValue::null()
    };
    let data = match prior {
        Some(data) if !write => data,
        _ => JsObject::from_proto_and_data(None, PageData(style)),
    };
    Ok(JsArray::from_iter([body, result, data.into()], ctx).into())
}

fn page_parts(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args[0].as_string().ok_or_else(illegal)?;
    if s.len() > MAX_TEXT {
        return Err(quota(ctx));
    }
    let (d, r) = lode_css::page_parts(&s.to_std_string_lossy());
    Ok(JsArray::from_iter([JsString::from(d).into(), JsString::from(r).into()], ctx).into())
}

/// The start and end selector text of a valid `@scope` prelude (`null` when omitted),
/// or `null` for a malformed prelude.
fn scope_parts(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if s.len() > MAX_TEXT {
        return Err(quota(ctx));
    }
    let mode = match args.get(1) {
        Some(v) if v.is_boolean() => {
            if v.to_boolean() {
                1
            } else {
                0
            }
        }
        Some(v) => v.as_number().map_or(0, |n| n as i32),
        None => 0,
    };
    let source = s.to_std_string_lossy();
    let parts = match (args.get(2).and_then(JsValue::as_object), mode) {
        (Some(o), 2) => o
            .downcast_ref::<NamespaceTable>()
            .ok_or_else(illegal)?
            .0
            .scope_parts_in_style(&source),
        (Some(o), 1) => o
            .downcast_ref::<NamespaceTable>()
            .ok_or_else(illegal)?
            .0
            .scope_parts(&source, true),
        (Some(o), _) => o
            .downcast_ref::<NamespaceTable>()
            .ok_or_else(illegal)?
            .0
            .scope_parts(&source, false),
        (None, 2) => lode_css::scope_parts_in_style(&source),
        (None, 1) => lode_css::scope_parts(&source, true),
        (None, _) => lode_css::scope_parts(&source, false),
    };
    let Some((start, end)) = parts else {
        return Ok(JsValue::null());
    };
    let value = |v: Option<String>| match v {
        None => JsValue::null(),
        Some(s) => JsString::from(s).into(),
    };
    Ok(JsArray::from_iter([value(start), value(end)], ctx).into())
}

fn adopt(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, shared) = this_document(args.first().ok_or_else(illegal)?)?;
    let list = JsArray::from_object(
        args.get(1)
            .and_then(JsValue::as_object)
            .ok_or_else(illegal)?,
    )?;
    let n = list.length(ctx)?;
    if n > 64 {
        return Err(quota(ctx));
    }
    let mut total = 0;
    let mut sheets = Vec::new();
    for i in 0..n {
        let value = list.get(i as u32, ctx)?.as_string().ok_or_else(illegal)?;
        if value.len() > MAX_TEXT {
            return Err(quota(ctx));
        }
        let value = value.to_std_string_lossy();
        total += value.len();
        if value.len() > MAX_TEXT || total > MAX_ADOPTED_TEXT {
            return Err(quota(ctx));
        }
        sheets.push(value)
    }
    // A single sheet may be shared by the document and shadow roots.
    // Apply the fallible shadow update only after validating the whole
    // document list. Neither owner changes on a quota error.
    let mut doc = shared.doc_mut()?;
    if let Some(number) = args.get(2).and_then(JsValue::as_number) {
        let text = args
            .get(3)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?;
        if !doc.set_shadow_sheet(number as u32, &text.to_std_string_lossy()) {
            drop(doc);
            return Err(quota(ctx));
        }
    }
    doc.set_adopted_styles(sheets);
    Ok(JsValue::undefined())
}
/// The text of a `<link>` sheet that [`link_text`] gave.
#[derive(boa_engine::JsData, boa_gc::Trace, boa_gc::Finalize)]
struct Given(#[unsafe_ignore_trace] Arc<str>);

/// The origin-clean text of a `<link>` sheet and a mark for it, or `null` (pending, failed, not
/// clean, no host). `true` when it is the text of the mark that is the second argument.
fn link_text(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let text = super::cssom::query(&shared, |host, doc| host.link_sheet_text(doc, id))
        .ok()
        .flatten();
    let Some(text) = text else {
        return Ok(JsValue::null());
    };
    let mark = args.get(1).and_then(JsValue::as_object);
    let same = mark
        .as_ref()
        .and_then(JsObject::downcast_ref::<Given>)
        .is_some_and(|g| Arc::ptr_eq(&g.0, &text));
    if same {
        return Ok(true.into());
    }
    let value = JsString::from(&*text).into();
    let mark = JsObject::from_proto_and_data(None, Given(text));
    Ok(JsArray::from_iter([value, mark.into()], ctx).into())
}

/// The number of the sheet that a `<style>` element has now, or `null`.
fn style_stamp(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let stamp = shared.doc_mut()?.style_sheet_stamp(id);
    Ok(stamp.map_or_else(JsValue::null, |n| (n as f64).into()))
}

/// The whole number `args[i]`, if it is one.
fn count(args: &[JsValue], i: usize) -> Option<usize> {
    let n = args.get(i).and_then(JsValue::as_number)?;
    Some(n as usize)
}

/// The texts of the rules in the internal array `list`.
fn rule_texts(list: Option<&JsValue>, ctx: &mut Context) -> JsResult<Vec<Arc<str>>> {
    let list = JsArray::from_object(list.and_then(JsValue::as_object).ok_or_else(illegal)?)?;
    let n = list.length(ctx)?;
    if n > lode_dom::MAX_STYLE_RULES as u64 {
        return Err(quota(ctx));
    }
    let mut rules = Vec::with_capacity(n as usize);
    let mut bytes = 0;
    for i in 0..n {
        let rule = list.get(i as u32, ctx)?.as_string().ok_or_else(illegal)?;
        bytes += rule.len();
        if bytes > MAX_TEXT {
            return Err(quota(ctx));
        }
        rules.push(Arc::from(rule.to_std_string_lossy()));
    }
    Ok(rules)
}

/// The texts of the rules of a constructed sheet or that of a `<link>`.
#[derive(Default, boa_engine::JsData, boa_gc::Trace, boa_gc::Finalize)]
struct RuleTexts(#[unsafe_ignore_trace] std::cell::RefCell<rule_source::RuleSource>);

/// `joinTexts(texts, at, gone, rules)`: puts `rules` in the place of `gone` texts from `at` on
/// (`null`: of all of them, and `texts` may be `null`). An array of the changed `texts` and the
/// text of the sheet.
fn join_texts(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let text = |s: &str| JsValue::from(JsString::from(s));
    let (kept, css) = joined(args, ctx, text)?;
    Ok(JsArray::from_iter([kept, css], ctx).into())
}

/// `texts` of [`join_texts`] with the change made, and `take` of the text of the sheet.
fn joined<T>(
    args: &[JsValue],
    ctx: &mut Context,
    take: impl FnOnce(&str) -> T,
) -> JsResult<(JsValue, T)> {
    let (at, gone, rules) = (
        count(args, 1),
        count(args, 2),
        rule_texts(args.get(3), ctx)?,
    );
    let kept = args.first().and_then(JsValue::as_object);
    let kept = kept.unwrap_or_else(|| JsObject::from_proto_and_data(None, RuleTexts::default()));
    let text = {
        let data = kept.downcast_ref::<RuleTexts>().ok_or_else(illegal)?;
        let mut texts = data.0.borrow_mut();
        let range = match gone {
            None => 0..texts.len(),
            Some(n) => at.unwrap_or(0)..at.unwrap_or(0).saturating_add(n),
        };
        if range.end > texts.len() {
            return Err(illegal());
        }
        take(texts.replace(range, &rules).ok_or_else(|| quota(ctx))?)
    };
    Ok((kept.into(), text))
}

/// `linkRules(texts, at, gone, rules, link)`: [`join_texts`] for the clean sheet of a `<link>`,
/// whose text the core gets. The changed `texts` and the mark of the text ([`link_text`]);
/// `null` when the core refuses.
fn link_rules(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.get(4).ok_or_else(illegal)?)?;
    let (kept, text) = joined(args, ctx, |s| Arc::<str>::from(s))?;
    let taken = super::cssom::query(&shared, |host, doc| {
        host.set_link_sheet_text(doc, id, text.clone())
    });
    if !taken.unwrap_or(false) {
        return Ok(JsValue::null());
    }
    let mark = JsObject::from_proto_and_data(None, Given(text));
    Ok(JsArray::from_iter([kept, mark.into()], ctx).into())
}

/// Changes the rules of a `<style>` element's sheet: the element, the sheet's number, the first
/// rule, how many go (`null` for all) and the texts of those that come. `false` when the element
/// has another sheet now.
fn change_style(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let (at, gone, rules) = (
        count(args, 2),
        count(args, 3),
        rule_texts(args.get(4), ctx)?,
    );
    let done = shared.doc_mut()?.change_style_rules(
        id,
        count(args, 1).unwrap_or(0) as u64,
        at.unwrap_or(0),
        gone,
        rules,
    );
    match done {
        Ok(()) => Ok(true.into()),
        Err(lode_dom::StyleRulesError::Gone) => Ok(false.into()),
        Err(lode_dom::StyleRulesError::TooLarge) => Err(quota(ctx)),
    }
}

/// Installed lazily (see `lazy.rs`): nothing else reads these names while it installs, and Rust
/// never calls into the binding.
/// Classify a stylesheet owner from its DOM node. JS prototype changes and
/// shadowed attributes cannot turn a link into an inline stylesheet.
fn owner_kind(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = shared.doc()?;
    let Some(el) = doc.element(id) else {
        return Err(illegal());
    };
    if !doc.is_html_element(id) || !doc.ancestors(id).any(|p| p == doc.root()) {
        return Ok(0.into());
    }
    let kind = match el.name.as_str() {
        "style" => 1,
        "link"
            if el.attr("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|k| k.eq_ignore_ascii_case("stylesheet"))
            }) =>
        {
            2
        }
        _ => 0,
    };
    Ok(kind.into())
}

pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: concat!(
        "(",
        include_str!("sheets.js"),
        ")(",
        include_str!("sheets/feature_values.js"),
        ")"
    ),
    hooks: &[
        split,
        adopt,
        link_text,
        page_parts,
        property,
        owner_kind,
        key_text,
        super::shadow::adopt_sheets,
        super::shadow::sheet_text,
        import_fields,
        scope_parts,
        style_stamp,
        change_style,
        join_texts,
        link_rules,
        cssom_text,
        media_list,
        counter_fields,
        page_style,
        feature_values::fields,
        split_nested,
        nested_selector,
        register_property,
        super::inline_style::style_map,
    ],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    protos: &super::Protos,
) -> JsResult<()> {
    let global = ctx.global_object();
    let css = global
        .get(boa_engine::js_string!("CSS"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let (style, link, doc) = (&protos.style_element, &protos.link, &protos.document);
    let shadow = &protos.shadow_root;
    let ensure = lazy.defer(
        ctx,
        &BINDING,
        &[
            (style, "sheet", super::lazy::ENUMERABLE),
            (style, "disabled", super::lazy::ENUMERABLE),
            (link, "sheet", super::lazy::ENUMERABLE),
            (link, "disabled", super::lazy::ENUMERABLE),
            (doc, "styleSheets", super::lazy::ENUMERABLE),
            (doc, "adoptedStyleSheets", super::lazy::ENUMERABLE),
            (shadow, "styleSheets", super::lazy::ENUMERABLE),
            (shadow, "adoptedStyleSheets", super::lazy::ENUMERABLE),
            (&global, "CSSGroupingRule", super::lazy::HIDDEN),
            (&global, "CSSConditionRule", super::lazy::HIDDEN),
            (&global, "CSSSupportsRule", super::lazy::HIDDEN),
            (&global, "CSSLayerBlockRule", super::lazy::HIDDEN),
            (&global, "CSSLayerStatementRule", super::lazy::HIDDEN),
            (&global, "CSSContainerRule", super::lazy::HIDDEN),
            (&global, "CSSPageRule", super::lazy::HIDDEN),
            (&global, "CSSMarginRule", super::lazy::HIDDEN),
            (&global, "CSSPropertyRule", super::lazy::HIDDEN),
            (&global, "CSSStartingStyleRule", super::lazy::HIDDEN),
            (&global, "CSSScopeRule", super::lazy::HIDDEN),
            (&global, "CSSNestedDeclarations", super::lazy::HIDDEN),
            (&css, "registerProperty", super::lazy::METHOD),
            (&global, "CSSRule", super::lazy::HIDDEN),
            (&global, "CSSRuleList", super::lazy::HIDDEN),
            (&global, "StyleSheetList", super::lazy::HIDDEN),
            (&global, "StyleSheet", super::lazy::HIDDEN),
            (&global, "CSSStyleSheet", super::lazy::HIDDEN),
            (&global, "CSSStyleRule", super::lazy::HIDDEN),
            (&global, "CSSMediaRule", super::lazy::HIDDEN),
            (&global, "CSSImportRule", super::lazy::HIDDEN),
            (&global, "CSSNamespaceRule", super::lazy::HIDDEN),
            (&global, "CSSCounterStyleRule", super::lazy::HIDDEN),
            (&global, "CSSFontFeatureValuesRule", super::lazy::HIDDEN),
            (&global, "CSSFontFaceRule", super::lazy::HIDDEN),
            (&global, "CSSKeyframesRule", super::lazy::HIDDEN),
            (&global, "CSSKeyframeRule", super::lazy::HIDDEN),
            (&global, "MediaList", super::lazy::HIDDEN),
        ],
    )?;
    ctx.insert_data(SheetFactory(ensure));
    Ok(())
}

#[derive(Clone, boa_engine::JsData, boa_gc::Trace, boa_gc::Finalize)]
struct SheetFactory(boa_engine::JsObject);

/// Only a host-validated CSS module reaches this private lazy factory.
pub(crate) fn module_sheet(source: &str, url: &str, ctx: &mut Context) -> JsResult<JsValue> {
    let ensure = ctx
        .get_data::<SheetFactory>()
        .ok_or_else(illegal)?
        .0
        .clone();
    ensure
        .call(&JsValue::undefined(), &[], ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(
            &JsValue::undefined(),
            &[JsString::from(source).into(), JsString::from(url).into()],
            ctx,
        )
}

fn property(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let arg = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_string)
            .filter(|v| v.len() <= 16384)
            .map(|v| v.to_std_string_lossy())
            .ok_or_else(|| quota(ctx))
    };
    let name = arg(0)?;
    let body = arg(1)?;
    let Some((n, syntax, inherits, initial)) = lode_css::property_descriptors(&name, &body) else {
        return Ok(JsValue::null());
    };
    Ok(JsArray::from_iter(
        [
            JsValue::from(JsString::from(n)),
            JsString::from(syntax).into(),
            inherits.into(),
            initial.map_or_else(JsValue::null, |v| JsString::from(v).into()),
        ],
        ctx,
    )
    .into())
}

/// `CSS.registerProperty(definition)`: the descriptor arrives as `(name, syntax, inherits,
/// initialValue)` with the IDL conversions already done in `sheets.js`. The property is
/// validated by the stylesheet parser's own rule code and appended to the document's
/// registrations as an `@property` rule (CSS Properties and Values API 1 §4); a missing
/// `initialValue` gives the guaranteed-invalid initial value for any syntax.
fn register_property(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let text = |i: usize| -> JsResult<String> {
        args.get(i)
            .and_then(JsValue::as_string)
            .map(|v| v.to_std_string_lossy())
            .ok_or_else(illegal)
    };
    let name = text(0)?;
    let syntax = text(1)?;
    let inherits = args.get(2).is_some_and(JsValue::to_boolean);
    // `initialValue` is a non-nullable IDL CSSOMString: only `undefined` is absent.
    let initial = match args.get(3) {
        Some(v) if !v.is_undefined() => {
            Some(v.as_string().ok_or_else(illegal)?.to_std_string_lossy())
        }
        _ => None,
    };
    let canonical = lode_css::canonical_property_name(&name)
        .map_err(|e| s.exc("SyntaxError", e.to_string()))?;
    let state =
        super::cssom::try_query(&s, |host, doc| host.property_registration(doc, &canonical))?
            .unwrap_or_default();
    let mut d = s.doc_mut()?;
    if state.registered
        || d.registered_properties()
            .iter()
            .any(|(key, _)| key == &canonical)
    {
        return Err(s.exc(
            "InvalidModificationError",
            "This custom property is already registered",
        ));
    }
    let reg = lode_css::register_property(&name, &syntax, inherits, initial.as_deref())
        .map_err(|e| s.exc("SyntaxError", e.to_string()))?;
    let doc_names: std::collections::HashSet<&str> = d
        .registered_properties()
        .iter()
        .map(|(key, _)| key.as_str())
        .collect();
    if state.count.max(doc_names.len()) >= lode_css::MAX_REGISTRATIONS {
        return Err(s.exc(
            "QuotaExceededError",
            "Too many registered custom properties",
        ));
    }
    let used: usize = d
        .registered_properties()
        .iter()
        .map(|(_, source)| source.len())
        .sum();
    if used.saturating_add(reg.source.len()) > lode_css::MAX_REGISTERED_SOURCE_BYTES {
        return Err(s.exc(
            "QuotaExceededError",
            "Registered custom property source limit exceeded",
        ));
    }
    d.register_property(reg.name, reg.source);
    Ok(JsValue::undefined())
}
