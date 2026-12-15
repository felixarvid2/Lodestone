//! Opaque handles shared by live Range and NodeIterator objects.
use super::{MAX_TEXT_BYTES, Shared, arg_node, illegal, this_wrapper, wrap};
use boa_engine::{Context, JsData, JsObject, JsResult, JsValue, object::builtins::JsArray};
use boa_gc::{Finalize, Trace};
use lode_dom::positions::{Position, PositionHandle};
use std::rc::Rc;

#[derive(Trace, Finalize, JsData)]
struct Handle {
    #[unsafe_ignore_trace]
    shared: Rc<Shared>,
    #[unsafe_ignore_trace]
    handle: PositionHandle,
}

pub(super) fn create(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (root, s) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    let pos = if args.get(1).is_some_and(JsValue::to_boolean) {
        Position::Iterator {
            root,
            reference: root,
            before: true,
        }
    } else {
        Position::Range([(root, 0); 2])
    };
    let handle = s
        .doc_mut()?
        .track_position(pos)
        .ok_or_else(|| s.exc("QuotaExceededError", "Too many live positions"))?;
    Ok(JsObject::from_proto_and_data(None, Handle { shared: s, handle }).into())
}

pub(super) fn access(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    let h = obj.downcast_ref::<Handle>().ok_or_else(illegal)?;
    let s = &h.shared;
    let mut doc = s.doc_mut()?;
    let pos = doc.live_position(&h.handle).ok_or_else(illegal)?;
    if args.len() > 1 {
        let id = |i: usize| arg_node(s, args.get(i).ok_or_else(illegal)?, "boundary");
        let offset = |i: usize| {
            args.get(i)
                .and_then(JsValue::as_number)
                .map(|n| n as usize)
                .ok_or_else(illegal)
        };
        match pos {
            Position::Iterator {
                reference, before, ..
            } => {
                *reference = id(1)?;
                *before = args.get(2).is_some_and(JsValue::to_boolean);
            }
            Position::Range(points) => {
                *points = [(id(1)?, offset(2)?), (id(3)?, offset(4)?)];
                doc.highlight_changed(&h.handle);
            }
        }
        return Ok(JsValue::undefined());
    }
    let pos = *pos;
    drop(doc);
    Ok(match pos {
        Position::Iterator {
            reference, before, ..
        } => JsArray::from_iter([wrap(s, reference)?, before.into()], ctx).into(),
        Position::Range([(a, x), (b, y)]) => {
            JsArray::from_iter([wrap(s, a)?, x.into(), wrap(s, b)?, y.into()], ctx).into()
        }
    })
}

pub(super) fn edit(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    let n = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_number)
            .map(|v| v as usize)
            .ok_or_else(illegal)
    };
    let text = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    if text.len() > MAX_TEXT_BYTES {
        return Err(s.exc("QuotaExceededError", "Text is too long"));
    }
    let text = text.to_std_string_lossy();
    if text.len() > MAX_TEXT_BYTES {
        return Err(s.exc("QuotaExceededError", "Text is too long"));
    }
    let mut d = s.doc_mut()?;
    if let Some(v) = args.get(5) {
        d.move_split_points(id, arg_node(&s, v, "sibling")?, n(2)?);
    }
    d.set_edited_text(id, text, n(2)?, n(3)?, n(4)?);
    Ok(JsValue::undefined())
}
pub(super) fn rects(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    let off = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_number)
            .map(|v| v as usize)
            .ok_or_else(illegal)
    };
    let span = [off(1)?, off(2)?];
    let rects = super::cssom::query(&s, |host, doc| host.text_rects(doc, id, span))?;
    Ok(JsArray::from_iter(
        rects
            .into_iter()
            .map(|r| super::cssom::new_rect(&s.protos.dom_rect, r)),
        ctx,
    )
    .into())
}

pub(super) fn selection(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    let handle = args
        .get(1)
        .and_then(JsValue::as_object)
        .and_then(|o| o.downcast_ref::<Handle>().map(|h| h.handle.clone()));
    s.doc_mut()?.select_position(handle);
    Ok(JsValue::undefined())
}

pub(super) fn highlights(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    use lode_dom::positions::HighlightRange;
    let (_, s) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    let rows = args[1..].chunks_exact(6);
    if rows.len() > 256 {
        return Err(s.exc("QuotaExceededError", "Highlight budget"));
    }
    let mut list = Vec::new();
    for row in rows {
        let name = row[0]
            .as_string()
            .ok_or_else(illegal)?
            .to_std_string_lossy();
        if name.len() > 128 {
            return Err(s.exc("QuotaExceededError", "Highlight name"));
        }
        let range = if row[1].is_null() {
            let end = |i: usize| -> JsResult<_> {
                Ok((
                    arg_node(&s, &row[i], "boundary")?,
                    row[i + 1].as_number().ok_or_else(illegal)? as usize,
                ))
            };
            HighlightRange::Fixed([end(2)?, end(4)?])
        } else {
            let obj = row[1].as_object().ok_or_else(illegal)?;
            let h = obj.downcast_ref::<Handle>().ok_or_else(illegal)?;
            if !Rc::ptr_eq(&h.shared, &s) {
                continue;
            }
            HighlightRange::Live(h.handle.clone())
        };
        list.push((std::sync::Arc::from(name), range));
    }
    s.doc_mut()?.replace_highlights(list);
    Ok(JsValue::undefined())
}

pub(super) fn caret(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use super::cssom::{CaretQuery, CaretUnit};
    let (id, s) = this_wrapper(&args[0])?;
    let request = if args.len() == 3 {
        CaretQuery::Point(
            args[1].as_number().ok_or_else(illegal)? as f32,
            args[2].as_number().ok_or_else(illegal)? as f32,
        )
    } else {
        let unit = match args[3]
            .as_string()
            .ok_or_else(illegal)?
            .to_std_string_lossy()
            .as_str()
        {
            "character" => CaretUnit::Character,
            "word" => CaretUnit::Word,
            "line" => CaretUnit::Line,
            "lineboundary" => CaretUnit::LineBoundary,
            _ => return Ok(JsValue::null()),
        };
        CaretQuery::Move(
            id,
            args[1].as_number().ok_or_else(illegal)? as usize,
            args[2].to_boolean(),
            unit,
        )
    };
    let Some((n, x)) = super::cssom::query(&s, |h, d| h.caret(d, request))? else {
        return Ok(JsValue::null());
    };
    Ok(JsArray::from_iter([wrap(&s, n)?, JsValue::from(x as f64)], ctx).into())
}
