//! Web Animations. The binding owns JS identity and promises. Only bounded,
//! validated timing data and keyframe declarations cross into the document.
use super::{cssom, events, illegal, lazy, this_document, this_element, wrap};
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, object::builtins::JsArray};

fn clock(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    Ok(crate::event_loop::frame_ms(ctx).into())
}

fn send(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (node, shared) = this_element(a.first().ok_or_else(illegal)?)?;
    let num = |i: usize| a.get(i).and_then(JsValue::as_number).ok_or_else(illegal);
    let text = |i: usize| {
        a.get(i)
            .and_then(JsValue::as_string)
            .filter(|s| s.len() <= 65536)
            .map(|s| s.to_std_string_lossy())
            .ok_or_else(illegal)
    };
    let id = num(1)? as u32;
    let quota = || shared.exc("QuotaExceededError", "Web Animations input limit");
    let value = if a.len() == 2 {
        None
    } else {
        let frames =
            JsArray::from_object(a.get(16).and_then(JsValue::as_object).ok_or_else(illegal)?)?;
        let len = frames.length(ctx)?;
        if len > 256 || len % 2 != 0 {
            return Err(quota());
        }
        let mut blocks = Vec::new();
        let mut bytes = 0;
        for i in (0..len as u32).step_by(2) {
            let offset = frames.get(i, ctx)?.as_number().ok_or_else(illegal)? as f32;
            let css = frames.get(i + 1, ctx)?.as_string().ok_or_else(illegal)?;
            if css.len() > lode_dom::MAX_WEB_ANIMATION_BYTES {
                return Err(quota());
            }
            let css = css.to_std_string_lossy();
            bytes += css.len();
            if bytes > lode_dom::MAX_WEB_ANIMATION_BYTES {
                return Err(quota());
            }
            blocks.push((offset, css));
        }
        let css = if a[3].is_null() {
            None
        } else {
            Some((text(3)?, num(4)? as usize))
        };
        Some(lode_dom::WebAnimation {
            id,
            revision: num(2)? as u32,
            css,
            time: num(5)? / 1000.,
            rate: num(6)?,
            paused: a[7].to_boolean(),
            cancelled: a[8].to_boolean(),
            timeline_null: a.get(24).is_some_and(JsValue::to_boolean),
            delay: num(9)? / 1000.,
            duration: num(10)? / 1000.,
            iterations: num(11)?,
            iteration_start: num(12)?,
            direction: text(13)?,
            fill: text(14)?,
            easing: text(15)?,
            default_op: num(20)? as u8,
            iteration_accumulate: a.get(22).is_some_and(JsValue::to_boolean),
            composition: blocks
                .iter()
                .zip(text(21)?.bytes())
                .filter_map(|((offset, _), op)| op.checked_sub(b'0').map(|v| (*offset, v)))
                .collect(),
            frames: blocks,
            end_delay: num(17)? / 1000.,
            edited: a[18].to_boolean(),
            transition: a[19].to_boolean(),
            scroll: false,
            pseudo: a
                .get(23)
                .and_then(JsValue::as_string)
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default(),
            computed: Vec::new(),
        })
    };
    let mut doc = shared.doc_mut()?;
    if !doc.set_web_animation(node, id, value) {
        return Err(quota());
    }
    Ok(JsValue::undefined())
}

fn build_row(
    shared: &std::rc::Rc<super::Shared>,
    ctx: &mut Context,
    node: lode_dom::NodeId,
    v: &lode_dom::WebAnimation,
) -> JsResult<Vec<JsValue>> {
    let Some((name, slot)) = v.css.clone() else {
        return Ok(Vec::new());
    };
    let mut points = Vec::<JsValue>::new();
    for (offset, property, value, easing) in &v.computed {
        points.extend([
            f64::from(*offset).into(),
            JsString::from(property.as_str()).into(),
            JsString::from(value.as_str()).into(),
            JsString::from(easing.as_str()).into(),
        ]);
    }
    Ok(vec![
        wrap(shared, node)?,
        JsString::from(name).into(),
        (slot as u32).into(),
        (v.time * 1000.).into(),
        v.rate.into(),
        v.paused.into(),
        (v.delay * 1000.).into(),
        (v.duration * 1000.).into(),
        v.iterations.into(),
        JsString::from(v.direction.as_str()).into(),
        JsString::from(v.fill.as_str()).into(),
        JsString::from(v.easing.as_str()).into(),
        v.transition.into(),
        JsArray::from_iter(points, ctx).into(),
        v.scroll.into(),
        v.default_op.into(),
        JsArray::from_iter(
            v.composition
                .iter()
                .flat_map(|&(offset, op)| [f64::from(offset).into(), op.into()]),
            ctx,
        )
        .into(),
        JsString::from(v.pseudo.as_str()).into(),
    ])
}

fn list(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = events::shared_of(ctx)?;
    let target = a.first().ok_or_else(illegal)?;
    let root = if this_document(target).is_ok() {
        None
    } else if let Ok((id, ..)) = super::shadow::this_shadow(target) {
        Some(id)
    } else {
        Some(this_element(target)?.0)
    };
    let subtree = a.get(1).is_some_and(JsValue::to_boolean);
    let rows = if shared.layout.borrow().is_none() {
        vec![]
    } else {
        cssom::query(&shared, |host, doc| host.css_animations(doc))?
    };
    let mut out = Vec::new();
    for (node, v) in rows {
        if v.css.is_none() {
            continue;
        }
        // Without `subtree`, an element lists only its own animation, not its generated boxes'.
        if !v.pseudo.is_empty() && !subtree && root.is_some() {
            continue;
        }
        if let Some(id) = root
            && id != node
            && (!subtree || !shared.doc()?.is_inclusive_ancestor(id, node))
        {
            continue;
        }
        out.extend(build_row(&shared, ctx, node, &v)?);
    }
    Ok(JsArray::from_iter(out, ctx).into())
}

/// The context's `ensure` function of the motion binding.
struct MotionApi(JsObject);

fn api(ctx: &mut Context) -> JsResult<Option<JsObject>> {
    let Some(ensure) = ctx.get_data::<MotionApi>().map(|m| m.0.clone()) else {
        return Ok(None);
    };
    Ok(ensure.call(&JsValue::undefined(), &[], ctx)?.as_object())
}

/// Whether `v` is an `Animation` object of this context, for the `animation` dictionary member
/// and the interface brand check.
pub(super) fn is_animation(ctx: &mut Context, v: &JsValue) -> JsResult<bool> {
    let Some(api) = api(ctx)? else {
        return Ok(false);
    };
    let check = api
        .get(JsString::from("isAnimation"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .clone();
    Ok(check
        .call(&JsValue::undefined(), std::slice::from_ref(v), ctx)?
        .to_boolean())
}

/// The `CSSAnimation` or `CSSTransition` object of the event described by `animation`.
pub(super) fn event_animation(
    shared: &std::rc::Rc<super::Shared>,
    ctx: &mut Context,
    node: lode_dom::NodeId,
    animation: &lode_dom::WebAnimation,
) -> JsResult<JsValue> {
    let Some(api) = api(ctx)? else {
        return Ok(JsValue::null());
    };
    let fields = build_row(shared, ctx, node, animation)?;
    if fields.is_empty() {
        return Ok(JsValue::null());
    }
    let row = JsArray::from_iter(fields, ctx);
    let find = api
        .get(JsString::from("eventAnimation"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?
        .clone();
    find.call(&JsValue::undefined(), &[row.into()], ctx)
}

fn valid(_: &JsValue, a: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    if a.len() == 1 {
        this_element(&a[0])?;
        return Ok(true.into());
    }
    let name = a
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let value = a
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    Ok((!name.contains(['{', '}', ':', ';'])
        && !value.contains(['{', '}', ';'])
        && lode_css::css_supports(&name, Some(&value)))
    .into())
}
fn ease(_: &JsValue, a: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let name = a
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let t = a.get(1).and_then(JsValue::as_number).ok_or_else(illegal)?;
    Ok(lode_css::sample_easing(&name, t as f32)
        .map_or_else(JsValue::null, |v| JsValue::from(f64::from(v))))
}
fn percent(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    super::inline_style::css_percent(ctx)
}
pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("motion.js"),
    hooks: &[clock, send, list, valid, ease, percent],
};
pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy, p: &super::Protos) -> JsResult<()> {
    let g = ctx.global_object();
    let ensure = lazy.defer(
        ctx,
        &BINDING,
        &[
            (&g, "Animation", lazy::HIDDEN),
            (&g, "AnimationEffect", lazy::HIDDEN),
            (&g, "KeyframeEffect", lazy::HIDDEN),
            (&g, "AnimationTimeline", lazy::HIDDEN),
            (&g, "DocumentTimeline", lazy::HIDDEN),
            (&g, "CSSAnimation", lazy::HIDDEN),
            (&g, "CSSTransition", lazy::HIDDEN),
            (&g, "AnimationPlaybackEvent", lazy::HIDDEN),
            (&p.document, "timeline", lazy::READ_ONLY | lazy::ENUMERABLE),
            (
                &p.document,
                "getAnimations",
                lazy::METHOD | lazy::ENUMERABLE,
            ),
            (&p.element, "animate", lazy::METHOD | lazy::ENUMERABLE),
            (&p.element, "getAnimations", lazy::METHOD | lazy::ENUMERABLE),
            (
                &p.shadow_root,
                "getAnimations",
                lazy::METHOD | lazy::ENUMERABLE,
            ),
        ],
    )?;
    ctx.insert_data(MotionApi(ensure));
    Ok(())
}
