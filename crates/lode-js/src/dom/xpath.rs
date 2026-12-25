//! XPath iterators read a document revision independently of mutation observers.
use super::{
    MAX_DOC_NODES, Protos, illegal,
    lazy::{Binding, HIDDEN, Lazy, METHOD},
    node::{parent, visible_children},
    this_wrapper, wrap,
};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use lode_dom::{Document, ElementData, Namespace, NodeData, NodeId};
use std::collections::HashSet;
fn revision(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    Ok((s.doc()?.tree_revision() as f64).into())
}

/// The node after `id` in the document order of the tree under `top`, without its content if
/// `skip`.
fn following(d: &Document, top: NodeId, mut id: NodeId, skip: bool) -> Option<NodeId> {
    if !skip && let Some(child) = visible_children(d, id).next() {
        return Some(child);
    }
    while id != top {
        if let Some(next) = d.node(id).next_sibling() {
            return Some(next);
        }
        id = parent(d, id)?;
    }
    None
}

/// Whether `name`, or what is after its last colon, is `wanted` in any case.
fn is_named(name: &str, wanted: &str) -> bool {
    let (name, wanted) = (name.as_bytes(), wanted.as_bytes());
    let Some(before) = name.len().checked_sub(wanted.len()) else {
        return false;
    };
    name[before..].eq_ignore_ascii_case(wanted)
        && (before == 0 || name[before - 1] == b':' && !wanted.contains(&b':'))
}

/// The attribute `name` of `e` in no namespace, in any case on an HTML element if `html`.
fn value_of<'e>(e: &'e ElementData, name: &str, html: bool) -> Option<&'e str> {
    let html = html && e.namespace == Namespace::Html;
    let found = e.attrs.iter().find(|a| {
        if a.namespace.is_some() || a.prefix.is_some() || a.name == "xmlns" {
            false
        } else if html {
            a.name.eq_ignore_ascii_case(name)
        } else {
            a.name == name
        }
    });
    found.map(|a| a.value.as_str())
}

/// A predicate that asks for the value of an attribute.
struct Quick {
    how: fn(&str, &str) -> bool,
    attr: String,
    text: String,
    html: bool,
}

impl Quick {
    fn from_args(args: &[JsValue]) -> JsResult<Option<Self>> {
        let [how, attr, text, html] = args else {
            return Ok(None);
        };
        let string = |v: &JsValue| {
            let v = v.as_string().ok_or_else(illegal)?;
            JsResult::Ok(v.to_std_string_lossy())
        };
        Ok(Some(Quick {
            how: match &*string(how)? {
                "has" => |_, _| true,
                "=" => |value, text| value == text,
                "contains" => |value, text| value.contains(text),
                "starts-with" => |value, text| value.starts_with(text),
                _ => return Err(illegal()),
            },
            attr: string(attr)?,
            text: string(text)?,
            html: html.to_boolean(),
        }))
    }

    fn holds(&self, d: &Document, n: NodeId) -> bool {
        d.element(n)
            .and_then(|e| value_of(e, &self.attr, self.html))
            .is_some_and(|value| (self.how)(value, &self.text))
    }
}

/// `walk(node, axis, kind, name)`: the nodes on `axis` of `node` that have the `nodeType` `kind`
/// (0 for any but a doctype). With a `name` also the elements only that may have it: in any case
/// and with any prefix; the caller looks closer. At the end, how many nodes were
/// visited, below zero if all it found are HTML elements of just that name. With `how, attribute,
/// text, html` after it, only the elements for whose attribute that holds (see [`Quick`]).
fn walk(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let [node, axis, kind, name, quick @ ..] = args else {
        return Err(illegal());
    };
    let quick = Quick::from_args(quick)?;
    let axis = axis.as_string().ok_or_else(illegal)?.to_std_string_lossy();
    let kind = kind.to_u32(ctx)?;
    let name = name.as_string().map(|n| n.to_std_string_lossy());
    let (id, shared) = this_wrapper(node)?;
    let mut found = Vec::new();
    let mut visited = 0i32;
    let mut plain = name.is_some();
    {
        let d = shared.doc()?;
        if d.get(id).is_none() {
            return Err(shared.stale());
        }
        let mut add = |n: NodeId| {
            visited += 1;
            let wanted = match d.data(n) {
                NodeData::Element(e) => {
                    matches!(kind, 0 | 1)
                        && name.as_ref().is_none_or(|name| {
                            let is = is_named(&e.name, name);
                            plain &= !is || e.namespace == Namespace::Html && !e.name.contains(':');
                            is
                        })
                }
                NodeData::Text(_) => matches!(kind, 0 | 3),
                NodeData::ProcessingInstruction { .. } => matches!(kind, 0 | 7),
                NodeData::Comment(_) => matches!(kind, 0 | 8),
                NodeData::Doctype { .. } => false,
                NodeData::Document | NodeData::TemplateContents | NodeData::ShadowRoot(_) => {
                    kind == 0
                }
            };
            if wanted && quick.as_ref().is_none_or(|q| q.holds(&d, n)) {
                found.push(n);
            }
        };
        let up = |from: Option<NodeId>| std::iter::successors(from, |&n| parent(&d, n));
        match &*axis {
            "self" => add(id),
            "parent" => parent(&d, id).into_iter().for_each(add),
            "ancestor" => up(parent(&d, id)).for_each(add),
            "ancestor-or-self" => up(Some(id)).for_each(add),
            "child" => visible_children(&d, id).for_each(add),
            "following-sibling" if parent(&d, id).is_some() => {
                std::iter::successors(d.node(id).next_sibling(), |&n| d.node(n).next_sibling())
                    .for_each(add);
            }
            "preceding-sibling" if parent(&d, id).is_some() => {
                std::iter::successors(d.node(id).prev_sibling(), |&n| d.node(n).prev_sibling())
                    .filter(|&n| !d.data(n).is_tree_root())
                    .for_each(add);
            }
            "descendant" | "descendant-or-self" => {
                if axis != "descendant" {
                    add(id);
                }
                std::iter::successors(following(&d, id, id, false), |&n| {
                    following(&d, id, n, false)
                })
                .for_each(add);
            }
            "following" => {
                let top = up(Some(id)).last().unwrap_or(id);
                std::iter::successors(following(&d, top, id, true), |&n| {
                    following(&d, top, n, false)
                })
                .for_each(add);
            }
            "preceding" => {
                let above: HashSet<NodeId> = up(Some(id)).collect();
                let top = up(Some(id)).last().unwrap_or(id);
                std::iter::successors(Some(top), |&n| following(&d, top, n, false))
                    .take_while(|&n| n != id)
                    .filter(|n| !above.contains(n))
                    .for_each(add);
                found.reverse();
            }
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(found.len() + 1);
    for id in found {
        out.push(wrap(&shared, id)?);
    }
    out.push(if plain { -visited } else { visited }.into());
    Ok(JsArray::from_iter(out, ctx).into())
}

/// `attribute(element, name, html)`: the value of the attribute `name` in no namespace, in any
/// case on an HTML element if `html`, or `null`.
fn attribute(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let [element, name, html] = args else {
        return Err(illegal());
    };
    let name = name.as_string().ok_or_else(illegal)?.to_std_string_lossy();
    let (id, shared) = this_wrapper(element)?;
    let d = shared.doc()?;
    let e = d.element(id).ok_or_else(|| shared.stale())?;
    let found = value_of(e, &name, html.to_boolean());
    Ok(found.map_or(JsValue::null(), |value| JsString::from(value).into()))
}

/// `arrange(nodes)`: each of `nodes` once, in document order; `null` if they are not all nodes of
/// one tree (attributes are not).
fn arrange(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let nodes = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let len = nodes
        .get(boa_engine::js_string!("length"), ctx)?
        .to_u32(ctx)?;
    let mut set = HashSet::new();
    let mut tree = None;
    for i in 0..len.min(MAX_DOC_NODES as u32) {
        let node = nodes.get(i, ctx)?;
        let Ok((id, shared)) = this_wrapper(&node) else {
            return Ok(JsValue::null());
        };
        if tree.get_or_insert_with(|| shared.clone()).map.as_ptr() != shared.map.as_ptr() {
            return Ok(JsValue::null());
        }
        set.insert(id);
    }
    let Some(shared) = tree else {
        return Ok(JsArray::from_iter([], ctx).into());
    };
    let mut out = Vec::with_capacity(set.len());
    {
        let d = shared.doc()?;
        if set.iter().any(|&id| d.get(id).is_none()) {
            return Err(shared.stale());
        }
        // The nearest node that holds them all.
        let mut above: Option<Vec<NodeId>> = None;
        for &id in &set {
            let up: Vec<NodeId> = std::iter::successors(Some(id), |&n| parent(&d, n)).collect();
            above = Some(match above {
                None => up,
                Some(old) => {
                    let same = (old.iter().rev().zip(up.iter().rev()))
                        .take_while(|(a, b)| a == b)
                        .count();
                    if same == 0 {
                        return Ok(JsValue::null());
                    }
                    old[old.len() - same..].to_vec()
                }
            });
        }
        let top = above.and_then(|a| a.first().copied());
        let mut next = top;
        while let (Some(id), Some(top)) = (next, top) {
            if set.contains(&id) {
                out.push(id);
                if out.len() == set.len() {
                    break;
                }
            }
            next = following(&d, top, id, false);
        }
    }
    let out = out
        .into_iter()
        .map(|id| wrap(&shared, id))
        .collect::<JsResult<Vec<_>>>()?;
    Ok(JsArray::from_iter(out, ctx).into())
}
pub(super) static BINDING: Binding = Binding {
    source: include_str!("xpath.js"),
    hooks: &[revision, walk, arrange, attribute],
};
// Capture the final document and XML accessors, including those installed by
// custom elements. Pass XPath the walker operations and the private Attr cache.
// Ordinary child and sibling steps need not install NamedNodeMap.
const CAPTURE: &str = include_str!("xpath_capture.js");

pub(super) fn install(ctx: &mut Context, lazy: &Lazy, p: &Protos, nodes: JsValue) -> JsResult<()> {
    let g = ctx.global_object();
    let captured = super::lazy::capture(ctx, CAPTURE)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(
            &JsValue::undefined(),
            &[
                nodes,
                p.attributes.captured.clone(),
                p.attributes.ensure.clone().into(),
            ],
            ctx,
        )?;
    lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&g, "XPathResult", HIDDEN),
            (&g, "XPathExpression", HIDDEN),
            (&g, "XPathEvaluator", HIDDEN),
            (&p.document, "evaluate", METHOD),
            (&p.document, "createExpression", METHOD),
            (&p.document, "createNSResolver", METHOD),
        ],
        Some(captured),
    )?;
    Ok(())
}

#[cfg(test)]
#[test]
fn names_in_any_case_and_with_any_prefix() {
    for name in [
        "div", "a:div", "a:b:DIV", ":", "a:", "", "é:div", "xdiv", "di",
    ] {
        for wanted in ["div", "DIV", "a:div", "b:div", "", ":", "é", "iv"] {
            let local = name.rsplit(':').next().unwrap();
            let is = local.eq_ignore_ascii_case(wanted) || name.eq_ignore_ascii_case(wanted);
            assert_eq!(is_named(name, wanted), is, "{name} {wanted}");
        }
    }
}
