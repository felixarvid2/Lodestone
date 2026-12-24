//! Share HTML value conversion and the step base with native editing and validity.
use super::{illegal, this_element, type_error};
use boa_engine::{Context, JsResult, JsValue};
use lode_dom::{forms, numeric as num};

pub(super) fn convert(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (n, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let op = args
        .get(1)
        .and_then(JsValue::as_number)
        .ok_or_else(illegal)? as u8;
    let mut d = s.doc_mut()?;
    let e = d
        .element(n)
        .filter(|e| e.name == "input")
        .ok_or_else(illegal)?;
    let t = e.attr("type").unwrap_or("").to_ascii_lowercase();
    let is_date = op == 1 || op == 3;
    let allowed = if is_date {
        num::temporal(&t) && t != "datetime-local"
    } else {
        num::temporal(&t) || matches!(t.as_str(), "range" | "number")
    };
    let invalid = || {
        s.exc(
            "InvalidStateError",
            "This control does not support the operation",
        )
    };
    if !allowed {
        return match op {
            0 => Ok(f64::NAN.into()),
            1 => Ok(JsValue::null()),
            _ => Err(invalid()),
        };
    }
    let current = if t == "range" {
        forms::range_value(&d, n)
    } else {
        num::parse(&t, &forms::current_text(&d, n))
    };
    if op == 0 {
        return Ok(current.unwrap_or(f64::NAN).into());
    }
    if op == 1 {
        let value = if t == "month" {
            current
                .and_then(|m| num::format("month", m))
                .and_then(|ym| num::parse("date", &format!("{ym}-01")))
        } else {
            current
        };
        return Ok(value.map_or_else(JsValue::null, Into::into));
    }
    let x = args
        .get(2)
        .and_then(JsValue::as_number)
        .ok_or_else(illegal)?;
    if x.is_infinite() {
        return Err(type_error("Expected a finite value"));
    }
    let value = if op == 4 {
        let scale = num::Scale::new(e, &t);
        if scale.step.is_none() {
            return Err(invalid());
        }
        let Some(x) = scale.advance(current, x as i64) else {
            return Ok(JsValue::undefined());
        };
        // A step past the last value of the type changes nothing.
        let Some(v) = num::format(&t, x) else {
            return Ok(JsValue::undefined());
        };
        Some(v)
    } else if is_date && t == "month" {
        num::format("date", x).map(|d| d[..d.len() - 3].to_owned())
    } else if is_date && t == "time" {
        num::format(&t, x.rem_euclid(86400000.))
    } else {
        num::format(&t, x)
    };
    let value = value.unwrap_or_default();
    d.commit_text_edit(n);
    if t == "range" {
        d.set_control_range(n, &value);
    } else {
        d.set_control_value(n, &value);
    }
    Ok(JsValue::undefined())
}
