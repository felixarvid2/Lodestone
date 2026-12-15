//! Native top-layer membership is the authority for hit testing, focus and CSS.
use super::{
    Shared,
    events::{self, Recv, Tk},
    this_element, wrap,
};
use boa_engine::{Context, JsResult, JsValue, object::builtins::JsArray};
use lode_dom::Layer;
pub(super) fn needs_default(s: &Shared, target: &Recv, ty: &str) -> JsResult<bool> {
    if !matches!(ty, "keydown" | "click" | "submit") {
        return Ok(false);
    }
    let d = s.doc()?;
    if !d.top_layer().is_empty() {
        return Ok(true);
    }
    let Recv::Key(Tk::Node(id)) = target else {
        return Ok(false);
    };
    Ok(match ty {
        "click" => d.ancestors(*id).chain([*id]).any(|n| {
            d.element(n)
                .is_some_and(|e| e.attr("popovertarget").is_some())
        }),
        "submit" => d.ancestors(*id).any(|n| d.is_element(n, "dialog")),
        _ => false,
    })
}
fn layer(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if args.is_empty() {
        let s = events::shared_of(ctx)?;
        let layers = s.doc()?.top_layer().to_vec();
        let nodes = layers
            .into_iter()
            .map(|(id, _)| wrap(&s, id))
            .collect::<JsResult<Vec<_>>>()?;
        return Ok(JsArray::from_iter(nodes, ctx).into());
    }
    let (id, s) = this_element(&args[0])?;
    if let Some(action) = args.get(1).and_then(JsValue::as_number) {
        if action == 4. {
            return Ok(s.doc()?.inert(id).into());
        }
        if s.doc()?.layer(id) == Some(Layer::Fullscreen) {
            return Ok(5.into());
        }
        let kind = match action as i32 {
            1 => Some(Layer::Modal),
            2 => Some(Layer::Auto),
            3 => Some(Layer::Manual),
            _ => None,
        };
        if !s.doc_mut()?.set_layer(id, kind) {
            return Err(s.exc("QuotaExceededError", "Top layer limit"));
        }
    }
    let value = match s.doc()?.layer(id) {
        Some(Layer::Modal) => 1,
        Some(Layer::Auto) => 2,
        Some(Layer::Manual) => 3,
        Some(Layer::Fullscreen) => 5,
        None => 0,
    };
    Ok(value.into())
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    super::platform::factory(ctx, include_str!("layers.js"), &[layer])?;
    Ok(())
}
