//! Read-only access to the page's selected resource. No request or pixel access here.
use super::{cssom::query, illegal, this_element};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use std::cell::Cell;

#[derive(Default)]
struct Delivery {
    pending: Cell<bool>,
    ready: Cell<bool>,
}
fn gate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let d = ctx.get_data::<Delivery>().ok_or_else(illegal)?;
    if let Some(b) = args.first().and_then(JsValue::as_boolean) {
        d.pending.set(b);
        return Ok(JsValue::undefined());
    }
    Ok(d.ready.replace(false).into())
}
fn status(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(args.first().ok_or_else(illegal)?)?;
    let Some((url, w, h, done)) = query(&s, |host, d| host.image_status(d, id)).ok().flatten()
    else {
        return Ok(JsValue::null());
    };
    Ok(JsArray::from_iter(
        [JsString::from(url).into(), w.into(), h.into(), done.into()],
        ctx,
    )
    .into())
}
impl crate::JsContext {
    pub(super) fn pending_images(&self) -> bool {
        self.ctx
            .get_data::<Delivery>()
            .is_some_and(|s| s.pending.get())
    }
    pub(super) fn deliver_images(&mut self) -> Result<bool, crate::JsError> {
        if !self.pending_images() {
            return Ok(false);
        }
        let s = self.ctx.get_data::<Delivery>().unwrap();
        s.ready.set(true);
        let result = self.eval("__lodeImages()");
        self.ctx.get_data::<Delivery>().unwrap().ready.set(false);
        result.map(|v| matches!(v, crate::Value::Bool(true)))
    }
}
pub(super) static IMAGES: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("image.js"),
    hooks: &[
        status,
        gate,
        super::custom::name,
        super::geometry::metrics,
        super::geometry::fragments,
    ],
};

pub(super) static PLAYBACK: super::lazy::Binding = super::lazy::Binding {
    source: include_str!("playback.js"),
    hooks: &[super::custom::name],
};

pub(super) fn install(
    ctx: &mut Context,
    lazy: &super::lazy::Lazy,
    p: &super::Protos,
) -> JsResult<()> {
    use super::lazy::{self, ENUMERABLE as RW, HIDDEN, METHOD, READ_ONLY};
    const RO: u8 = RW | READ_ONLY;
    const FN: u8 = RW | METHOD;
    ctx.insert_data(Delivery::default());
    let global = ctx.global_object();
    let image = &p.extra_html["img"];
    let video = &p.extra_html["video"];
    let media = &video.get_prototype_of(ctx)?.ok_or_else(illegal)?;
    let source = &p.extra_html["source"];
    let track = &p.extra_html["track"];
    let ops = lazy::capture(ctx, include_str!("resource_capture.js"))?;
    lazy.defer_with(
        ctx,
        &PLAYBACK,
        &[
            (video, "width", RW),
            (video, "height", RW),
            (source, "width", RW),
            (source, "height", RW),
            (video, "playsInline", RW),
            (source, "type", RW),
            (source, "media", RW),
            (source, "srcset", RW),
            (source, "sizes", RW),
            (track, "srclang", RW),
            (track, "label", RW),
            (track, "kind", RW),
            (track, "default", RW),
            (media, "currentSrc", RO),
            (media, "controls", RW),
            (media, "autoplay", RW),
            (media, "loop", RW),
            (media, "defaultMuted", RW),
            (media, "src", RW),
            (video, "poster", RW),
            (track, "src", RW),
            (source, "src", RW),
            (media, "crossOrigin", RW),
            (media, "preload", RW),
            (media, "muted", RW),
            (media, "volume", RW),
            (media, "playbackRate", RW),
            (media, "defaultPlaybackRate", RW),
            (media, "preservesPitch", RW),
            (media, "currentTime", RW),
            (video, "videoWidth", RO),
            (video, "videoHeight", RO),
            (&global, "TimeRanges", HIDDEN),
            (media, "buffered", RO),
            (media, "played", RO),
            (media, "seekable", RO),
            (media, "duration", RO),
            (media, "seeking", RO),
            (media, "paused", RO),
            (media, "ended", RO),
            (media, "readyState", RO),
            (media, "networkState", RO),
            (&global, "MediaError", HIDDEN),
            (media, "error", RO),
            (media, "load", FN),
            (media, "pause", FN),
            (media, "play", FN),
            (media, "canPlayType", FN),
            (&global, "Audio", HIDDEN),
        ],
        Some(ops.clone()),
    )?;
    let ensure = lazy.defer_with(
        ctx,
        &IMAGES,
        &[
            (image, "crossOrigin", RW),
            (image, "src", RW),
            (image, "alt", RW),
            (image, "srcset", RW),
            (image, "sizes", RW),
            (image, "useMap", RW),
            (image, "referrerPolicy", RW),
            (image, "loading", RW),
            (image, "decoding", RW),
            (image, "currentSrc", RO),
            (image, "naturalWidth", RO),
            (image, "naturalHeight", RO),
            (image, "width", RW),
            (image, "height", RW),
            (image, "fetchPriority", RW),
            (image, "x", RO),
            (image, "y", RO),
            (image, "complete", RO),
            (&global, "Image", HIDDEN),
            (image, "decode", METHOD),
        ],
        Some(ops),
    )?;
    lazy::delivery(ctx, "__lodeImages", ensure)
}
