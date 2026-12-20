//! CSS Animations 1, using the same clock, event queue and style overlay as transitions.
use super::*;
use crate::animation::Effect;

const MAX_EFFECTS: usize = 1024;
#[derive(Default, Debug)]
pub(super) struct Animations {
    pub(super) targets: HashMap<Target, Stack>,
    count: usize,
    pub(super) running: usize,
}

#[derive(Default, Debug)]
pub(super) struct Stack {
    runs: Vec<Playing>,
    pub(super) values: Vec<(Prop, AnimValue)>,
}

#[derive(Debug)]
struct Playing {
    effect: Effect,
    /// Accumulated time from before the last resume.
    held: f64,
    anchor: Option<Instant>,
    phase: Phase,
    iteration: f64,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Phase {
    Before,
    Active,
    After,
}

impl Playing {
    fn advancing(&self) -> bool {
        self.phase != Phase::After && !self.effect.paused
    }
    fn local(&self, at: Option<Instant>) -> f64 {
        self.held
            + self.anchor.zip(at).map_or(0., |(t, now)| {
                now.saturating_duration_since(t).as_secs_f64()
            })
    }
    fn duration(&self) -> f64 {
        if self.effect.duration == 0. {
            0.
        } else {
            self.effect.duration * self.effect.iterations
        }
    }
    fn emit(
        &self,
        key: Target,
        events: &mut Vec<TransitionEvent>,
        kind: TransitionEventKind,
        elapsed: f64,
    ) {
        if events.len() < MAX_QUEUED_EVENTS {
            events.push(TransitionEvent {
                node: key.0,
                pseudo: key.1,
                kind,
                animation_name: Some(self.effect.name.clone()),
                property: "",
                elapsed: elapsed.clamp(0., f64::from(f32::MAX)) as f32,
            });
        }
    }
    fn cancel(&self, key: Target, at: Option<Instant>, events: &mut Vec<TransitionEvent>) {
        if self.phase != Phase::After {
            self.emit(
                key,
                events,
                TransitionEventKind::AnimationCancel,
                (self.local(at) - self.effect.delay).clamp(0., self.duration()),
            );
        }
    }
    fn sample(
        &mut self,
        key: Target,
        at: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
        values: &mut Vec<(Prop, AnimValue)>,
    ) {
        use TransitionEventKind::*;
        let e = &self.effect;
        // Align exact millisecond boundaries despite decimal rounding in
        // repeated durations (e.g. 3 * 100ms versus a pump at 300ms).
        let elapsed = self.local(at) - e.delay;
        let elapsed = if elapsed.abs() < 1e-12 { 0. } else { elapsed };
        let duration = self.duration();
        let phase = if elapsed < 0. {
            Phase::Before
        } else if elapsed >= duration || (duration - elapsed).abs() < 1e-12 {
            Phase::After
        } else {
            Phase::Active
        };
        let overall = match phase {
            Phase::Before => 0.,
            Phase::Active => {
                let t = elapsed / e.duration;
                if (t - t.round()).abs() < 1e-12 {
                    t.round()
                } else {
                    t
                }
            }
            Phase::After if e.iterations.is_infinite() => 1.,
            Phase::After => e.iterations,
        };
        // At an integral end the boundary belongs to the preceding iteration.
        let (iteration, fraction) =
            if phase == Phase::After && overall > 0. && overall.fract() == 0. {
                (overall - 1., 1.)
            } else {
                (overall.floor(), overall.fract())
            };
        match (self.phase, phase) {
            (Phase::Before, Phase::Active | Phase::After) => {
                self.emit(key, events, AnimationStart, (-e.delay).clamp(0., duration))
            }
            (Phase::After, Phase::Active | Phase::Before) => {
                self.emit(key, events, AnimationStart, duration)
            }
            // Coalesce skipped iterations, even after a huge clock jump.
            (Phase::Active, Phase::Active) if iteration != self.iteration => {
                self.emit(key, events, AnimationIteration, iteration * e.duration)
            }
            _ => {}
        }
        if self.phase != phase {
            if phase == Phase::After {
                self.emit(key, events, AnimationEnd, duration);
            }
            if phase == Phase::Before {
                self.emit(key, events, AnimationEnd, (-e.delay).clamp(0., duration));
            }
        }
        self.phase = phase;
        self.iteration = iteration;
        if (phase == Phase::Before && !matches!(e.fill, "backwards" | "both"))
            || (phase == Phase::After && !matches!(e.fill, "forwards" | "both"))
        {
            return;
        }
        let reverse = match e.direction {
            "reverse" => true,
            "alternate" => iteration % 2. == 1.,
            "alternate-reverse" => iteration % 2. == 0.,
            _ => false,
        };
        let progress = if reverse { 1. - fraction } else { fraction } as f32;
        for track in e.tracks.iter() {
            let points = &track.points;
            let i = points
                .partition_point(|p| p.0 <= progress)
                .clamp(1, points.len() - 1);
            let (start, a, easing) = &points[i - 1];
            let (end, b, _) = &points[i];
            // The underlying value of an implicit endpoint includes earlier
            // animations on this property, sampled at the current time.
            let underlying = values
                .iter()
                .find(|(p, _)| *p == track.prop)
                .map(|(_, v)| v);
            let a = if i == 1 && track.implicit_start {
                underlying.unwrap_or(a)
            } else {
                a
            };
            let b = if i == points.len() - 1 && track.implicit_end {
                underlying.unwrap_or(b)
            } else {
                b
            };
            let easing = easing.as_ref().unwrap_or(&e.timing);
            let progress = (progress - start) / (end - start);
            // During backwards fill a step at the origin has not happened yet.
            let before = if reverse {
                phase == Phase::After
            } else {
                phase == Phase::Before
            };
            let p = match easing {
                TimingFunction::Steps(n, pos) => steps_at(*n, *pos, progress, before),
                _ => easing.apply(progress),
            };
            let p = if p.is_finite() {
                p.clamp(-1e6, 1e6)
            } else {
                0.
            };
            let value = if let Some(shown) = shown_between(a, b) {
                if p <= 0. {
                    a.clone()
                } else if p >= 1. {
                    b.clone()
                } else {
                    shown
                }
            } else {
                interpolate(a, b, p).unwrap_or_else(|| if p < 0.5 { a.clone() } else { b.clone() })
            };
            // Last animation in list order wins for each property.
            if let Some((_, old)) = values.iter_mut().find(|(prop, _)| *prop == track.prop) {
                *old = value;
            } else {
                values.push((track.prop, value));
            }
        }
    }
}

impl Stack {
    fn sample(
        &mut self,
        key: Target,
        at: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
    ) -> bool {
        let mut values = Vec::new();
        for run in &mut self.runs {
            run.sample(key, at, events, &mut values);
        }
        if values == self.values {
            return false;
        }
        self.values = values;
        true
    }
    fn running(&self) -> usize {
        self.runs.iter().filter(|r| r.advancing()).count()
    }
}

impl Animations {
    pub(super) fn forget_dead(&mut self, doc: &Document) {
        self.targets.retain(|(id, _), s| {
            if doc.contains(*id) {
                return true;
            }
            self.count -= s.runs.len();
            self.running -= s.running();
            false
        });
    }
    pub(super) fn update(
        &mut self,
        key: Target,
        style: Option<&ComputedStyle>,
        fresh: bool,
        now: Option<Instant>,
        last: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
    ) -> bool {
        let effects = style
            .and_then(|s| s.animation.as_ref())
            .map_or(&[][..], |a| &a.effects[..]);
        if effects.is_empty() && !self.targets.contains_key(&key) {
            return false;
        }
        let at = now.or(last);
        let mut stack = self.targets.remove(&key).unwrap_or_default();
        self.count -= stack.runs.len();
        self.running -= stack.running();
        let mut old = std::mem::take(&mut stack.runs);
        // CSS Animations §3.10: match repeated names from the end without restarting.
        for effect in effects.iter().take(MAX_EFFECTS - self.count).rev() {
            let mut run =
                if !fresh && let Some(i) = old.iter().rposition(|r| r.effect.name == effect.name) {
                    old.remove(i)
                } else {
                    Playing {
                        effect: effect.clone(),
                        held: 0.,
                        anchor: None,
                        phase: Phase::Before,
                        iteration: 0.,
                    }
                };
            if effect.paused {
                run.held = run.local(at);
                run.anchor = None;
            } else if run.anchor.is_none() {
                run.anchor = now;
            }
            run.effect = effect.clone();
            stack.runs.push(run);
        }
        stack.runs.reverse();
        for r in old {
            r.cancel(key, at, events);
        }
        let changed = stack.sample(key, at, events);
        if !stack.runs.is_empty() {
            self.count += stack.runs.len();
            self.running += stack.running();
            self.targets.insert(key, stack);
        }
        changed
    }
    pub(super) fn tick(
        &mut self,
        now: Instant,
        events: &mut Vec<TransitionEvent>,
        changed: &mut Vec<Target>,
    ) {
        if self.running == 0 {
            return;
        }
        let mut keys: Vec<_> = self.targets.keys().copied().collect();
        keys.sort_by_key(target_order);
        for key in keys {
            let stack = self.targets.get_mut(&key).unwrap();
            let active = stack.running();
            if active == 0 {
                continue;
            }
            for run in &mut stack.runs {
                if run.advancing() {
                    run.anchor.get_or_insert(now);
                }
            }
            if stack.sample(key, Some(now), events) {
                changed.push(key);
            }
            self.running = self.running - active + stack.running();
        }
    }
}
