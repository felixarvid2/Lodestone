//! Optional media and device bindings. No implicit network or device access.
use super::{
    Protos, illegal,
    lazy::{Binding, ENUMERABLE, HIDDEN, Lazy, METHOD},
};
use boa_engine::{Context, JsResult};
pub(super) static TRACKS: Binding = Binding {
    source: include_str!("tracks.js"),
    hooks: &[],
};
pub(super) fn install(ctx: &mut Context, lazy: &Lazy, p: &Protos) -> JsResult<()> {
    let g = ctx.global_object();
    let t = &p.extra_html["track"];
    let m = p.extra_html["video"].prototype().ok_or_else(illegal)?;
    lazy.defer(
        ctx,
        &TRACKS,
        &[
            (&g, "TextTrack", HIDDEN),
            (&g, "TextTrackList", HIDDEN),
            (&g, "VTTCue", HIDDEN),
            (&g, "TextTrackCueList", HIDDEN),
            (t, "track", ENUMERABLE),
            (t, "readyState", ENUMERABLE),
            (&m, "textTracks", ENUMERABLE),
            (&m, "addTextTrack", METHOD),
        ],
    )?;
    Ok(())
}
