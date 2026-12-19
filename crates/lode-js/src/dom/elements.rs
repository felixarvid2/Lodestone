//! Named control access can be the first use of the collection binding.
//! Keep the small prototype interceptors and the initial descriptors eager.
//! The private collection classes and their maps are per-realm and lazy.
use super::{Protos, lazy};
use boa_engine::{Context, JsResult, JsValue, js_string};

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("elements.js"),
    hooks: &[
        super::forms::collection,
        super::forms::receiver,
        super::collections::alias,
        super::tree::options::indexed,
        super::collections::radio::value,
    ],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy, p: &Protos) -> JsResult<()> {
    use lazy::{ENUMERABLE as RW, HIDDEN, METHOD, READ_ONLY};
    const RO: u8 = RW | READ_ONLY;
    let captured = lazy::capture(ctx, include_str!("elements_capture.js"))?;
    let connect = captured
        .as_object()
        .ok_or_else(super::illegal)?
        .get(js_string!("connect"), ctx)?
        .as_callable()
        .ok_or_else(super::illegal)?;
    let global = ctx.global_object();
    let extra = &p.extra_html;
    let ensure = lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&p.select, "options", RO),
            (&p.form, "elements", RO),
            (&p.select, "selectedOptions", RO),
            (&extra["datalist"], "options", RO),
            (&global, "HTMLOptionsCollection", HIDDEN),
            (&global, "RadioNodeList", HIDDEN),
            (&global, "HTMLFormControlsCollection", HIDDEN),
            (&p.select, "item", RW | METHOD),
            (&p.select, "namedItem", RW | METHOD),
            (&extra["optgroup"], "label", RW),
            (&extra["optgroup"], "disabled", RW),
            (&global, "Option", HIDDEN),
            (&extra["time"], "dateTime", RW),
            (&extra["data"], "value", RW),
            (&extra["progress"], "labels", RO),
            (&extra["meter"], "labels", RO),
            (&extra["progress"], "max", RW),
            (&extra["progress"], "value", RW),
            (&extra["progress"], "position", RO),
            (&extra["meter"], "min", RW),
            (&extra["meter"], "max", RW),
            (&extra["meter"], "low", RW),
            (&extra["meter"], "high", RW),
            (&extra["meter"], "optimum", RW),
            (&extra["meter"], "value", RW),
        ],
        Some(captured),
    )?;
    connect.call(&JsValue::undefined(), &[ensure.into()], ctx)?;
    Ok(())
}
