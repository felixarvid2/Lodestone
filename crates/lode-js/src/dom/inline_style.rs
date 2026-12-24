//! Inline declarations use the DOM attribute as their only source of truth.
//! A write takes the normal mutation path including CSP and restyling.
use super::{MAX_ATTR_VALUE_BYTES, illegal, node, observer, read, this_element, type_error};
use boa_engine::{Context, JsResult, JsString, JsValue, Script, Source, object::builtins::JsArray};
use lode_css::InlineStyle;

fn operation(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(this)?;
    let limit = || s.exc("QuotaExceededError", "inline style exceeds its limit");
    let mut argument = |index: usize| -> JsResult<String> {
        let v = args
            .get(index)
            .ok_or_else(|| type_error("missing style argument"))?
            .to_string(ctx)?;
        if v.len() > MAX_ATTR_VALUE_BYTES {
            return Err(limit());
        }
        let text = v.to_std_string_lossy();
        if text.len() > MAX_ATTR_VALUE_BYTES {
            return Err(limit());
        }
        Ok(text)
    };
    let op = argument(0)?;
    let name = argument(1)?;
    let value = if op == "set" || op == "replace" {
        argument(2)?
    } else {
        String::new()
    };
    let priority = if op == "set" {
        argument(3)?
    } else {
        String::new()
    };
    // Argument conversion can run script that rewrites the same attribute.
    let mut style = if op == "replace" {
        let quirks = read(&s, id, lode_dom::Document::quirks_mode)?;
        InlineStyle::parse_in(&value, quirks)
    } else {
        read(&s, id, |d| {
            // Text that the page's policy blocks is not in the element's declarations.
            InlineStyle::parse_in(
                d.element(id)
                    .and_then(|e| d.style_attribute(e))
                    .unwrap_or(""),
                d.quirks_mode(),
            )
        })?
    }
    .ok_or_else(limit)?;
    let mut result = JsValue::undefined();
    match op.as_str() {
        "text" => return Ok(JsString::from(style.css_text()).into()),
        "get" => return Ok(JsString::from(style.value(&name)).into()),
        "priority" => {
            return Ok(JsString::from(if style.important(&name) {
                "important"
            } else {
                ""
            })
            .into());
        }
        "item" => return Ok(JsString::from(style.item(name.parse().unwrap_or(usize::MAX))).into()),
        "length" => return Ok(style.len().into()),
        "keys" => {
            return Ok(JsArray::from_iter(
                (0..style.len()).map(|i| JsValue::from(JsString::from(style.item(i)))),
                ctx,
            )
            .into());
        }
        "remove" => {
            let Some(old) = style.remove(&name) else {
                return Ok(JsString::default().into());
            };
            result = JsString::from(old).into();
        }
        "set" => {
            if !style.set(&name, &value, &priority) {
                return Ok(result);
            }
        }
        "replace" => {}
        _ => return Err(illegal()),
    }
    node::set_cssom_style(&s, id, &style.css_text())?;
    Ok(result)
}

fn value_parts(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let source = args
        .first()
        .and_then(JsValue::as_string)
        .filter(|s| s.len() <= 65536)
        .ok_or_else(illegal)?;
    let transforms = args.get(1).is_some_and(JsValue::to_boolean);
    let Some(parts) = InlineStyle::value_parts(&source.to_std_string_lossy(), transforms, 256)
    else {
        return Ok(JsValue::null());
    };
    Ok(JsArray::from_iter(parts.into_iter().map(|s| JsString::from(s).into()), ctx).into())
}

pub(super) static TYPED: super::lazy::Binding = super::lazy::Binding {
    source: concat!(
        "(function(P,share,valid,parts){\n",
        include_str!("typed.js"),
        "(P,share,valid,parts,",
        include_str!("typed_numeric.js"),
        ",",
        include_str!("typed_extras.js"),
        ")})",
    ),
    hooks: &[valid, value_parts],
};

pub(super) fn install_typed(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
) -> JsResult<()> {
    use super::lazy::{ENUMERABLE, HIDDEN, METHOD};
    let g = ctx.global_object();
    let css = g
        .get(boa_engine::js_string!("CSS"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let classes = [
        "CSSStyleValue",
        "CSSKeywordValue",
        "CSSNumericValue",
        "CSSUnitValue",
        "CSSMathValue",
        "CSSMathSum",
        "CSSMathProduct",
        "CSSMathNegate",
        "CSSMathInvert",
        "CSSMathMin",
        "CSSMathMax",
        "CSSMathClamp",
        "CSSUnparsedValue",
        "CSSImageValue",
        "CSSTransformValue",
        "CSSMatrixComponent",
        "CSSTranslate",
        "CSSScale",
        "CSSRotate",
        "StylePropertyMap",
        "StylePropertyMapReadOnly",
    ];
    let units = [
        "px", "in", "cm", "mm", "Q", "pt", "pc", "deg", "grad", "turn", "rad", "s", "ms", "Hz",
        "kHz", "dppx", "dpi", "dpcm", "number", "percent", "em", "rem", "ex", "rex", "ch", "rch",
        "cap", "rcap", "ic", "ric", "lh", "rlh", "fr", "vw", "vh", "vi", "vb", "vmin", "vmax",
        "svw", "svh", "svi", "svb", "svmin", "svmax", "lvw", "lvh", "lvi", "lvb", "lvmin", "lvmax",
        "dvw", "dvh", "dvi", "dvb", "dvmin", "dvmax", "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax",
    ];
    let mut surface: Vec<_> = classes.into_iter().map(|name| (&g, name, HIDDEN)).collect();
    surface.extend(units.into_iter().map(|name| (&css, name, ENUMERABLE)));
    surface.extend([
        (&p.element, "attributeStyleMap", HIDDEN),
        (&p.element, "computedStyleMap", METHOD),
    ]);
    lazy.defer(ctx, &TYPED, &surface)?;
    Ok(())
}

fn valid(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let arg = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_string)
            .filter(|s| s.len() <= MAX_ATTR_VALUE_BYTES)
            .map(|s| s.to_std_string_lossy())
            .ok_or_else(illegal)
    };
    let name = arg(0)?;
    let value = arg(1)?;
    Ok(InlineStyle::parse("")
        .is_some_and(|mut s| s.set(&name, &value, ""))
        .into())
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let factory = Script::parse(
        Source::from_bytes(include_str!("inline_style.js")),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let api = observer::native(operation).to_js_function(ctx.realm());
    factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[api.into()], ctx)?;
    Ok(())
}
