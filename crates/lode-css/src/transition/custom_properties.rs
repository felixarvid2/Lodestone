//! Transitions of registered and unregistered custom properties share the timing, reversal and
//! event rules for longhands, but their values must be applied before var() substitution.
//! A registered property interpolates by its type; an unregistered one (and a registered `*`
//! one) is discrete, and starts only with `transition-behavior: allow-discrete` (CSS
//! Transitions 2 §2.1, §2.5).
use super::*;
use crate::{
    animation::variables::{self, Kind},
    custom::CustomValue,
    registered::Registry,
    varmap::VarMap,
};
use std::hash::RandomState;

type Key = (Arc<str>, Kind);
pub(super) type Variable = Run<Key, CustomValue>;
pub(super) type Snapshot = Vec<(Key, CustomValue)>;

/// Most custom properties one transition style snapshots: explicitly named ones, then registered
/// ones and, for `all`, entries of the element's custom property map. A longer set transitions
/// only its first items (the style and its snapshot store at most 256 names anyway).
const MAX_SNAPSHOT: usize = 32;

impl TransitionStyle {
    /// Whether the custom property `name` has transitions here, when it is registered.
    pub(crate) fn names_variable(&self, name: &str) -> bool {
        self.variable_params(name).is_some()
    }

    fn variable_params(&self, name: &str) -> Option<Params> {
        let i = self.property.iter().rposition(|p| match p {
            TransitionTarget::All => true,
            TransitionTarget::Unknown(n) => n.as_ref() == name,
            _ => false,
        })?;
        Some(self.at(i))
    }

    /// Whether this transition style snapshots any custom property.
    pub(crate) fn has_variables(&self) -> bool {
        !self.snapshot.is_empty()
    }

    /// The before-change values of the snapshotted custom properties, read from the element's
    /// previous custom property map (a style change that newly lists a custom property has no
    /// snapshot in its before-change style).
    pub(crate) fn before_values(
        &self,
        old: &VarMap,
        registry: &Registry,
        hasher: &RandomState,
    ) -> BeforeValues {
        self.snapshot
            .iter()
            .map(|((name, _), _)| (name.clone(), variables::value(old, registry, hasher, name)))
            .collect()
    }
}

/// Adds `name` to `snapshot` when the transition style matches it and its values can transition
/// (an interpolating type, or a discrete one with `allow-discrete`).
fn consider(
    snapshot: &mut Snapshot,
    t: &TransitionStyle,
    name: &str,
    vars: &VarMap,
    registry: &Registry,
    hasher: &RandomState,
) {
    if snapshot.len() >= MAX_SNAPSHOT || snapshot.iter().any(|(k, _)| k.0.as_ref() == name) {
        return;
    }
    let Some(params) = t.variable_params(name) else {
        return;
    };
    let kind = variables::kind(registry, name);
    if matches!(kind, Kind::Discrete) && !params.allow_discrete {
        return;
    }
    snapshot.push((
        (Arc::from(name), kind),
        variables::value(vars, registry, hasher, name),
    ));
}

impl ComputedStyle {
    pub(crate) fn transition_variables(
        &mut self,
        vars: &VarMap,
        registry: &Registry,
        hasher: &RandomState,
    ) {
        let Some(t) = self.transition.as_mut() else {
            return;
        };
        let all = t.property.contains(&TransitionTarget::All);
        if !all
            && !t
                .property
                .iter()
                .any(|p| matches!(p, TransitionTarget::Unknown(n) if n.starts_with("--")))
        {
            return;
        }
        let mut snapshot: Snapshot = Vec::new();
        for p in &t.property {
            if let TransitionTarget::Unknown(name) = p
                && name.starts_with("--")
            {
                consider(&mut snapshot, t, name, vars, registry, hasher);
            }
        }
        if all {
            for name in &registry.names {
                consider(&mut snapshot, t, name, vars, registry, hasher);
            }
            if snapshot.len() < MAX_SNAPSHOT {
                vars.for_each_name(|name| {
                    consider(&mut snapshot, t, name, vars, registry, hasher);
                    snapshot.len() < MAX_SNAPSHOT
                });
            }
        }
        if !snapshot.is_empty() {
            Arc::make_mut(t).snapshot = snapshot;
        }
    }
}

impl Variable {
    pub(super) fn sample(&self, now: Option<Instant>) -> CustomValue {
        if self.discrete {
            return if self.output(now) < 0.5 {
                self.from.clone()
            } else {
                self.to.clone()
            };
        }
        variables::sample(&self.prop.1, &self.from, &self.to, self.output(now))
    }
    pub(super) fn cancel(
        &self,
        key: Target,
        at: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
    ) {
        let event = self.variable_event(
            key,
            TransitionEventKind::Cancel,
            self.cancel_elapsed(at),
            self.local_time(at),
        );
        events.push(event);
    }
    /// The local time, in seconds, at `at` (the active time plus the delay).
    pub(super) fn local_time(&self, at: Option<Instant>) -> f64 {
        f64::from(self.active_at(at) + self.delay)
    }
    /// The `CSSTransition` snapshot for a custom property transition, at local time `time`.
    fn variable_snapshot(&self, time: f64) -> Box<lode_dom::WebAnimation> {
        self.event_snapshot(
            self.prop.0.as_ref(),
            time,
            [
                super::playback::variable(&self.from),
                super::playback::variable(&self.to),
            ],
        )
    }
    pub(super) fn variable_event(
        &self,
        (el, which): Target,
        kind: TransitionEventKind,
        elapsed: f32,
        time: f64,
    ) -> TransitionEvent {
        let mut animation = self.variable_snapshot(time);
        animation.pseudo = crate::animation::pseudo_name(which).into();
        TransitionEvent {
            node: el,
            pseudo: which,
            kind,
            property: "",
            custom_property: Some(self.prop.0.clone()),
            animation_name: None,
            elapsed,
            animation,
        }
    }
    /// Queues the events of a newly created custom property transition (CSS Transitions 1 §6):
    /// `transitionrun` always, and `transitionstart` when a negative delay already starts it.
    pub(super) fn queue_start(&mut self, (el, which): Target, starts: &mut Vec<TransitionEvent>) {
        let at = self.at_start();
        if !self.run_sent {
            self.run_sent = true;
            let event = self.variable_event((el, which), TransitionEventKind::Run, at, 0.0);
            starts.push(event);
        }
        if self.delay <= 0.0 && !self.start_sent {
            self.start_sent = true;
            let event = self.variable_event((el, which), TransitionEventKind::Start, at, 0.0);
            starts.push(event);
        }
    }
    /// Queues the phase events of a Web Animations control change (seek, finish, pause, clearing
    /// the timeline), as [`Run::control_events`] does for longhands. Returns whether it runs on.
    pub(super) fn control_events(
        &mut self,
        (el, which): Target,
        old_e: f32,
        new_e: f32,
        events: &mut Vec<TransitionEvent>,
    ) -> bool {
        let time = f64::from(new_e + self.delay);
        if !self.run_sent {
            self.run_sent = true;
            let event =
                self.variable_event((el, which), TransitionEventKind::Run, self.at_start(), time);
            events.push(event);
        }
        let phase = |e: f32| {
            if e < 0.0 {
                0
            } else if e >= self.duration {
                2
            } else {
                1
            }
        };
        let (old, new) = (phase(old_e), phase(new_e));
        if new_e >= 0.0 && !self.start_sent {
            self.start_sent = true;
            let event = self.variable_event(
                (el, which),
                TransitionEventKind::Start,
                self.at_start(),
                time,
            );
            events.push(event);
        } else if old == 2 && new <= 1 {
            let event =
                self.variable_event((el, which), TransitionEventKind::Start, self.duration, time);
            events.push(event);
        }
        if new == 2 {
            let event =
                self.variable_event((el, which), TransitionEventKind::End, self.duration, time);
            events.push(event);
            return false;
        }
        if new == 0 && old >= 1 {
            let event = self.variable_event((el, which), TransitionEventKind::End, 0.0, time);
            events.push(event);
        }
        true
    }
}
impl Rec {
    pub(super) fn count(&self) -> usize {
        self.running.len() + self.custom.len()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn update_custom(
        &mut self,
        key: Target,
        ts: Option<&TransitionStyle>,
        prev: Option<&ComputedStyle>,
        before_vars: Option<&BeforeValues>,
        (now, at): (Option<Instant>, Option<Instant>),
        count: &mut usize,
        events: &mut Vec<TransitionEvent>,
        starts: &mut Vec<TransitionEvent>,
    ) -> bool {
        let next = ts.map_or(&[][..], |t| &t.snapshot[..]);
        let old = std::mem::take(&mut self.custom);
        let mut touched = false;
        for r in &old {
            if next.iter().any(|(k, v)| *k == r.prop && *v == r.to) {
                self.custom.push(r.clone());
            } else {
                *count -= 1;
                touched = true;
                r.cancel(key, at, events);
            }
        }
        let Some(t) = ts else { return touched };
        let previous = prev
            .and_then(|s| s.transition.as_ref())
            .map_or(&[][..], |t| &t.snapshot[..]);
        for (k, v) in next {
            if *count >= MAX_RUNNING_PER_DOCUMENT || self.count() >= MAX_RUNNING_PER_ELEMENT {
                break;
            }
            if self.custom.iter().any(|r| r.prop == *k) {
                continue;
            }
            let Some(mut params) = t.variable_params(&k.0) else {
                continue;
            };
            let prior = old.iter().find(|r| r.prop == *k);
            let Some(before) = prior
                .map(|r| &r.current)
                .or_else(|| previous.iter().find(|(p, _)| p == k).map(|(_, x)| x))
                .or_else(|| {
                    before_vars.and_then(|b| {
                        b.iter()
                            .find(|(n, _)| n.as_ref() == k.0.as_ref())
                            .map(|(_, x)| x)
                    })
                })
            else {
                continue;
            };
            if before == v {
                continue;
            }
            let interpolable = variables::interpolate(&k.1, before, v, 0.5).is_some();
            if !interpolable && !params.allow_discrete {
                continue;
            }
            let mut factor = 1.;
            let mut origin = before.clone();
            if let Some(r) = prior
                && r.reversing_start == *v
            {
                factor = (r.output(at) * r.factor + 1. - r.factor)
                    .abs()
                    .clamp(0., 1.);
                params.duration *= factor;
                if params.delay < 0. {
                    params.delay *= factor;
                }
                origin = r.to.clone();
            }
            if params.duration + params.delay <= 0. {
                continue;
            }
            let mut run = Run {
                prop: k.clone(),
                from: before.clone(),
                to: v.clone(),
                reversing_start: origin,
                factor,
                start: now,
                delay: params.delay,
                duration: params.duration,
                timing: params.timing,
                discrete: !interpolable,
                allow_keywords: false,
                current: before.clone(),
                run_sent: false,
                start_sent: false,
                serial: playback::serial(),
                control: None,
            };
            run.current = run.sample(now);
            run.queue_start(key, starts);
            self.custom.push(run);
            *count += 1;
            touched = true;
        }
        touched
    }
}
