//! Iterative copying and normalization, including deep trees and inert documents.
use super::*;
use crate::dom::node::visible_children;

fn allocate(d: &mut Document, data: NodeData) -> NodeId {
    match data {
        NodeData::Document => d.root(),
        NodeData::Element(e) => d.create_element_in(&e.name, e.namespace, e.attrs),
        NodeData::TemplateContents => d.create_template_contents(),
        NodeData::Text(t) => d.create_text(t),
        NodeData::Comment(c) => d.create_comment(c),
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => d.create_doctype(&name, &public_id, &system_id),
        NodeData::ProcessingInstruction { target, data } => {
            d.create_processing_instruction(target, data)
        }
    }
}

fn bytes(data: &NodeData) -> usize {
    match data {
        NodeData::Element(e) => {
            e.name.len()
                + e.attrs
                    .iter()
                    .map(|a| a.name.len() + a.value.len())
                    .sum::<usize>()
        }
        NodeData::Text(s) | NodeData::Comment(s) => s.len(),
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => name.len() + public_id.len() + system_id.len(),
        NodeData::ProcessingInstruction { target, data } => target.len() + data.len(),
        _ => 0,
    }
}

pub(super) fn clone_node(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    let deep = args.first().is_some_and(JsValue::to_boolean);
    let mut doc = shared.doc_mut()?;
    live(&shared, &doc, &[Some(id)])?;
    let document = is_kind(&doc, id, Kind::Document);
    let capacity = if document {
        MAX_DOC_NODES
    } else {
        MAX_DOC_NODES.saturating_sub(doc.live_count())
    };
    let mut nodes = vec![(id, None, 0)];
    let mut total = 0;
    let mut i = 0;
    while i < nodes.len() {
        let (n, _, depth) = nodes[i];
        total += bytes(doc.data(n));
        if nodes.len() > capacity || total > MAX_TEXT_BYTES {
            return Err(shared.exc("QuotaExceededError", "the copy is too large"));
        }
        if depth > MAX_TREE_DEPTH {
            return Err(shared.exc("HierarchyRequestError", "the copy is too deep"));
        }
        if deep {
            nodes.extend(doc.children(n).map(|child| (child, Some(i), depth + 1)));
        }
        i += 1;
    }
    let mut other = document.then(Document::new);
    if let Some(copy) = &mut other {
        copy.set_quirks_mode(doc.quirks_mode());
    }
    let mut ids = Vec::with_capacity(nodes.len());
    for (n, parent, _) in nodes {
        let data = doc.data(n).clone();
        let dest = other.as_mut().unwrap_or(&mut doc);
        let copy = allocate(dest, data);
        if let Some(p) = parent {
            dest.append_child(ids[p], copy)
                .map_err(|e| dom_error(&shared, e))?;
        }
        ids.push(copy);
    }
    drop(doc);
    if let Some(d) = other {
        return crate::dom::markup::inert(ctx, d);
    }
    wrap(&shared, ids[0])
}

pub(super) fn normalize(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    let mut d = shared.doc_mut()?;
    live(&shared, &d, &[Some(id)])?;
    let mut parents = vec![id];
    let mut runs = Vec::new();
    while let Some(p) = parents.pop() {
        let mut run = Vec::new();
        let mut len = 0;
        for child in visible_children(&d, p).map(Some).chain([None]) {
            if let Some(n) = child {
                if let NodeData::Text(s) = d.data(n) {
                    len += s.len();
                    if len > MAX_TEXT_BYTES {
                        return Err(shared.exc("QuotaExceededError", "normalized text is too long"));
                    }
                    run.push(n);
                    continue;
                }
                if d.element(n).is_some() {
                    parents.push(n)
                }
            }
            if run.len() > 1 || !run.is_empty() && len == 0 {
                runs.push(std::mem::take(&mut run))
            }
            run.clear();
            len = 0;
        }
    }
    for run in runs {
        let mut text = String::new();
        let mut first = None;
        for &n in &run {
            if let NodeData::Text(t) = d.data(n)
                && !t.is_empty()
            {
                first.get_or_insert(n);
                text.push_str(t);
            }
        }
        if let Some(n) = first
            && let NodeData::Text(old) = d.data(n)
            && *old != text
        {
            d.set_text(n, text);
        }
        for n in run {
            if Some(n) != first {
                d.detach(n)
            }
        }
    }
    Ok(JsValue::undefined())
}
