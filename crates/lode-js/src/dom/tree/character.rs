//! CharacterData uses UTF-16 offsets even though the arena stores UTF-8.
//! Convert arguments outside the arena borrow, then resolve the receiver
//! again. A conversion can edit the text or adopt it into another document.
use super::*;
use crate::dom::{Native, accessor_with, getter, illegal, quick_function, read};
use boa_engine::{JsString, NativeFunction};

fn data(doc: &Document, id: NodeId) -> Option<&str> {
    match doc.data(id) {
        NodeData::Text(s) | NodeData::Comment(s) => Some(s),
        NodeData::ProcessingInstruction { data, .. } => Some(data),
        _ => None,
    }
}

fn character(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, s) = this_wrapper(this)?;
    if !read(&s, id, |d| data(d, id).is_some())? {
        return Err(illegal());
    }
    Ok((id, s))
}

fn text(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, s) = this_wrapper(this)?;
    if !read(&s, id, |d| matches!(d.data(id), NodeData::Text(_)))? {
        return Err(illegal());
    }
    Ok((id, s))
}

fn node_value(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    if let Some(attr) = crate::dom::traversal::AttrNode::from_value(this) {
        return Ok(JsString::from(attr.value()?).into());
    }
    let (id, s) = this_wrapper(this)?;
    read(&s, id, |d| {
        data(d, id).map_or_else(JsValue::null, |v| JsString::from(v).into())
    })
}

fn too_long(s: &Shared) -> boa_engine::JsError {
    s.exc("QuotaExceededError", "The text is too long")
}

fn set_value(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(attr) = crate::dom::traversal::AttrNode::from_value(this) {
        return attr.set_nullable(this, args, ctx);
    }
    let (id, s) = this_wrapper(this)?;
    if read(&s, id, |d| data(d, id).is_some())? {
        return set_text_content(this, args, ctx);
    }
    Ok(JsValue::undefined())
}

pub(super) fn text_argument(s: &Shared, args: &[JsValue], ctx: &mut Context) -> JsResult<String> {
    let v = match args.first() {
        None => JsString::default(),
        Some(v) if v.is_null_or_undefined() => JsString::default(),
        Some(v) => v.to_string(ctx)?,
    };
    to_text(s, v)
}

pub(super) fn initial_data(s: &Shared, args: &[JsValue], ctx: &mut Context) -> JsResult<String> {
    required(args, 1)?;
    to_text(s, args[0].to_string(ctx)?)
}

fn to_text(s: &Shared, v: JsString) -> JsResult<String> {
    if v.len() > MAX_TEXT_BYTES {
        return Err(too_long(s));
    }
    Ok(v.to_std_string_lossy())
}

fn check_offset(s: &Shared, at: usize, len: usize) -> JsResult<()> {
    if at > len {
        return Err(s.exc("IndexSizeError", "Offset is past the end"));
    }
    Ok(())
}

fn required(args: &[JsValue], n: usize) -> JsResult<()> {
    if args.len() < n {
        return Err(type_error("missing required argument"));
    }
    Ok(())
}

fn substring(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    character(this)?;
    required(args, 2)?;
    let offset = args[0].to_u32(ctx)? as usize;
    let count = args[1].to_u32(ctx)? as usize;
    let (id, s) = character(this)?;
    let doc = s.doc()?;
    let value = JsString::from(data(&doc, id).ok_or_else(illegal)?);
    check_offset(&s, offset, value.len())?;
    Ok(value
        .slice(offset, offset.saturating_add(count).min(value.len()))
        .into())
}

#[derive(Clone, Copy)]
enum Change {
    Append,
    Insert,
    Delete,
    Replace,
}

fn change(this: &JsValue, args: &[JsValue], ctx: &mut Context, op: Change) -> JsResult<JsValue> {
    character(this)?;
    required(
        args,
        match op {
            Change::Append => 1,
            Change::Insert | Change::Delete => 2,
            Change::Replace => 3,
        },
    )?;
    let at = match op {
        Change::Append => None,
        _ => Some(args[0].to_u32(ctx)? as usize),
    };
    let count = match op {
        Change::Delete | Change::Replace => args[1].to_u32(ctx)? as usize,
        _ => 0,
    };
    let piece = match op {
        Change::Append => args[0].to_string(ctx)?,
        Change::Insert => args[1].to_string(ctx)?,
        Change::Replace => args[2].to_string(ctx)?,
        Change::Delete => JsString::default(),
    };

    let (id, s) = character(this)?;
    let mut doc = s.doc_mut()?;
    let old = data(&doc, id).ok_or_else(illegal)?;
    let len = old.encode_utf16().count();
    let at = at.unwrap_or(len);
    check_offset(&s, at, len)?;
    let count = count.min(len - at);
    if (len - count).saturating_add(piece.len()) > MAX_TEXT_BYTES {
        return Err(too_long(&s));
    }
    // Decode the joined sequence once so adjacent surrogate halves can pair.
    let units = old
        .encode_utf16()
        .take(at)
        .chain(piece.iter())
        .chain(old.encode_utf16().skip(at + count));
    let mut value = String::new();
    for c in char::decode_utf16(units) {
        value.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
        check_text_size(&s, &value)?;
    }
    doc.set_edited_text(id, value, at, count, piece.len());
    Ok(JsValue::undefined())
}

fn whole_text(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (mut id, s) = text(this)?;
    let doc = s.doc()?;
    while let Some(prev) = doc.node(id).prev_sibling() {
        if !matches!(doc.data(prev), NodeData::Text(_)) {
            break;
        }
        id = prev;
    }
    let mut result = String::new();
    let mut len = 0usize;
    while let NodeData::Text(part) = doc.data(id) {
        len = len.saturating_add(part.encode_utf16().count());
        if len > MAX_TEXT_BYTES {
            return Err(too_long(&s));
        }
        result.push_str(part);
        let Some(next) = doc.node(id).next_sibling() else {
            break;
        };
        id = next;
    }
    Ok(JsString::from(result).into())
}

fn split(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    text(this)?;
    required(args, 1)?;
    let offset = args[0].to_u32(ctx)? as usize;
    let (id, s) = text(this)?;
    let mut doc = s.doc_mut()?;
    let old = JsString::from(data(&doc, id).ok_or_else(illegal)?);
    check_offset(&s, offset, old.len())?;
    check_node_cap(&s, &doc)?;
    let head = old.slice(0, offset).to_std_string_lossy();
    let tail = old.slice(offset, old.len()).to_std_string_lossy();
    check_text_size(&s, &head)?;
    check_text_size(&s, &tail)?;
    let parent = doc.node(id).parent();
    let next = doc.node(id).next_sibling();
    if let Some(parent) = parent {
        // Both halves are text leaves. Validate the sibling position
        // before consuming a node slot or changing any live range.
        validate(&doc, parent, id, next, false).map_err(|e| fail(&s, e))?;
    }
    let sibling = if doc.is_cdata_section(id) {
        doc.create_cdata_section(tail)
    } else {
        doc.create_text(tail)
    };
    if let Some(parent) = parent {
        doc.insert_before(parent, sibling, next)
            .map_err(|e| dom_error(&s, e))?;
        s.scripts.borrow_mut().inserted(&doc, parent, sibling);
        doc.move_split_points(id, sibling, offset);
    }
    doc.set_edited_text(id, head, offset, old.len() - offset, 0);
    drop(doc);
    wrap(&s, sibling)
}

/// An accessor of a node's text, which is read without a script context where the node has one.
fn data_accessor(b: &mut Builder<'_>, name: &'static str, get: Native, set: Native) {
    let get = quick_function(
        NativeFunction::from_fn_ptr(get),
        |node, doc, reply| match doc.data(node.id) {
            NodeData::Text(text) | NodeData::Comment(text) => reply.text(text),
            _ => None,
        },
    );
    accessor_with(b, name, get, set);
}

pub(super) fn node_members(b: &mut Builder<'_>) {
    data_accessor(b, "nodeValue", node_value, set_value);
}

pub(in crate::dom) fn members(b: &mut Builder<'_>) {
    data_accessor(
        b,
        "data",
        |this, args, ctx| {
            character(this)?;
            node_value(this, args, ctx)
        },
        |this, args, ctx| {
            character(this)?;
            set_value(this, args, ctx)
        },
    );
    getter(b, "length", |this, _, _| {
        let (id, s) = character(this)?;
        let doc = s.doc()?;
        Ok(data(&doc, id)
            .ok_or_else(illegal)?
            .encode_utf16()
            .count()
            .into())
    });
    method(b, "substringData", 2, substring);
    method(b, "appendData", 1, |t, a, c| {
        change(t, a, c, Change::Append)
    });
    method(b, "insertData", 2, |t, a, c| {
        change(t, a, c, Change::Insert)
    });
    method(b, "deleteData", 2, |t, a, c| {
        change(t, a, c, Change::Delete)
    });
    method(b, "replaceData", 3, |t, a, c| {
        change(t, a, c, Change::Replace)
    });
}

pub(in crate::dom) fn text_members(b: &mut Builder<'_>) {
    getter(b, "wholeText", whole_text);
    method(b, "splitText", 1, split);
}

/// `ProcessingInstruction.prototype`. No instruction applies a style sheet through `sheet`.
pub(in crate::dom) fn instruction_members(b: &mut Builder<'_>) {
    super::instruction::members(b);
    getter(b, "target", |this, _, _| {
        let (id, s) = this_wrapper(this)?;
        let target = read(&s, id, |d| match d.data(id) {
            NodeData::ProcessingInstruction { target, .. } => Some(JsString::from(target.as_str())),
            _ => None,
        })?;
        target.map(JsValue::from).ok_or_else(illegal)
    });
    getter(b, "sheet", |this, _, _| {
        let (id, s) = this_wrapper(this)?;
        if !read(&s, id, |d| {
            matches!(d.data(id), NodeData::ProcessingInstruction { .. })
        })? {
            return Err(illegal());
        }
        Ok(JsValue::null())
    });
}
