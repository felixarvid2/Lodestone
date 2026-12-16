//! The specialized options collection and the select itself edit the same
//! bounded list. Validate replacements before adding any padding nodes.
use super::*;
use crate::dom::{
    accessor, arg_string, forms::control, getter, illegal, node, observer, read, this_element,
};
use boa_engine::JsString;
use lode_dom::forms;

// Match forms::options, also used for selection, validity and submission.
// Text and comments consume a visit too. Only a direct HTML optgroup
// extends the scan by its children. Count up to one visit beyond the cap
// so we can distinguish a full scan from a truncated one before a write.
fn is_group(d: &Document, node: NodeId) -> bool {
    d.is_html_element(node) && d.element(node).is_some_and(|e| e.name == "optgroup")
}

fn remaining(d: &Document, select: NodeId) -> Option<usize> {
    let mut left = forms::MAX_SCAN_NODES;
    for child in d.children(select) {
        left = left.checked_sub(1)?;
        if is_group(d, child) {
            left = left.checked_sub(d.children(child).take(left + 1).count())?;
        }
    }
    Some(left)
}

fn visits(d: &Document, select: NodeId, parent: NodeId, item: NodeId) -> usize {
    if parent == select {
        if is_group(d, item) {
            return 1 + d.children(item).take(forms::MAX_SCAN_NODES).count();
        }
        return 1;
    }
    usize::from(d.node(parent).parent() == Some(select) && is_group(d, parent))
}

fn check_move(
    s: &Shared,
    d: &Document,
    select: NodeId,
    parent: NodeId,
    item: NodeId,
    padding: usize,
) -> JsResult<()> {
    // Moving an existing option or group does not need room for a second
    // copy. A nested descendant outside the scan earns no such credit.
    let old = d
        .node(item)
        .parent()
        .map_or(0, |p| visits(d, select, p, item));
    let needed = (padding + visits(d, select, parent, item)).saturating_sub(old);
    if needed > 0 && remaining(d, select).is_none_or(|left| left < needed) {
        return Err(quota(s));
    }
    Ok(())
}

fn option_or_group(v: &JsValue, group: bool) -> JsResult<()> {
    let (id, s) = this_element(v)?;
    if read(&s, id, |d| {
        d.is_html_element(id)
            && (d.is_element(id, "option") || group && d.is_element(id, "optgroup"))
    })? {
        Ok(())
    } else {
        Err(type_error("Expected an option or optgroup"))
    }
}

fn quota(s: &Shared) -> boa_engine::JsError {
    s.exc("QuotaExceededError", "Select scan limit")
}

// The new options are empty HTML elements in the select's own document.
// Keeping the operation inside a single borrow prevents partially filled
// lists from reaching custom element reactions.
fn grow(s: &Shared, d: &mut Document, id: NodeId, count: usize) -> JsResult<()> {
    if count == 0 {
        return Ok(());
    }
    if d.live_count().saturating_add(count) > MAX_DOC_NODES {
        return Err(s.exc("QuotaExceededError", "the document has too many nodes"));
    }
    if level(d, id) + 1 > MAX_TREE_DEPTH {
        return Err(s.exc("HierarchyRequestError", "the tree would become too deep"));
    }
    let previous = d.node(id).last_child();
    let start = d.observation_start();
    for _ in 0..count {
        let n = d.create_element("option", vec![]);
        d.append_child(id, n).map_err(|e| dom_error(s, e))?;
    }
    d.finish_replacement(start, id, previous, None);
    Ok(())
}

fn set_length(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    control(this, "select")?;
    let count = args.first().ok_or_else(illegal)?.to_u32(ctx)? as usize;
    let (id, s) = control(this, "select")?;
    if count > forms::MAX_SCAN_NODES {
        return Err(quota(&s));
    }
    let mut d = s.doc_mut()?;
    let list = forms::options(&d, id);
    if count == list.len() {
        return Ok(JsValue::undefined());
    }
    // On a truncated list, shrinking the visible prefix can expose
    // unseen options and leave the requested length unachievable.
    let left = remaining(&d, id).ok_or_else(|| quota(&s))?;
    if count > list.len() {
        if count - list.len() > left {
            return Err(quota(&s));
        }
        grow(&s, &mut d, id, count - list.len())?;
    } else {
        for &n in list[count..].iter().rev() {
            d.detach(n);
        }
    }
    Ok(JsValue::undefined())
}

fn set_index(this: &JsValue, at: usize, value: &JsValue) -> JsResult<()> {
    let (id, s) = control(this, "select")?;
    let mut d = s.doc_mut()?;
    let list = forms::options(&d, id);
    let old = list.get(at).copied();
    if value.is_null_or_undefined() {
        if let Some(old) = old {
            d.detach(old);
        }
        return Ok(());
    }
    drop(d);
    option_or_group(value, false)?;
    let new = arg_node(&s, value, "value")?;
    if at >= forms::MAX_SCAN_NODES {
        return Err(quota(&s));
    }
    if let Some(old) = old {
        if old != new {
            let parent = s.doc()?.node(old).parent().ok_or_else(illegal)?;
            replace(&s, parent, new, old)?;
        }
        return Ok(());
    }
    let mut d = s.doc_mut()?;
    validate(&d, id, new, None, false).map_err(|f| fail(&s, f))?;
    check_move(&s, &d, id, id, new, at - list.len())?;
    grow(&s, &mut d, id, at - list.len())?;
    d.append_child(id, new).map_err(|e| dom_error(&s, e))?;
    s.scripts.borrow_mut().inserted(&d, id, new);
    Ok(())
}

pub(in crate::dom) fn indexed(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let [select, index, value] = args else {
        return Err(illegal());
    };
    set_index(
        select,
        index.as_number().ok_or_else(illegal)? as usize,
        value,
    )?;
    observer::after_mutation(ctx)?;
    Ok(true.into())
}

fn add(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    control(this, "select")?;
    let value = args.first().ok_or_else(illegal)?;
    option_or_group(value, true)?;
    let mut index = None;
    let before = match args.get(1) {
        Some(v) if !v.is_null_or_undefined() => {
            if this_wrapper(v).is_ok() {
                let (node, shared) = this_element(v)?;
                if !read(&shared, node, |d| d.is_html_element(node))? {
                    return Err(illegal());
                }
                Some(v)
            } else {
                index = usize::try_from(v.to_i32(ctx)?).ok();
                None
            }
        }
        _ => None,
    };
    let (id, s) = control(this, "select")?;
    let new = arg_node(&s, value, "item")?;
    let d = s.doc()?;
    live(&s, &d, &[Some(new)])?;
    if d.is_inclusive_ancestor(new, id) {
        return Err(s.exc(
            "HierarchyRequestError",
            "An option cannot contain the select",
        ));
    }
    let list = forms::options(&d, id);
    let reference = match before {
        Some(v) => Some(arg_node(&s, v, "before")?),
        None => index.and_then(|i| list.get(i).copied()),
    };
    let parent = if let Some(n) = reference {
        live(&s, &d, &[Some(n)])?;
        // A template's content has an arena owner but is a separate tree.
        let mut ancestors = std::iter::successors(node::parent(&d, n), |&p| node::parent(&d, p));
        if !ancestors.any(|p| p == id) {
            return Err(s.exc("NotFoundError", "Missing option"));
        }
        node::parent(&d, n).ok_or_else(illegal)?
    } else {
        id
    };
    if reference != Some(new) {
        check_move(&s, &d, id, parent, new, 0)?;
        drop(d);
        pre_insert(&s, parent, new, reference)?;
    }
    Ok(JsValue::undefined())
}

fn remove_at(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    control(this, "select")?;
    let Some(value) = args.first() else {
        return remove(this, args, ctx);
    };
    let i = value.to_i32(ctx)?;
    let (id, s) = control(this, "select")?;
    let mut d = s.doc_mut()?;
    if let Ok(index) = usize::try_from(i)
        && let Some(&node) = forms::options(&d, id).get(index)
    {
        d.detach(node);
    }
    Ok(JsValue::undefined())
}

fn size(raw: &str) -> u32 {
    let raw = raw.trim_start_matches([' ', '\n', '\t', '\x0c', '\r']);
    let raw = raw.strip_prefix('+').unwrap_or(raw);
    let n = raw.bytes().take_while(u8::is_ascii_digit).count();
    raw[..n].parse().unwrap_or_default()
}

pub(in crate::dom) fn select_members(b: &mut Builder<'_>) {
    accessor(
        b,
        "length",
        |this, _, _| {
            let (id, s) = control(this, "select")?;
            read(&s, id, |d| forms::options(d, id).len().into())
        },
        set_length,
    );
    accessor(
        b,
        "size",
        |this, _, _| {
            let (id, s) = control(this, "select")?;
            read(&s, id, |d| {
                d.element(id)
                    .and_then(|e| e.attr("size"))
                    .map_or(0, size)
                    .into()
            })
        },
        |this, args, ctx| {
            control(this, "select")?;
            let n = args.first().ok_or_else(illegal)?.to_u32(ctx)?;
            let (id, s) = control(this, "select")?;
            node::set_named_attribute(&s, id, "size", &n.to_string())?;
            Ok(JsValue::undefined())
        },
    );
    method(b, "add", 1, add);
    method(b, "remove", 0, remove_at);
}

// HTML option text excludes scripts and collapses only ASCII whitespace.
// Skip whole subtrees without recursion or a temporary descendant array.
fn option_text(d: &Document, id: NodeId, s: &Shared) -> JsResult<JsValue> {
    let mut out = String::new();
    let mut space = false;
    let mut next = d.node(id).first_child();
    while let Some(mut n) = next {
        if let NodeData::Text(t) = d.data(n) {
            for c in t.chars() {
                if c.is_ascii_whitespace() {
                    space = !out.is_empty();
                } else {
                    if space {
                        out.push(' ');
                        space = false;
                    }
                    out.push(c);
                    check_text_size(s, &out)?;
                }
            }
        }
        if !matches!(d.data(n), NodeData::TemplateContents)
            && !d.is_element(n, "script")
            && let Some(child) = d.node(n).first_child()
        {
            next = Some(child);
            continue;
        }
        loop {
            next = d.node(n).next_sibling();
            if next.is_some() {
                break;
            }
            n = d.node(n).parent().ok_or_else(illegal)?;
            if n == id {
                break;
            }
        }
    }
    Ok(JsString::from(out).into())
}

pub(in crate::dom) fn option_members(b: &mut Builder<'_>) {
    getter(b, "index", |this, _, _| {
        let (id, s) = control(this, "option")?;
        read(&s, id, |d| {
            forms::select_of(d, id)
                .and_then(|root| forms::options(d, root).iter().position(|&n| n == id))
                .unwrap_or(0)
                .into()
        })
    });
    accessor(
        b,
        "text",
        |this, _, _| {
            let (id, s) = control(this, "option")?;
            let d = s.doc()?;
            option_text(&d, id, &s)
        },
        |this, args, ctx| {
            control(this, "option")?;
            let v = args.first().ok_or_else(illegal)?.to_string(ctx)?;
            set_text_content(this, &[v.into()], ctx)
        },
    );
    accessor(
        b,
        "label",
        |this, _, _| {
            let (id, s) = control(this, "option")?;
            let d = s.doc()?;
            match d.element(id).and_then(|e| e.attr("label")) {
                Some(label) => Ok(JsString::from(label).into()),
                None => option_text(&d, id, &s),
            }
        },
        |this, args, ctx| {
            control(this, "option")?;
            let v = arg_string(args, 0, ctx)?;
            let (id, s) = control(this, "option")?;
            node::set_named_attribute(&s, id, "label", &v)?;
            Ok(JsValue::undefined())
        },
    );
}
