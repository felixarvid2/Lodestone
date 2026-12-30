//! Computed snapshots and script playback of CSS effects. The serial is
//! private to the binding: an old handle must not pause a new transition.
use super::*;
use crate::{
    animation::Effect,
    computed_value::{computed_property_value, tokens_text},
    custom::CustomValue,
};
use lode_dom::WebAnimation;
use std::sync::atomic::{AtomicU32, Ordering};

pub(super) fn serial() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
#[derive(Clone, Debug)]
pub(super) struct Playback {
    revision: u32,
    pub(super) hold: f32,
    pub(super) rate: f32,
    pub(super) anchor: Option<Instant>,
}
impl Playback {
    pub(super) fn local(&self, now: Instant) -> f32 {
        self.hold
            + self.rate
                * self
                    .anchor
                    .map_or(0., |s| now.saturating_duration_since(s).as_secs_f32())
    }
}
impl<P, V> Run<P, V> {
    pub(super) fn paused(&self) -> bool {
        self.control.as_ref().is_some_and(|c| c.rate == 0.)
    }
    fn input<'a>(&self, commands: &'a [WebAnimation]) -> Option<&'a WebAnimation> {
        commands.iter().find(|c| {
            c.transition
                && c.css
                    .as_ref()
                    .is_some_and(|(_, id)| *id == self.serial as usize)
                && self
                    .control
                    .as_ref()
                    .is_none_or(|p| p.revision != c.revision)
        })
    }
    fn apply(&mut self, c: &WebAnimation, now: Option<Instant>) {
        self.control = Some(Playback {
            revision: c.revision,
            rate: if c.paused { 0. } else { c.rate as f32 },
            hold: c.time as f32,
            anchor: now,
        });
        self.delay = c.delay as f32;
        self.duration = c.duration as f32;
        if let Some(t) = parse_timing(crate::custom::trim_whitespace(&crate::tokenizer::tokenize(
            &c.easing,
        ))) {
            self.timing = t;
        }
    }
    fn snapshot(
        &self,
        name: &str,
        at: Option<Instant>,
        values: [String; 2],
        budget: &mut usize,
    ) -> WebAnimation {
        let time = at.map_or(0., |n| f64::from(self.elapsed(n) + self.delay));
        self.snapshot_at(name, time, values, budget)
    }

    /// The snapshot with an explicit local time, in seconds.
    pub(super) fn snapshot_at(
        &self,
        name: &str,
        time: f64,
        values: [String; 2],
        budget: &mut usize,
    ) -> WebAnimation {
        let easing = self.timing.to_css();
        let mut computed = Vec::new();
        for (i, value) in values.into_iter().enumerate() {
            push(
                &mut computed,
                budget,
                i as f32,
                name,
                value,
                "linear".into(),
            );
        }
        WebAnimation {
            id: 0,
            revision: 0,
            css: Some((name.into(), self.serial as usize)),
            transition: true,
            scroll: false,
            pseudo: String::new(),
            time,
            rate: self.control.as_ref().map_or(1., |c| f64::from(c.rate)),
            paused: self.paused(),
            cancelled: false,
            timeline_null: false,
            delay: f64::from(self.delay),
            duration: f64::from(self.duration),
            end_delay: 0.,
            iterations: 1.,
            iteration_start: 0.,
            direction: "normal".into(),
            fill: "backwards".into(),
            easing,
            default_op: 0,
            iteration_accumulate: false,
            composition: Vec::new(),
            frames: Vec::new(),
            computed,
            edited: false,
        }
    }

    /// The snapshot carried by an event's `animation` attribute. The budget is per event and
    /// bounded like one getAnimations() row.
    pub(super) fn event_snapshot(
        &self,
        name: &str,
        time: f64,
        values: [String; 2],
    ) -> Box<WebAnimation> {
        let mut budget = 65536;
        Box::new(self.snapshot_at(name, time, values, &mut budget))
    }
}
impl Rec {
    pub(super) fn control(
        &mut self,
        key: Target,
        commands: &[WebAnimation],
        now: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
    ) -> bool {
        let mut changed = false;
        self.running.retain_mut(|r| {
            let Some(c) = r.input(commands) else {
                return true;
            };
            changed = true;
            if c.cancelled || c.timeline_null {
                let event = r.transition_event(
                    key,
                    TransitionEventKind::Cancel,
                    r.cancel_elapsed(now),
                    r.local_time(now),
                );
                events.push(event);
                return false;
            }
            let old_e = r.active_at(now);
            r.apply(c, now);
            let new_e = r.active_at(now);
            let keep = r.control_events((key.0, key.1), old_e, new_e, events);
            r.current = r.value(now);
            keep
        });
        self.custom.retain_mut(|r| {
            let Some(c) = r.input(commands) else {
                return true;
            };
            changed = true;
            if c.cancelled || c.timeline_null {
                let event = r.variable_event(
                    key,
                    TransitionEventKind::Cancel,
                    r.cancel_elapsed(now),
                    r.local_time(now),
                );
                events.push(event);
                return false;
            }
            let old_e = r.active_at(now);
            r.apply(c, now);
            let new_e = r.active_at(now);
            let keep = r.control_events((key.0, key.1), old_e, new_e, events);
            r.current = r.sample(now);
            keep
        });
        changed
    }
}
type Point = (f32, String, String, String);
fn push(
    out: &mut Vec<Point>,
    budget: &mut usize,
    offset: f32,
    name: &str,
    value: String,
    easing: String,
) {
    let size = name.len() + value.len() + easing.len() + 16;
    if size <= *budget && size <= 65536 && !name.is_empty() && !value.is_empty() {
        *budget -= size;
        out.push((offset, name.to_owned(), value, easing));
    }
}
pub(super) fn text(p: Prop, v: &AnimValue) -> String {
    let mut style = ComputedStyle::default();
    write(&mut style, p, v);
    computed_property_value(&style, prop_name(p), None).unwrap_or_default()
}
pub(super) fn variable(v: &CustomValue) -> String {
    match v {
        CustomValue::Tokens(t) => tokens_text(&t.tokens),
        _ => String::new(),
    }
}
pub(super) fn points(e: &Effect, budget: &mut usize) -> Vec<Point> {
    let mut out = Vec::new();
    for t in e.tracks.iter() {
        for (offset, value, easing) in &t.points {
            if *budget == 0 {
                return out;
            }
            if (*offset == 0. && t.implicit_start) || (*offset == 1. && t.implicit_end) {
                continue;
            }
            push(
                &mut out,
                budget,
                *offset,
                prop_name(t.prop),
                text(t.prop, value),
                easing.as_ref().unwrap_or(&e.timing).to_css(),
            );
        }
    }
    for t in e.variables.iter() {
        for (offset, value, easing) in &t.points {
            if *budget == 0 {
                return out;
            }
            if (*offset == 0. && t.implicit_start) || (*offset == 1. && t.implicit_end) {
                continue;
            }
            push(
                &mut out,
                budget,
                *offset,
                &t.prop.0,
                variable(value),
                easing.as_ref().unwrap_or(&e.timing).to_css(),
            );
        }
    }
    out
}
impl Transitions {
    pub(super) fn append_transitions(
        &self,
        rows: &mut Vec<(NodeId, WebAnimation)>,
        budget: &mut usize,
    ) {
        for (&(node, pseudo), rec) in &self.records {
            if pseudo.is_some() {
                continue;
            }
            for run in &rec.running {
                if rows.len() >= 256 {
                    return;
                }
                let values = [text(run.prop, &run.from), text(run.prop, &run.to)];
                rows.push((
                    node,
                    run.snapshot(prop_name(run.prop), self.last_frame, values, budget),
                ));
            }
            for run in &rec.custom {
                if rows.len() >= 256 {
                    return;
                }
                let values = [variable(&run.from), variable(&run.to)];
                rows.push((
                    node,
                    run.snapshot(&run.prop.0, self.last_frame, values, budget),
                ));
            }
        }
    }
}
