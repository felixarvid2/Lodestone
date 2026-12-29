//! Transitions of registered properties share the timing, reversal and event
//! rules for longhands, but their values must be applied before var() substitution.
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
        if registry.is_empty()
            || (!t.property.contains(&TransitionTarget::All)
                && !t
                    .property
                    .iter()
                    .any(|p| matches!(p,TransitionTarget::Unknown(n) if n.starts_with("--"))))
        {
            return;
        }
        let snapshot: Snapshot = registry
            .names
            .iter()
            .filter_map(|name| {
                t.variable_params(name)?;
                let kind = variables::kind(registry, name);
                (kind != Kind::Discrete).then(|| {
                    (
                        (name.clone(), kind),
                        variables::value(vars, registry, hasher, name),
                    )
                })
            })
            .take(32)
            .collect();
        if !snapshot.is_empty() {
            Arc::make_mut(t).snapshot = snapshot;
        }
    }
}

impl Variable {
    pub(super) fn sample(&self, now: Option<Instant>) -> CustomValue {
        variables::sample(&self.prop.1, &self.from, &self.to, self.output(now))
    }
    pub(super) fn cancel(
        &self,
        key: Target,
        at: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
    ) {
        events.push(TransitionEvent {
            node: key.0,
            pseudo: key.1,
            kind: TransitionEventKind::Cancel,
            property: "",
            custom_property: Some(self.prop.0.clone()),
            animation_name: None,
            elapsed: self.cancel_elapsed(at),
        });
    }
}
impl Rec {
    pub(super) fn count(&self) -> usize {
        self.running.len() + self.custom.len()
    }

    pub(super) fn update_custom(
        &mut self,
        key: Target,
        ts: Option<&TransitionStyle>,
        prev: Option<&ComputedStyle>,
        (now, at): (Option<Instant>, Option<Instant>),
        count: &mut usize,
        events: &mut Vec<TransitionEvent>,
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
            else {
                continue;
            };
            if before == v {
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
                discrete: false,
                allow_keywords: false,
                current: before.clone(),
                run_sent: false,
                start_sent: false,
                serial: playback::serial(),
                control: None,
            };
            run.current = run.sample(now);
            self.custom.push(run);
            *count += 1;
            touched = true;
        }
        touched
    }
}
