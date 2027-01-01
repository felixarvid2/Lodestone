//! Inline declarations use the DOM attribute as their only source of truth.
//! A write takes the normal mutation path including CSP and restyling.
use super::{
    MAX_ATTR_VALUE_BYTES, Native, Shared, illegal, node, observer, part, quick_function,
    this_element, this_wrapper, type_error,
};
use boa_engine::{
    Context, JsData, JsError, JsObject, JsResult, JsString, JsValue, JsVariant, NativeFunction,
    Script, Source, js_string,
    object::{FunctionObjectBuilder, builtins::JsArray},
    property::PropertyKey,
    traps::{Answer, HostTraps, Target},
};
use boa_gc::{Finalize, Trace};
use lode_css::InlineStyle;
use lode_dom::NodeId;
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

/// What `element.style` stands for: the target of its proxy.
#[derive(Trace, Finalize, JsData)]
struct Declarations {
    /// The element's wrapper.
    owner: JsValue,
    /// The declarations of the attribute's text when last asked.
    #[unsafe_ignore_trace]
    parsed: RefCell<Option<Parsed>>,
}

struct Parsed {
    text: String,
    style: InlineStyle,
}

fn limit(s: &Shared) -> JsError {
    s.exc("QuotaExceededError", "inline style exceeds its limit")
}

impl Declarations {
    /// Runs `f` with the current declarations.
    fn with<R>(&self, f: impl FnOnce(&mut Parsed) -> R) -> JsResult<(R, NodeId, Rc<Shared>)> {
        let (id, s) = this_wrapper(&self.owner)?;
        let result = {
            let d = s.doc()?;
            let e = d.element(id).ok_or_else(|| s.stale())?;
            // Text that the page's policy blocks is not in the element's declarations.
            let text = d.style_attribute(e).unwrap_or("");
            let quirks = d.quirks_mode();
            let mut slot = self.parsed.borrow_mut();
            match &mut *slot {
                Some(parsed) if parsed.text == text && parsed.style.quirks() == quirks => f(parsed),
                slot => f(slot.insert(Parsed {
                    text: text.to_owned(),
                    style: InlineStyle::parse_in(text, quirks).ok_or_else(|| limit(&s))?,
                })),
            }
        };
        Ok((result, id, s))
    }

    fn read<R>(&self, f: impl FnOnce(&InlineStyle) -> R) -> JsResult<R> {
        Ok(self.with(|parsed| f(&parsed.style))?.0)
    }

    /// Writes the attribute if `f` reports a change. The caller finishes the mutation.
    fn change<R>(&self, f: impl FnOnce(&mut InlineStyle) -> Option<R>) -> JsResult<Option<R>> {
        let (changed, id, s) = self.with(|parsed| {
            let result = f(&mut parsed.style)?;
            // Should the write fail, this is not the attribute's text, and is parsed anew.
            parsed.text = parsed.style.css_text();
            Some((result, parsed.text.clone()))
        })?;
        let Some((result, text)) = changed else {
            return Ok(None);
        };
        node::set_cssom_style(&s, id, &text)?;
        Ok(Some(result))
    }
}

/// Runs `f` with the declarations behind `this`, a style object.
fn declarations<R>(
    this: &JsValue,
    ctx: &mut Context,
    f: impl FnOnce(&Declarations) -> JsResult<R>,
) -> JsResult<R> {
    let object = this.as_object().ok_or_else(illegal)?;
    let target = match ctx.host_target(&object) {
        Some(target) => target,
        None => ctx.host_object(&object)?,
    };
    let declarations = target.downcast_ref::<Declarations>().ok_or_else(illegal)?;
    f(&declarations)
}

/// The document of the style object `this`.
fn shared(this: &JsValue, ctx: &mut Context) -> JsResult<Rc<Shared>> {
    declarations(this, ctx, |d| Ok(this_wrapper(&d.owner)?.1))
}

fn text(value: &JsValue, s: &Shared, ctx: &mut Context) -> JsResult<String> {
    let value = value.to_string(ctx)?;
    if value.len() > MAX_ATTR_VALUE_BYTES {
        return Err(limit(s));
    }
    let text = value.to_std_string_lossy();
    if text.len() > MAX_ATTR_VALUE_BYTES {
        return Err(limit(s));
    }
    Ok(text)
}

fn string(text: &str) -> JsValue {
    JsString::from(text).into()
}

/// `f` over a named property of the style object `this`.
fn of_property(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    f: impl FnOnce(&InlineStyle, &str) -> JsValue,
) -> JsResult<JsValue> {
    let Some(name) = args.first() else {
        return Err(type_error("Expected a property"));
    };
    let s = shared(this, ctx)?;
    let name = text(name, &s, ctx)?;
    declarations(this, ctx, |d| d.read(|style| f(style, &name)))
}

fn get_property_value(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    of_property(this, args, ctx, |style, name| string(&style.value(name)))
}

fn get_property_priority(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    of_property(this, args, ctx, |style, name| {
        string(if style.important(name) {
            "important"
        } else {
            ""
        })
    })
}

fn set_property(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let [name, value, rest @ ..] = args else {
        return Err(type_error("Expected a property and a value"));
    };
    let s = shared(this, ctx)?;
    let name = text(name, &s, ctx)?;
    let value = match value.is_null() {
        true => String::new(),
        false => text(value, &s, ctx)?,
    };
    let priority = match rest.first() {
        Some(priority) if !priority.is_null_or_undefined() => text(priority, &s, ctx)?,
        _ => String::new(),
    };
    // The conversions can have run a script that rewrote the attribute.
    declarations(this, ctx, |d| {
        d.change(|style| style.set(&name, &value, &priority).then_some(()))
    })?;
    Ok(JsValue::undefined())
}

fn remove_property(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(name) = args.first() else {
        return Err(type_error("Expected a property"));
    };
    let s = shared(this, ctx)?;
    let name = text(name, &s, ctx)?;
    let old = declarations(this, ctx, |d| d.change(|style| style.remove(&name)))?;
    Ok(string(&old.unwrap_or_default()))
}

/// `(op, name, value)`: the rare operations of the traps (`inline_style.js`) on the style object
/// `this`, and those named as the property of a getter.
fn operation(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = shared(this, ctx)?;
    let mut argument = |index: usize| {
        let missing = || type_error("missing style argument");
        text(args.get(index).ok_or_else(missing)?, &s, ctx)
    };
    let op = argument(0)?;
    Ok(match op.as_str() {
        "text" => declarations(this, ctx, |d| d.read(|style| string(&style.css_text())))?,
        "length" => declarations(this, ctx, |d| d.read(|style| style.len().into()))?,
        "get" => {
            let name = argument(1)?;
            declarations(this, ctx, |d| d.read(|style| string(&style.value(&name))))?
        }
        "item" => {
            let index = argument(1)?.parse().unwrap_or(usize::MAX);
            declarations(this, ctx, |d| d.read(|style| string(style.item(index))))?
        }
        "keys" => {
            let keys = declarations(this, ctx, |d| {
                d.read(|style| {
                    (0..style.len())
                        .map(|i| string(style.item(i)))
                        .collect::<Vec<_>>()
                })
            })?;
            JsArray::from_iter(keys, ctx).into()
        }
        "set" => {
            let (name, value) = (argument(1)?, argument(2)?);
            declarations(this, ctx, |d| {
                d.change(|style| style.set(&name, &value, "").then_some(()))
            })?;
            JsValue::undefined()
        }
        "replace" => {
            let value = argument(1)?;
            declarations(this, ctx, |d| replace(&d.owner, &value))?;
            JsValue::undefined()
        }
        _ => return Err(illegal()),
    })
}

/// Makes the declarations of `text` those of the element `owner`.
fn replace(owner: &JsValue, text: &str) -> JsResult<()> {
    let (id, s) = this_element(owner)?;
    let quirks = s.doc()?.quirks_mode();
    let style = InlineStyle::parse_in(text, quirks).ok_or_else(|| limit(&s))?;
    node::set_cssom_style(&s, id, &style.css_text())
}

/// The CSS property that an IDL attribute of a style object stands for.
fn css_name(key: &str) -> Cow<'_, str> {
    if key == "cssFloat" {
        return "float".into();
    }
    if key.len() > 1024 || key.starts_with("--") || !key.bytes().any(|b| b.is_ascii_uppercase()) {
        return key.into();
    }
    let mut name = String::with_capacity(key.len() + 4);
    if let Some(rest) = key.strip_prefix("webkit")
        && rest.starts_with(|c: char| c.is_ascii_uppercase())
    {
        name.push('-');
    }
    for c in key.chars() {
        if c.is_ascii_uppercase() {
            name.push('-');
        }
        name.push(c.to_ascii_lowercase());
    }
    name.into()
}

/// What the engine asks for a read or a write on a style object itself.
struct Fast {
    /// The members of the interface, over what any object has (`api` in `inline_style.js`).
    members: OnceCell<JsObject>,
}

impl HostTraps for Fast {
    fn get(&self, target: &Target, key: &PropertyKey, ctx: &mut Context) -> JsResult<Answer> {
        let d = target.downcast_ref::<Declarations>().ok_or_else(illegal)?;
        let text = match key {
            PropertyKey::Index(i) => {
                let item = d.read(|style| match style.item(i.get() as usize) {
                    "" => JsValue::undefined(),
                    name => string(name),
                })?;
                return Ok(Answer::Value(item));
            }
            PropertyKey::String(name) => name.to_std_string_lossy(),
            PropertyKey::Symbol(_) => return Ok(Answer::Trap),
        };
        match text.as_str() {
            "cssText" => return Ok(Answer::Value(d.read(|style| string(&style.css_text()))?)),
            "length" => return Ok(Answer::Value(d.read(|style| style.len().into())?)),
            _ => {}
        }
        let name = css_name(&text);
        let value = d.read(|style| {
            let value = style.value(&name);
            (!value.is_empty()).then(|| string(&value))
        })?;
        drop(d);
        if let Some(value) = value {
            return Ok(Answer::Value(value));
        }
        let members = self.members.get().ok_or_else(illegal)?;
        if text != "constructor" && !members.has_property(key.clone(), ctx)? {
            return Ok(Answer::Value(JsString::default().into()));
        }
        if METHODS.iter().any(|(method, ..)| *method == text) {
            return members.get(key.clone(), ctx).map(Answer::Value);
        }
        Ok(Answer::Trap)
    }

    fn set(
        &self,
        target: &Target,
        key: &PropertyKey,
        value: &JsValue,
        ctx: &mut Context,
    ) -> JsResult<Option<bool>> {
        let PropertyKey::String(name) = key else {
            return Ok(None);
        };
        // Any other value converts by a script's own functions, or not at all.
        let value = match value.variant() {
            JsVariant::Null => String::new(),
            JsVariant::String(_) | JsVariant::Integer32(_) | JsVariant::Float64(_) => {
                let d = target.downcast_ref::<Declarations>().ok_or_else(illegal)?;
                text(value, &this_wrapper(&d.owner)?.1, ctx)?
            }
            _ => return Ok(None),
        };
        let name = name.to_std_string_lossy();
        let changed = {
            let d = target.downcast_ref::<Declarations>().ok_or_else(illegal)?;
            if name == "cssText" {
                replace(&d.owner, &value)?;
                Some(())
            } else {
                d.change(|style| style.set(&css_name(&name), &value, "").then_some(()))?
            }
        };
        if changed.is_none() {
            // Nothing to write, or a member that is read-only.
            let members = self.members.get().ok_or_else(illegal)?;
            return Ok(Some(!members.has_property(key.clone(), ctx)?));
        }
        observer::after_mutation(ctx)?;
        Ok(Some(true))
    }
}

/// The members of the interface that are functions.
const METHODS: [(&str, usize, Native); 4] = [
    ("getPropertyValue", 1, get_property_value),
    ("getPropertyPriority", 1, get_property_priority),
    ("setProperty", 2, set_property),
    ("removeProperty", 1, remove_property),
];

/// Per context: what the style object of an element is made of.
struct Maker {
    prototype: JsObject,
    handler: JsObject,
}

fn get_style(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    part(
        this,
        ctx,
        |parts| &mut parts.style,
        |ctx| {
            let maker = Rc::clone(ctx.get_data::<Rc<Maker>>().ok_or_else(illegal)?);
            let declarations = Declarations {
                owner: this.clone(),
                parsed: RefCell::default(),
            };
            let target = JsObject::from_proto_and_data(maker.prototype.clone(), declarations);
            ctx.host_proxy(&target, &maker.handler)
        },
    )
}

fn set_style(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_element(this)?;
    let value = text(args.first().unwrap_or(&JsValue::undefined()), &s, ctx)?;
    replace(this, &value)?;
    Ok(JsValue::undefined())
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

/// Every token of a value as four entries: what it is, its name or unit in lower case, its value,
/// and its text with the comments before it.
fn value_tokens(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let source = args
        .first()
        .and_then(JsValue::as_string)
        .filter(|s| s.len() <= MAX_ATTR_VALUE_BYTES)
        .ok_or_else(illegal)?;
    let tokens = InlineStyle::value_tokens(&source.to_std_string_lossy());
    let entries = tokens.into_iter().flat_map(|token| {
        [
            JsString::from(token.kind).into(),
            JsString::from(token.name).into(),
            JsValue::from(token.value),
            JsString::from(token.text).into(),
        ]
    });
    Ok(JsArray::from_iter(entries, ctx).into())
}

fn longhands(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let name = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    let count = InlineStyle::longhands(&name.to_std_string_lossy());
    Ok(JsValue::from(i32::try_from(count).unwrap_or(i32::MAX)))
}

/// The computed value of a property of an element, where `getComputedStyle` has the used one.
fn computed(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (element, name) = (
        args.first().ok_or_else(illegal)?,
        args.get(1)
            .and_then(JsValue::as_string)
            .ok_or_else(illegal)?,
    );
    let value = super::cssom::computed_text(element, &name.to_std_string_lossy())?;
    Ok(JsString::from(value).into())
}

pub(super) static TYPED: super::lazy::Binding = super::lazy::Binding {
    source: include_str!(concat!(env!("OUT_DIR"), "/typed.js")),
    hooks: &[accepted, value_parts, value_tokens, longhands, computed],
};

/// Per context: what installs Typed OM and gives its functions.
struct TypedFactory(JsObject);

fn typed_functions(ctx: &mut Context) -> JsResult<JsObject> {
    let ensure = ctx.get_data::<Rc<TypedFactory>>().ok_or_else(illegal)?;
    Ok(ensure
        .0
        .clone()
        .call(&JsValue::undefined(), &[], ctx)?
        .as_object()
        .ok_or_else(illegal)?
        .clone())
}

/// A fresh `CSSUnitValue` of 100% for bindings that must not call a page-replaceable factory.
pub(super) fn css_percent(ctx: &mut Context) -> JsResult<JsValue> {
    let functions = typed_functions(ctx)?;
    functions
        .get(js_string!("percent"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[], ctx)
}

/// `CSSStyleRule.styleMap`: the map of the rule with the declarations given.
pub(super) fn style_map(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (Some(rule), Some(style)) = (args.first(), args.get(1)) else {
        return Err(illegal());
    };
    let functions = typed_functions(ctx)?;
    functions
        .get(js_string!("declared"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[rule.clone(), style.clone()], ctx)
}

pub(super) fn install_typed(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
) -> JsResult<()> {
    use super::lazy::{ENUMERABLE, HIDDEN, METHOD, READ_ONLY};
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
        "CSSNumericArray",
        "CSSUnparsedValue",
        "CSSVariableReferenceValue",
        "CSSImageValue",
        "CSSTransformValue",
        "CSSTransformComponent",
        "CSSMatrixComponent",
        "CSSTranslate",
        "CSSScale",
        "CSSRotate",
        "CSSSkew",
        "CSSSkewX",
        "CSSSkewY",
        "CSSPerspective",
        "StylePropertyMap",
        "StylePropertyMapReadOnly",
    ];
    let units = [
        "px", "in", "cm", "mm", "Q", "pt", "pc", "deg", "grad", "turn", "rad", "s", "ms", "Hz",
        "kHz", "dppx", "dpi", "dpcm", "em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic",
        "ric", "lh", "rlh", "vw", "vh", "vi", "vb", "vmin", "vmax", "svw", "svh", "svi", "svb",
        "svmin", "svmax", "lvw", "lvh", "lvi", "lvb", "lvmin", "lvmax", "dvw", "dvh", "dvi", "dvb",
        "dvmin", "dvmax", "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax", "number", "percent", "fr",
    ];
    let mut surface: Vec<_> = classes.into_iter().map(|name| (&g, name, HIDDEN)).collect();
    surface.extend(units.into_iter().map(|name| (&css, name, ENUMERABLE)));
    let styled = [
        super::prototype(ctx, "HTMLElement")?,
        super::prototype(ctx, "SVGElement")?,
        super::prototype(ctx, "MathMLElement")?,
    ];
    surface.extend((styled.iter()).map(|p| (p, "attributeStyleMap", READ_ONLY | ENUMERABLE)));
    surface.extend([(&p.element, "computedStyleMap", METHOD | ENUMERABLE)]);
    let ensure = lazy.defer(ctx, &TYPED, &surface)?;
    ctx.insert_data(Rc::new(TypedFactory(ensure)));
    Ok(())
}

/// The text of a value as a declaration keeps it; `null` for one that the property does not take.
fn accepted(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let arg = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_string)
            .filter(|s| s.len() <= MAX_ATTR_VALUE_BYTES)
            .map(|s| s.to_std_string_lossy())
            .ok_or_else(illegal)
    };
    let (name, value) = (arg(0)?, arg(1)?);
    let kept = InlineStyle::parse("").filter(|_| !value.is_empty());
    let kept = kept.and_then(|mut style| {
        let taken = style.set(&name, &value, "");
        taken.then(|| style.value(&name).into_owned())
    });
    Ok(kept.map_or_else(JsValue::null, |text| JsString::from(text).into()))
}
/// Gives what makes the declarations of a CSS rule (see `inline_style.js`).
pub(super) fn install(ctx: &mut Context) -> JsResult<JsValue> {
    let factory = Script::parse(
        Source::from_bytes(include_str!("inline_style.js")),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let fast = Rc::new(Fast {
        members: OnceCell::new(),
    });
    let handler = ctx.host_handler(fast.clone())?;
    let methods = JsObject::with_null_proto();
    for (name, length, function) in METHODS {
        let function = FunctionObjectBuilder::new(ctx.realm(), observer::native(function))
            .name(JsString::from(name))
            .length(length)
            .build();
        methods.create_data_property_or_throw(JsString::from(name), function, ctx)?;
    }
    let mut arguments: Vec<JsValue> = vec![handler.clone().into(), methods.into()];
    let get_style = quick_function(NativeFunction::from_fn_ptr(get_style), |node, _, reply| {
        reply.object(node.parts.as_ref()?.style.as_ref()?)
    });
    let operation = observer::native(operation).to_js_function(ctx.realm());
    let get_style = super::half(ctx, get_style, "get", "style");
    let set_style = super::half(ctx, observer::native(set_style), "set", "style");
    arguments.extend([operation, get_style, set_style].map(JsValue::from));
    let made = factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &arguments, ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let members = made.get(js_string!("members"), ctx)?;
    let _ = fast.members.set(members.as_object().ok_or_else(illegal)?);
    let prototype = ctx
        .global_object()
        .get(js_string!("CSSStyleDeclaration"), ctx)?
        .as_object()
        .ok_or_else(illegal)?
        .get(js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    ctx.insert_data(Rc::new(Maker { prototype, handler }));
    made.get(js_string!("rule"), ctx)
}
