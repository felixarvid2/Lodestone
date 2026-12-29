//! `Intl`. `intl.js` reads what a page asks for, in the order the specification gives, and the
//! formatting is here, on the locale data of CLDR ([`locales`]). Only the Gregorian calendar is
//! supported. The default locale is `en-US` whatever the machine's is, so that a page does not learn
//! it. The default time zone is the machine's, as for `Date`, which tells it anyway.
mod collate;
mod date;
mod locales;
mod number;

use super::{illegal, lazy, time_zones};
use boa_engine::{
    Context, JsArgs, JsData, JsObject, JsResult, JsString, JsValue, object::builtins::JsArray,
};
use boa_gc::{Finalize, Trace};
use collate::{Collator, Sensitivity};
use locales::{Cache, Locale};
use number::{Decimal, Digits, Notation, Parts, Rounding, Sign, Style, Width};
use std::{cell::RefCell, rc::Rc};

pub(in crate::dom) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("intl.js"),
    hooks: &[
        super::segments,
        zone,
        available,
        text,
        open_number,
        format_number,
        open_date,
        format_date,
        open_collator,
        collate,
    ],
};

struct Locales(RefCell<Cache>);

/// A formatter's native half. It holds no object of the engine.
#[derive(JsData, Finalize, Trace)]
struct Handle(#[unsafe_ignore_trace] Kind);

enum Kind {
    Number(number::Format),
    Date(date::Format),
    Collator(Collator),
}

fn locale(ctx: &mut Context, tag: &str) -> JsResult<Rc<Locale>> {
    if ctx.get_data::<Locales>().is_none() {
        ctx.insert_data(Locales(RefCell::default()));
    }
    let cache = ctx.get_data::<Locales>().ok_or_else(illegal)?;
    Ok(cache.0.borrow_mut().get(tag))
}

fn string(args: &[JsValue], i: usize) -> JsResult<String> {
    let value = args.get_or_undefined(i).as_string().ok_or_else(illegal)?;
    Ok(value.to_std_string_lossy())
}

fn js(s: &str) -> JsValue {
    JsString::from(s).into()
}

/// `(name)`: the usual spelling of a time zone, or undefined for an unknown one. `()`: all zones.
/// `(offset, ms)`: the machine's zone, whose clock is `offset` seconds from UTC at `ms`.
fn zone(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    if args.is_empty() {
        return Ok(js(&time_zones::all()));
    }
    if let Some(offset) = args[0].as_number() {
        let ms = args.get_or_undefined(1).as_number().ok_or_else(illegal)?;
        return Ok(js(&time_zones::machine(
            offset as i64,
            (ms / 1000.0) as i64,
        )));
    }
    let name = string(args, 0)?;
    let found = (name.len() <= 64)
        .then(|| time_zones::find(&name))
        .flatten();
    Ok(found.map_or_else(JsValue::undefined, |s| js(&s)))
}

/// `(tag)`: the locale with data that a canonical tag falls back to, or undefined.
fn available(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    Ok(locales::available(&string(args, 0)?).map_or_else(JsValue::undefined, js))
}

/// `(tag, key)`: one entry of the locale's data, or undefined.
fn text(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let locale = locale(ctx, &string(args, 0)?)?;
    Ok(locale
        .get(&string(args, 1)?)
        .map_or_else(JsValue::undefined, js))
}

/// The members of an options object `intl.js` made: it has no prototype and no accessors.
struct Record<'a>(&'a JsObject);

impl Record<'_> {
    fn get(&self, key: &str, ctx: &mut Context) -> JsResult<Option<JsValue>> {
        let value = self.0.get(JsString::from(key), ctx)?;
        Ok((!value.is_undefined()).then_some(value))
    }

    fn string(&self, key: &str, ctx: &mut Context) -> JsResult<Option<String>> {
        let value = self.get(key, ctx)?;
        Ok(value.and_then(|v| Some(v.as_string()?.to_std_string_lossy())))
    }

    fn integer(&self, key: &str, default: i32, ctx: &mut Context) -> JsResult<i32> {
        let value = self.get(key, ctx)?.and_then(|v| v.as_number());
        Ok(value.map_or(default, |n| n as i32))
    }

    fn flag(&self, key: &str, ctx: &mut Context) -> JsResult<Option<bool>> {
        Ok(self.get(key, ctx)?.and_then(|v| v.as_boolean()))
    }
}

fn handle(kind: Kind) -> JsValue {
    JsObject::from_proto_and_data(None, Handle(kind)).into()
}

fn width(name: Option<String>) -> Width {
    match name.as_deref() {
        Some("name" | "long") => Width::Long,
        Some("narrowSymbol" | "narrow") => Width::Narrow,
        Some("code") => Width::Code,
        _ => Width::Short,
    }
}

/// `(tag, options)`: a number formatter.
fn open_number(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let locale_ = locale(ctx, &string(args, 0)?)?;
    let common = locale(ctx, "und")?;
    let object = args.get_or_undefined(1).as_object().ok_or_else(illegal)?;
    let o = Record(&object);
    let style = match o.string("style", ctx)?.as_deref() {
        Some("percent") => Style::Percent,
        Some("currency") => Style::Currency {
            code: o.string("currency", ctx)?.ok_or_else(illegal)?,
            width: width(o.string("currencyDisplay", ctx)?),
            accounting: o.string("currencySign", ctx)?.as_deref() == Some("accounting"),
        },
        Some("unit") => Style::Unit {
            name: o.string("unit", ctx)?.ok_or_else(illegal)?,
            width: width(o.string("unitDisplay", ctx)?),
        },
        _ => Style::Decimal,
    };
    let notation = match o.string("notation", ctx)?.as_deref() {
        Some("scientific") => Notation::Scientific,
        Some("engineering") => Notation::Engineering,
        Some("compact") => match o.string("compactDisplay", ctx)?.as_deref() {
            Some("long") => Notation::CompactLong,
            _ => Notation::CompactShort,
        },
        _ => Notation::Standard,
    };
    let least = locale_.text("nG").parse().unwrap_or(1);
    let grouping = match o.string("useGrouping", ctx)?.as_deref() {
        Some("always") => Some(1),
        Some("min2") => Some(least.max(2)),
        Some("auto") => Some(least),
        _ => None,
    };
    let sign = match o.string("signDisplay", ctx)?.as_deref() {
        Some("always") => Sign::Always,
        Some("never") => Sign::Never,
        Some("exceptZero") => Sign::ExceptZero,
        Some("negative") => Sign::Negative,
        _ => Sign::Auto,
    };
    let rounding = match o.string("roundingMode", ctx)?.as_deref() {
        Some("ceil") => Rounding::Ceil,
        Some("floor") => Rounding::Floor,
        Some("expand") => Rounding::Expand,
        Some("trunc") => Rounding::Trunc,
        Some("halfCeil") => Rounding::HalfCeil,
        Some("halfFloor") => Rounding::HalfFloor,
        Some("halfTrunc") => Rounding::HalfTrunc,
        Some("halfEven") => Rounding::HalfEven,
        _ => Rounding::HalfExpand,
    };
    let has_fraction = o.get("maximumFractionDigits", ctx)?.is_some();
    let has_significant = o.get("maximumSignificantDigits", ctx)?.is_some();
    let digits = match (has_fraction, has_significant) {
        (true, true) => {
            Digits::Both(o.string("roundingPriority", ctx)?.as_deref() != Some("lessPrecision"))
        }
        (_, true) => Digits::Significant,
        _ => Digits::Fraction,
    };
    let options = number::Options {
        style,
        notation,
        sign,
        grouping,
        integer: o.integer("minimumIntegerDigits", 1, ctx)?.clamp(1, 21) as usize,
        fraction: (
            o.integer("minimumFractionDigits", 0, ctx)?.clamp(0, 100),
            o.integer("maximumFractionDigits", 3, ctx)?.clamp(0, 100),
        ),
        significant: (
            o.integer("minimumSignificantDigits", 1, ctx)?.clamp(1, 21),
            o.integer("maximumSignificantDigits", 21, ctx)?.clamp(1, 21),
        ),
        digits,
        rounding,
        increment: o.integer("roundingIncrement", 1, ctx)?.clamp(1, 5000) as u32,
        strip: o.string("trailingZeroDisplay", ctx)?.as_deref() == Some("stripIfInteger"),
        system: o.string("numberingSystem", ctx)?,
    };
    Ok(handle(Kind::Number(number::Format::new(
        locale_, &common, options,
    ))))
}

fn joined(parts: &Parts) -> JsValue {
    js(&parts.iter().map(|p| p.1.as_str()).collect::<String>())
}

/// `[type, value, ...]`.
fn listed(parts: &Parts, ctx: &mut Context) -> JsValue {
    let flat = parts.iter().flat_map(|(k, v)| [js(k), js(v)]);
    JsArray::from_iter(flat, ctx).into()
}

type Range = Vec<(&'static str, String, &'static str)>;

fn ranged(parts: &Range, as_parts: bool, ctx: &mut Context) -> JsValue {
    if as_parts {
        let flat = parts.iter().flat_map(|(k, v, s)| [js(k), js(v), js(s)]);
        return JsArray::from_iter(flat, ctx).into();
    }
    js(&parts.iter().map(|p| p.1.as_str()).collect::<String>())
}

/// `(handle, number as text, what, end as text)`: `what` is 0 for a string, 1 for parts, 2 and 3
/// for the cardinal and ordinal plural category, and 4 and 5 for a range as string and parts.
fn format_number(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let object = args.get_or_undefined(0).as_object().ok_or_else(illegal)?;
    let what = args.get_or_undefined(2).as_number().unwrap_or_default() as u8;
    let value = Decimal::parse(&string(args, 1)?).ok_or_else(super::limit)?;
    let end = if what >= 4 {
        Some(Decimal::parse(&string(args, 3)?).ok_or_else(super::limit)?)
    } else {
        None
    };
    enum Out {
        Text(&'static str),
        Parts(Parts),
        Range(Range),
    }
    let out = {
        let handle = object.downcast_ref::<Handle>().ok_or_else(illegal)?;
        let Kind::Number(f) = &handle.0 else {
            return Err(illegal());
        };
        match (what, end) {
            (2, _) => Out::Text(f.plural(&value, "p")),
            (3, _) => Out::Text(f.plural(&value, "o")),
            (_, Some(end)) => Out::Range(f.range(&value, &end)),
            _ => Out::Parts(f.parts(&value)),
        }
    };
    Ok(match out {
        Out::Text(s) => js(s),
        Out::Parts(p) if what == 1 => listed(&p, ctx),
        Out::Parts(p) => joined(&p),
        Out::Range(p) => ranged(&p, what == 5, ctx),
    })
}

/// `(tag, options)`: `[a date formatter, the fields of its pattern, its hour letter]`.
fn open_date(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let locale_ = locale(ctx, &string(args, 0)?)?;
    let common = locale(ctx, "und")?;
    let object = args.get_or_undefined(1).as_object().ok_or_else(illegal)?;
    let o = Record(&object);
    let options = date::Options {
        fields: o.string("fields", ctx)?.unwrap_or_default(),
        date_style: o.string("dateStyle", ctx)?,
        time_style: o.string("timeStyle", ctx)?,
        cycle: o.string("cycle", ctx)?.and_then(|s| s.chars().next()),
        twelve: o.flag("hour12", ctx)?,
        zone: o.string("timeZone", ctx)?.ok_or_else(illegal)?,
    };
    let system = o.string("numberingSystem", ctx)?.unwrap_or_default();
    let digits = common.text(&format!("D.{system}")).chars().collect();
    let format = date::Format::new(locale_, common, digits, &options);
    let fields = js(&format.fields());
    let cycle = format
        .cycle
        .map_or_else(JsValue::undefined, |c| js(c.encode_utf8(&mut [0; 4])));
    let out = [handle(Kind::Date(format)), fields, cycle];
    Ok(JsArray::from_iter(out, ctx).into())
}

/// `(handle, ms, what, end, offset, end offset)`: `what` as in [`format_number`]. The offsets are
/// those of the machine's clock, in seconds, when its zone is the one asked for.
fn format_date(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let object = args.get_or_undefined(0).as_object().ok_or_else(illegal)?;
    let number = |i: usize| args.get_or_undefined(i).as_number().map(|n| n as i64);
    let moment = |i: usize, offset: usize| {
        let offset = number(offset);
        number(i).map(|ms| date::Moment { ms, offset })
    };
    let start = moment(1, 4).ok_or_else(illegal)?;
    let what = args.get_or_undefined(2).as_number().unwrap_or_default() as u8;
    let (parts, range) = {
        let handle = object.downcast_ref::<Handle>().ok_or_else(illegal)?;
        let Kind::Date(f) = &handle.0 else {
            return Err(illegal());
        };
        match moment(3, 5) {
            Some(end) if what >= 4 => (Parts::new(), f.range(start, end)),
            _ => (f.parts(start), Range::new()),
        }
    };
    // Pages look for an ordinary space before AM and PM, so browsers write one here.
    let space = |s: &str| s.replace('\u{202f}', " ");
    Ok(match what {
        1 => listed(&parts.iter().map(|(k, v)| (*k, space(v))).collect(), ctx),
        5 => ranged(&range, true, ctx),
        4 if range.iter().any(|p| p.2 != "shared") => ranged(&range, false, ctx),
        _ => {
            let parts = parts.iter().map(|p| &p.1);
            let text: String = parts.chain(range.iter().map(|p| &p.1)).cloned().collect();
            js(&space(&text))
        }
    })
}

/// `(language, sensitivity, numeric, upper first, ignore punctuation)`: a collator.
fn open_collator(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let sensitivity = match string(args, 1)?.as_str() {
        "base" => Sensitivity::Base,
        "accent" => Sensitivity::Accent,
        "case" => Sensitivity::Case,
        _ => Sensitivity::Variant,
    };
    let flag = |i: usize| args.get_or_undefined(i).to_boolean();
    let c = Collator::new(&string(args, 0)?, sensitivity, flag(2), flag(3), flag(4));
    Ok(handle(Kind::Collator(c)))
}

/// `(handle, a, b)`: -1, 0 or 1.
fn collate(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let object = args.get_or_undefined(0).as_object().ok_or_else(illegal)?;
    let text = |i: usize| args.get_or_undefined(i).as_string().ok_or_else(illegal);
    let (a, b) = (text(1)?, text(2)?);
    let handle = object.downcast_ref::<Handle>().ok_or_else(illegal)?;
    let Kind::Collator(c) = &handle.0 else {
        return Err(illegal());
    };
    Ok((c.compare(a.as_str(), b.as_str()) as i32).into())
}
