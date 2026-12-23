//! CSSOM receives inline and explicitly constructed source, and the text of an external
//! `<link>` sheet only when the core attests that its fetch result (after redirects) is
//! origin-clean for this document (`LayoutHost::link_sheet_text`). Any other external sheet
//! throws `SecurityError` on `cssRules`, `insertRule` and `deleteRule`.
use super::{events, illegal, this_document, this_element};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};

fn quota(ctx: &Context) -> boa_engine::JsError {
    events::shared_of(ctx).map_or_else(
        |e| e,
        |s| s.exc("QuotaExceededError", "Stylesheet limit exceeded"),
    )
}

fn key_text(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let source = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if source.len() > 262144 {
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
    if s.len() > 262144 {
        return Err(quota(ctx));
    }
    let Some((href, layer)) = lode_css::import_fields(&s.to_std_string_lossy()) else {
        return Ok(JsValue::null());
    };
    let name = match layer {
        None => JsValue::null(),
        Some(lode_css::ImportLayer::Anonymous) => JsString::from("").into(),
        Some(lode_css::ImportLayer::Named(path)) => JsString::from(path.join(".")).into(),
    };
    Ok(JsArray::from_iter([JsValue::from(JsString::from(href)), name], ctx).into())
}

fn split(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if s.len() > 262144 {
        return Err(quota(ctx));
    }
    let source = s.to_std_string_lossy();
    if source.len() > 262144 {
        return Err(quota(ctx));
    }
    let rules = lode_css::split_rule_text(&source).ok_or_else(|| {
        events::shared_of(ctx).map_or_else(
            |e| e,
            |s| s.exc("SyntaxError", "Invalid or oversized CSS rule list"),
        )
    })?;
    let mut list = Vec::new();
    for rule in rules {
        let valid = !rule.kind.is_empty() || lode_css::SelectorList::parse(&rule.prelude).is_ok();
        list.extend([
            JsValue::from(JsString::from(rule.kind)),
            JsString::from(rule.prelude).into(),
            rule.body
                .map_or_else(JsValue::null, |b| JsString::from(b).into()),
            valid.into(),
        ]);
    }
    Ok(JsArray::from_iter(list, ctx).into())
}

fn page_parts(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args[0].as_string().ok_or_else(illegal)?;
    if s.len() > 262144 {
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
    if s.len() > 262144 {
        return Err(quota(ctx));
    }
    let nested = args.get(1).is_some_and(JsValue::to_boolean);
    let Some((start, end)) = lode_css::scope_parts(&s.to_std_string_lossy(), nested) else {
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
        if value.len() > 262144 {
            return Err(quota(ctx));
        }
        let value = value.to_std_string_lossy();
        total += value.len();
        if value.len() > 262144 || total > 1048576 {
            return Err(quota(ctx));
        }
        sheets.push(value)
    }
    shared.doc_mut()?.set_adopted_styles(sheets);
    Ok(JsValue::undefined())
}
/// The origin-clean text of a `<link>` sheet, or `null` (pending, failed, not clean, no host).
fn link_text(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let text = super::cssom::query(&shared, |host, doc| host.link_sheet_text(doc, id))
        .ok()
        .flatten();
    Ok(text.map_or_else(JsValue::null, |t| JsString::from(t).into()))
}

/// Gives a clean `<link>` sheet new text after a CSSOM mutation; `false` when the core refuses.
fn set_link_text(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let text = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if text.len() > 262144 {
        return Ok(false.into());
    }
    let text = text.to_std_string_lossy();
    let taken = super::cssom::query(&shared, |host, doc| {
        host.set_link_sheet_text(doc, id, &text)
    })
    .unwrap_or(false);
    Ok(taken.into())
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
    source: include_str!("sheets.js"),
    hooks: &[
        split,
        adopt,
        link_text,
        set_link_text,
        page_parts,
        property,
        owner_kind,
        key_text,
        super::shadow::adopt_sheets,
        super::shadow::sheet_text,
        import_fields,
        scope_parts,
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
            (&global, "CSSSupportsRule", super::lazy::HIDDEN),
            (&global, "CSSLayerBlockRule", super::lazy::HIDDEN),
            (&global, "CSSLayerStatementRule", super::lazy::HIDDEN),
            (&global, "CSSContainerRule", super::lazy::HIDDEN),
            (&global, "CSSPageRule", super::lazy::HIDDEN),
            (&global, "CSSPropertyRule", super::lazy::HIDDEN),
            (&global, "CSSStartingStyleRule", super::lazy::HIDDEN),
            (&global, "CSSScopeRule", super::lazy::HIDDEN),
            (&css, "registerProperty", super::lazy::METHOD),
            (&global, "CSSRule", super::lazy::HIDDEN),
            (&global, "CSSRuleList", super::lazy::HIDDEN),
            (&global, "StyleSheetList", super::lazy::HIDDEN),
            (&global, "CSSStyleSheet", super::lazy::HIDDEN),
            (&global, "CSSStyleRule", super::lazy::HIDDEN),
            (&global, "CSSMediaRule", super::lazy::HIDDEN),
            (&global, "CSSImportRule", super::lazy::HIDDEN),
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
    let s = events::shared_of(ctx)?;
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
    if args[2].to_boolean() {
        let mut d = s.doc_mut()?;
        let entries = d.registered_properties();
        if entries.iter().any(|(key, _)| key == &n) {
            return Err(s.exc("InvalidModificationError", "Property already registered"));
        }
        let source = format!("@property {name}{{{body}}}");
        if entries.len() >= lode_css::MAX_REGISTRATIONS
            || entries.iter().map(|(_, rule)| rule.len()).sum::<usize>() + source.len() > 262144
        {
            return Err(quota(ctx));
        }
        d.register_property(n, source);
        return Ok(true.into());
    }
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
