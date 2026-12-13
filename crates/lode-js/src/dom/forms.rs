//! Live form values (HTML §4.10.5, §4.10.11). Read the same state as the
//! editor, form submission and painting. Script assignments don't fire events.

use std::rc::Rc;

use boa_engine::{Context, JsResult, JsString, JsValue};
use lode_dom::{
    NodeId,
    forms::{self, InputType},
};

use super::{
    Builder, MAX_ATTR_VALUE_BYTES, MAX_TEXT_BYTES, Shared, accessor, arg_string, illegal,
    node::set_named_attribute, read, this_element, tree,
};

fn control(this: &JsValue, name: &str) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, shared) = this_element(this)?;
    if !read(&shared, id, |d| {
        d.is_html_element(id) && d.is_element(id, name)
    })? {
        return Err(illegal());
    }
    Ok((id, shared))
}

fn string(value: &str) -> JsValue {
    JsString::from(value).into()
}

fn input_value(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = control(this, "input")?;
    read(&shared, id, |d| {
        let Some(element) = d.element(id) else {
            return JsValue::undefined();
        };
        match forms::input_type(element) {
            Some(ty) if ty.is_text_field() => string(&forms::current_text(d, id)),
            Some(InputType::Range | InputType::Color) => {
                string(&forms::control_value(d, id).unwrap_or_default())
            }
            Some(InputType::Checkbox | InputType::Radio) => {
                string(element.attr("value").unwrap_or("on"))
            }
            Some(InputType::File) => string(""),
            _ => string(element.attr("value").unwrap_or("")),
        }
    })
}

/// The value setters use LegacyNullToEmptyString. Convert before borrowing:
/// an object's toString can change the input type.
fn value_arg(shared: &Shared, args: &[JsValue], ctx: &mut Context) -> JsResult<String> {
    if args.first().is_some_and(JsValue::is_null) {
        return Ok(String::new());
    }
    let raw = args.first().cloned().unwrap_or_default().to_string(ctx)?;
    if raw.len() > MAX_ATTR_VALUE_BYTES {
        return Err(shared.exc("QuotaExceededError", "the control value is too long"));
    }
    let value = raw.to_std_string_escaped();
    if value.len() > MAX_ATTR_VALUE_BYTES {
        return Err(shared.exc("QuotaExceededError", "the control value is too long"));
    }
    Ok(value)
}

fn set_input_value(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = control(this, "input")?;
    let value = value_arg(&shared, args, ctx)?;
    let ty =
        read(&shared, id, |d| d.element(id).and_then(forms::input_type))?.ok_or_else(illegal)?;
    match ty {
        ty if ty.is_text_field() => {
            let text = forms::sanitize_input_value(&value, ty);
            shared.doc_mut()?.set_control_value(id, &text);
        }
        InputType::Range => {
            shared.doc_mut()?.set_control_range(id, &value);
        }
        InputType::Color => {
            shared.doc_mut()?.set_control_color(id, &value);
        }
        InputType::File => {
            if !value.is_empty() {
                return Err(shared.exc("InvalidStateError", "a file input can only be cleared"));
            }
        }
        _ => set_named_attribute(&shared, id, "value", &value)?,
    }
    Ok(JsValue::undefined())
}

pub(super) fn input_members(b: &mut Builder<'_>) {
    accessor(b, "value", input_value, set_input_value);
    accessor(
        b,
        "defaultValue",
        |this, _, _| {
            let (id, shared) = control(this, "input")?;
            read(&shared, id, |d| {
                string(d.element(id).and_then(|e| e.attr("value")).unwrap_or(""))
            })
        },
        |this, args, ctx| {
            let (id, shared) = control(this, "input")?;
            let value = arg_string(args, 0, ctx)?;
            set_named_attribute(&shared, id, "value", &value)?;
            Ok(JsValue::undefined())
        },
    );
    accessor(
        b,
        "checked",
        |this, _, _| {
            let (id, shared) = control(this, "input")?;
            read(&shared, id, |d| forms::checkedness(d, id).into())
        },
        |this, args, _| {
            let (id, shared) = control(this, "input")?;
            shared
                .doc_mut()?
                .set_input_checked(id, args.first().is_some_and(JsValue::to_boolean));
            Ok(JsValue::undefined())
        },
    );
    accessor(
        b,
        "defaultChecked",
        |this, _, _| {
            let (id, shared) = control(this, "input")?;
            read(&shared, id, |d| {
                d.element(id)
                    .is_some_and(|e| e.attr("checked").is_some())
                    .into()
            })
        },
        |this, args, _| {
            let (id, shared) = control(this, "input")?;
            if args.first().is_some_and(JsValue::to_boolean) {
                set_named_attribute(&shared, id, "checked", "")?;
            } else {
                shared.doc_mut()?.remove_attribute(id, "checked");
            }
            Ok(JsValue::undefined())
        },
    );
}

pub(super) fn textarea_members(b: &mut Builder<'_>) {
    accessor(
        b,
        "value",
        |this, _, _| {
            let (id, shared) = control(this, "textarea")?;
            read(&shared, id, |d| string(&forms::textarea_value(d, id)))
        },
        |this, args, ctx| {
            let (id, shared) = control(this, "textarea")?;
            let value = value_arg(&shared, args, ctx)?;
            shared.doc_mut()?.set_control_value(id, &value);
            Ok(JsValue::undefined())
        },
    );
    accessor(
        b,
        "defaultValue",
        |this, _, _| {
            let (id, shared) = control(this, "textarea")?;
            read(&shared, id, |d| {
                let mut s = String::new();
                for node in d.children(id) {
                    if let lode_dom::NodeData::Text(text) = d.data(node) {
                        if text.len() > MAX_TEXT_BYTES - s.len() {
                            return Err(
                                shared.exc("QuotaExceededError", "the default value is too long")
                            );
                        }
                        s.push_str(text);
                    }
                }
                Ok(string(&s))
            })?
        },
        |this, args, ctx| {
            control(this, "textarea")?;
            let text = args.first().cloned().unwrap_or_default().to_string(ctx)?;
            tree::set_text_content(this, &[text.into()], ctx)
        },
    );
}
