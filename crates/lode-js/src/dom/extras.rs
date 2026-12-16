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
pub(super) static SANITIZER: Binding = Binding {
    source: include_str!("sanitizer.js"),
    hooks: &[super::markup::sanitize::apply],
};
pub(super) static POLICY: Binding = Binding {
    source: include_str!("policy.js"),
    hooks: &[super::reporting::take_reports],
};
pub(super) static TRUSTED: Binding = Binding {
    source: include_str!("trusted.js"),
    hooks: &[handler_attribute],
};

/// Sink introspection uses the handlers supported by this document. It does not
/// decide whether script may be compiled or run.
fn handler_attribute(
    _: &boa_engine::JsValue,
    args: &[boa_engine::JsValue],
    _: &mut Context,
) -> JsResult<boa_engine::JsValue> {
    let name = args
        .first()
        .and_then(boa_engine::JsValue::as_string)
        .ok_or_else(illegal)?;
    Ok(super::event_handlers::is_handler_attribute(&name.to_std_string_escaped()).into())
}
pub(super) static TYPED_EXTRAS: Binding = Binding {
    source: include_str!("typed_extras.js"),
    hooks: &[],
};
pub(super) static PERIPHERALS: Binding = Binding {
    source: include_str!("peripherals.js"),
    hooks: &[super::peripherals::host, super::lazy::later],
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
    let doc = g
        .get(boa_engine::js_string!("Document"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    lazy.defer(
        ctx,
        &SANITIZER,
        &[
            (&g, "Sanitizer", HIDDEN),
            (&p.element, "setHTML", METHOD),
            (&doc, "parseHTML", METHOD),
        ],
    )?;

    lazy.defer(
        ctx,
        &POLICY,
        &[
            (&g, "SecurityPolicyViolationEvent", HIDDEN),
            (&g, "ReportingObserver", HIDDEN),
            (&g, "__lodePolicy", super::lazy::READ_ONLY),
        ],
    )?;

    lazy.defer(
        ctx,
        &TRUSTED,
        &[
            (&g, "TrustedHTML", HIDDEN),
            (&g, "TrustedScript", HIDDEN),
            (&g, "TrustedScriptURL", HIDDEN),
            (&g, "TrustedTypePolicy", HIDDEN),
            (&g, "TrustedTypePolicyFactory", HIDDEN),
            (&g, "trustedTypes", super::lazy::READ_ONLY),
        ],
    )?;

    lazy.defer(
        ctx,
        &TYPED_EXTRAS,
        &[
            (&g, "CSSUnparsedValue", HIDDEN),
            (&g, "CSSImageValue", HIDDEN),
            (&g, "CSSTransformValue", HIDDEN),
            (&g, "CSSMatrixComponent", HIDDEN),
            (&g, "CSSTranslate", HIDDEN),
            (&g, "CSSScale", HIDDEN),
            (&g, "CSSRotate", HIDDEN),
        ],
    )?;
    let nav = g
        .get(boa_engine::js_string!("Navigator"), ctx)?
        .as_object()
        .ok_or_else(illegal)?
        .get(boa_engine::js_string!("prototype"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    ctx.insert_data(super::peripherals::State::default());
    lazy.defer_with(
        ctx,
        &PERIPHERALS,
        &[
            (&g, "Gamepad", HIDDEN),
            (&g, "GamepadEvent", HIDDEN),
            (&g, "GamepadButton", HIDDEN),
            (&g, "GamepadHapticActuator", HIDDEN),
            (&g, "SpeechSynthesis", HIDDEN),
            (&g, "SpeechSynthesisVoice", HIDDEN),
            (&g, "SpeechSynthesisUtterance", HIDDEN),
            (&g, "SpeechSynthesisEvent", HIDDEN),
            (&g, "SpeechSynthesisErrorEvent", HIDDEN),
            (&nav, "getGamepads", METHOD),
            (&g, "speechSynthesis", super::lazy::READ_ONLY),
            (&p.document, "ariaNotify", METHOD),
            (&p.element, "ariaNotify", METHOD),
        ],
        Some(nav.clone().into()),
    )?;
    Ok(())
}
