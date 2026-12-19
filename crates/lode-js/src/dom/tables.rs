//! Positions use one traversal in the same order as the live collection.
//! Only wrappers and numbers leave the document, never a borrow.
use super::{Protos, collections::HtmlList, illegal, lazy, this_element};
use boa_engine::{Context, JsResult, JsValue};

fn index(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = shared.doc()?;
    let position = |items: Vec<_>| {
        items
            .into_iter()
            .position(|v| v == id)
            .map_or(-1, |i| i as i32)
    };
    let Some(parent) = doc.node(id).parent() else {
        return Ok((-1).into());
    };
    let has = |el, tag: &str| doc.is_html_element(el) && doc.is_element(el, tag);
    let section = has(parent, "thead") || has(parent, "tbody") || has(parent, "tfoot");
    let result = match args.get(1).and_then(JsValue::as_number) {
        Some(3.) if section => {
            let Some(table) = doc.node(parent).parent().filter(|&n| has(n, "table")) else {
                return Ok((-1).into());
            };
            position(HtmlList::Rows.ids(&doc, table))
        }
        Some(3. | 4.) if has(parent, "table") => position(HtmlList::Rows.ids(&doc, parent)),
        Some(4.) if section => position(HtmlList::Section.ids(&doc, parent)),
        Some(6.) if has(parent, "tr") => position(HtmlList::Cells.ids(&doc, parent)),
        _ => -1,
    };
    Ok(result.into())
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("tables.js"),
    hooks: &[super::forms::collection, super::custom::name, index],
};
pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy, p: &Protos) -> JsResult<()> {
    use lazy::{ENUMERABLE as RW, METHOD, READ_ONLY};
    const RO: u8 = RW | READ_ONLY;
    const FN: u8 = RW | METHOD;
    let table = &p.extra_html["table"];
    let section = &p.extra_html["tbody"];
    let row = &p.extra_html["tr"];
    let cell = &p.extra_html["td"];
    let ops = lazy::capture(ctx, include_str!("tables_capture.js"))?;
    lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (table, "align", RW),
            (table, "bgColor", RW),
            (table, "cellPadding", RW),
            (table, "cellSpacing", RW),
            (section, "align", RW),
            (section, "vAlign", RW),
            (row, "align", RW),
            (row, "vAlign", RW),
            (row, "bgColor", RW),
            (cell, "align", RW),
            (cell, "vAlign", RW),
            (cell, "bgColor", RW),
            (table, "rows", RO),
            (section, "rows", RO),
            (table, "tBodies", RO),
            (row, "cells", RO),
            (table, "caption", RW),
            (table, "createCaption", FN),
            (table, "deleteCaption", FN),
            (table, "tHead", RW),
            (table, "createTHead", FN),
            (table, "deleteTHead", FN),
            (table, "tFoot", RW),
            (table, "createTFoot", FN),
            (table, "deleteTFoot", FN),
            (table, "createTBody", FN),
            (row, "rowIndex", RO),
            (row, "sectionRowIndex", RO),
            (cell, "cellIndex", RO),
            (table, "insertRow", FN),
            (table, "deleteRow", FN),
            (section, "insertRow", FN),
            (section, "deleteRow", FN),
            (row, "insertCell", FN),
            (row, "deleteCell", FN),
            (cell, "colSpan", RW),
            (cell, "rowSpan", RW),
            (cell, "headers", RW),
            (cell, "abbr", RW),
            (cell, "scope", RW),
        ],
        Some(ops),
    )?;
    Ok(())
}
