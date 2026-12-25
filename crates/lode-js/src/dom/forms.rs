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

pub(super) fn control(this: &JsValue, name: &str) -> JsResult<(NodeId, Rc<Shared>)> {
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
    // Web IDL checks the receiver first. String conversion can run script,
    // change the input type and even move the control to another document.
    let (_, owner) = control(this, "input")?;
    let value = value_arg(&owner, args, ctx)?;
    let (id, shared) = control(this, "input")?;
    let ty =
        read(&shared, id, |d| d.element(id).and_then(forms::input_type))?.ok_or_else(illegal)?;
    match ty {
        ty if ty.is_text_field() => {
            let kind = read(&shared, id, |d| {
                d.element(id)
                    .and_then(|e| e.attr("type"))
                    .unwrap_or("")
                    .to_ascii_lowercase()
            })?;
            let text = if lode_dom::numeric::temporal(&kind) {
                lode_dom::numeric::sanitize(&kind, &value)
            } else {
                forms::sanitize_input_value(&value, ty)
            };
            shared.doc_mut()?.commit_text_edit(id);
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
            control(this, "input")?;
            let value = arg_string(args, 0, ctx)?;
            let (id, shared) = control(this, "input")?;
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
            let (_, owner) = control(this, "textarea")?;
            let value = value_arg(&owner, args, ctx)?;
            let (id, shared) = control(this, "textarea")?;
            shared.doc_mut()?.commit_text_edit(id);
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

pub(super) fn labeled_control(d: &lode_dom::Document, label: NodeId) -> Option<NodeId> {
    let labelable = |n: NodeId| {
        d.is_html_element(n)
            && (d.is_associated(n)
                || d.element(n).is_some_and(|e| {
                    matches!(
                        e.name.as_str(),
                        "button"
                            | "input"
                            | "meter"
                            | "output"
                            | "progress"
                            | "select"
                            | "textarea"
                    ) && forms::input_type(e) != Some(forms::InputType::Hidden)
                }))
    };
    match d.element(label)?.attr("for") {
        Some("") => None,
        Some(id) => forms::find_by_id(d, label, id).filter(|&n| labelable(n)),
        None => d
            .tree_descendants(label)
            .take(forms::MAX_FORM_ID_SCAN)
            .find(|&n| labelable(n)),
    }
}

// A label with 'for' points at the first matching ID. A wrapping label
// without 'for' labels only its first labelable descendant.
pub(super) fn labels(doc: &lode_dom::Document, node: NodeId) -> Vec<NodeId> {
    let Some(e) = doc.element(node) else {
        return Vec::new();
    };
    if forms::input_type(e) == Some(InputType::Hidden) {
        return Vec::new();
    }
    let id = e
        .id()
        .filter(|id| !id.is_empty() && forms::find_by_id(doc, node, id) == Some(node));
    doc.tree_descendants(doc.tree_root(node))
        .take(forms::MAX_FORM_ID_SCAN)
        .filter(|&n| {
            let Some(label) = doc
                .element(n)
                .filter(|l| l.name == "label" && doc.is_html_element(n))
            else {
                return false;
            };
            if let Some(target) = label.attr("for") {
                return Some(target) == id;
            }
            doc.is_inclusive_ancestor(n, node) && labeled_control(doc, n) == Some(node)
        })
        .collect()
}

pub(super) fn select_members(b: &mut Builder<'_>) {
    tree::options::select_members(b);
    accessor(
        b,
        "selectedIndex",
        |this, _, _| {
            let (id, s) = control(this, "select")?;
            read(&s, id, |d| {
                let selected = forms::selected_options(d, id);
                let index = selected
                    .first()
                    .and_then(|v| forms::options(d, id).iter().position(|o| o == v));
                JsValue::from(index.map_or(-1, |i| i as i32))
            })
        },
        |this, args, ctx| {
            control(this, "select")?;
            let i = args.first().ok_or_else(illegal)?.to_i32(ctx)?;
            let (id, s) = control(this, "select")?;
            s.doc_mut()?.select_index(id, usize::try_from(i).ok());
            Ok(JsValue::undefined())
        },
    );
    accessor(
        b,
        "value",
        |this, _, _| {
            let (id, s) = control(this, "select")?;
            read(&s, id, |d| {
                string(
                    &forms::selected_options(d, id)
                        .first()
                        .map(|&o| forms::option_value(d, o))
                        .unwrap_or_default(),
                )
            })
        },
        |this, args, ctx| {
            control(this, "select")?;
            let v = arg_string(args, 0, ctx)?;
            let (id, s) = control(this, "select")?;
            let mut d = s.doc_mut()?;
            let i = forms::options(&d, id)
                .iter()
                .position(|&o| forms::option_value(&d, o) == v);
            d.select_index(id, i);
            Ok(JsValue::undefined())
        },
    );
}

pub(super) fn option_members(b: &mut Builder<'_>) {
    tree::options::option_members(b);
    accessor(
        b,
        "selected",
        |this, _, _| {
            let (id, s) = control(this, "option")?;
            read(&s, id, |d| forms::option_is_selected(d, id).into())
        },
        |this, args, _| {
            let (id, s) = control(this, "option")?;
            s.doc_mut()?
                .set_option_selected(id, args.first().is_some_and(JsValue::to_boolean));
            Ok(JsValue::undefined())
        },
    );
    accessor(
        b,
        "value",
        |this, _, _| {
            let (id, s) = control(this, "option")?;
            read(&s, id, |d| string(&forms::option_value(d, id)))
        },
        |this, args, ctx| {
            control(this, "option")?;
            let value = arg_string(args, 0, ctx)?;
            let (id, s) = control(this, "option")?;
            set_named_attribute(&s, id, "value", &value)?;
            Ok(JsValue::undefined())
        },
    );
}

pub(super) fn collection(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use super::collections::{HtmlList, Source, live_list};
    let (root, s) = this_element(args.first().ok_or_else(illegal)?)?;
    match args.get(1).and_then(JsValue::as_number) {
        Some(k @ 3.0..=9.0) => {
            let kind = match k as u8 {
                3 => HtmlList::Rows,
                4 => HtmlList::Section,
                5 => HtmlList::Bodies,
                6 => HtmlList::Cells,
                7 => HtmlList::Selected,
                8 => HtmlList::DataList,
                _ => {
                    let name = super::arg_string(args, 2, ctx)?;
                    if name.len() > super::MAX_ATTR_VALUE_BYTES {
                        return Err(s.exc("QuotaExceededError", "Control name too long"));
                    }
                    return live_list(ctx, &s, root, Source::Controls { group: Some(name) }, false);
                }
            };
            live_list(ctx, &s, root, Source::Html { kind }, true)
        }
        Some(0.) => live_list(ctx, &s, root, Source::Controls { group: None }, true),
        Some(1.) => live_list(
            ctx,
            &s,
            root,
            Source::Html {
                kind: HtmlList::Options,
            },
            true,
        ),
        Some(2.) => {
            if s.doc()?.element(root).and_then(forms::input_type) == Some(InputType::Hidden) {
                return Ok(JsValue::null());
            }
            live_list(
                ctx,
                &s,
                root,
                Source::Html {
                    kind: HtmlList::Labels,
                },
                false,
            )
        }
        _ => Err(illegal()),
    }
}

pub(super) fn owner(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let form = read(&s, id, |d| {
        let control = if d.is_element(id, "option") {
            forms::select_of(d, id)
        } else {
            Some(id)
        };
        control.and_then(|n| forms::form_owner(d, n))
    })?;
    super::wrap_opt(&s, form)
}

fn reset(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = control(args.first().ok_or_else(illegal)?, "form")?;
    s.doc_mut()?.reset_form(id);
    Ok(JsValue::undefined())
}

/// Whether script can focus `id`.
fn focusable(d: &lode_dom::Document, id: NodeId) -> bool {
    let Some(e) = d.element(id) else {
        return false;
    };
    let eligible = matches!(
        e.name.as_str(),
        "input" | "select" | "button" | "textarea" | "summary" | "dialog"
    ) || d.edit_host(id) == Some(id)
        || d.is_associated(id)
        || (e.name == "a" && e.attr("href").is_some())
        || e.attr("tabindex").is_some();
    eligible
        && !d.delegates_focus(id)
        && !d.inert(id)
        && !forms::is_disabled(d, id)
        && d.is_inclusive_ancestor(d.root(), id)
        && !matches!(
            forms::input_type(e),
            Some(InputType::Hidden | InputType::File)
        )
}

/// Those of `nodes` whose style lets them take the focus.
fn shown(s: &Rc<Shared>, nodes: &[NodeId]) -> JsResult<Vec<NodeId>> {
    use super::cssom::{not_hidden, query};
    let kept = match query(s, |host, d| host.focus_shown(d, nodes)) {
        Ok(kept) => kept,
        // The host has no styles now: only what the document tells.
        Err(_) => not_hidden(&*s.doc_mut()?, nodes),
    };
    Ok((nodes.iter().zip(kept))
        .filter_map(|(&n, kept)| kept.then_some(n))
        .collect())
}

/// What takes the focus for `id`: itself, or the first in its shadow tree when it delegates the
/// focus. With `inside` (a dialog that opens) the first one in it that can,
/// else itself.
pub(super) fn focus_area(s: &Rc<Shared>, id: NodeId, inside: bool) -> JsResult<Option<NodeId>> {
    let pick = |kept: &dyn Fn(NodeId) -> bool| -> JsResult<Option<NodeId>> {
        let d = s.doc_mut()?;
        let area = |n: NodeId| {
            if d.delegates_focus(n) {
                d.focus_delegate(n, &|n| focusable(&d, n) && kept(n))
            } else {
                Some(n).filter(|&n| d.focus() == Some(n) || focusable(&d, n) && kept(n))
            }
        };
        let auto = |n: &NodeId| (d.element(*n)).is_some_and(|e| e.attr("autofocus").is_some());
        let within = || d.descendants(id).skip(1);
        Ok(if inside && !auto(&id) {
            (within().filter(auto).find_map(area))
                .or_else(|| within().find_map(area))
                .or_else(|| area(id))
        } else {
            area(id)
        })
    };
    // Styles are asked for once, for all that could be picked.
    let asked = std::cell::RefCell::new(Vec::new());
    if let Some(focus) = pick(&|n| {
        asked.borrow_mut().push(n);
        false
    })? {
        return Ok(Some(focus));
    }
    let asked = asked.into_inner();
    if asked.is_empty() {
        return Ok(None);
    }
    let shown: std::collections::HashSet<NodeId> = shown(s, &asked)?.into_iter().collect();
    pick(&|n| shown.contains(&n))
}

/// Focuses the element (or the one it delegates the focus to) or blurs it: `null` when nothing
/// changes, else what had the focus, whether that one has an edit to report as a change, and
/// what has it now. With `null` for whether to focus: whether it has the focus, also in a shadow
/// tree, where `document.activeElement` is the host.
fn focus(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    if args.get(1).is_some_and(JsValue::is_null) {
        return Ok((s.doc()?.focus() == Some(id)).into());
    }
    let focus = args.get(1).is_some_and(JsValue::to_boolean);
    let next = if focus {
        focus_area(&s, id, false)?
    } else {
        None
    };
    let mut d = s.doc_mut()?;
    let old = d.focus();
    if old == next
        || (if focus {
            next.is_none()
        } else {
            old != Some(id)
        })
    {
        return Ok(JsValue::null());
    }
    let change = old.is_some_and(|n| d.commit_text_edit(n));
    let visible = args.get(2).and_then(JsValue::as_boolean);
    d.focus_by(next, lode_dom::FocusBy::Script(visible));
    drop(d);
    Ok(boa_engine::object::builtins::JsArray::from_iter(
        [
            super::wrap_opt(&s, old)?,
            change.into(),
            super::wrap_opt(&s, next)?,
        ],
        ctx,
    )
    .into())
}

// The editor stores character boundaries, whereas the DOM API counts UTF-16
// code units. A boundary inside a surrogate pair snaps to the preceding scalar.
fn selection(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use forms::SelectionDirection;
    let area = args.get(1).is_some_and(JsValue::to_boolean);
    let (id, s) = control(
        args.first().ok_or_else(illegal)?,
        if area { "textarea" } else { "input" },
    )?;
    let mut d = s.doc_mut()?;
    // Temporal and image inputs currently use text storage in the editor,
    // but their HTML interfaces have no selection.
    if !area {
        let el = d.element(id).ok_or_else(illegal)?;
        let kind = el.attr("type").unwrap_or("").to_ascii_lowercase();
        if !matches!(
            forms::input_type(el),
            Some(
                InputType::Text
                    | InputType::Password
                    | InputType::Search
                    | InputType::Tel
                    | InputType::Url
            )
        ) || kind == "image"
            || lode_dom::numeric::temporal(&kind)
        {
            if args.len() > 2 {
                return Err(s.exc(
                    "InvalidStateError",
                    "This control does not support a selection",
                ));
            }
            return Ok(JsValue::null());
        }
    }
    let value = forms::current_text(&d, id);
    // The binding converts all arguments before this borrow.
    if let [_, _, start, end, dir, ..] = args {
        let index = |offset: &JsValue| -> JsResult<usize> {
            let offset = offset.as_number().ok_or_else(illegal)? as usize;
            let mut units = 0;
            Ok(value
                .chars()
                .take_while(|c| {
                    units += c.len_utf16();
                    units <= offset
                })
                .count())
        };
        let direction = match dir.as_number().ok_or_else(illegal)? as i32 {
            -1 => SelectionDirection::Backward,
            1 => SelectionDirection::Forward,
            _ => SelectionDirection::None,
        };
        d.set_directed_selection(id, index(start)?, index(end)?, direction);
    }
    let units = |i| value.chars().take(i).map(char::len_utf16).sum::<usize>();
    let a = units(d.control_anchor(id));
    let b = units(d.control_caret(id));
    let direction = match d.control_direction(id) {
        SelectionDirection::Backward => "backward",
        SelectionDirection::Forward => "forward",
        SelectionDirection::None => "none",
    };
    drop(d);
    Ok(boa_engine::object::builtins::JsArray::from_iter(
        [
            JsValue::from(a.min(b)),
            JsValue::from(a.max(b)),
            string(direction),
        ],
        ctx,
    )
    .into())
}

// Use the same bounded order as form.elements, without consulting the
// page's live collection (its length is replaceable). Release the document
// borrow before wrapping any nodes, and never expose the array.
pub(super) fn control_snapshot(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (form, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let ids = {
        let doc = s.doc()?;
        lode_dom::forms::form_controls(&doc, form)
    };
    let items = ids
        .into_iter()
        .map(|id| super::wrap(&s, id))
        .collect::<JsResult<Vec<_>>>()?;
    let list = boa_engine::object::builtins::JsArray::from_iter(items, ctx);
    list.set_prototype_of(None, ctx)?;
    Ok(list.into())
}

// Validate a control against the actual HTML element before invoking an
// argument conversion. HTMLElement members also accept custom elements.
pub(super) fn receiver(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let obj = args.first().ok_or_else(illegal)?;
    if let Some(tag) = args.get(1).and_then(JsValue::as_string) {
        control(obj, &tag.to_std_string_lossy())?;
    } else {
        let (id, shared) = this_element(obj)?;
        if !read(&shared, id, |d| d.is_html_element(id))? {
            return Err(illegal());
        }
    }
    Ok(JsValue::undefined())
}

fn count(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (form, shared) = control(args.first().ok_or_else(illegal)?, "form")?;
    read(&shared, form, |d| {
        JsValue::from(forms::form_controls(d, form).len() as u32)
    })
}

pub(super) static BINDING: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("forms.js"),
    hooks: &[
        collection,
        owner,
        reset,
        focus,
        selection,
        super::numeric::convert,
        receiver,
        control_snapshot,
        count,
        super::layers::trust,
    ],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
) -> JsResult<()> {
    use super::lazy::{self, ENUMERABLE as RW, METHOD, READ_ONLY};
    const RO: u8 = RW | READ_ONLY;
    let input = &p.input;
    let area = &p.textarea;
    let select = &p.select;
    let option = &p.option;
    let button = &p.button;
    let form = &p.form;
    let mut surface = Vec::new();
    for (target, labels) in [
        (input, true),
        (area, true),
        (select, true),
        (option, false),
        (button, true),
    ] {
        surface.extend([(target, "disabled", RW), (target, "form", RO)]);
        if labels {
            surface.extend([(target, "name", RW), (target, "labels", RO)]);
        }
    }
    for target in [input, area, select] {
        surface.push((target, "required", RW));
    }
    for target in [input, select] {
        surface.push((target, "multiple", RW));
    }
    surface.extend([
        (input, "size", RW),
        (select, "size", RW),
        (area, "rows", RW),
        (area, "cols", RW),
        (button, "value", RW),
        (form, "name", RW),
        (form, "target", RW),
        (input, "valueAsNumber", RW),
        (input, "valueAsDate", RW),
        (input, "stepUp", METHOD),
        (input, "stepDown", METHOD),
    ]);
    for target in [button, input] {
        for key in ["formTarget", "formAction", "formMethod", "formEnctype"] {
            surface.push((target, key, RW));
        }
    }
    surface.extend([(&p.details, "open", RW), (&p.details, "name", RW)]);
    for key in [
        "inputMode",
        "enterKeyHint",
        "autocapitalize",
        "autocorrect",
        "spellcheck",
        "translate",
        "inert",
        "autofocus",
    ] {
        surface.push((&p.html_element, key, RW));
    }
    surface.extend([
        (option, "defaultSelected", RW),
        (area, "type", RO),
        (input, "alt", RW),
        (input, "src", RW),
        (select, "type", RO),
        (form, "length", RO),
        (input, "type", RW),
        (button, "type", RW),
    ]);
    for (target, multiline) in [(input, false), (area, true)] {
        surface.extend([(target, "textLength", RO), (target, "dirName", RW)]);
        if multiline {
            surface.push((target, "wrap", RW));
        }
        surface.extend([
            (target, "placeholder", RW),
            (target, "setRangeText", METHOD),
            (target, "readOnly", RW),
            (target, "select", METHOD),
            (target, "setSelectionRange", METHOD),
            (target, "selectionStart", RW),
            (target, "selectionEnd", RW),
            (target, "selectionDirection", RW),
        ]);
    }
    surface.extend([
        (&p.output, "type", RO),
        (&p.output, "value", RW),
        (&p.output, "defaultValue", RW),
        (form, "reset", METHOD),
        (&p.events.input, "getTargetRanges", METHOD),
        (&p.html_element, "focus", METHOD),
        (&p.html_element, "blur", METHOD),
        (&p.svg_element, "focus", METHOD),
        (&p.svg_element, "blur", METHOD),
        (&p.mathml_element, "focus", METHOD),
        (&p.mathml_element, "blur", METHOD),
        (form, "autocomplete", RW),
        (form, "acceptCharset", RW),
    ]);
    let ops = lazy::capture(ctx, include_str!("forms_capture.js"))?;
    lazy.defer_with(ctx, &BINDING, &surface, Some(ops))?;
    Ok(())
}
