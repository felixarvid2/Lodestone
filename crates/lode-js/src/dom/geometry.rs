//! CSSOM View bindings. Only primitive numbers cross the lease, and all
//! Web IDL coercions happen before taking the document borrow.
use super::{
    Native,
    cssom::{new_rect, query},
    events, illegal, this_element, wrap_opt,
};
use boa_engine::{
    Context, JsResult, JsValue, NativeFunction, Script, Source, object::builtins::JsArray,
};

fn metrics(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args.first().ok_or_else(illegal)?;
    let (node, shared) = if target.is_null() {
        (None, events::shared_of(ctx)?)
    } else {
        let (id, shared) = this_element(target)?;
        (Some(id), shared)
    };
    let g = query(&shared, |host, doc| host.geometry(doc, node))?;
    let parent = wrap_opt(&shared, g.offset_parent)?;
    let values = g
        .client
        .into_iter()
        .chain(g.scroll)
        .chain(g.offset)
        .chain(g.content)
        .map(|n| JsValue::from(f64::from(n)))
        .chain([parent, g.clips[0].into(), g.clips[1].into()]);
    Ok(JsArray::from_iter(values, ctx).into())
}

fn fragments(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let rects = query(&shared, |host, doc| host.client_rects(doc, id))?;
    Ok(JsArray::from_iter(
        rects
            .into_iter()
            .map(|r| new_rect(&shared.protos.dom_rect, r)),
        ctx,
    )
    .into())
}

fn scroll(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let target = args.first().ok_or_else(illegal)?;
    let (node, shared) = if target.is_null() {
        (None, events::shared_of(ctx)?)
    } else {
        let (id, shared) = this_element(target)?;
        (Some(id), shared)
    };
    let coord = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_number)
            .filter(|n| n.is_finite())
            .unwrap_or_default()
            .clamp(-1e30, 1e30) as f32
    };
    query(&shared, |host, doc| {
        let behavior = match args
            .get(3)
            .and_then(JsValue::as_string)
            .map(|s| s.to_std_string_lossy())
            .as_deref()
        {
            Some("smooth") => Some(true),
            Some("instant") => Some(false),
            _ => None,
        };
        host.scroll_to(doc, node, [coord(1), coord(2)], behavior)
    })?;
    Ok(JsValue::undefined())
}

#[derive(Default)]
struct Delivery {
    active: std::cell::Cell<bool>,
    ready: std::cell::Cell<bool>,
}

fn gate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let d = ctx.get_data::<Delivery>().ok_or_else(illegal)?;
    if let Some(active) = args.first().and_then(JsValue::as_boolean) {
        d.active.set(active);
        return Ok(JsValue::undefined());
    }
    Ok(d.ready.replace(false).into())
}

fn validate(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    this_element(args.first().ok_or_else(illegal)?)?;
    Ok(JsValue::undefined())
}

impl crate::JsContext {
    /// Whether a layout update has any observer targets to sample.
    pub fn observes_layout(&self) -> bool {
        self.pending_images()
            || self.pending_fonts()
            || self
                .ctx
                .get_data::<Delivery>()
                .is_some_and(|d| d.active.get())
    }

    /// The one-shot gate only opens after layout. The usual eval deadline
    /// and microtask checkpoint cover all samples and callbacks together.
    pub fn deliver_layout(&mut self) -> Result<bool, crate::JsError> {
        let images = self.deliver_images()?;
        let fonts = self.deliver_fonts()? || images;
        if let Some(d) = self.ctx.get_data::<Delivery>().filter(|d| d.active.get()) {
            d.ready.set(true);
            let result = self.eval("__lodeLayoutObservers()");
            if let Some(d) = self.ctx.get_data::<Delivery>() {
                d.ready.set(false)
            }
            result.map(|v| fonts || matches!(v, crate::Value::Bool(true)))
        } else {
            Ok(fonts)
        }
    }
}

pub(super) struct Visual(pub boa_engine::JsObject);

pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(Delivery::default());
    let factory =
        Script::parse(Source::from_bytes(include_str!("geometry.js")), None, ctx)?.evaluate(ctx)?;
    let hooks = [metrics as Native, fragments, scroll].map(|f| {
        NativeFunction::from_fn_ptr(f)
            .to_js_function(ctx.realm())
            .into()
    });
    let visual =
        factory
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), &hooks, ctx)?;
    ctx.insert_data(Visual(visual.as_object().ok_or_else(illegal)?));
    let factory = Script::parse(
        Source::from_bytes(include_str!("layout_observers.js")),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let hooks = [metrics as Native, validate, gate].map(|f| {
        NativeFunction::from_fn_ptr(f)
            .to_js_function(ctx.realm())
            .into()
    });
    let run =
        factory
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), &hooks, ctx)?;
    ctx.register_global_property(
        boa_engine::js_string!("__lodeLayoutObservers"),
        run,
        boa_engine::property::Attribute::empty(),
    )
}
