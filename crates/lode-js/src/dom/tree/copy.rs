//! Iterative copying and normalization, including deep trees and inert documents.
use super::*;
use crate::dom::{
    node::visible_children,
    traversal::{AttrNode, copy_attribute},
};

fn allocate(
    d: &mut Document,
    data: NodeData,
    namespace: Option<&str>,
    cdata: bool,
    utf16: Option<&[u16]>,
) -> NodeId {
    match data {
        NodeData::Document => d.root(),
        NodeData::Element(e) => match namespace {
            Some(ns) => d.create_xml_element_with_is(e.name, ns, e.attrs, e.is),
            None => d.create_element_in_with_is(e.name, e.namespace, e.attrs, e.is),
        },
        NodeData::TemplateContents => d.create_template_contents(),
        NodeData::ShadowRoot(init) => d.create_shadow_root(init),
        NodeData::Text(t) if cdata => match utf16 {
            Some(units) => d.create_cdata_section_utf16(units),
            None => d.create_cdata_section(t),
        },
        NodeData::Text(t) => match utf16 {
            Some(units) => d.create_text_utf16(units),
            None => d.create_text(t),
        },
        NodeData::Comment(c) => match utf16 {
            Some(units) => d.create_comment_utf16(units),
            None => d.create_comment(c),
        },
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => d.create_doctype(&name, &public_id, &system_id),
        NodeData::ProcessingInstruction { target, data } => match utf16 {
            Some(units) => d.create_processing_instruction_utf16(target, units),
            None => d.create_processing_instruction(target, data),
        },
    }
}

pub(super) fn bytes(doc: &Document, n: NodeId) -> usize {
    doc.xml_namespace(n).map_or(0, str::len)
        + match doc.data(n) {
            NodeData::Element(e) => {
                e.name.len()
                    + e.attrs
                        .iter()
                        .map(|a| {
                            a.name.len()
                                + a.value.len()
                                + a.prefix.as_deref().map_or(0, str::len)
                                + a.namespace.as_deref().map_or(0, str::len)
                        })
                        .sum::<usize>()
            }
            NodeData::Text(s) | NodeData::Comment(s) => s
                .len()
                .max(doc.data_utf16(n).map_or(0, |units| units.len() * 2)),
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } => name.len() + public_id.len() + system_id.len(),
            NodeData::ProcessingInstruction { target, data } => {
                target
                    .len()
                    .max(doc.data_utf16(n).map_or(0, |units| units.len() * 2))
                    + data.len()
            }
            _ => 0,
        }
}

/// The children a copy of `n` gets: a shadow root when it is clonable (an adopted host keeps its
/// root in any case), the others when `all`.
fn copied_children(
    d: &Document,
    n: NodeId,
    all: bool,
    adopt: bool,
) -> impl Iterator<Item = NodeId> + '_ {
    d.children(n).filter(move |&c| match d.shadow_init(c) {
        Some(init) => adopt || init.clonable,
        None => all,
    })
}

pub(super) fn clone_node(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(attr) = AttrNode::from_value(this) {
        let doc = crate::dom::node::owner_document(&attr.owner, attr.element(), ctx)?;
        return copy_attribute(&doc, this, ctx);
    }
    let (id, shared) = this_wrapper(this)?;
    let deep = args.first().is_some_and(JsValue::to_boolean);
    let mut doc = shared.doc_mut()?;
    live(&shared, &doc, &[Some(id)])?;
    if doc.shadow_init(id).is_some() {
        return Err(shared.exc("NotSupportedError", "a shadow root cannot be cloned"));
    }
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
        total += bytes(&doc, n);
        if nodes.len() > capacity || total > MAX_TEXT_BYTES {
            return Err(shared.exc("QuotaExceededError", "the copy is too large"));
        }
        if depth > MAX_TREE_DEPTH {
            return Err(shared.exc("HierarchyRequestError", "the copy is too deep"));
        }
        // A shallow copy reaches other nodes only through a shadow root, which is copied whole.
        nodes.extend(
            copied_children(&doc, n, deep || i > 0, false).map(|child| (child, Some(i), depth + 1)),
        );
        i += 1;
    }
    let mut other = document.then(Document::new);
    if let Some(copy) = &mut other {
        copy.set_quirks_mode(doc.quirks_mode());
        copy.set_limited_quirks(doc.line_height_quirk() && !doc.quirks_mode());
    }
    let mut ids = Vec::with_capacity(nodes.len());
    let mut scripts = shared.scripts.borrow_mut();
    for (n, parent, _) in nodes {
        let data = doc.data(n).clone();
        let utf16 = doc.data_utf16(n).map(|units| units.to_vec());
        let namespace = doc.xml_namespace(n).map(str::to_owned);
        let cdata = doc.is_cdata_section(n);
        let own = other.is_none();
        let dest = other.as_mut().unwrap_or(&mut doc);
        let copy = allocate(dest, data, namespace.as_deref(), cdata, utf16.as_deref());
        if own {
            scripts.copied(dest, n, copy);
        }
        if let Some(p) = parent {
            dest.graft(ids[p], copy);
        }
        ids.push(copy);
    }
    drop((doc, scripts));
    if let Some(d) = other {
        let address = crate::dom::markup::address::Address::cloned(&shared, deep);
        let value = crate::dom::markup::create_document(ctx, d, shared.xml.get())?;
        let (_, clone) = this_document(&value)?;
        clone.charset.set(shared.charset.get());
        return address.attach(value);
    }
    wrap(&shared, ids[0])
}

pub(super) fn normalize(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    if AttrNode::from_value(this).is_some() {
        return Ok(JsValue::undefined());
    }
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
                // CDATA sections are not "exclusive Text nodes": they stay, and end a run.
                if let NodeData::Text(s) = d.data(n)
                    && !d.is_cdata_section(n)
                {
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
        let mut parts: Vec<u16> = Vec::new();
        let mut first = None;
        for &n in &run {
            if let NodeData::Text(t) = d.data(n)
                && !t.is_empty()
            {
                first.get_or_insert(n);
                if let Some(units) = d.data_utf16(n) {
                    parts.extend_from_slice(units);
                } else {
                    parts.extend(t.encode_utf16());
                }
            }
        }
        let initial = first
            .and_then(|n| character::data_len(&d, n))
            .unwrap_or_default();
        if let Some(n) = first
            && let Some(old_units) = character::data_units(&d, n)
            && old_units != parts
        {
            let start = old_units.len();
            let added = parts.len().saturating_sub(start);
            let text = character::DomText::from_units(parts);
            character::set_text(&mut d, n, text, start, 0, added);
        }
        let mut at = 0;
        for &n in &run {
            if let Some(head) = first
                && n != head
            {
                d.move_merged_points(n, head, at);
            }
            if Some(n) == first {
                at = initial
            } else if let Some(len) = character::data_len(&d, n) {
                at += len;
            }
        }
        for n in run {
            if Some(n) != first {
                d.detach(n)
            }
        }
    }
    Ok(JsValue::undefined())
}

/// What an insertion below a node of `dest` takes for the argument `value`: `None` for a node that
/// is of `dest` afterwards, adopted when it was another document's (DOM "insert"). A fragment
/// stays where it is and empties, so for another document's it is the adopted children, to be
/// kept alive until they are inserted.
pub(super) fn adopt_argument(
    dest: &std::rc::Rc<Shared>,
    value: &JsValue,
    ctx: &mut Context,
) -> JsResult<Option<Vec<JsValue>>> {
    let Ok((id, source)) = this_wrapper(value) else {
        return Ok(None);
    };
    if std::rc::Rc::ptr_eq(dest, &source) {
        return Ok(None);
    }
    let children = {
        let doc = source.doc()?;
        live(&source, &doc, &[Some(id)])?;
        if is_kind(&doc, id, Kind::Document) || doc.shadow_init(id).is_some() {
            return Err(dest.exc(
                "HierarchyRequestError",
                "a document or shadow root cannot be inserted",
            ));
        }
        is_kind(&doc, id, Kind::Fragment).then(|| visible_children(&doc, id).collect::<Vec<_>>())
    };
    let root = dest.doc()?.root();
    let owner = crate::dom::wrap_inside(dest, root, ctx)?;
    let Some(children) = children else {
        transfer(&owner, std::slice::from_ref(value), ctx, true)?;
        return Ok(None);
    };
    children
        .into_iter()
        .map(|child| {
            let child = crate::dom::wrap_inside(&source, child, ctx)?;
            transfer(&owner, &[child], ctx, true)
        })
        .collect::<JsResult<Vec<_>>>()
        .map(Some)
}

/// Cross-document adoption transfers existing wrappers (including those of
/// descendants) to the destination arena. Validate the entire copy first.
pub(super) fn transfer(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    adopt: bool,
) -> JsResult<JsValue> {
    use crate::dom::{NodeWrapper, this_document};
    let (_, dest) = this_document(this)?;
    let value = args.first().ok_or_else(super::super::illegal)?;
    if !adopt && AttrNode::from_value(value).is_some() {
        return copy_attribute(this, value, ctx);
    }
    let (id, source) = this_wrapper(value)?;
    let deep = adopt || args.get(1).is_some_and(JsValue::to_boolean);
    if source.doc()?.root() == id {
        return Err(dest.exc("NotSupportedError", "A document cannot be transferred"));
    }
    if source.doc()?.shadow_init(id).is_some() {
        return Err(if adopt {
            dest.exc(
                "HierarchyRequestError",
                "A shadow root cannot leave its host",
            )
        } else {
            dest.exc("NotSupportedError", "A shadow root cannot be copied")
        });
    }
    if std::rc::Rc::ptr_eq(&dest, &source) {
        if adopt {
            source.doc_mut()?.detach(id);
            return Ok(value.clone());
        }
        return clone_node(value, &[deep.into()], ctx);
    }
    let mut from = source.doc_mut()?;
    let mut to = dest.doc_mut()?;
    live(&source, &from, &[Some(id)])?;
    let capacity = MAX_DOC_NODES.saturating_sub(to.live_count());
    let mut nodes = vec![(id, None, 0)];
    let mut i = 0;
    let mut total = 0;
    while i < nodes.len() {
        let (n, _, depth) = nodes[i];
        total += bytes(&from, n);
        if nodes.len() > capacity || total > MAX_TEXT_BYTES {
            return Err(dest.exc("QuotaExceededError", "The transferred subtree is too large"));
        }
        if depth > MAX_TREE_DEPTH {
            return Err(dest.exc("HierarchyRequestError", "The subtree is too deep"));
        }
        nodes.extend(
            copied_children(&from, n, deep || i > 0, adopt)
                .map(|child| (child, Some(i), depth + 1)),
        );
        i += 1;
    }
    if adopt && !to.can_adopt_validation(&from, nodes.iter().map(|n| n.0)) {
        return Err(dest.exc("QuotaExceededError", "Form control limit"));
    }
    let cursors = if adopt {
        source
            .cursors
            .reserve(&mut from, id, &dest, &mut to, nodes.iter().map(|n| n.0))?
    } else {
        Default::default()
    };
    let mut ids = Vec::with_capacity(nodes.len());
    for &(n, parent, _) in &nodes {
        let utf16 = from.data_utf16(n).map(|units| units.to_vec());
        let copy = allocate(
            &mut to,
            from.data(n).clone(),
            from.xml_namespace(n),
            from.is_cdata_section(n),
            utf16.as_deref(),
        );
        if let Some(p) = parent {
            to.graft(ids[p], copy);
        }
        ids.push(copy);
    }
    if adopt {
        // Both documents have been exclusively borrowed since preflight.
        let moved = nodes.iter().map(|n| n.0).zip(ids.iter().copied());
        if !to.adopt_validation(&mut from, moved) {
            return Err(dest.exc("QuotaExceededError", "Form control limit"));
        }
        from.detach(id);
        cursors.finish(&source, &dest, &mut to, &ids)?;
        for (&(old, _, _), &new) in nodes.iter().zip(&ids) {
            from.adopt_input_state(old, &mut to, new);
        }
        crate::dom::devices::selection::adopt(
            ctx,
            (&source, &mut from),
            (&dest, &mut to),
            nodes.iter().map(|n| n.0).zip(ids.iter().copied()),
        );
        // Capture the source removal while it still refers to the original
        // wrapper. Drain destination copy operations before moving any
        // registrations. Harvest only queues records, never runs callbacks.
        drop(from);
        drop(to);
        let queued = crate::dom::observer::harvest(ctx);
        let listeners: Vec<_> = (nodes.iter().zip(&ids))
            .map(|(&(old, ..), &new)| (new, crate::dom::events::take_moved(&source, old)))
            .filter(|(_, list)| !list.is_empty())
            .collect();
        let mut to = dest.doc_mut()?;
        let moved = nodes.iter().map(|n| n.0).zip(ids.iter().copied());
        for (old, new) in moved.clone() {
            source.snapshots.transfer(old, &dest, &mut to, new);
            let Some(weak) = source.map.borrow_mut().remove(&old) else {
                continue;
            };
            let Some(obj) = weak.upgrade().and_then(|cell| cell.obj.borrow().clone()) else {
                continue;
            };
            if let Some(mut w) = obj.downcast_mut::<NodeWrapper>() {
                source.release_later(&[old]);
                to.pin(new);
                if let Some(attrs) = &mut w.attributes {
                    attrs.adopt(&dest, &mut to, new);
                }
                w.id = new;
                w.shared = dest.clone();
                dest.map.borrow_mut().insert(new, weak);
            }
        }
        drop(to);
        for (node, list) in listeners {
            crate::dom::events::put_moved(&dest, node, list, ctx)?;
        }
        crate::dom::observer::adopted(ctx, &source, &dest, moved)?;
        queued?;
    } else {
        drop(to);
        drop(from);
    }
    wrap(&dest, ids[0])
}
