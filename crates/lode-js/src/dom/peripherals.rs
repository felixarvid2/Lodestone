//! Permission-checked snapshots and requests. No device handle reaches script.
use super::{
    events, illegal,
    permissions::{Decision as D, Request as R, activate, request},
    web,
};
use boa_engine::{Context, JsResult, JsString, JsValue};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
#[derive(Default)]
pub(super) struct State {
    exposed: Cell<bool>,
    actuators: Cell<u8>,
    spoken: Cell<bool>,
    announcements: Cell<Option<(Instant, u8)>>,
}
pub(super) fn host(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let state = ctx.get_data::<State>().ok_or_else(illegal)?;
    let string = |i: usize, cap: usize| -> JsResult<String> {
        let s = a.get(i).and_then(JsValue::as_string).ok_or_else(illegal)?;
        if s.len() <= cap {
            let s = s.to_std_string_lossy();
            if s.len() <= cap {
                return Ok(s);
            }
        }
        Err(events::shared_of(ctx)?.exc("QuotaExceededError", "Host text limit"))
    };
    let num = |i: usize, max: u16| {
        a.get(i)
            .and_then(JsValue::as_number)
            .unwrap_or(0.)
            .clamp(0., max as f64) as u16
    };
    let op = string(0, 32)?;
    let ask = |r| request(ctx, r);
    let ok = |r| JsValue::from(ask(r) == D::Grant);
    match op.as_str() {
        "announce" => {
            let text = string(1, 1024)?;
            let (start, n) = state
                .announcements
                .get()
                .filter(|(t, _)| t.elapsed() < Duration::from_secs(1))
                .unwrap_or_else(|| (Instant::now(), 0));
            if n < 8 && !text.is_empty() {
                state.announcements.set(Some((start, n + 1)));
                ask(R::AriaNotify {
                    text,
                    high: a.get(2).is_some_and(JsValue::to_boolean),
                });
            }
            Ok(JsValue::undefined())
        }
        "pads" => {
            state.actuators.set(0);
            if !web::secure(ctx) {
                return Ok(JsValue::null());
            }
            let D::Gamepads(pads) = ask(R::Gamepads) else {
                return Ok(JsValue::null());
            };
            let valid = |p: &&super::permissions::GamepadSnapshot| {
                p.index < 4 && p.id.len() <= 128 && p.axes.len() <= 16 && p.buttons.len() <= 32
            };
            let pads: Vec<_> = pads.iter().take(4).filter(valid).collect();
            if pads
                .iter()
                .any(|p| p.button_press && p.buttons.iter().any(|&b| b >= 500))
            {
                state.exposed.set(true)
            }
            if !state.exposed.get() {
                return Ok(JsValue::null());
            }
            let mut snapshots = Vec::new();
            let mut seen = 0u8;
            for p in pads {
                let mask = 1 << p.index;
                if seen & mask != 0 {
                    continue;
                }
                seen |= mask;
                if p.vibration {
                    state.actuators.set(state.actuators.get() | mask)
                }
                snapshots.push(serde_json::json!([
                    p.index,
                    p.id,
                    p.standard,
                    p.timestamp_ms,
                    p.axes,
                    p.buttons,
                    p.vibration
                ]));
            }
            Ok(JsString::from(serde_json::Value::Array(snapshots).to_string()).into())
        }
        "pulse" => {
            let index = num(1, 255) as u8;
            if !web::secure(ctx) || index >= 4 || state.actuators.get() & (1 << index) == 0 {
                return Ok(false.into());
            }
            Ok(ok(R::GamepadPulse {
                index,
                duration_ms: num(2, 5000),
                strong: num(3, 1000),
                weak: num(4, 1000),
            }))
        }
        "voices" => {
            let D::Voices(voices) = ask(R::SpeechVoices) else {
                return Ok(JsValue::null());
            };
            let v = voices
                .iter()
                .take(32)
                .filter(|v| v.name.len() <= 128 && v.uri.len() <= 256 && v.lang.len() <= 64)
                .map(|v| serde_json::json!([v.name, v.lang, v.uri, v.local, v.default]))
                .collect();
            Ok(JsString::from(serde_json::Value::Array(v).to_string()).into())
        }
        "speak" => {
            let r = R::Speak {
                text: string(1, 8192)?,
                lang: string(2, 64)?,
                voice: string(3, 256)?,
                rate_milli: num(4, 10000).max(100),
                pitch_milli: num(5, 2000),
                volume_milli: num(6, 1000),
            };
            let granted = activate(ctx) && ask(r) == D::Grant;
            if granted {
                state.spoken.set(true)
            }
            Ok(granted.into())
        }
        "cancel" if state.spoken.get() => {
            state.spoken.set(false);
            Ok(ok(R::SpeechCancel))
        }
        "pause" if state.spoken.get() => Ok(ok(R::SpeechPause)),
        "resume" if state.spoken.get() => Ok(ok(R::SpeechResume)),
        _ => Ok(false.into()),
    }
}
