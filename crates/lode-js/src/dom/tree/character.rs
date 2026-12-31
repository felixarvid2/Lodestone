//! CharacterData uses UTF-16 offsets and DOMStrings. The arena stores the UTF-8 view layout
//! needs, with U+FFFD for an unpaired surrogate; a side table in [`Document`] holds the exact
//! UTF-16 code units of nodes that have one, so script can split and join surrogate halves.
//! Convert arguments outside the arena borrow, then resolve the receiver
//! again. A conversion can edit the text or adopt it into another document.
use super::*;
use crate::dom::{Native, accessor_with, getter, illegal, quick_function, read};
use boa_engine::{JsString, NativeFunction};

/// A character-data value: the lossy UTF-8 view kept in the arena, and the exact UTF-16 code
/// units when the text has unpaired surrogates.
pub(in crate::dom) struct DomText {
    pub(in crate::dom) view: String,
    pub(in crate::dom) units: Option<Vec<u16>>,
}

impl DomText {
    pub(in crate::dom) fn from_js(value: &JsString) -> Self {
        match value.to_std_string() {
            Ok(view) => Self { view, units: None },
            Err(_) => {
                let units = value.to_vec();
                let view = String::from_utf16_lossy(&units);
                Self {
                    view,
                    units: Some(units),
                }
            }
        }
    }

    pub(in crate::dom) fn from_units(units: Vec<u16>) -> Self {
        let mut view = String::with_capacity(units.len());
        let mut lone = false;
        for part in char::decode_utf16(units.iter().copied()) {
            match part {
                Ok(c) => view.push(c),
                Err(_) => {
                    lone = true;
                    view.push(char::REPLACEMENT_CHARACTER);
                }
            }
        }
        Self {
            view,
            units: lone.then_some(units),
        }
    }

    pub(in crate::dom) fn is_empty(&self) -> bool {
        self.view.is_empty()
    }
}

/// Creates a text node holding `text`, keeping unpaired surrogates.
pub(in crate::dom) fn create_text(d: &mut Document, text: DomText) -> NodeId {
    match text.units {
        Some(units) => d.create_text_utf16(&units),
        None => d.create_text(text.view),
    }
}

/// Creates a CDATA section holding `text`, keeping unpaired surrogates.
pub(in crate::dom) fn create_cdata(d: &mut Document, text: DomText) -> NodeId {
    match text.units {
        Some(units) => d.create_cdata_section_utf16(&units),
        None => d.create_cdata_section(text.view),
    }
}

/// Creates a comment node holding `text`, keeping unpaired surrogates.
pub(in crate::dom) fn create_comment(d: &mut Document, text: DomText) -> NodeId {
    match text.units {
        Some(units) => d.create_comment_utf16(&units),
        None => d.create_comment(text.view),
    }
}

/// Creates a processing instruction with `data`, keeping unpaired surrogates.
pub(in crate::dom) fn create_instruction(
    d: &mut Document,
    target: String,
    data: DomText,
) -> NodeId {
    match data.units {
        Some(units) => d.create_processing_instruction_utf16(target, &units),
        None => d.create_processing_instruction(target, data.view),
    }
}

/// Replaces the character data of `id` with `text`, keeping unpaired surrogates.
pub(in crate::dom) fn set_text(
    d: &mut Document,
    id: NodeId,
    text: DomText,
    offset: usize,
    count: usize,
    added: usize,
) -> bool {
    match text.units {
        Some(units) => d.set_text_utf16(id, &units, offset, count, added),
        None => d.set_edited_text(id, text.view, offset, count, added),
    }
}

fn data(doc: &Document, id: NodeId) -> Option<&str> {
    match doc.data(id) {
        NodeData::Text(s) | NodeData::Comment(s) => Some(s),
        NodeData::ProcessingInstruction { data, .. } => Some(data),
        _ => None,
    }
}

/// The character data of `id` as script sees it, unpaired surrogates included.
pub(in crate::dom) fn data_js(doc: &Document, id: NodeId) -> Option<JsString> {
    if let Some(units) = doc.data_utf16(id) {
        return Some(JsString::from(units));
    }
    data(doc, id).map(JsString::from)
}

/// The exact UTF-16 code units of the character data of `id`.
pub(in crate::dom) fn data_units(doc: &Document, id: NodeId) -> Option<Vec<u16>> {
    if let Some(units) = doc.data_utf16(id) {
        return Some(units.to_vec());
    }
    data(doc, id).map(|s| s.encode_utf16().collect())
}

/// The UTF-16 length of the character data of `id`.
pub(in crate::dom) fn data_len(doc: &Document, id: NodeId) -> Option<usize> {
    if let Some(units) = doc.data_utf16(id) {
        return Some(units.len());
    }
    data(doc, id).map(|s| s.encode_utf16().count())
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
        data_js(d, id).map_or_else(JsValue::null, JsValue::from)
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

/// `CharacterData.data = value`.
fn set_data(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    character(this)?;
    let (_, shared) = this_wrapper(this)?;
    let text = data_argument(&shared, args, ctx)?;
    let (id, s) = character(this)?;
    check_text_size(&s, &text.view)?;
    let mut doc = s.doc_mut()?;
    live(&s, &doc, &[Some(id)])?;
    if !set_text(&mut doc, id, text, 0, usize::MAX, 0) {
        return Err(illegal());
    }
    Ok(JsValue::undefined())
}

pub(in crate::dom) fn text_argument(
    s: &Shared,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<DomText> {
    let v = match args.first() {
        None => JsString::default(),
        Some(v) if v.is_null_or_undefined() => JsString::default(),
        Some(v) => v.to_string(ctx)?,
    };
    to_text(s, v)
}

/// `CharacterData.data = value`: `[LegacyNullToEmptyString] DOMString`, so `null` is empty
/// while `undefined` is the string `"undefined"` (DOM §4.10).
fn data_argument(s: &Shared, args: &[JsValue], ctx: &mut Context) -> JsResult<DomText> {
    let v = match args.first() {
        None => JsString::default(),
        Some(v) if v.is_null() => JsString::default(),
        Some(v) => v.to_string(ctx)?,
    };
    to_text(s, v)
}

pub(in crate::dom) fn initial_data(
    s: &Shared,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<DomText> {
    required(args, 1)?;
    to_text(s, args[0].to_string(ctx)?)
}

/// A required DOMString argument at `at`, keeping unpaired surrogates.
pub(in crate::dom) fn required_text(
    s: &Shared,
    args: &[JsValue],
    at: usize,
    ctx: &mut Context,
) -> JsResult<DomText> {
    required(args, at + 1)?;
    to_text(s, args[at].to_string(ctx)?)
}

fn to_text(s: &Shared, v: JsString) -> JsResult<DomText> {
    if v.len() > MAX_TEXT_BYTES {
        return Err(too_long(s));
    }
    Ok(DomText::from_js(&v))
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
    let value = data_js(&doc, id).ok_or_else(illegal)?;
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
    let old_units = data_units(&doc, id).ok_or_else(illegal)?;
    let len = old_units.len();
    let at = at.unwrap_or(len);
    check_offset(&s, at, len)?;
    let count = count.min(len - at);
    if (len - count).saturating_add(piece.len()) > MAX_TEXT_BYTES {
        return Err(too_long(&s));
    }
    let mut units = Vec::with_capacity((len - count).saturating_add(piece.len()));
    units.extend_from_slice(&old_units[..at]);
    units.extend(piece.iter());
    units.extend_from_slice(&old_units[at + count..]);
    let value = DomText::from_units(units);
    check_text_size(&s, &value.view)?;
    set_text(&mut doc, id, value, at, count, piece.len());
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
    let mut parts = Vec::new();
    let mut len = 0usize;
    while matches!(doc.data(id), NodeData::Text(_)) {
        let part = data_js(&doc, id).ok_or_else(illegal)?;
        len = len.saturating_add(part.len());
        if len > MAX_TEXT_BYTES {
            return Err(too_long(&s));
        }
        parts.push(part);
        let Some(next) = doc.node(id).next_sibling() else {
            break;
        };
        id = next;
    }
    Ok(JsString::concat_array(&parts).into())
}

fn split(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    text(this)?;
    required(args, 1)?;
    let offset = args[0].to_u32(ctx)? as usize;
    let (id, s) = text(this)?;
    let mut doc = s.doc_mut()?;
    let old = data_js(&doc, id).ok_or_else(illegal)?;
    check_offset(&s, offset, old.len())?;
    check_node_cap(&s, &doc)?;
    let head = DomText::from_js(&old.slice(0, offset));
    let tail = DomText::from_js(&old.slice(offset, old.len()));
    check_text_size(&s, &head.view)?;
    check_text_size(&s, &tail.view)?;
    let parent = doc.node(id).parent();
    let next = doc.node(id).next_sibling();
    if let Some(parent) = parent {
        // Both halves are text leaves. Validate the sibling position
        // before consuming a node slot or changing any live range.
        validate(&doc, parent, id, next, false).map_err(|e| fail(&s, e))?;
    }
    let sibling = if doc.is_cdata_section(id) {
        create_cdata(&mut doc, tail)
    } else {
        create_text(&mut doc, tail)
    };
    if let Some(parent) = parent {
        doc.insert_before(parent, sibling, next)
            .map_err(|e| dom_error(&s, e))?;
        s.scripts.borrow_mut().inserted(&doc, parent, sibling);
        doc.move_split_points(id, sibling, offset);
    }
    set_text(&mut doc, id, head, offset, old.len() - offset, 0);
    drop(doc);
    wrap(&s, sibling)
}

/// An accessor of a node's text, which is read without a script context where the node has one.
fn data_accessor(b: &mut Builder<'_>, name: &'static str, get: Native, set: Native) {
    let get = quick_function(NativeFunction::from_fn_ptr(get), |node, doc, reply| {
        // The quick path has no context to build a JsString from UTF-16 units.
        if doc.data_utf16(node.id).is_some() {
            return None;
        }
        match doc.data(node.id) {
            NodeData::Text(text) | NodeData::Comment(text) => reply.text(text),
            _ => None,
        }
    });
    accessor_with(b, name, get, set);
}

pub(in crate::dom) fn node_members(b: &mut Builder<'_>) {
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
        set_data,
    );
    getter(b, "length", |this, _, _| {
        let (id, s) = character(this)?;
        let doc = s.doc()?;
        Ok(data_len(&doc, id).ok_or_else(illegal)?.into())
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
