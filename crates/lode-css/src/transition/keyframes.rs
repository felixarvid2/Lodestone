//! CSS Animations 1, using the same clock, event queue and style overlay as transitions.
use super::*;
use crate::animation::variables;
use crate::animation::{Composite, Effect, Progress, ScrollDriven};

const MAX_EFFECTS: usize = 4096;
#[derive(Default, Debug)]
pub(super) struct Animations {
    pub(super) targets: HashMap<Target, Stack>,
    count: usize,
    pub(super) running: usize,
    /// The targets with a scroll-driven effect, so that scrolling looks at nothing else.
    pub(super) driven: HashSet<Target>,
    /// One of those started or changed and has not been placed on its timeline.
    pub(super) unplaced: bool,
    /// Some advancing animation does not rest: it wants every frame.
    pub(super) awake: bool,
}

/// How long an animation that nobody sees goes without a new value.
const REST: std::time::Duration = std::time::Duration::from_secs(1);

/// What [`Transitions::tick_seen`] asks about animations that only change colours, opacity or
/// where a background is.
pub struct Unseen<'a> {
    /// Whether nothing that the element and its descendants, or that a box generated in it,
    /// paint can be in view.
    pub unseen: &'a mut dyn FnMut(NodeId, Option<PseudoElement>) -> bool,
    /// Whether the page listens to the events of animations: they come in time then.
    pub heard: &'a mut dyn FnMut() -> bool,
}

impl std::fmt::Debug for Unseen<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unseen").finish_non_exhaustive()
    }
}

#[derive(Clone, Default, Debug)]
pub(super) struct Stack {
    runs: Vec<Playing>,
    /// It rests: its values are older than the frame, and are made again at this time.
    pub(super) due: Option<Instant>,
    /// When a resting one has an event for the page before that.
    told: Option<Instant>,
    pub(super) variables: variables::Samples,
    pub(super) values: Vec<(Prop, AnimValue)>,
}

/// The `WebAnimation` snapshot of one CSS animation at local time `time` (seconds, or 0 for a
/// scroll-driven one), as both `getAnimations()` and its events report it.
fn web_animation(
    e: &Effect,
    pseudo: &str,
    time: f64,
    budget: &mut usize,
) -> lode_dom::WebAnimation {
    lode_dom::WebAnimation {
        id: e.control.as_ref().map_or(0, |c| c.id),
        revision: 0,
        css: Some((e.name.to_string(), e.slot)),
        time: if e.scroll.is_some() { 0. } else { time },
        scroll: e.scroll.is_some(),
        rate: e.rate(),
        paused: e.paused,
        cancelled: false,
        timeline_null: false,
        delay: e.delay,
        duration: e.duration,
        iterations: e.iterations,
        iteration_start: e.iteration_start,
        direction: e.direction.into(),
        fill: e.fill.into(),
        easing: e.timing.to_css(),
        default_op: e.composite.code(),
        iteration_accumulate: false,
        composition: e
            .composition
            .iter()
            .map(|&(offset, op)| (offset, op.code()))
            .collect(),
        frames: Vec::new(),
        transition: false,
        edited: false,
        end_delay: e.end_delay,
        pseudo: pseudo.into(),
        computed: super::playback::points(e, budget),
    }
}

#[derive(Clone, Debug)]
struct Playing {
    effect: Effect,
    /// Accumulated time from before the last resume.
    held: f64,
    anchor: Option<Instant>,
    phase: Phase,
    iteration: f64,
    /// Where a scroll-driven effect's timeline is, as a fraction of its range. `None` while
    /// the timeline is inactive or not yet known.
    position: Option<Progress>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Phase {
    Before,
    Active,
    After,
}

impl Playing {
    fn advancing(&self) -> bool {
        self.effect.scroll.is_none()
            && !self.effect.paused
            && if self.effect.rate() < 0. {
                self.held > 0.
            } else {
                self.phase != Phase::After
            }
    }
    fn local(&self, at: Option<Instant>) -> f64 {
        self.held
            + self.anchor.zip(at).map_or(0., |(t, now)| {
                now.saturating_duration_since(t).as_secs_f64() * self.effect.rate()
            })
    }
    /// Whether it only paints other colours, or a background elsewhere in its box: no box moves,
    /// whatever its progress.
    fn only_paints(&self) -> bool {
        let e = &self.effect;
        let paint = |p: Prop| {
            matches!(
                p,
                Prop::Opacity
                    | Prop::Color
                    | Prop::BackgroundColor
                    | Prop::BackgroundPositionX
                    | Prop::BackgroundPositionY
            )
        };
        e.variables.is_empty() && e.tracks.iter().all(|t| paint(t.prop))
    }
    /// Seconds from `now` to its next event, `None` without one or when that is not told.
    fn next_event(&self, now: Instant) -> Option<f64> {
        let e = &self.effect;
        let elapsed = self.local(Some(now)) - e.delay;
        let next = match self.phase {
            Phase::Before => 0.,
            // An iteration ends off the whole numbers when the first one starts inside.
            Phase::Active => {
                let first = e.iteration_start.fract();
                let ends = ((elapsed / e.duration + first).floor() + 1. - first) * e.duration;
                ends.min(self.duration())
            }
            Phase::After => return None,
        };
        let left = (next - elapsed) / e.rate();
        (left.is_finite() && left >= 0.).then_some(left)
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
        time: f64,
    ) {
        if !self.effect.script() && events.len() < MAX_QUEUED_EVENTS {
            let mut budget = 65536;
            events.push(TransitionEvent {
                node: key.0,
                pseudo: key.1,
                kind,
                animation_name: Some(self.effect.name.clone()),
                custom_property: None,
                property: "",
                // A timeline has no seconds to report.
                elapsed: if self.effect.scroll.is_some() {
                    0.
                } else {
                    elapsed.clamp(0., f64::from(f32::MAX)) as f32
                },
                animation: Box::new(web_animation(
                    &self.effect,
                    crate::animation::pseudo_name(key.1),
                    time,
                    &mut budget,
                )),
            });
        }
    }
    fn cancel(&self, key: Target, at: Option<Instant>, events: &mut Vec<TransitionEvent>) {
        if self.phase != Phase::After {
            let elapsed = (self.local(at) - self.effect.delay).clamp(0., self.duration());
            self.emit(
                key,
                events,
                TransitionEventKind::AnimationCancel,
                elapsed,
                self.local(at),
            );
        }
    }
    fn sample(
        &mut self,
        key: Target,
        at: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
        values: &mut Vec<(Prop, AnimValue)>,
        vars: &mut variables::Samples,
    ) {
        use TransitionEventKind::*;
        let e = &self.effect;
        let unlinked = self.position == Some(Progress::Unlinked);
        let driven = e.scroll.is_some() && !unlinked;
        // The time, and the effect's own times in the same unit: seconds, or for a timeline
        // fractions of its range.
        let (local, one, delay, end_delay) = if driven {
            let Some(Progress::At(position)) = self.position else {
                return;
            };
            let total = e.delay + e.duration * e.iterations + e.end_delay;
            if e.duration == 0. {
                // `auto`: the iterations fill the range, and delays in seconds mean nothing.
                let one = if e.iterations > 0. {
                    1. / e.iterations
                } else {
                    0.
                };
                (position, one, 0., 0.)
            } else if total > 0. && total.is_finite() {
                (
                    position,
                    e.duration / total,
                    e.delay / total,
                    e.end_delay / total,
                )
            } else {
                (position, 0., 0., 0.)
            }
        } else {
            let local = if unlinked { 0. } else { self.local(at) };
            (local, e.duration, e.delay, e.end_delay)
        };
        // Align exact millisecond boundaries despite decimal rounding in
        // repeated durations (e.g. 3 * 100ms versus a pump at 300ms).
        let backwards = !driven && !unlinked && e.rate() < 0.;
        if backwards && local <= 0. && !e.paused {
            self.anchor = None;
            self.held = 0.;
        }
        let elapsed = if backwards { local.max(0.) } else { local } - delay;
        let elapsed = if elapsed.abs() < 1e-12 { 0. } else { elapsed };
        let duration = if one == 0. { 0. } else { one * e.iterations };
        let end = (duration + delay + end_delay).max(0.);
        let before_bound = delay.min(end).max(0.);
        let after_bound = (delay + duration).min(end).max(0.);
        // A clock has passed a boundary that it has reached; the ends of a timeline's range
        // belong to the effect.
        let phase = if driven {
            if local < before_bound - 1e-9 {
                Phase::Before
            } else if local > after_bound + 1e-9 || (duration == 0. && local >= after_bound) {
                Phase::After
            } else {
                Phase::Active
            }
        } else if local < before_bound || (backwards && local == before_bound) {
            Phase::Before
        } else if local > after_bound || (!backwards && (after_bound - local).abs() < 1e-12) {
            Phase::After
        } else {
            Phase::Active
        };
        let overall = match phase {
            Phase::Before if one > 0. => ((local - delay) / one).clamp(0., e.iterations),
            Phase::Before => 0.,
            Phase::Active => {
                let t = elapsed / one;
                if (t - t.round()).abs() < 1e-12 {
                    t.round()
                } else {
                    t
                }
            }
            Phase::After if one > 0. && end_delay < 0. => {
                ((local.min(end) - delay) / one).clamp(0., e.iterations)
            }
            Phase::After if e.iterations.is_infinite() => 1.,
            Phase::After => e.iterations,
        } + e.iteration_start;
        // At an integral end the boundary belongs to the preceding iteration.
        let (iteration, fraction) = if phase != Phase::Before
            && e.iterations > 0.
            && overall > 0.
            && overall.fract() == 0.
            && (one == 0. || elapsed >= duration - 1e-9)
        {
            (overall - 1., 1.)
        } else {
            (overall.floor(), overall.fract())
        };
        match (self.phase, phase) {
            (Phase::Before, Phase::Active | Phase::After) => self.emit(
                key,
                events,
                AnimationStart,
                (-delay).clamp(0., duration),
                local,
            ),
            (Phase::After, Phase::Active | Phase::Before) => {
                self.emit(key, events, AnimationStart, duration, local)
            }
            // Coalesce skipped iterations, even after a huge clock jump.
            (Phase::Active, Phase::Active) if iteration != self.iteration => {
                self.emit(key, events, AnimationIteration, iteration * one, local)
            }
            _ => {}
        }
        if self.phase != phase {
            if phase == Phase::After {
                self.emit(key, events, AnimationEnd, duration, local);
            }
            if phase == Phase::Before {
                self.emit(
                    key,
                    events,
                    AnimationEnd,
                    (-delay).clamp(0., duration),
                    local,
                );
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

        let before = if reverse {
            phase == Phase::After
        } else {
            phase == Phase::Before
        };
        let progress = if e.script() {
            let eased = e.timing.apply(progress);
            if eased.is_finite() { eased } else { 0. }
        } else {
            progress
        };
        // A script animation's effect timing is applied above to the iteration progress, so
        // keyframe segments without an easing of their own interpolate linearly (the effect's
        // timing must not apply a second time). See Web Animations 1 §4.5.
        let fallback = if e.script() {
            &TimingFunction::Linear
        } else {
            &e.timing
        };
        for track in e.variables.iter() {
            let kind = &track.prop.1;
            let old_index = vars.iter().position(|(k, _)| *k == track.prop.0);
            let base = old_index
                .and_then(|i| vars.get(i).map(|(_, v)| v.clone()))
                .or_else(|| track.base.as_deref().cloned())
                .or_else(|| track.points.first().map(|p| p.1.clone()))
                .unwrap_or(crate::custom::CustomValue::Initial);
            let (a, b, p, i) = segment(track, None, progress, before, fallback);
            let last = track.points.len().saturating_sub(1);
            let a_final = variable_endpoint(
                kind,
                e,
                track,
                i - 1,
                &base,
                a,
                i - 1 == 0 && track.implicit_start,
                b,
            );
            let b_final = variable_endpoint(
                kind,
                e,
                track,
                i,
                &base,
                b,
                i == last && track.implicit_end,
                a,
            );
            let mut v = if p <= 0. {
                a_final
            } else if p >= 1. {
                b_final
            } else {
                variables::interpolate(kind, &a_final, &b_final, p).unwrap_or_else(|| {
                    if p < 0.5 {
                        a_final.clone()
                    } else {
                        b_final.clone()
                    }
                })
            };
            if let Some(prev) = variable_previous(e, track, kind, iteration)
                && let Some(acc) = variables::combine(kind, Composite::Accumulate, &prev, &v)
            {
                v = acc;
            }
            if let Some((_, value)) = old_index.and_then(|i| vars.get_mut(i)) {
                *value = v;
            } else {
                vars.push((track.prop.0.clone(), v));
            }
        }
        for track in e.tracks.iter() {
            let underlying = values
                .iter()
                .find(|(p, _)| *p == track.prop)
                .map(|(_, v)| v);
            let (a, b, p, i) = segment(track, underlying, progress, before, fallback);
            let start = composition::endpoint(e, track, i - 1, underlying, a);
            let end = composition::endpoint(e, track, i, underlying, b);
            let (a, b) = (start.as_ref().unwrap_or(a), end.as_ref().unwrap_or(b));
            let previous = composition::previous(e, track, iteration);
            let accumulated = previous.as_ref().and_then(|v| {
                Some((
                    composition::iteration_value(v, a)?,
                    composition::iteration_value(v, b)?,
                ))
            });
            let (a, b) = accumulated.as_ref().map_or((a, b), |(x, y)| (x, y));
            let value = if let Some(shown) = shown_between(a, b) {
                if p <= 0. {
                    a.clone()
                } else if p >= 1. {
                    b.clone()
                } else {
                    shown
                }
            } else {
                interpolate_with(a, b, p, e.allow_keywords)
                    .unwrap_or_else(|| if p < 0.5 { a.clone() } else { b.clone() })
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
        let mut vars = Vec::new();
        for run in &mut self.runs {
            run.sample(key, at, events, &mut values, &mut vars);
        }
        if values == self.values && vars == self.variables {
            return false;
        }
        self.variables = vars;
        self.values = values;
        true
    }
    fn running(&self) -> usize {
        self.runs.iter().filter(|r| r.advancing()).count()
    }
    fn can_rest(&self) -> bool {
        self.runs
            .iter()
            .all(|r| r.only_paints() && r.effect.rate() > 0.)
    }
    /// Whether all it does is to wait for its start.
    fn waits(&self) -> bool {
        let mut runs = self.runs.iter().filter(|r| r.advancing());
        runs.all(|r| r.phase == Phase::Before && r.effect.rate() > 0.)
    }
    /// When its next event is due, or the next start.
    fn next_event(&self, now: Instant) -> Option<Instant> {
        let runs = self.runs.iter().filter(|r| r.advancing());
        let next = runs.filter_map(|r| r.next_event(now));
        let next = next.map(|s| now + std::time::Duration::from_secs_f64(s.min(3600.) + 1e-6));
        next.min()
    }
    /// Its events until `now`; the values stay as old as they are.
    fn tell(&mut self, key: Target, now: Instant, events: &mut Vec<TransitionEvent>) {
        for run in &mut self.runs {
            run.sample(key, Some(now), events, &mut Vec::new(), &mut Vec::new());
        }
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
        self.driven.retain(|(id, _)| doc.contains(*id));
    }
    /// The scroll-driven effects of every target.
    pub(super) fn driven_effects(&self) -> impl Iterator<Item = (Target, &ScrollDriven)> {
        self.driven.iter().flat_map(|&key| {
            let runs = self.targets.get(&key).map_or(&[][..], |s| &s.runs);
            runs.iter()
                .filter_map(move |r| Some((key, r.effect.scroll.as_deref()?)))
        })
    }
    /// Puts every scroll-driven effect where `progress` has its timeline and samples the
    /// targets again; returns those whose values changed.
    pub(super) fn place(
        &mut self,
        at: Option<Instant>,
        events: &mut Vec<TransitionEvent>,
        progress: impl Fn(Target, &ScrollDriven) -> Option<Progress>,
    ) -> Vec<Target> {
        self.unplaced = false;
        let mut keys: Vec<_> = self.driven.iter().copied().collect();
        keys.sort_by_key(target_order);
        keys.retain(|&key| {
            let Some(stack) = self.targets.get_mut(&key) else {
                return false;
            };
            for run in &mut stack.runs {
                if let Some(driven) = run.effect.scroll.clone()
                    // A paused one stays where it was.
                    && !(run.effect.paused && run.position.is_some())
                {
                    run.position = progress(key, &driven);
                }
            }
            stack.sample(key, at, events)
        });
        keys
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
        let before = old.len();
        let mut kept = 0;
        // CSS Animations §3.10: match repeated names from the end without restarting.
        for effect in effects.iter().take(MAX_EFFECTS - self.count).rev() {
            let mut known = false;
            let mut run = if (!fresh || effect.script())
                && let Some(i) = old.iter().rposition(|r| {
                    r.effect.name == effect.name && r.effect.script() == effect.script()
                }) {
                let run = old.remove(i);
                known = run.effect.scroll == effect.scroll;
                kept += usize::from(run.effect == *effect);
                run
            } else {
                Playing {
                    effect: effect.clone(),
                    held: effect.control.as_ref().map_or(0., |c| c.time),
                    anchor: None,
                    phase: Phase::Before,
                    iteration: 0.,
                    position: None,
                }
            };
            self.unplaced |= effect.scroll.is_some() && !known;
            if let Some(c) = &effect.control
                && run.effect.control.as_ref() != Some(c)
            {
                run.held = c.time;
                run.anchor = None;
            }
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
        // The restyle that shows the values of a resting one does not wake it.
        if kept != before || kept != stack.runs.len() {
            (stack.due, stack.told) = (None, None);
            self.awake = true;
        }
        // Nor does it get new values because something else was restyled.
        let changed = stack.due.is_none() && stack.sample(key, at, events);
        if stack.runs.iter().any(|r| r.effect.scroll.is_some()) {
            self.driven.insert(key);
        } else {
            self.driven.remove(&key);
        }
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
        mut unseen: Option<Unseen<'_>>,
    ) {
        self.awake = false;
        if self.running == 0 {
            return;
        }
        let mut heard = None;
        // They get their new values together: each time costs a frame.
        let due = (self.targets.values()).any(|s| s.due.is_some_and(|due| due <= now));
        let mut keys: Vec<_> = self.targets.keys().copied().collect();
        keys.sort_by_key(target_order);
        for key in keys {
            let stack = self.targets.get_mut(&key).unwrap();
            let active = stack.running();
            if active == 0 {
                (stack.due, stack.told) = (None, None);
                continue;
            }
            let rests =
                stack.can_rest() && unseen.as_mut().is_some_and(|u| (u.unseen)(key.0, key.1));
            if rests && !due && stack.due.is_some() {
                if stack.told.is_some_and(|told| told <= now) {
                    stack.tell(key, now, events);
                    stack.told = stack.next_event(now);
                    self.running = self.running - active + stack.running();
                }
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
            (stack.due, stack.told) = (None, None);
            if stack.running() == 0 {
                // It has ended.
            } else if rests && let Some(u) = &mut unseen {
                stack.due = Some(now + REST);
                if *heard.get_or_insert_with(|| (u.heard)()) {
                    stack.told = stack.next_event(now);
                }
            } else {
                if stack.waits() {
                    stack.told = stack.next_event(now);
                }
                self.awake |= stack.told.is_none();
            }
            self.running = self.running - active + stack.running();
        }
    }
    /// When the first one that rests or waits wants a tick.
    pub(super) fn due(&self) -> Option<Instant> {
        let times = self.targets.values().flat_map(|s| [s.due, s.told]);
        times.flatten().min()
    }
    /// See [`Transitions::catch_up`].
    pub(super) fn catch_up(
        &mut self,
        now: Instant,
        mut of: impl FnMut(NodeId) -> bool,
        events: &mut Vec<TransitionEvent>,
    ) -> Vec<Target> {
        let mut changed = Vec::new();
        for (key, stack) in &mut self.targets {
            if stack.due.is_some() && of(key.0) {
                self.running -= stack.running();
                if stack.sample(*key, Some(now), events) {
                    changed.push(*key);
                }
                self.running += stack.running();
            }
        }
        changed
    }
}

fn segment<'a, P, V>(
    track: &'a crate::animation::Track<P, V>,
    underlying: Option<&'a V>,
    progress: f32,
    before: bool,
    timing: &TimingFunction,
) -> (&'a V, &'a V, f32, usize) {
    let points = &track.points;
    let i = points
        .partition_point(|p| p.0 <= progress)
        .clamp(1, points.len() - 1);
    let (start, a, easing) = &points[i - 1];
    let (end, b, _) = &points[i];
    // The underlying value of an implicit endpoint includes earlier
    // animations on this property, sampled at the current time.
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
    let easing = easing.as_ref().unwrap_or(timing);
    let progress = (progress - start) / (end - start);
    // During backwards fill a step at the origin has not happened yet.
    let p = match easing {
        TimingFunction::Steps(n, pos) => steps_at(*n, *pos, progress, before),
        _ => easing.apply(progress),
    };
    let p = if p.is_finite() {
        p.clamp(-1e6, 1e6)
    } else {
        0.
    };

    (a, b, p, i)
}

/// The composite operation of the custom-property keyframe at index `i`.
fn variable_op(e: &Effect, track: &variables::VariableTrack, i: usize) -> Composite {
    let offset = track.points.get(i).map_or(0., |p| p.0);
    e.composition
        .iter()
        .rev()
        .find(|(o, _)| *o == offset)
        .map_or(e.composite, |(_, op)| *op)
}

/// One endpoint of a custom-property keyframe segment after composition with the underlying
/// value. An implicit endpoint of a replace animation is the underlying value; of an additive
/// or accumulating one it is the neutral value combined with the underlying value.
#[allow(clippy::too_many_arguments)]
fn variable_endpoint(
    kind: &variables::Kind,
    e: &Effect,
    track: &variables::VariableTrack,
    index: usize,
    base: &crate::custom::CustomValue,
    raw: &crate::custom::CustomValue,
    implicit: bool,
    other: &crate::custom::CustomValue,
) -> crate::custom::CustomValue {
    let op = if implicit {
        let other_index = if index == 0 {
            1.min(track.points.len().saturating_sub(1))
        } else {
            track.points.len().saturating_sub(2)
        };
        variable_op(e, track, other_index)
    } else {
        variable_op(e, track, index)
    };
    if implicit {
        if op == Composite::Replace {
            return base.clone();
        }
        if let Some(neutral) = variables::neutral(kind, other)
            && let Some(v) = variables::combine(kind, op, base, &neutral)
        {
            return v;
        }
        return base.clone();
    }
    if op == Composite::Replace {
        return raw.clone();
    }
    variables::combine(kind, op, base, raw).unwrap_or_else(|| raw.clone())
}

/// The final keyframe of the completed iterations accumulated for `iterationComposite:
/// accumulate`, as the standard track composition does.
fn variable_previous(
    e: &Effect,
    track: &variables::VariableTrack,
    kind: &variables::Kind,
    iteration: f64,
) -> Option<crate::custom::CustomValue> {
    if !e.control.as_ref()?.iteration_accumulate || iteration < 1. || track.implicit_end {
        return None;
    }
    let mut count = iteration as u32;
    let mut add = track.points.last()?.1.clone();
    let mut sum = None;
    while count != 0 {
        if count & 1 != 0 {
            sum = Some(match sum {
                Some(v) => variables::combine(kind, Composite::Accumulate, &v, &add)?,
                None => add.clone(),
            });
        }
        count >>= 1;
        if count != 0 {
            add = variables::combine(kind, Composite::Accumulate, &add, &add)?;
        }
    }
    sum
}

impl Transitions {
    /// Author animations for the Web Animations bindings. Never return stylesheet source.
    pub fn css_animations(&self) -> Vec<(NodeId, lode_dom::WebAnimation)> {
        let mut rows = Vec::new();
        let mut budget = 1_048_576;
        let mut keys: Vec<Target> = self.animations.targets.keys().copied().collect();
        keys.sort_by_key(target_order);
        for key in keys {
            let Some(stack) = self.animations.targets.get(&key) else {
                continue;
            };
            let (node, which) = key;
            let pseudo = crate::animation::pseudo_name(which);
            for run in &stack.runs {
                let e = &run.effect;
                let scroll = e.scroll.is_some();
                // A scroll-driven one is listed while its timeline is active, wherever that is.
                let gone = if scroll {
                    run.position.is_none()
                } else {
                    run.phase == Phase::After && !matches!(e.fill, "forwards" | "both")
                };
                if e.script() || gone {
                    continue;
                }
                if rows.len() >= 256 {
                    break;
                }
                rows.push((
                    node,
                    web_animation(e, pseudo, run.local(self.last_frame), &mut budget),
                ));
            }
        }
        self.append_transitions(&mut rows, &mut budget);
        // Tree order; an element before its generated boxes, and its transitions before its
        // animations (Web Animations 1 §5.4).
        rows.sort_by_key(|(node, a)| {
            let box_rank = match a.pseudo.as_str() {
                "" => 0,
                "::marker" => 1,
                "::before" => 2,
                "::after" => 3,
                _ => 4,
            };
            (
                node.index(),
                node.generation(),
                box_rank,
                u8::from(!a.transition),
            )
        });
        rows
    }
}

/// A read-only copy of an isolated stacking context's timing state. It has no
/// document or JS references and never posts events back to the view.
#[derive(Clone, Debug)]
pub struct LayerMotion {
    node: NodeId,
    animations: Stack,
    transitions: Vec<Run>,
    opacity: f32,
    transform: Vec<TransformFunction>,
    filters: Vec<crate::FilterFunction>,
    pub origin: crate::TransformOrigin,
}
impl LayerMotion {
    pub fn advancing(&self, at: Instant) -> bool {
        self.transitions.iter().any(|r| r.elapsed(at) < r.duration)
            || self.animations.runs.iter().any(|r| {
                r.advancing()
                    && if r.effect.rate() < 0. {
                        r.local(Some(at)) > 0.
                    } else {
                        r.local(Some(at))
                            < r.duration() + r.effect.delay + r.effect.end_delay.min(0.)
                    }
            })
    }
    /// Sample both properties together, with the same ordering as the cascade.
    pub fn sample(&self, at: Instant) -> (f32, Vec<TransformFunction>) {
        let (alpha, matrix, _) = self.sample_with_filters(at);
        (alpha, matrix)
    }
    /// Sample the complete layer once, including its pre-opacity filter list.
    pub fn sample_with_filters(
        &self,
        at: Instant,
    ) -> (f32, Vec<TransformFunction>, Vec<crate::FilterFunction>) {
        let mut filters = self.filters.clone();
        let mut opacity = self.opacity;
        let mut transform = self.transform.clone();
        let mut scratch = self.animations.clone();
        scratch.sample((self.node, None), Some(at), &mut Vec::new());
        for (prop, value) in scratch
            .values
            .into_iter()
            .chain(self.transitions.iter().map(|r| {
                (
                    r.prop,
                    if r.elapsed(at) >= r.duration {
                        r.to.clone()
                    } else {
                        r.value(Some(at))
                    },
                )
            }))
        {
            match (prop, value) {
                (Prop::Opacity, AnimValue::Number(n)) => opacity = n.clamp(0., 1.),
                (Prop::Transform, AnimValue::Transform(t)) => transform = t,
                (Prop::Filter, AnimValue::Filters(f)) => filters = f,
                _ => {}
            }
        }
        (opacity, transform, filters)
    }
}
impl ComputedStyle {
    /// Keyframes that need a stacking context even at an identity endpoint.
    pub fn animated_layer(&self) -> bool {
        self.animation.as_ref().is_some_and(|a| {
            a.effects.iter().any(|e| {
                e.tracks.iter().any(|t| {
                    matches!(
                        t.prop,
                        Prop::Opacity
                            | Prop::Filter
                            | Prop::Transform
                            | Prop::Translate
                            | Prop::Rotate
                            | Prop::Scale
                    )
                })
            })
        })
    }
}
impl Transitions {
    pub fn layer_motion(&self, node: NodeId, styles: &StyledDocument) -> Option<LayerMotion> {
        let key = (node, None);
        let stack = self.animations.targets.get(&key);
        let runs = self.records.get(&key).map_or(&[][..], |r| &r.running[..]);
        let supported = |prop| matches!(prop, Prop::Opacity | Prop::Transform | Prop::Filter);
        // Keep two independent matrix stages so that clamping is preserved between
        // primitives. Inspect future keyframes too, even if the current value is none.
        let eligible = |list: &[crate::FilterFunction]| {
            list.len() <= 2
                && list.iter().all(|f| {
                    !matches!(
                        f,
                        crate::FilterFunction::Blur(_) | crate::FilterFunction::DropShadow { .. }
                    )
                })
        };
        let fits = |v: &AnimValue| !matches!(v,AnimValue::Filters(fs) if !eligible(fs));
        if self.records.get(&key).is_some_and(|r| !r.custom.is_empty())
            || runs.iter().any(|r| r.control.is_some())
        {
            return None;
        }
        if runs.is_empty() && stack.is_none_or(|s| s.running() == 0) {
            return None;
        }
        if runs
            .iter()
            .any(|r| !supported(r.prop) || r.start.is_none() || !fits(&r.from) || !fits(&r.to))
            || stack.is_some_and(|s| {
                s.runs.iter().any(|r| {
                    !r.effect.variables.is_empty()
                        || r.effect.tracks.iter().any(|t| {
                            !supported(t.prop)
                                || t.base.as_deref().is_some_and(|v| !fits(v))
                                || t.points.iter().any(|(_, v, _)| !fits(v))
                        })
                        || (r.advancing() && r.anchor.is_none())
                })
            })
        {
            return None;
        }
        let style = styles.get(node)?;
        let filters = match styles.anim_base(node, Prop::Filter) {
            Some(AnimValue::Filters(fs)) => fs,
            _ => &style.filter,
        };
        if style.individual_transforms.is_some() || !eligible(filters) || !eligible(&style.filter) {
            return None;
        }
        Some(LayerMotion {
            filters: filters.clone(),
            node,
            animations: stack.cloned().unwrap_or_default(),
            transitions: runs.to_vec(),
            opacity: match styles.anim_base(node, Prop::Opacity) {
                Some(AnimValue::Number(v)) => *v,
                _ => style.opacity,
            },
            transform: match styles.anim_base(node, Prop::Transform) {
                Some(AnimValue::Transform(v)) => v.clone(),
                _ => style.transform.clone(),
            },
            origin: style.transform_origin.clone(),
        })
    }
}
