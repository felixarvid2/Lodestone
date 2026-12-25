//! HTML §4.10.22.4: take one snapshot of successful controls for FormData.
//! Read the same form owner, disabled, checked and selected state as native
//! submission. Keep unencoded strings (including LF), File objects and custom
//! entries for the binding. This function never requests a navigation.
use super::{MAX_BODY_BYTES, MAX_FORM_PARTS, illegal, type_error};
use crate::dom::{Shared, devices::selection, forms::control, this_element, wrap};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use lode_dom::{
    ElementData, NodeId,
    forms::{self, InputType},
};
use std::rc::Rc;

fn image(e: &ElementData) -> bool {
    forms::input_type(e) == Some(InputType::Image)
}

fn submitter(form: NodeId, shared: &Rc<Shared>, arg: &JsValue) -> JsResult<Option<NodeId>> {
    if arg.is_null_or_undefined() {
        return Ok(None);
    }
    let (id, owner) = this_element(arg)?;
    let doc = owner.doc()?;
    if !doc.is_html_element(id) || !doc.element(id).is_some_and(forms::is_submit_button) {
        return Err(type_error("Expected a submitter"));
    }
    if !Rc::ptr_eq(shared, &owner) || forms::form_owner(&doc, id) != Some(form) {
        return Err(shared.exc("NotFoundError", "Different form"));
    }
    Ok(Some(id))
}

// Dense private pairs: a string value is text, a selection record or null denotes
// a file input, and a null name precedes a form-associated custom element.
// Bound the intermediate strings in UTF-16 units. The binding charges the
// expanded file and custom entries against the same budget before dispatch.
#[derive(Default)]
struct Snapshot {
    items: Vec<JsValue>,
    units: usize,
    fields: usize,
}

impl Snapshot {
    fn push(&mut self, name: &str, value: JsValue) -> JsResult<()> {
        self.fields += 1;
        self.units += name.encode_utf16().count() + value.as_string().map_or(0, |v| v.len());
        if self.fields > MAX_FORM_PARTS || self.units > MAX_BODY_BYTES {
            return Err(type_error("FormData limit"));
        }
        self.items.push(JsString::from(name).into());
        self.items.push(value);
        Ok(())
    }

    fn text(&mut self, name: &str, value: &str) -> JsResult<()> {
        self.push(name, JsString::from(value).into())
    }
}

pub(super) fn snapshot(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let [form_value, button_value, ..] = args else {
        return Err(illegal());
    };
    let (form, shared) = control(form_value, "form")?;
    let button = submitter(form, &shared, button_value)?;
    let controls = forms::form_controls(&*shared.doc()?, form);
    if controls.len() > forms::MAX_FORM_CONTROLS {
        return Err(type_error("Form control limit"));
    }
    let mut out = Snapshot::default();
    for id in controls {
        let doc = shared.doc()?;
        if forms::is_disabled(&doc, id)
            || doc
                .ancestors(id)
                .take(forms::MAX_ANCESTOR_STEPS)
                .any(|n| doc.is_html_element(n) && doc.is_element(n, "datalist"))
        {
            continue;
        }
        if doc.is_associated(id) {
            drop(doc);
            out.items.push(JsValue::null());
            out.items.push(wrap(&shared, id)?);
            continue;
        }
        let e = doc.element(id).ok_or_else(illegal)?;
        let name = e.attr("name").unwrap_or("");
        if image(e) {
            if Some(id) == button {
                let prefix = if name.is_empty() {
                    String::new()
                } else {
                    format!("{name}.")
                };
                out.text(&format!("{prefix}x"), "0")?;
                out.text(&format!("{prefix}y"), "0")?;
            }
            continue;
        }
        if name.is_empty() {
            continue;
        }
        if Some(id) == button {
            out.text(name, e.attr("value").unwrap_or(""))?;
        } else if e.name == "select" {
            for option in forms::selected_options(&doc, id) {
                if !forms::is_disabled(&doc, option) {
                    out.text(name, &forms::option_value(&doc, option))?;
                }
            }
        } else if e.name == "textarea" {
            out.text(name, &forms::current_text(&doc, id))?;
            if let Some(dir) = forms::submitted_dirname(&doc, id) {
                out.text(dir, forms::html_direction(&doc, id).as_str())?;
            }
        } else if let Some(ty) = forms::input_type(e) {
            match ty {
                InputType::Button | InputType::Reset | InputType::Submit | InputType::Image => {}
                InputType::Checkbox | InputType::Radio => {
                    if forms::checkedness(&doc, id) {
                        out.text(name, e.attr("value").unwrap_or("on"))?;
                    }
                }
                InputType::Hidden => {
                    let value = if name.eq_ignore_ascii_case("_charset_") {
                        "UTF-8"
                    } else {
                        e.attr("value").unwrap_or("")
                    };
                    out.text(name, value)?;
                }
                InputType::File => out.push(name, selection::record(ctx, &shared, &doc, id))?,
                InputType::Range | InputType::Color => {
                    out.text(name, &forms::control_value(&doc, id).unwrap_or_default())?
                }
                _ => {
                    out.text(name, &forms::current_text(&doc, id))?;
                    if let Some(dir) = forms::submitted_dirname(&doc, id) {
                        out.text(dir, forms::html_direction(&doc, id).as_str())?;
                    }
                }
            }
        }
    }
    let items = JsArray::from_iter(out.items, ctx);
    items.set_prototype_of(None, ctx)?;
    Ok(items.into())
}
