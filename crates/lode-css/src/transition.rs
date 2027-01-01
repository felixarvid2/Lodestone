//! CSS Animations and CSS Transitions Level 1: the `transition-*` properties, timing functions, interpolation of
//! computed values, and the state of the running transitions of one document.
//!
//! # Model
//!
//! The five longhands (`transition-property`, `-duration`, `-timing-function`, `-delay`,
//! `-behavior`) and the `transition` shorthand are parsed here and computed into one
//! [`TransitionStyle`] per element (`ComputedStyle::transition`, `None` when all five have their
//! initial values, which is the common case and costs nothing).
//!
//! The animated values are not part of the cascade proper. A [`Transitions`] (owned by the
//! embedder, `lodestone`) holds the running transitions and their current values as
//! [`Overrides`]; the cascade applies them on top of an element's computed style (the
//! "animations origin") before its children inherit from it, and keeps the values it replaced
//! (the after-change values) in the [`crate::StyledDocument`] (see
//! [`crate::StyledDocument::anim_base`]). An element with overrides is never a style sharing
//! source or target.
//!
//! After each rendering update the embedder calls [`Transitions::after_style`], which compares
//! the after-change values of the elements with a non-initial `transition-*` style with the ones
//! it saw last time and starts, reverses or cancels transitions (CSS Transitions 1 §3). It only
//! examines what the update recomputed: the cascade notes every element it visits that has or
//! had a transition style (an incremental restyle visits every element whose style can have
//! changed, children reached by an inherited change included), plus the elements with running
//! transitions; only after a full restyle (a new `StyledDocument`) does it walk the document.
//! The before-change value of a property no transition was recorded for is the element's stored
//! style: the cascade notes it when it restyles the element, and after a full restyle (a sheet
//! change, container queries, a resize) the embedder hands the replaced document over with
//! [`crate::StyledDocument::keep_before_change`]. An element inserted since the last style change
//! (new, moved, or back after it was taken out) has no before-change style: the embedder notes
//! the inserted subtrees' roots from the mutation log ([`Transitions::note_mutations`]), and
//! `after_style` checks a candidate's ancestors against them on the walk up that tells whether it
//! is in the tree, so the cost does not grow with the size of the subtrees.
//! The embedder also calls [`Transitions::tick`] with the frame time, which advances them,
//! completes them and queues
//! the `transitionrun` / `transitionstart` / `transitionend` / `transitioncancel` events.
//! Both return the elements whose overrides changed; the embedder restyles them.
//!
//! # Starting styles
//!
//! `@starting-style` rules (CSS Transitions 2 §3.3; at top level, nested in style rules, and
//! inside `@media`, `@supports`, `@layer`, ...) are kept in the sheet's rule list in source order
//! with a flag, and indexed apart from the others, so they never apply to after-change styles.
//! When the cascade computes an element or a `::before` / `::after` / `::marker` box that has a
//! transition style and that a starting rule matches, it also computes its starting style: the
//! cascade again with the starting rules added (they cascade like any other rules, so they do
//! not necessarily win), inheriting from the parent's after-change style. At most
//! `cascade::MAX_STARTING_STYLES_PER_PASS` per pass. `after_style` uses it in place of the
//! before-change style of a target that has none: no record and no rendered previous style
//! (inserted, moved, shown from `display: none`, or present at the document's first style),
//! so such a target transitions from it. An element only taken for inserted because the
//! mutation log overflowed uses it only when it really had no rendered style.
//!
//! # What interpolates
//!
//! See [`ANIMATABLE`]: colours (sRGB, premultiplied by alpha), `opacity`, lengths, percentages
//! and `calc()` of a length and a percentage (`width`, `height`, `min-*`, `max-*`, margins,
//! paddings, insets, `text-indent`), px values (border and outline widths, `outline-offset`,
//! `letter-spacing`, `word-spacing`), numbers (`flex-grow`, `flex-shrink`), integers (`order`,
//! `math-depth`, `z-index` other than `auto`), `visibility`, `transform` (matching function lists, or a 2D
//! matrix decomposition when both lists are free of percentages) and `box-shadow` (lists are
//! padded with transparent zero shadows; matching `inset`). Any other property, and a pair of
//! values of a listed property that cannot be interpolated (`auto` and a length, a `calc()` with
//! `min()` / `max()`, ...), is discrete: it does not transition, unless
//! `transition-behavior: allow-discrete` is set, which flips the value half way (only for the
//! listed properties). `display` transitions only with `allow-discrete`: between `none` and
//! another value the other value shows for the whole transition, so an element set to
//! `display: none` stays rendered (its other transitions running) until its `display` transition
//! ends. `content-visibility` too transitions only with `allow-discrete`: between `hidden` and
//! another value the other value shows for the whole transition, so contents set to `hidden`
//! stay rendered until it ends. An element whose style was `display: none` has no
//! before-change style: when it is shown it transitions from its starting style, if it has one.
//! Nor have its descendants (and their generated boxes), which had no style either: the cascade
//! notes an element shown by an incremental restyle (`StyledDocument::note_shown`),
//! `after_style` treats everything below it like an inserted subtree, and when starting rules
//! exist the incremental restyle recomputes the shown subtree (not the `display: none` subtrees
//! inside it) so that its starting styles are computed. After a full restyle the replaced styles
//! say the same.
//! Web Animations reads computed effects and controls playback through the document.
//!
//! # Generated boxes
//!
//! `::before`, `::after` and `::marker` ([`TRANSITION_PSEUDOS`]) transition as elements do:
//! their records and animated values are keyed by (element, pseudo-element), the cascade applies
//! the animated values to the box's style when it computes it with its element (and keeps the
//! after-change values, see `StyledDocument::pseudo_anim_base`; those of the properties it
//! inherits from an animated element are the element's), and their events carry
//! [`TransitionEvent::pseudo`] and go to the element. `after_style` and `tick` return the
//! element of a box whose animated values changed: a restyle of the element computes its boxes
//! again. A box takes part while it is generated (`content` other than `none`, `display` other
//! than `none`, for `::marker` a list item with a matching rule) and its element is rendered;
//! a discrete transition to `display: none` keeps the box shown until its end. The marker
//! keeps its computed style even when hidden so layout can suppress the default bullet.
//! A generated box's first-line style shares its running values, records and events.
//!
//! # Known deviations
//!
//! - An element that inherits a property from an animated parent takes the parent's
//!   after-change value as its own (the cascade passes the after-change values of animated
//!   inherited properties down to the children that inherit them); a property that is not
//!   inherited but declared `inherit` takes the parent's animated value as its after-change
//!   value, and so does a value that depends on an animated one (`currentcolor`, `em`).
//! - `currentcolor` in `box-shadow` resolves against the element's own colour when it starts.
//! - An overflowed mutation log (see `lode_dom::MutationBatch::overflowed`) does not say what was
//!   inserted: every element without running transitions is then treated as inserted, so no
//!   transition starts on one in that update; elements with running transitions keep them (and
//!   start or retarget as usual), even one that was in fact moved.
//!
//! # Caps
//!
//! At most [`MAX_RUNNING_PER_ELEMENT`] running transitions per element and per generated box,
//! and [`MAX_RUNNING_PER_DOCUMENT`] per document, those of generated boxes included; a transition that would exceed a cap is not
//! started (the property takes its after-change value at once). Lists in the `transition-*`
//! properties hold at most [`MAX_TRANSITION_LIST`] items (a longer one is invalid).

use std::collections::{HashMap, HashSet};
pub(crate) mod composition;
mod custom_properties;
mod keyframes;
mod matrix3d;
mod playback;
use crate::animation::variables::Samples;
pub(crate) type VariableSamples = (Samples, Samples);
/// The before-change values of the custom properties a style change transitions.
pub(crate) type BeforeValues = Vec<(Arc<str>, crate::custom::CustomValue)>;
pub use keyframes::{LayerMotion, Unseen};
use std::sync::Arc;
use std::time::Instant;

use lode_dom::{Document, NodeId};

use crate::properties::{Prop, longhands_of};
use crate::tokenizer::Token;
use crate::{
    BoxShadow, Calc, CalcSize, CalcSizeBasis, Color, ComputedStyle, Display, InterpolateSize,
    LengthPercentage, LengthPercentageAuto, Linear, PseudoElement, SizeKeyword, StyledDocument,
    TransformFunction, Visibility,
};

/// Most items in one `transition-*` list; a longer list is invalid.
pub const MAX_TRANSITION_LIST: usize = 256;
/// Most points of a `linear()` easing. Animation libraries sample a spring or a curve of their own
/// every 10 ms: 2000 points for 20 s.
const MAX_LINEAR_POINTS: usize = 8192;
/// Most running transitions on one element, and on each of its generated boxes
/// ([`TRANSITION_PSEUDOS`]).
pub const MAX_RUNNING_PER_ELEMENT: usize = 64;
/// Most running transitions in one document, those of generated boxes included.
pub const MAX_RUNNING_PER_DOCUMENT: usize = 4096;
/// Most transition events queued between two [`Transitions::take_events`]; later ones are
/// dropped (a script that restarts and cancels transitions in a loop without a frame).
pub const MAX_QUEUED_EVENTS: usize = 4 * MAX_RUNNING_PER_DOCUMENT;
/// Longest duration or delay kept, in seconds (larger values are clamped).
pub(crate) const MAX_TIME_S: f32 = 1.0e7;

/// The pseudo-elements that transition like elements, in the order their events come after
/// their element's (the tree order of their boxes).
pub(crate) const TRANSITION_PSEUDOS: [PseudoElement; 3] = [
    PseudoElement::Marker,
    PseudoElement::Before,
    PseudoElement::After,
];

/// What transitions: an element (`None`) or one of its generated boxes.
type Target = (NodeId, Option<PseudoElement>);

/// Sorts targets in tree-arena order, an element before its generated boxes.
fn target_order(t: &Target) -> (usize, u32, usize) {
    let rank = match t.1 {
        None => 0,
        Some(w) => 1 + TRANSITION_PSEUDOS.iter().position(|&p| p == w).unwrap_or(0),
    };
    (t.0.index(), t.0.generation(), rank)
}

/// The style of the generated box `which` of `el`, if it generates one: a `::marker` with
/// `content: none` generates none.
fn pseudo_style(
    styles: &StyledDocument,
    el: NodeId,
    which: PseudoElement,
) -> Option<&ComputedStyle> {
    styles.pseudo(el, which).filter(|s| {
        which != PseudoElement::Marker || s.content.as_ref().is_none_or(|c| !c.is_empty())
    })
}

/// The `transition-*` longhands, in the order of [`TransitionStyle`]'s lists.
pub(crate) const TRANSITION_PROPS: [Prop; 5] = [
    Prop::TransitionProperty,
    Prop::TransitionDuration,
    Prop::TransitionTimingFunction,
    Prop::TransitionDelay,
    Prop::TransitionBehavior,
];

/// The `<step-position>` of `steps()`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StepPosition {
    JumpStart,
    JumpEnd,
    JumpNone,
    JumpBoth,
}

/// An `<easing-function>`.
#[derive(Clone, Debug, PartialEq)]
pub enum TimingFunction {
    Linear,
    /// `cubic-bezier(x1, y1, x2, y2)`; the keywords `ease`, `ease-in`, ... are stored as this.
    CubicBezier(f32, f32, f32, f32),
    /// `steps(n, position)`; `step-start` and `step-end` too.
    Steps(u32, StepPosition),
    /// `linear(...)`: (input, output) points with ascending inputs.
    Points(Arc<[(f32, f32)]>),
}

impl TimingFunction {
    pub const EASE: TimingFunction = TimingFunction::CubicBezier(0.25, 0.1, 0.25, 1.0);

    /// The output progress for the input progress `x` (`0..=1`).
    pub fn apply(&self, x: f32) -> f32 {
        match self {
            TimingFunction::Linear => x,
            TimingFunction::CubicBezier(x1, y1, x2, y2) => cubic_bezier(*x1, *y1, *x2, *y2, x),
            TimingFunction::Steps(n, pos) => steps(*n, *pos, x),
            TimingFunction::Points(points) => linear_points(points, x),
        }
    }
}

pub(crate) fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if x <= 0.0 || x >= 1.0 {
        return x.clamp(0.0, 1.0);
    }
    let (x1, y1, x2, y2) = (x1 as f64, y1 as f64, x2 as f64, y2 as f64);
    let bez = |t: f64, a: f64, b: f64| {
        let mt = 1.0 - t;
        3.0 * mt * mt * t * a + 3.0 * mt * t * t * b + t * t * t
    };
    let target = x as f64;
    // Bisection on t: x(t) is monotonic because x1, x2 are in 0..=1.
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    let mut t = target;
    for _ in 0..64 {
        let v = bez(t, x1, x2);
        if (v - target).abs() < 1e-9 {
            break;
        }
        if v < target {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    bez(t, y1, y2) as f32
}

fn steps(n: u32, pos: StepPosition, x: f32) -> f32 {
    steps_at(n, pos, x, false)
}
fn steps_at(n: u32, pos: StepPosition, x: f32, before: bool) -> f32 {
    let n = n.max(1) as f32;
    let x = x.clamp(0.0, 1.0);
    let mut step = (x * n).floor();
    if matches!(pos, StepPosition::JumpStart | StepPosition::JumpBoth) {
        step += 1.0;
    }
    if before && (x * n).fract() == 0. {
        step -= 1.;
    }
    let jumps = match pos {
        StepPosition::JumpStart | StepPosition::JumpEnd => n,
        StepPosition::JumpNone => n - 1.0,
        StepPosition::JumpBoth => n + 1.0,
    };
    if x >= 1.0 && !before {
        // At the end the output is 1 (the last step's top).
        return 1.0;
    }
    if jumps <= 0.0 {
        return 0.0;
    }
    (step / jumps).clamp(0.0, 1.0)
}

fn linear_points(points: &[(f32, f32)], x: f32) -> f32 {
    let Some(first) = points.first() else {
        return x;
    };
    let last = points[points.len() - 1];
    if x < first.0 {
        return first.1;
    }
    // Not a number too.
    if x.partial_cmp(&last.0) != Some(std::cmp::Ordering::Less) {
        return last.1;
    }
    // The first point after `x`, and the last one that is not.
    let i = points.partition_point(|p| p.0 <= x);
    let (a, b) = (points[i - 1], points[i]);
    a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
}

/// One item of `transition-property`.
#[derive(Clone, Debug, PartialEq)]
pub enum TransitionTarget {
    All,
    None,
    /// A longhand, or the longhands of a shorthand, with the name as written (lower case).
    Props(Arc<str>, Arc<[PropId]>),
    /// A name this engine does not know: it keeps its place in the list.
    Unknown(Arc<str>),
}

/// A longhand, opaque outside this crate.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PropId(pub(crate) Prop);

impl PropId {
    /// The CSS name, for the animatable longhands (see [`ANIMATABLE`]); `""` for others.
    pub fn name(self) -> &'static str {
        prop_name(self.0)
    }
}

/// The specified value of one `transition-*` longhand.
#[derive(Clone, Debug, PartialEq)]
pub enum TransitionValue {
    Property(Vec<TransitionTarget>),
    /// Durations or delays, in seconds.
    Times(Vec<f32>),
    Timing(Vec<TimingFunction>),
    /// `allow-discrete` (true) or `normal`.
    Behavior(Vec<bool>),
}

/// The computed `transition-*` longhands of an element. The lists other than `property` repeat
/// to its length (CSS Transitions 1 §2).
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionStyle {
    pub property: Vec<TransitionTarget>,
    pub duration: Vec<f32>,
    pub timing: Vec<TimingFunction>,
    pub delay: Vec<f32>,
    pub allow_discrete: Vec<bool>,
    snapshot: custom_properties::Snapshot,
}

impl Default for TransitionStyle {
    fn default() -> Self {
        TransitionStyle {
            property: vec![TransitionTarget::All],
            duration: vec![0.0],
            timing: vec![TimingFunction::EASE],
            delay: vec![0.0],
            allow_discrete: vec![false],
            snapshot: Vec::new(),
        }
    }
}

impl TransitionStyle {
    pub(crate) fn longhand(&self, i: usize) -> TransitionValue {
        match i {
            0 => TransitionValue::Property(self.property.clone()),
            1 => TransitionValue::Times(self.duration.clone()),
            2 => TransitionValue::Timing(self.timing.clone()),
            3 => TransitionValue::Times(self.delay.clone()),
            _ => TransitionValue::Behavior(self.allow_discrete.clone()),
        }
    }

    pub(crate) fn set(&mut self, i: usize, v: &TransitionValue) {
        match (i, v) {
            (0, TransitionValue::Property(p)) => self.property = p.clone(),
            (1, TransitionValue::Times(t)) => self.duration = t.clone(),
            (2, TransitionValue::Timing(t)) => self.timing = t.clone(),
            (3, TransitionValue::Times(t)) => self.delay = t.clone(),
            (4, TransitionValue::Behavior(b)) => self.allow_discrete = b.clone(),
            _ => {}
        }
    }

    /// The parameters that apply to `p`: the last matching item of `transition-property` (CSS
    /// Transitions 1 §2.1). `None` when no item names it.
    pub(crate) fn params(&self, p: Prop) -> Option<Params> {
        let i = self.property.iter().rposition(|t| match t {
            TransitionTarget::All => true,
            TransitionTarget::Props(_, ps) => ps.iter().any(|x| x.0 == p),
            _ => false,
        })?;
        Some(self.at(i))
    }
    fn at(&self, i: usize) -> Params {
        let pick = |v: &[f32]| v.get(i % v.len().max(1)).copied().unwrap_or(0.0);
        Params {
            duration: pick(&self.duration).max(0.0),
            delay: pick(&self.delay),
            timing: self
                .timing
                .get(i % self.timing.len().max(1))
                .cloned()
                .unwrap_or(TimingFunction::EASE),
            allow_discrete: self
                .allow_discrete
                .get(i % self.allow_discrete.len().max(1))
                .copied()
                .unwrap_or(false),
        }
    }

    /// Whether `display` transitions with `allow-discrete`: a box set to `display: none` can
    /// stay rendered while it hides.
    pub(crate) fn hides_discretely(&self) -> bool {
        self.params(Prop::Display).is_some_and(|p| p.allow_discrete)
    }

    /// The animatable properties some item names.
    fn tracked(&self, out: &mut Vec<Prop>) {
        if self.property.contains(&TransitionTarget::All) {
            out.extend_from_slice(&ANIMATABLE);
            return;
        }
        for t in &self.property {
            if let TransitionTarget::Props(_, ps) = t {
                for p in ps.iter() {
                    if ANIMATABLE.contains(&p.0) && !out.contains(&p.0) {
                        out.push(p.0);
                    }
                }
            }
        }
    }
}

/// The parameters of one property's transition.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Params {
    duration: f32,
    delay: f32,
    timing: TimingFunction,
    allow_discrete: bool,
}

// ---- serialization ----

fn list<T>(v: &[T], f: impl Fn(&T) -> String) -> String {
    v.iter().map(f).collect::<Vec<_>>().join(", ")
}

pub(crate) fn time(t: f32) -> String {
    format!("{}s", crate::computed_value::number(f64::from(t)))
}

impl TimingFunction {
    /// The serialization `getComputedStyle` reports.
    pub fn to_css(&self) -> String {
        let n = |v: f32| crate::computed_value::number(f64::from(v));
        match self {
            TimingFunction::Linear => "linear".into(),
            TimingFunction::CubicBezier(a, b, c, d) => match (*a, *b, *c, *d) {
                (0.25, 0.1, 0.25, 1.0) => "ease".into(),
                (0.42, 0.0, 1.0, 1.0) => "ease-in".into(),
                (0.0, 0.0, 0.58, 1.0) => "ease-out".into(),
                (0.42, 0.0, 0.58, 1.0) => "ease-in-out".into(),
                _ => format!("cubic-bezier({}, {}, {}, {})", n(*a), n(*b), n(*c), n(*d)),
            },
            TimingFunction::Steps(k, StepPosition::JumpEnd) => format!("steps({k})"),
            TimingFunction::Steps(k, p) => format!(
                "steps({k}, {})",
                match p {
                    StepPosition::JumpStart => "jump-start",
                    StepPosition::JumpNone => "jump-none",
                    StepPosition::JumpBoth => "jump-both",
                    StepPosition::JumpEnd => "jump-end",
                }
            ),
            TimingFunction::Points(p) => format!(
                "linear({})",
                list(p, |(i, o)| format!("{} {}%", n(*o), n(*i * 100.0)))
            ),
        }
    }
}

/// The resolved values of the `transition-*` longhands, for `getComputedStyle`.
pub(crate) fn serialize(s: &ComputedStyle, longhand: usize) -> String {
    let d = TransitionStyle::default();
    let t = s.transition.as_deref().unwrap_or(&d);
    match longhand {
        0 => list(&t.property, |p| match p {
            TransitionTarget::All => "all".into(),
            TransitionTarget::None => "none".into(),
            TransitionTarget::Props(n, _) | TransitionTarget::Unknown(n) => n.to_string(),
        }),
        1 => list(&t.duration, |v| time(*v)),
        2 => list(&t.timing, TimingFunction::to_css),
        3 => list(&t.delay, |v| time(*v)),
        _ => list(&t.allow_discrete, |b| {
            if *b { "allow-discrete" } else { "normal" }.into()
        }),
    }
}

// ---- parsing ----

/// Splits a value into its top-level components: whitespace separates them, a function with its
/// arguments is one.
pub(crate) fn components(toks: &[Token]) -> Vec<&[Token]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if matches!(toks[i], Token::Whitespace) {
            i += 1;
            continue;
        }
        let start = i;
        if matches!(toks[i], Token::Function(_) | Token::LParen) {
            let mut depth = 0usize;
            while i < toks.len() {
                match toks[i] {
                    Token::Function(_) | Token::LParen => depth += 1,
                    Token::RParen => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
        }
        i += 1;
        out.push(&toks[start..i.min(toks.len())]);
    }
    out
}

fn args(toks: &[Token]) -> Vec<&[Token]> {
    // `toks` is `Function(..) ... RParen`.
    let inner = &toks[1..toks.len().saturating_sub(1)];
    crate::gradient::split_commas(inner)
        .into_iter()
        .map(|a| {
            let s = a
                .iter()
                .position(|t| !matches!(t, Token::Whitespace))
                .unwrap_or(a.len());
            let e = a
                .iter()
                .rposition(|t| !matches!(t, Token::Whitespace))
                .map_or(s, |e| e + 1);
            &a[s..e.max(s)]
        })
        .collect()
}

fn number(toks: &[Token]) -> Option<f32> {
    match toks {
        [Token::Number { value, .. }] if value.is_finite() => Some(*value as f32),
        _ => None,
    }
}

fn parse_time(c: &[Token]) -> Option<f32> {
    parse_seconds(c).map(|t| t as f32)
}
pub(crate) fn parse_seconds(c: &[Token]) -> Option<f64> {
    match c {
        [Token::Dimension { value, unit, .. }] => {
            let v = match unit.to_ascii_lowercase().as_str() {
                "s" => *value,
                "ms" => *value / 1000.0,
                _ => return None,
            };
            // NaNs from a math function become 0 and infinities clamp to the time range.
            Some(if v.is_nan() {
                0.0
            } else if v.is_infinite() {
                v.signum() * f64::from(MAX_TIME_S)
            } else {
                v.clamp(-f64::from(MAX_TIME_S), f64::from(MAX_TIME_S))
            })
        }
        _ => None,
    }
}

fn ident_of(c: &[Token]) -> Option<String> {
    match c {
        [Token::Ident(s)] if s.starts_with("--") => Some(s.clone()),
        [Token::Ident(s)] => Some(s.to_ascii_lowercase()),
        _ => None,
    }
}

/// An `<easing-function>` component.
pub(crate) fn parse_timing(c: &[Token]) -> Option<TimingFunction> {
    if let Some(k) = ident_of(c) {
        return Some(match k.as_str() {
            "linear" => TimingFunction::Linear,
            "ease" => TimingFunction::EASE,
            "ease-in" => TimingFunction::CubicBezier(0.42, 0.0, 1.0, 1.0),
            "ease-out" => TimingFunction::CubicBezier(0.0, 0.0, 0.58, 1.0),
            "ease-in-out" => TimingFunction::CubicBezier(0.42, 0.0, 0.58, 1.0),
            "step-start" => TimingFunction::Steps(1, StepPosition::JumpStart),
            "step-end" => TimingFunction::Steps(1, StepPosition::JumpEnd),
            _ => return None,
        });
    }
    let Some(Token::Function(name)) = c.first() else {
        return None;
    };
    if !matches!(c.last(), Some(Token::RParen)) || c.len() < 2 {
        return None;
    }
    let a = args(c);
    match name.to_ascii_lowercase().as_str() {
        "cubic-bezier" => {
            if a.len() != 4 {
                return None;
            }
            let v: Vec<f32> = a.iter().map(|t| number(t)).collect::<Option<_>>()?;
            if !(0.0..=1.0).contains(&v[0]) || !(0.0..=1.0).contains(&v[2]) {
                return None;
            }
            Some(TimingFunction::CubicBezier(v[0], v[1], v[2], v[3]))
        }
        "steps" => {
            let n = match a.first()? {
                [
                    Token::Number {
                        value,
                        is_int: true,
                    },
                ] if *value >= 1.0 => (*value).min(1e6) as u32,
                _ => return None,
            };
            let pos = match a.len() {
                1 => StepPosition::JumpEnd,
                2 => match ident_of(a[1])?.as_str() {
                    "jump-start" | "start" => StepPosition::JumpStart,
                    "jump-end" | "end" => StepPosition::JumpEnd,
                    "jump-none" => StepPosition::JumpNone,
                    "jump-both" => StepPosition::JumpBoth,
                    _ => return None,
                },
                _ => return None,
            };
            if pos == StepPosition::JumpNone && n < 2 {
                return None;
            }
            Some(TimingFunction::Steps(n, pos))
        }
        "linear" => parse_linear(&a),
        _ => None,
    }
}

/// `linear(<number> <percentage>{0,2}, ...)` (CSS Easing 2 §3.1), with the missing inputs
/// filled in as the specification says.
fn parse_linear(a: &[&[Token]]) -> Option<TimingFunction> {
    if a.len() > MAX_LINEAR_POINTS {
        return None;
    }
    let mut pts: Vec<(Option<f32>, f32)> = Vec::new();
    for item in a {
        let parts = components(item);
        let mut out = None;
        let mut ins = Vec::new();
        for p in parts {
            match p {
                [Token::Number { value, .. }] if out.is_none() && value.is_finite() => {
                    out = Some(*value as f32)
                }
                [Token::Percentage(v)] if ins.len() < 2 && v.is_finite() => {
                    ins.push(*v as f32 / 100.0)
                }
                _ => return None,
            }
        }
        let out = out?;
        if ins.is_empty() {
            pts.push((None, out));
        }
        for i in ins {
            pts.push((Some(i), out));
        }
    }
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len();
    if pts[0].0.is_none() {
        pts[0].0 = Some(0.0);
    }
    if pts[n - 1].0.is_none() {
        pts[n - 1].0 =
            Some(1.0f32.max(pts[..n - 1].iter().filter_map(|p| p.0).fold(0.0, f32::max)));
    }
    // Inputs never decrease.
    let mut max = f32::MIN;
    for p in pts.iter_mut() {
        if let Some(i) = p.0 {
            max = max.max(i);
            p.0 = Some(max);
        }
    }
    // Runs of missing inputs are spaced evenly between their neighbours.
    let mut i = 0;
    while i < n {
        if pts[i].0.is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let mut end = i;
        while pts[end].0.is_none() {
            end += 1;
        }
        let (a0, b0) = (pts[start].0.unwrap_or(0.0), pts[end].0.unwrap_or(1.0));
        for (k, j) in (start + 1..end).enumerate() {
            pts[j].0 = Some(a0 + (b0 - a0) * (k + 1) as f32 / (end - start) as f32);
        }
        i = end;
    }
    let points: Vec<(f32, f32)> = pts
        .into_iter()
        .map(|(i, o)| (i.unwrap_or(0.0), o))
        .collect();
    Some(TimingFunction::Points(points.into()))
}

fn parse_target(name: &str) -> Option<TransitionTarget> {
    Some(match name {
        "all" => TransitionTarget::All,
        "none" => TransitionTarget::None,
        "initial" | "inherit" | "unset" | "default" | "revert" | "revert-layer" => return None,
        n => match longhands_of(crate::standard_name(n)) {
            Some(ps) => TransitionTarget::Props(n.into(), ps.into_iter().map(PropId).collect()),
            None => TransitionTarget::Unknown(n.into()),
        },
    })
}

/// Parses a `transition-*` longhand or the `transition` shorthand into longhand values.
pub(crate) fn parse(name: &str, toks: &[Token]) -> Option<Vec<(Prop, TransitionValue)>> {
    let items = crate::gradient::split_commas(toks);
    if items.len() > MAX_TRANSITION_LIST {
        return None;
    }
    let comps: Vec<Vec<&[Token]>> = items.iter().map(|i| components(i)).collect();
    if comps.iter().any(|c| c.is_empty()) {
        return None;
    }
    fn single<'t>(c: &[&'t [Token]]) -> Option<&'t [Token]> {
        if c.len() == 1 { Some(c[0]) } else { None }
    }
    let v = match name {
        "transition-property" => {
            let mut out = Vec::new();
            for c in &comps {
                let t = parse_target(&ident_of(single(c)?)?)?;
                if t == TransitionTarget::None && comps.len() > 1 {
                    return None;
                }
                out.push(t);
            }
            vec![(Prop::TransitionProperty, TransitionValue::Property(out))]
        }
        "transition-duration" | "transition-delay" => {
            let mut out = Vec::new();
            for c in &comps {
                let t = parse_time(single(c)?)?;
                if name == "transition-duration" && t < 0.0 {
                    return None;
                }
                out.push(t);
            }
            let p = if name == "transition-duration" {
                Prop::TransitionDuration
            } else {
                Prop::TransitionDelay
            };
            vec![(p, TransitionValue::Times(out))]
        }
        "transition-timing-function" => {
            let out = comps
                .iter()
                .map(|c| parse_timing(single(c)?))
                .collect::<Option<Vec<_>>>()?;
            vec![(Prop::TransitionTimingFunction, TransitionValue::Timing(out))]
        }
        "transition-behavior" => {
            let out = comps
                .iter()
                .map(|c| match ident_of(single(c)?)?.as_str() {
                    "allow-discrete" => Some(true),
                    "normal" => Some(false),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            vec![(Prop::TransitionBehavior, TransitionValue::Behavior(out))]
        }
        "transition" => {
            let mut s = TransitionStyle {
                property: Vec::new(),
                duration: Vec::new(),
                timing: Vec::new(),
                delay: Vec::new(),
                allow_discrete: Vec::new(),
                snapshot: Vec::new(),
            };
            for c in &comps {
                let (mut prop, mut dur, mut delay, mut timing, mut beh) =
                    (None, None, None, None, None);
                for part in c {
                    if let Some(t) = parse_time(part) {
                        if dur.is_none() {
                            if t < 0.0 {
                                return None;
                            }
                            dur = Some(t);
                        } else if delay.is_none() {
                            delay = Some(t);
                        } else {
                            return None;
                        }
                    } else if let Some(f) = parse_timing(part).filter(|_| timing.is_none()) {
                        timing = Some(f);
                    } else {
                        let k = ident_of(part)?;
                        match k.as_str() {
                            "allow-discrete" | "normal" if beh.is_none() => {
                                beh = Some(k == "allow-discrete")
                            }
                            _ if prop.is_none() => prop = Some(parse_target(&k)?),
                            _ => return None,
                        }
                    }
                }
                if prop == Some(TransitionTarget::None) && comps.len() > 1 {
                    return None;
                }
                s.property.push(prop.unwrap_or(TransitionTarget::All));
                s.duration.push(dur.unwrap_or(0.0));
                s.delay.push(delay.unwrap_or(0.0));
                s.timing.push(timing.unwrap_or(TimingFunction::EASE));
                s.allow_discrete.push(beh.unwrap_or(false));
            }
            (0..5)
                .map(|i| (TRANSITION_PROPS[i], s.longhand(i)))
                .collect()
        }
        _ => return None,
    };
    Some(v)
}

// ---- values ----

/// The properties that interpolate (see the module documentation).
pub const ANIMATABLE_COUNT: usize = 86;
pub(crate) const ANIMATABLE: [Prop; ANIMATABLE_COUNT] = [
    Prop::Color,
    Prop::BackgroundColor,
    Prop::BorderTopColor,
    Prop::BorderRightColor,
    Prop::BorderBottomColor,
    Prop::BorderLeftColor,
    Prop::OutlineColor,
    Prop::TextDecorationColor,
    Prop::Opacity,
    Prop::Width,
    Prop::Height,
    Prop::MinWidth,
    Prop::MinHeight,
    Prop::MaxWidth,
    Prop::MaxHeight,
    Prop::MarginTop,
    Prop::MarginRight,
    Prop::MarginBottom,
    Prop::MarginLeft,
    Prop::PaddingTop,
    Prop::PaddingRight,
    Prop::PaddingBottom,
    Prop::PaddingLeft,
    Prop::Top,
    Prop::Right,
    Prop::Bottom,
    Prop::Left,
    Prop::BorderTopWidth,
    Prop::BorderRightWidth,
    Prop::BorderBottomWidth,
    Prop::BorderLeftWidth,
    Prop::OutlineWidth,
    Prop::OutlineOffset,
    Prop::LetterSpacing,
    Prop::WordSpacing,
    Prop::TextIndent,
    Prop::FlexGrow,
    Prop::FlexShrink,
    Prop::Order,
    Prop::MathDepth,
    Prop::ZIndex,
    Prop::Visibility,
    Prop::ClipPath,
    Prop::ShapeOutside,
    Prop::Clip,
    Prop::BorderTopLeftRadius,
    Prop::BorderTopRightRadius,
    Prop::BorderBottomRightRadius,
    Prop::BorderBottomLeftRadius,
    Prop::CornerTopLeftShape,
    Prop::CornerTopRightShape,
    Prop::CornerBottomRightShape,
    Prop::CornerBottomLeftShape,
    Prop::FontSize,
    Prop::FontWeight,
    Prop::LineHeight,
    Prop::RowGap,
    Prop::ColumnGap,
    Prop::BackgroundPositionX,
    Prop::BackgroundPositionY,
    Prop::TransformOrigin,
    Prop::PerspectiveOrigin,
    Prop::CaretColor,
    Prop::ColumnRuleColor,
    Prop::Fill,
    Prop::Stroke,
    Prop::FillOpacity,
    Prop::StrokeOpacity,
    Prop::StrokeWidth,
    Prop::StrokeDasharray,
    Prop::StrokeDashoffset,
    Prop::Cx,
    Prop::Cy,
    Prop::R,
    Prop::Rx,
    Prop::Ry,
    Prop::X,
    Prop::Y,
    Prop::FlexBasis,
    Prop::VerticalAlign,
    // Discrete: only with `allow-discrete` (see `Run::value`).
    Prop::Display,
    Prop::ContentVisibility,
    Prop::PointerEvents,
    Prop::OverflowX,
    Prop::OverflowY,
    Prop::ScrollSnapAlign,
];
// Transforms, filters and shadows are animatable too; kept out of the array above so the array's
// length stays a simple constant to check.
const ANIMATABLE_LISTS: [Prop; 8] = [
    Prop::Transform,
    Prop::Translate,
    Prop::Rotate,
    Prop::Scale,
    Prop::Filter,
    Prop::BoxShadow,
    Prop::TextShadow,
    Prop::BackdropFilter,
];

pub(crate) fn is_animatable(p: Prop) -> bool {
    ANIMATABLE.contains(&p) || ANIMATABLE_LISTS.contains(&p)
}

fn prop_name(p: Prop) -> &'static str {
    match p {
        Prop::Color => "color",
        Prop::BackgroundColor => "background-color",
        Prop::BorderTopColor => "border-top-color",
        Prop::BorderRightColor => "border-right-color",
        Prop::BorderBottomColor => "border-bottom-color",
        Prop::BorderLeftColor => "border-left-color",
        Prop::OutlineColor => "outline-color",
        Prop::TextDecorationColor => "text-decoration-color",
        Prop::Opacity => "opacity",
        Prop::Width => "width",
        Prop::Height => "height",
        Prop::MinWidth => "min-width",
        Prop::MinHeight => "min-height",
        Prop::MaxWidth => "max-width",
        Prop::MaxHeight => "max-height",
        Prop::MarginTop => "margin-top",
        Prop::MarginRight => "margin-right",
        Prop::MarginBottom => "margin-bottom",
        Prop::MarginLeft => "margin-left",
        Prop::PaddingTop => "padding-top",
        Prop::PaddingRight => "padding-right",
        Prop::PaddingBottom => "padding-bottom",
        Prop::PaddingLeft => "padding-left",
        Prop::Top => "top",
        Prop::Right => "right",
        Prop::Bottom => "bottom",
        Prop::Left => "left",
        Prop::BorderTopWidth => "border-top-width",
        Prop::BorderRightWidth => "border-right-width",
        Prop::BorderBottomWidth => "border-bottom-width",
        Prop::BorderLeftWidth => "border-left-width",
        Prop::OutlineWidth => "outline-width",
        Prop::OutlineOffset => "outline-offset",
        Prop::LetterSpacing => "letter-spacing",
        Prop::WordSpacing => "word-spacing",
        Prop::TextIndent => "text-indent",
        Prop::FlexGrow => "flex-grow",
        Prop::FlexShrink => "flex-shrink",
        Prop::Order => "order",
        Prop::MathDepth => "math-depth",
        Prop::ZIndex => "z-index",
        Prop::Visibility => "visibility",
        Prop::Display => "display",
        Prop::ContentVisibility => "content-visibility",
        Prop::Transform => "transform",
        Prop::Filter => "filter",
        Prop::Translate => "translate",
        Prop::Rotate => "rotate",
        Prop::Scale => "scale",
        Prop::BoxShadow => "box-shadow",
        Prop::ClipPath => "clip-path",
        Prop::ShapeOutside => "shape-outside",
        Prop::Clip => "clip",
        Prop::BorderTopLeftRadius => "border-top-left-radius",
        Prop::BorderTopRightRadius => "border-top-right-radius",
        Prop::BorderBottomRightRadius => "border-bottom-right-radius",
        Prop::BorderBottomLeftRadius => "border-bottom-left-radius",
        Prop::CornerTopLeftShape => "corner-top-left-shape",
        Prop::CornerTopRightShape => "corner-top-right-shape",
        Prop::CornerBottomRightShape => "corner-bottom-right-shape",
        Prop::CornerBottomLeftShape => "corner-bottom-left-shape",
        Prop::FontSize => "font-size",
        Prop::FontWeight => "font-weight",
        Prop::LineHeight => "line-height",
        Prop::RowGap => "row-gap",
        Prop::ColumnGap => "column-gap",
        Prop::BackgroundPositionX => "background-position-x",
        Prop::BackgroundPositionY => "background-position-y",
        Prop::TransformOrigin => "transform-origin",
        Prop::PerspectiveOrigin => "perspective-origin",
        Prop::CaretColor => "caret-color",
        Prop::ColumnRuleColor => "column-rule-color",
        Prop::Fill => "fill",
        Prop::Stroke => "stroke",
        Prop::FillOpacity => "fill-opacity",
        Prop::StrokeOpacity => "stroke-opacity",
        Prop::StrokeWidth => "stroke-width",
        Prop::StrokeDasharray => "stroke-dasharray",
        Prop::StrokeDashoffset => "stroke-dashoffset",
        Prop::Cx => "cx",
        Prop::Cy => "cy",
        Prop::R => "r",
        Prop::Rx => "rx",
        Prop::Ry => "ry",
        Prop::X => "x",
        Prop::Y => "y",
        Prop::FlexBasis => "flex-basis",
        Prop::VerticalAlign => "vertical-align",
        Prop::PointerEvents => "pointer-events",
        Prop::OverflowX => "overflow-x",
        Prop::OverflowY => "overflow-y",
        Prop::ScrollSnapAlign => "scroll-snap-align",
        Prop::TextShadow => "text-shadow",
        Prop::BackdropFilter => "backdrop-filter",
        _ => "",
    }
}

/// A computed value of an animatable property.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimValue {
    Color(Color),
    /// px, or a plain number.
    Number(f32),
    Integer(i32),
    ZIndex(Option<i32>),
    Lpa(LengthPercentageAuto),
    Lp(LengthPercentage),
    /// `text-indent`: the length and its `hanging` and `each-line` keywords.
    TextIndent(LengthPercentage, bool, bool),
    /// A sizing property (`width`, `height`, `min-*`, `max-*`): a length-percentage, a
    /// size keyword or a `calc-size()` (CSS Box Sizing 4 §7).
    Size(AnimSize),
    Visibility(Visibility),
    Display(Display),
    ContentVisibility(crate::ContentVisibility),
    Transform(Vec<TransformFunction>),
    Filters(Vec<crate::FilterFunction>),
    Translate(Option<crate::Translate>),
    Rotate(Option<crate::Rotate>),
    Scale(Option<[f32; 3]>),
    Shadows(Vec<BoxShadow>),
    ClipPath(Option<Arc<crate::ClipPath>>),
    ShapeOutside(Option<Arc<crate::ShapeOutside>>),
    Clip(Option<[Option<f32>; 4]>),
    /// One corner of `border-radius`.
    Radius(LengthPercentage, LengthPercentage),
    /// One corner shape (`corner-*-shape`, CSS Borders 4 §3.9.6).
    CornerShape(crate::CornerShape),
    LineHeight(crate::LineHeight),
    Gap(crate::Gap),
    /// `transform-origin`, `perspective-origin`.
    Origin(crate::TransformOrigin),
    /// One axis of `background-position`: percentage and px of each layer.
    Positions(Vec<(f32, f32)>),
    /// `fill`, `stroke`.
    Paint(crate::svg::SvgPaint),
    Dashes(Arc<[LengthPercentage]>),
    PointerEvents(crate::PointerEvents),
    Overflow(crate::Overflow),
    /// `caret-color`; `None` is `auto`.
    CaretColor(Option<Color>),
    /// `column-rule-color`: only single-value lists interpolate (CSS Gaps 1 §4.7 list
    /// interpolation is not implemented yet); other lists are discrete.
    GapColor(crate::GapList<Color>),
    /// `scroll-snap-align` (CSS Scroll Snap 1 §2.2); discrete.
    ScrollSnapAlign(crate::ScrollSnapAlign),
    FlexBasis(crate::FlexBasis),
    VerticalAlign(crate::VerticalAlign),
}

/// `filter` / `backdrop-filter` with `currentcolor` shadows resolved against `color`.
fn read_filters(list: &[crate::FilterFunction], color: Color) -> Vec<crate::FilterFunction> {
    list.iter()
        .map(|f| match *f {
            crate::FilterFunction::DropShadow {
                offset_x,
                offset_y,
                blur,
                color: None,
            } => crate::FilterFunction::DropShadow {
                offset_x,
                offset_y,
                blur,
                color: Some(color),
            },
            other => other,
        })
        .collect()
}

fn svg_style(s: &ComputedStyle) -> &crate::svg::SvgStyle {
    s.svg.as_deref().unwrap_or(crate::svg::SvgStyle::initial())
}

fn set_svg(s: &mut ComputedStyle, set: impl FnOnce(&mut crate::svg::SvgStyle)) {
    let mut style = svg_style(s).clone();
    set(&mut style);
    s.svg = Some(Arc::new(style));
}

/// The corner of `border-radius` that `p` names.
fn corner(r: &mut crate::BorderRadius, p: Prop) -> &mut crate::CornerRadius {
    match p {
        Prop::BorderTopLeftRadius => &mut r.top_left,
        Prop::BorderTopRightRadius => &mut r.top_right,
        Prop::BorderBottomRightRadius => &mut r.bottom_right,
        _ => &mut r.bottom_left,
    }
}

/// The corner shape that `p` names.
fn corner_shape(s: &mut crate::CornerShapes, p: Prop) -> &mut crate::CornerShape {
    match p {
        Prop::CornerTopLeftShape => &mut s.top_left,
        Prop::CornerTopRightShape => &mut s.top_right,
        Prop::CornerBottomRightShape => &mut s.bottom_right,
        _ => &mut s.bottom_left,
    }
}

/// The corner shape that `p` names, by value.
fn corner_shape_at(s: &crate::CornerShapes, p: Prop) -> crate::CornerShape {
    match p {
        Prop::CornerTopLeftShape => s.top_left,
        Prop::CornerTopRightShape => s.top_right,
        Prop::CornerBottomRightShape => s.bottom_right,
        _ => s.bottom_left,
    }
}

/// A computed sizing value (see [`AnimValue::Size`]).
#[derive(Clone, Debug, PartialEq)]
pub enum AnimSize {
    /// A `<length-percentage>`.
    Length(LengthPercentageAuto),
    /// The `auto` keyword.
    Auto,
    /// `none`, the initial value of `max-width` and `max-height` (not a size keyword).
    None,
    /// A size keyword: `min-content`, `max-content`, `fit-content`, `stretch`, or
    /// `fit-content()` / `stretch()`.
    Keyword(SizeKeyword),
    /// A `calc-size()`.
    CalcSize(Arc<CalcSize>),
}

fn lpa_side(e: &crate::Edges<LengthPercentageAuto>, i: usize) -> &LengthPercentageAuto {
    [&e.top, &e.right, &e.bottom, &e.left][i]
}

fn side_index(p: Prop) -> usize {
    match p {
        Prop::MarginTop
        | Prop::PaddingTop
        | Prop::Top
        | Prop::BorderTopWidth
        | Prop::BorderTopColor => 0,
        Prop::MarginRight
        | Prop::PaddingRight
        | Prop::Right
        | Prop::BorderRightWidth
        | Prop::BorderRightColor => 1,
        Prop::MarginBottom
        | Prop::PaddingBottom
        | Prop::Bottom
        | Prop::BorderBottomWidth
        | Prop::BorderBottomColor => 2,
        _ => 3,
    }
}

fn edge_mut<T>(e: &mut crate::Edges<T>, i: usize) -> &mut T {
    match i {
        0 => &mut e.top,
        1 => &mut e.right,
        2 => &mut e.bottom,
        _ => &mut e.left,
    }
}

fn edge<T: Clone>(e: &crate::Edges<T>, i: usize) -> T {
    match i {
        0 => e.top.clone(),
        1 => e.right.clone(),
        2 => e.bottom.clone(),
        _ => e.left.clone(),
    }
}

/// The value of `p` in `s`, `None` for a property that does not animate.
pub(crate) fn read(s: &ComputedStyle, p: Prop) -> Option<AnimValue> {
    use AnimValue as V;
    let i = side_index(p);
    Some(match p {
        Prop::Color => V::Color(s.color),
        Prop::BackgroundColor => V::Color(s.background_color),
        Prop::BorderTopColor
        | Prop::BorderRightColor
        | Prop::BorderBottomColor
        | Prop::BorderLeftColor => V::Color(edge(&s.border_color, i)),
        Prop::OutlineColor => V::Color(s.outline_color),
        Prop::TextDecorationColor => V::Color(s.text_decoration_color),
        Prop::Opacity => V::Number(s.opacity),
        Prop::Width => V::Size(read_size(&s.width, &s.size_keywords.width, false)),
        Prop::Height => V::Size(read_size(&s.height, &s.size_keywords.height, false)),
        Prop::MinWidth => V::Size(read_size(&s.min_width, &s.size_keywords.min_width, false)),
        Prop::MinHeight => V::Size(read_size(&s.min_height, &s.size_keywords.min_height, false)),
        Prop::MaxWidth => V::Size(read_size(&s.max_width, &s.size_keywords.max_width, true)),
        Prop::MaxHeight => V::Size(read_size(&s.max_height, &s.size_keywords.max_height, true)),
        Prop::MarginTop | Prop::MarginRight | Prop::MarginBottom | Prop::MarginLeft => {
            V::Lpa(lpa_side(&s.margin, i).clone())
        }
        Prop::PaddingTop | Prop::PaddingRight | Prop::PaddingBottom | Prop::PaddingLeft => {
            V::Lp(edge(&s.padding, i))
        }
        Prop::Top | Prop::Right | Prop::Bottom | Prop::Left => {
            V::Lpa(lpa_side(&s.inset, i).clone())
        }
        Prop::BorderTopWidth
        | Prop::BorderRightWidth
        | Prop::BorderBottomWidth
        | Prop::BorderLeftWidth => V::Number(edge(&s.border_width, i)),
        Prop::OutlineWidth => V::Number(s.outline_width),
        Prop::OutlineOffset => V::Number(s.outline_offset),
        Prop::LetterSpacing => V::Number(s.letter_spacing),
        Prop::WordSpacing => V::Number(s.word_spacing),
        Prop::TextIndent => V::TextIndent(
            s.text_indent.clone(),
            s.text_indent_hanging,
            s.text_indent_each_line,
        ),
        Prop::FlexGrow => V::Number(s.flex_grow),
        Prop::FlexShrink => V::Number(s.flex_shrink),
        Prop::Order => V::Integer(s.order),
        Prop::MathDepth => V::Integer(s.math_depth),
        Prop::ZIndex => V::ZIndex(s.z_index),
        Prop::Visibility => V::Visibility(s.visibility),
        Prop::Display => V::Display(s.display),
        Prop::ContentVisibility => V::ContentVisibility(s.content_visibility),
        Prop::Transform => V::Transform(s.transform.clone()),
        Prop::Filter => V::Filters(read_filters(&s.filter, s.color)),
        Prop::BackdropFilter => V::Filters(read_filters(&s.backdrop_filter, s.color)),
        Prop::BorderTopLeftRadius
        | Prop::BorderTopRightRadius
        | Prop::BorderBottomRightRadius
        | Prop::BorderBottomLeftRadius => {
            let c = corner(&mut s.border_radius.clone(), p).clone();
            V::Radius(c.horizontal, c.vertical)
        }
        Prop::CornerTopLeftShape
        | Prop::CornerTopRightShape
        | Prop::CornerBottomRightShape
        | Prop::CornerBottomLeftShape => V::CornerShape(corner_shape_at(&s.corner_shape, p)),
        Prop::FontSize => V::Number(s.font_size),
        Prop::FontWeight => V::Number(f32::from(s.font_weight)),
        Prop::LineHeight => V::LineHeight(s.line_height),
        Prop::RowGap => V::Gap(s.row_gap.clone()),
        Prop::ColumnGap => V::Gap(s.column_gap.clone()),
        Prop::BackgroundPositionX => V::Positions(
            s.background_layers
                .iter()
                .map(|l| (l.position.x_percent, l.position.x_px))
                .collect(),
        ),
        Prop::BackgroundPositionY => V::Positions(
            s.background_layers
                .iter()
                .map(|l| (l.position.y_percent, l.position.y_px))
                .collect(),
        ),
        Prop::TransformOrigin => V::Origin(s.transform_origin.clone()),
        Prop::PerspectiveOrigin => V::Origin(s.perspective_origin.clone()),
        Prop::CaretColor => V::CaretColor(s.caret_color),
        Prop::ColumnRuleColor => V::GapColor(s.column_rule_color.clone()),
        // `currentcolor` stays: a change of `color` is not a change of these.
        Prop::Fill => V::Paint(svg_style(s).fill.clone()),
        Prop::Stroke => V::Paint(svg_style(s).stroke.clone()),
        Prop::FillOpacity => V::Number(svg_style(s).fill_opacity),
        Prop::StrokeOpacity => V::Number(svg_style(s).stroke_opacity),
        Prop::StrokeWidth => V::Lp(svg_style(s).stroke_width.clone()),
        Prop::StrokeDasharray => V::Dashes(svg_style(s).stroke_dasharray.clone()),
        Prop::StrokeDashoffset => V::Lp(svg_style(s).stroke_dashoffset.clone()),
        Prop::Cx | Prop::Cy | Prop::R | Prop::Rx | Prop::Ry | Prop::X | Prop::Y => {
            let own = s.svg_own.as_deref();
            let length = own.and_then(|o| o.geometry.length(p)?.clone());
            V::Lp(length.unwrap_or(crate::LengthPercentage::Px(0.0)))
        }
        Prop::PointerEvents => V::PointerEvents(s.pointer_events),
        Prop::FlexBasis => V::FlexBasis(s.flex_basis.clone()),
        Prop::VerticalAlign => V::VerticalAlign(s.vertical_align.clone()),
        Prop::OverflowX => V::Overflow(s.overflow_x),
        Prop::OverflowY => V::Overflow(s.overflow_y),
        Prop::ScrollSnapAlign => V::ScrollSnapAlign(s.scroll_snap_align),
        // A text shadow is a box shadow without spread.
        Prop::TextShadow => V::Shadows(
            s.text_shadow
                .iter()
                .map(|t| BoxShadow {
                    offset_x: t.offset_x,
                    offset_y: t.offset_y,
                    blur: t.blur,
                    spread: 0.,
                    color: Some(t.color.unwrap_or(s.color)),
                    inset: false,
                })
                .collect(),
        ),
        Prop::Translate => V::Translate(s.translate().cloned()),
        Prop::Rotate => V::Rotate(s.rotate()),
        Prop::Scale => V::Scale(s.scale()),
        Prop::ClipPath => V::ClipPath(s.clip_path.clone()),
        Prop::ShapeOutside => V::ShapeOutside(s.shape_outside.clone()),
        Prop::Clip => V::Clip(s.clip),
        Prop::BoxShadow => V::Shadows(
            s.box_shadow
                .iter()
                .map(|b| BoxShadow {
                    color: Some(b.color.unwrap_or(s.color)),
                    ..*b
                })
                .collect(),
        ),
        _ => return None,
    })
}

/// The computed sizing value `(lpa, keyword)`: `max` makes `Auto` the `none` keyword
/// (which is not a size keyword and does not transition with anything else).
fn read_size(lpa: &LengthPercentageAuto, kw: &SizeKeyword, max: bool) -> AnimSize {
    match kw {
        SizeKeyword::None => {
            if *lpa == LengthPercentageAuto::Auto {
                if max { AnimSize::None } else { AnimSize::Auto }
            } else {
                AnimSize::Length(lpa.clone())
            }
        }
        SizeKeyword::CalcSize(c) => AnimSize::CalcSize(c.clone()),
        k => AnimSize::Keyword(k.clone()),
    }
}

fn non_negative(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

fn lpa_non_negative(v: &LengthPercentageAuto) -> LengthPercentageAuto {
    match v {
        LengthPercentageAuto::Px(x) => LengthPercentageAuto::Px(non_negative(*x)),
        LengthPercentageAuto::Percent(x) => LengthPercentageAuto::Percent(non_negative(*x)),
        o => o.clone(),
    }
}

/// `v` finite and within ±`MAX_LENGTH` (NaN is 0), as the cascade keeps every length.
fn fin(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(-crate::cascade::MAX_LENGTH, crate::cascade::MAX_LENGTH)
    }
}

fn fin_linear(l: Linear) -> Linear {
    Linear {
        px: fin(l.px),
        percent: fin(l.percent),
        anchor: l.anchor.map(fin),
    }
}

fn fin_lp(l: &LengthPercentage) -> LengthPercentage {
    match l {
        LengthPercentage::Px(x) => LengthPercentage::Px(fin(*x)),
        LengthPercentage::Percent(x) => LengthPercentage::Percent(fin(*x)),
        LengthPercentage::Calc(c) => match plain_calc(c) {
            Some((v, _)) => LengthPercentage::calc(calc_of(fin_linear(v))),
            None => l.clone(),
        },
    }
}

fn fin_lpa(l: &LengthPercentageAuto) -> LengthPercentageAuto {
    match l {
        LengthPercentageAuto::Px(x) => LengthPercentageAuto::Px(fin(*x)),
        LengthPercentageAuto::Percent(x) => LengthPercentageAuto::Percent(fin(*x)),
        LengthPercentageAuto::Calc(c) => match plain_calc(c) {
            Some((v, _)) => LengthPercentageAuto::calc(calc_of(fin_linear(v))),
            None => l.clone(),
        },
        LengthPercentageAuto::Auto => LengthPercentageAuto::Auto,
        // An `anchor()` is resolved by layout; its fallback is already a computed value.
        LengthPercentageAuto::Anchor(a) => LengthPercentageAuto::Anchor(a.clone()),
        // An `anchor-size()` is resolved by layout too.
        LengthPercentageAuto::AnchorSize(a) => LengthPercentageAuto::AnchorSize(a.clone()),
    }
}

/// `v` with every number finite and within ±`MAX_LENGTH`: an easing function may overshoot
/// without bound (`cubic-bezier(0, 1e30, 1, 1)`), and no non-finite or huge value may leave the
/// cascade.
fn sanitize(v: &AnimValue) -> AnimValue {
    use AnimValue as V;
    use TransformFunction as F;
    match v {
        V::Number(n) => V::Number(fin(*n)),
        V::Lpa(l) => V::Lpa(fin_lpa(l)),
        V::Lp(l) => V::Lp(fin_lp(l)),
        V::TextIndent(l, hanging, each_line) => V::TextIndent(fin_lp(l), *hanging, *each_line),
        V::Size(s) => V::Size(fin_size(s)),
        V::Transform(list) => V::Transform(
            list.iter()
                .map(|f| match f {
                    F::Matrix(m) => F::Matrix(m.map(fin)),
                    F::Translate(x, y) => F::Translate(fin_lp(x), fin_lp(y)),
                    F::Scale(x, y) => F::Scale(fin(*x), fin(*y)),
                    F::Rotate(r) => F::Rotate(fin(*r)),
                    F::Skew(x, y) => F::Skew(fin(*x), fin(*y)),
                    F::Matrix3d(m) => F::Matrix3d(m.map(fin)),
                })
                .collect(),
        ),
        V::Translate(Some(t)) => V::Translate(Some(crate::Translate {
            x: fin_lp(&t.x),
            y: fin_lp(&t.y),
            z: fin(t.z),
        })),
        V::Rotate(Some(r)) => V::Rotate(Some(crate::Rotate {
            axis: r.axis.map(fin),
            angle: fin(r.angle),
        })),
        V::Scale(Some(v)) => V::Scale(Some(v.map(fin))),
        V::Shadows(list) => V::Shadows(
            list.iter()
                .map(|b| BoxShadow {
                    offset_x: fin(b.offset_x),
                    offset_y: fin(b.offset_y),
                    blur: fin(b.blur),
                    spread: fin(b.spread),
                    ..*b
                })
                .collect(),
        ),
        V::ClipPath(c) => V::ClipPath(c.as_ref().map(|c| Arc::new(fin_clip_path(c)))),
        V::ShapeOutside(s) => V::ShapeOutside(s.as_ref().map(|s| {
            Arc::new(crate::ShapeOutside {
                shape: s.shape.as_ref().map(fin_shape),
                ..(**s).clone()
            })
        })),
        V::Clip(c) => V::Clip(c.map(|c| c.map(|v| v.map(fin)))),
        V::Radius(x, y) => V::Radius(fin_lp(x), fin_lp(y)),
        V::LineHeight(crate::LineHeight::Px(v)) => V::LineHeight(crate::LineHeight::Px(fin(*v))),
        V::Gap(crate::Gap::Size(v)) => V::Gap(crate::Gap::Size(fin_lp(v))),
        V::Origin(o) => V::Origin(crate::TransformOrigin {
            x: fin_lp(&o.x),
            y: fin_lp(&o.y),
        }),
        V::Positions(list) => V::Positions(list.iter().map(|&(a, b)| (fin(a), fin(b))).collect()),
        V::Dashes(list) => V::Dashes(list.iter().map(fin_lp).collect()),
        V::FlexBasis(crate::FlexBasis::Size(v)) => V::FlexBasis(crate::FlexBasis::Size(fin_lp(v))),
        V::VerticalAlign(crate::VerticalAlign::Length(v)) => {
            V::VerticalAlign(crate::VerticalAlign::Length(fin_lp(v)))
        }
        o => o.clone(),
    }
}

/// Writes `v` as the value of `p` in `s` (a value of another type is ignored).
pub(crate) fn write(s: &mut ComputedStyle, p: Prop, v: &AnimValue) {
    use AnimValue as V;
    let v = &sanitize(v);
    let i = side_index(p);
    match (p, v) {
        (Prop::Color, V::Color(c)) => s.color = *c,
        (Prop::BackgroundColor, V::Color(c)) => s.background_color = *c,
        (
            Prop::BorderTopColor
            | Prop::BorderRightColor
            | Prop::BorderBottomColor
            | Prop::BorderLeftColor,
            V::Color(c),
        ) => *edge_mut(&mut s.border_color, i) = *c,
        (Prop::OutlineColor, V::Color(c)) => s.outline_color = *c,
        (Prop::TextDecorationColor, V::Color(c)) => s.text_decoration_color = *c,
        (Prop::Opacity, V::Number(n)) => s.opacity = n.clamp(0.0, 1.0),
        (Prop::Width, V::Size(v)) => {
            let (l, k) = size_parts(v);
            s.width = l;
            if s.size_keywords.width != k {
                s.size_keywords.width = k;
            }
        }
        (Prop::Height, V::Size(v)) => {
            let (l, k) = size_parts(v);
            s.height = l;
            if s.size_keywords.height != k {
                s.size_keywords.height = k;
            }
        }
        (Prop::MinWidth, V::Size(v)) => {
            let (l, k) = size_parts(v);
            s.min_width = l;
            if s.size_keywords.min_width != k {
                s.size_keywords.min_width = k;
            }
        }
        (Prop::MinHeight, V::Size(v)) => {
            let (l, k) = size_parts(v);
            s.min_height = l;
            if s.size_keywords.min_height != k {
                s.size_keywords.min_height = k;
            }
        }
        (Prop::MaxWidth, V::Size(v)) => {
            let (l, k) = size_parts(v);
            s.max_width = l;
            if s.size_keywords.max_width != k {
                s.size_keywords.max_width = k;
            }
        }
        (Prop::MaxHeight, V::Size(v)) => {
            let (l, k) = size_parts(v);
            s.max_height = l;
            if s.size_keywords.max_height != k {
                s.size_keywords.max_height = k;
            }
        }
        (
            Prop::MarginTop | Prop::MarginRight | Prop::MarginBottom | Prop::MarginLeft,
            V::Lpa(l),
        ) => *edge_mut(&mut s.margin, i) = l.clone(),
        (
            Prop::PaddingTop | Prop::PaddingRight | Prop::PaddingBottom | Prop::PaddingLeft,
            V::Lp(l),
        ) => {
            *edge_mut(&mut s.padding, i) = match l {
                LengthPercentage::Px(x) => LengthPercentage::Px(non_negative(*x)),
                LengthPercentage::Percent(x) => LengthPercentage::Percent(non_negative(*x)),
                o => o.clone(),
            }
        }
        (Prop::Top | Prop::Right | Prop::Bottom | Prop::Left, V::Lpa(l)) => {
            *edge_mut(&mut s.inset, i) = l.clone()
        }
        (
            Prop::BorderTopWidth
            | Prop::BorderRightWidth
            | Prop::BorderBottomWidth
            | Prop::BorderLeftWidth,
            V::Number(n),
        ) => *edge_mut(&mut s.border_width, i) = non_negative(*n),
        (Prop::OutlineWidth, V::Number(n)) => s.outline_width = non_negative(*n),
        (Prop::OutlineOffset, V::Number(n)) => s.outline_offset = *n,
        (Prop::LetterSpacing, V::Number(n)) => s.letter_spacing = *n,
        (Prop::WordSpacing, V::Number(n)) => s.word_spacing = *n,
        (Prop::TextIndent, V::TextIndent(l, hanging, each_line)) => {
            s.text_indent = l.clone();
            s.text_indent_hanging = *hanging;
            s.text_indent_each_line = *each_line;
        }
        (Prop::FlexGrow, V::Number(n)) => s.flex_grow = non_negative(*n),
        (Prop::FlexShrink, V::Number(n)) => s.flex_shrink = non_negative(*n),
        (Prop::Order, V::Integer(n)) => s.order = *n,
        (Prop::MathDepth, V::Integer(n)) => s.math_depth = *n,
        (Prop::ZIndex, V::ZIndex(z)) => s.z_index = *z,
        (Prop::Visibility, V::Visibility(v)) => s.visibility = *v,
        (Prop::Display, V::Display(d)) => s.display = *d,
        (Prop::ContentVisibility, V::ContentVisibility(c)) => s.content_visibility = *c,
        (Prop::Transform, V::Transform(t)) => s.transform = t.clone(),
        (Prop::Filter, V::Filters(fs)) => s.filter = fs.clone().into(),
        (Prop::Translate, V::Translate(t)) => s.set_individual(|i| i.translate = t.clone()),
        (Prop::Rotate, V::Rotate(r)) => s.set_individual(|i| i.rotate = *r),
        (Prop::Scale, V::Scale(v)) => s.set_individual(|i| i.scale = *v),
        (Prop::BoxShadow, V::Shadows(b)) => {
            s.box_shadow = b
                .iter()
                .map(|b| BoxShadow {
                    blur: non_negative(b.blur),
                    ..*b
                })
                .collect()
        }
        (Prop::ClipPath, V::ClipPath(c)) => s.clip_path = c.clone(),
        (Prop::ShapeOutside, V::ShapeOutside(o)) => s.shape_outside = o.clone(),
        (Prop::Clip, V::Clip(c)) => s.clip = *c,
        (
            Prop::BorderTopLeftRadius
            | Prop::BorderTopRightRadius
            | Prop::BorderBottomRightRadius
            | Prop::BorderBottomLeftRadius,
            V::Radius(x, y),
        ) => {
            *corner(&mut s.border_radius, p) = crate::CornerRadius {
                horizontal: x.clone(),
                vertical: y.clone(),
            }
        }
        (
            Prop::CornerTopLeftShape
            | Prop::CornerTopRightShape
            | Prop::CornerBottomRightShape
            | Prop::CornerBottomLeftShape,
            V::CornerShape(k),
        ) => *corner_shape(&mut s.corner_shape, p) = *k,
        (Prop::FontSize, V::Number(n)) => s.font_size = n.max(0.),
        (Prop::FontWeight, V::Number(n)) => s.font_weight = n.clamp(1., 1000.).round() as u16,
        (Prop::LineHeight, V::LineHeight(h)) => s.line_height = *h,
        (Prop::RowGap, V::Gap(g)) => s.row_gap = g.clone(),
        (Prop::ColumnGap, V::Gap(g)) => s.column_gap = g.clone(),
        (Prop::BackgroundPositionX | Prop::BackgroundPositionY, V::Positions(list))
            if !list.is_empty() =>
        {
            for (layer, &(percent, px)) in s.background_layers.iter_mut().zip(list.iter().cycle()) {
                if p == Prop::BackgroundPositionX {
                    (layer.position.x_percent, layer.position.x_px) = (percent, px);
                } else {
                    (layer.position.y_percent, layer.position.y_px) = (percent, px);
                }
            }
        }
        (Prop::TransformOrigin, V::Origin(o)) => s.transform_origin = o.clone(),
        (Prop::PerspectiveOrigin, V::Origin(o)) => s.perspective_origin = o.clone(),
        (Prop::CaretColor, V::CaretColor(c)) => s.caret_color = *c,
        (Prop::ColumnRuleColor, V::GapColor(c)) => s.column_rule_color = c.clone(),
        (Prop::Fill, V::Paint(v)) => set_svg(s, |svg| svg.fill = v.clone()),
        (Prop::Stroke, V::Paint(v)) => set_svg(s, |svg| svg.stroke = v.clone()),
        (Prop::FillOpacity, V::Number(n)) => set_svg(s, |svg| svg.fill_opacity = n.clamp(0., 1.)),
        (Prop::StrokeOpacity, V::Number(n)) => {
            set_svg(s, |svg| svg.stroke_opacity = n.clamp(0., 1.))
        }
        (Prop::StrokeWidth, V::Lp(v)) => set_svg(s, |svg| svg.stroke_width = v.clone()),
        (Prop::StrokeDasharray, V::Dashes(v)) => set_svg(s, |svg| svg.stroke_dasharray = v.clone()),
        (Prop::StrokeDashoffset, V::Lp(v)) => set_svg(s, |svg| svg.stroke_dashoffset = v.clone()),
        (Prop::Cx | Prop::Cy | Prop::R | Prop::Rx | Prop::Ry | Prop::X | Prop::Y, V::Lp(v)) => {
            let mut own = (s.svg_own.as_deref())
                .unwrap_or(crate::svg::SvgOwnStyle::initial())
                .clone();
            if let Some(at) = own.geometry.length_mut(p) {
                *at = Some(v.clone());
            }
            s.svg_own = Some(Arc::new(own));
        }
        (Prop::PointerEvents, V::PointerEvents(v)) => s.pointer_events = *v,
        (Prop::FlexBasis, V::FlexBasis(v)) => s.flex_basis = v.clone(),
        (Prop::VerticalAlign, V::VerticalAlign(v)) => s.vertical_align = v.clone(),
        (Prop::OverflowX, V::Overflow(v)) => s.overflow_x = *v,
        (Prop::OverflowY, V::Overflow(v)) => s.overflow_y = *v,
        (Prop::ScrollSnapAlign, V::ScrollSnapAlign(v)) => s.scroll_snap_align = *v,
        (Prop::BackdropFilter, V::Filters(f)) => *s.backdrop_filter = f.clone(),
        (Prop::TextShadow, V::Shadows(list)) => {
            s.text_shadow = list
                .iter()
                .map(|b| crate::TextShadow {
                    offset_x: b.offset_x,
                    offset_y: b.offset_y,
                    blur: b.blur.max(0.),
                    color: b.color,
                })
                .collect()
        }
        _ => {}
    }
}

fn lerp(a: f32, b: f32, p: f32) -> f32 {
    a + (b - a) * p
}

/// An integer interpolated in `f64` so that the whole `i32` range stays exact. The result is
/// rounded to the nearest integer with ties towards +∞ (CSS Values 4 §5.2.1) and saturated to
/// the `i32` range.
fn lerp_integer(a: i32, b: i32, p: f32) -> i32 {
    let v = f64::from(a) + (f64::from(b) - f64::from(a)) * f64::from(p);
    (v + 0.5)
        .floor()
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

/// `clip-path`: two basic shapes against the same reference box (CSS Shapes 1 "Interpolation
/// of Basic Shapes"); anything else is not interpolable (discrete).
fn interpolate_clip_path(
    a: &Option<Arc<crate::ClipPath>>,
    b: &Option<Arc<crate::ClipPath>>,
    p: f32,
) -> Option<Option<Arc<crate::ClipPath>>> {
    match (a, b) {
        (None, None) => Some(None),
        (Some(x), Some(y)) if x.geometry_box == y.geometry_box => {
            let shape = match (&x.shape, &y.shape) {
                (Some(sx), Some(sy)) => Some(interpolate_basic_shape(sx, sy, p)?),
                (None, None) => None,
                _ => return None,
            };
            Some(Some(Arc::new(crate::ClipPath {
                shape,
                geometry_box: x.geometry_box,
            })))
        }
        _ => None,
    }
}

/// `shape-outside`: as `clip-path`; an image is discrete.
fn interpolate_shape_outside(
    a: &Option<Arc<crate::ShapeOutside>>,
    b: &Option<Arc<crate::ShapeOutside>>,
    p: f32,
) -> Option<Option<Arc<crate::ShapeOutside>>> {
    match (a, b) {
        (None, None) => Some(None),
        (Some(x), Some(y))
            if x.reference_box == y.reference_box && x.image.is_none() && y.image.is_none() =>
        {
            let shape = match (&x.shape, &y.shape) {
                (Some(sx), Some(sy)) => Some(interpolate_basic_shape(sx, sy, p)?),
                (None, None) => None,
                _ => return None,
            };
            Some(Some(Arc::new(crate::ShapeOutside {
                shape,
                reference_box: x.reference_box,
                image: None,
            })))
        }
        _ => None,
    }
}

/// `circle()`, `ellipse()` and `polygon()`: positions, radii and vertices by computed value.
/// A keyword radius needs the box, so it does not interpolate.
fn interpolate_round_or_polygon(
    a: &crate::BasicShape,
    b: &crate::BasicShape,
    p: f32,
) -> Option<crate::BasicShape> {
    use crate::{BasicShape as B, ShapeRadius as R};
    let radius = |a: &R, b: &R| match (a, b) {
        (R::Length(a), R::Length(b)) => Some(R::Length(lerp_non_negative(a, b, p)?)),
        _ => None,
    };
    Some(match (a, b) {
        (
            B::Circle {
                radius: ra,
                x: xa,
                y: ya,
            },
            B::Circle {
                radius: rb,
                x: xb,
                y: yb,
            },
        ) => B::Circle {
            radius: radius(ra, rb)?,
            x: lerp_lp(xa, xb, p)?,
            y: lerp_lp(ya, yb, p)?,
        },
        (
            B::Ellipse {
                rx: ra,
                ry: sa,
                x: xa,
                y: ya,
            },
            B::Ellipse {
                rx: rb,
                ry: sb,
                x: xb,
                y: yb,
            },
        ) => B::Ellipse {
            rx: radius(ra, rb)?,
            ry: radius(sa, sb)?,
            x: lerp_lp(xa, xb, p)?,
            y: lerp_lp(ya, yb, p)?,
        },
        (
            B::Polygon {
                evenodd: ea,
                points: a,
            },
            B::Polygon {
                evenodd: eb,
                points: b,
            },
        ) if ea == eb && a.len() == b.len() => B::Polygon {
            evenodd: *ea,
            points: a
                .iter()
                .zip(b)
                .map(|(a, b)| Some((lerp_lp(&a.0, &b.0, p)?, lerp_lp(&a.1, &b.1, p)?)))
                .collect::<Option<_>>()?,
        },
        _ => return None,
    })
}

/// The length two repeatable lists interpolate at: their least common multiple, bounded.
fn repeated_len(a: usize, b: usize) -> Option<usize> {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    let n = a.checked_div(x)?.checked_mul(b)?;
    (1..=256).contains(&n).then_some(n)
}

/// A radius cannot go below zero when the easing overshoots.
fn lerp_non_negative(
    a: &LengthPercentage,
    b: &LengthPercentage,
    p: f32,
) -> Option<LengthPercentage> {
    Some(match lerp_lp(a, b, p)? {
        LengthPercentage::Px(v) => LengthPercentage::Px(v.max(0.)),
        LengthPercentage::Percent(v) => LengthPercentage::Percent(v.max(0.)),
        calc => calc,
    })
}

fn interpolate_control(
    a: &crate::ShapeControl,
    b: &crate::ShapeControl,
    p: f32,
) -> Option<crate::ShapeControl> {
    if a.from != b.from {
        return None;
    }
    Some(crate::ShapeControl {
        x: lerp_lp(&a.x, &b.x, p)?,
        y: lerp_lp(&a.y, &b.y, p)?,
        from: a.from,
    })
}

fn interpolate_inset(
    a: &crate::BasicShape,
    b: &crate::BasicShape,
    p: f32,
) -> Option<crate::BasicShape> {
    use crate::BasicShape::Inset;
    let (
        Inset {
            top: ta,
            right: ra,
            bottom: ba,
            left: la,
            radius: ca,
        },
        Inset {
            top: tb,
            right: rb,
            bottom: bb,
            left: lb,
            radius: cb,
        },
    ) = (a, b)
    else {
        return None;
    };
    let corner = |a: &crate::CornerRadius, b: &crate::CornerRadius| {
        Some(crate::CornerRadius {
            horizontal: lerp_non_negative(&a.horizontal, &b.horizontal, p)?,
            vertical: lerp_non_negative(&a.vertical, &b.vertical, p)?,
        })
    };
    Some(Inset {
        top: lerp_lp(ta, tb, p)?,
        right: lerp_lp(ra, rb, p)?,
        bottom: lerp_lp(ba, bb, p)?,
        left: lerp_lp(la, lb, p)?,
        radius: Box::new(crate::BorderRadius {
            top_left: corner(&ca.top_left, &cb.top_left)?,
            top_right: corner(&ca.top_right, &cb.top_right)?,
            bottom_right: corner(&ca.bottom_right, &cb.bottom_right)?,
            bottom_left: corner(&ca.bottom_left, &cb.bottom_left)?,
        }),
    })
}

fn interpolate_basic_shape(
    a: &crate::BasicShape,
    b: &crate::BasicShape,
    p: f32,
) -> Option<crate::BasicShape> {
    use crate::BasicShape as B;
    use crate::ShapeCommand as C;
    match (a, b) {
        (B::Inset { .. }, B::Inset { .. }) => return interpolate_inset(a, b, p),
        (B::Shape { .. }, B::Shape { .. }) => {}
        _ => return interpolate_round_or_polygon(a, b, p),
    }
    let (
        crate::BasicShape::Shape {
            evenodd: ea,
            from: fa,
            commands: ca,
        },
        crate::BasicShape::Shape {
            evenodd: eb,
            from: fb,
            commands: cb,
        },
    ) = (a, b)
    else {
        return None;
    };
    if ea != eb || ca.len() != cb.len() {
        return None;
    }
    let mut commands = Vec::with_capacity(ca.len());
    for (x, y) in ca.iter().zip(cb) {
        let lp = |a: &LengthPercentage, b: &LengthPercentage| lerp_lp(a, b, p);
        let cmd = match (x, y) {
            (
                C::Move {
                    to: ta,
                    x: xa,
                    y: ya,
                },
                C::Move {
                    to: tb,
                    x: xb,
                    y: yb,
                },
            ) if ta == tb => C::Move {
                to: *ta,
                x: lp(xa, xb)?,
                y: lp(ya, yb)?,
            },
            (
                C::Line {
                    to: ta,
                    x: xa,
                    y: ya,
                },
                C::Line {
                    to: tb,
                    x: xb,
                    y: yb,
                },
            ) if ta == tb => C::Line {
                to: *ta,
                x: lp(xa, xb)?,
                y: lp(ya, yb)?,
            },
            (C::HLine { to: ta, x: xa }, C::HLine { to: tb, x: xb }) if ta == tb => C::HLine {
                to: *ta,
                x: lp(xa, xb)?,
            },
            (C::VLine { to: ta, y: ya }, C::VLine { to: tb, y: yb }) if ta == tb => C::VLine {
                to: *ta,
                y: lp(ya, yb)?,
            },
            (
                C::Curve {
                    to: ta,
                    x: xa,
                    y: ya,
                    controls: ka,
                },
                C::Curve {
                    to: tb,
                    x: xb,
                    y: yb,
                    controls: kb,
                },
            ) if ta == tb && ka.len() == kb.len() => C::Curve {
                to: *ta,
                x: lp(xa, xb)?,
                y: lp(ya, yb)?,
                controls: ka
                    .iter()
                    .zip(kb)
                    .map(|(a, b)| interpolate_control(a, b, p))
                    .collect::<Option<Vec<_>>>()?,
            },
            (
                C::Smooth {
                    to: ta,
                    x: xa,
                    y: ya,
                    control: ka,
                },
                C::Smooth {
                    to: tb,
                    x: xb,
                    y: yb,
                    control: kb,
                },
            ) if ta == tb => {
                let control = match (ka, kb) {
                    (None, None) => None,
                    (Some(a), Some(b)) => Some(interpolate_control(a, b, p)?),
                    _ => return None,
                };
                C::Smooth {
                    to: *ta,
                    x: lp(xa, xb)?,
                    y: lp(ya, yb)?,
                    control,
                }
            }
            (
                C::Arc {
                    to: ta,
                    x: xa,
                    y: ya,
                    rx: rxa,
                    ry: rya,
                    clockwise: cwa,
                    large: la,
                    rotate: ra,
                },
                C::Arc {
                    to: tb,
                    x: xb,
                    y: yb,
                    rx: rxb,
                    ry: ryb,
                    clockwise: cwb,
                    large: lb,
                    rotate: rb,
                },
            ) if ta == tb && cwa == cwb && la == lb => C::Arc {
                to: *ta,
                x: lp(xa, xb)?,
                y: lp(ya, yb)?,
                rx: lp(rxa, rxb)?,
                ry: lp(rya, ryb)?,
                clockwise: *cwa,
                large: *la,
                rotate: lerp(*ra, *rb, p),
            },
            (C::Close, C::Close) => C::Close,
            _ => return None,
        };
        commands.push(cmd);
    }
    Some(crate::BasicShape::Shape {
        evenodd: *ea,
        from: (lerp_lp(&fa.0, &fb.0, p)?, lerp_lp(&fa.1, &fb.1, p)?),
        commands,
    })
}

fn fin_shape(s: &crate::BasicShape) -> crate::BasicShape {
    use crate::BasicShape as B;
    use crate::ShapeCommand as C;
    let cp = |c: &crate::ShapeControl| crate::ShapeControl {
        x: fin_lp(&c.x),
        y: fin_lp(&c.y),
        from: c.from,
    };
    match s {
        B::Inset {
            top,
            right,
            bottom,
            left,
            radius,
        } => B::Inset {
            top: fin_lp(top),
            right: fin_lp(right),
            bottom: fin_lp(bottom),
            left: fin_lp(left),
            radius: radius.clone(),
        },
        B::Circle { radius, x, y } => B::Circle {
            radius: radius.clone(),
            x: fin_lp(x),
            y: fin_lp(y),
        },
        B::Ellipse { rx, ry, x, y } => B::Ellipse {
            rx: rx.clone(),
            ry: ry.clone(),
            x: fin_lp(x),
            y: fin_lp(y),
        },
        B::Polygon { evenodd, points } => B::Polygon {
            evenodd: *evenodd,
            points: points.iter().map(|(x, y)| (fin_lp(x), fin_lp(y))).collect(),
        },
        B::Shape {
            evenodd,
            from,
            commands,
        } => B::Shape {
            evenodd: *evenodd,
            from: (fin_lp(&from.0), fin_lp(&from.1)),
            commands: commands
                .iter()
                .map(|c| match c {
                    C::Move { to, x, y } => C::Move {
                        to: *to,
                        x: fin_lp(x),
                        y: fin_lp(y),
                    },
                    C::Line { to, x, y } => C::Line {
                        to: *to,
                        x: fin_lp(x),
                        y: fin_lp(y),
                    },
                    C::HLine { to, x } => C::HLine {
                        to: *to,
                        x: fin_lp(x),
                    },
                    C::VLine { to, y } => C::VLine {
                        to: *to,
                        y: fin_lp(y),
                    },
                    C::Curve { to, x, y, controls } => C::Curve {
                        to: *to,
                        x: fin_lp(x),
                        y: fin_lp(y),
                        controls: controls.iter().map(cp).collect(),
                    },
                    C::Smooth { to, x, y, control } => C::Smooth {
                        to: *to,
                        x: fin_lp(x),
                        y: fin_lp(y),
                        control: control.as_ref().map(cp),
                    },
                    C::Arc {
                        to,
                        x,
                        y,
                        rx,
                        ry,
                        clockwise,
                        large,
                        rotate,
                    } => C::Arc {
                        to: *to,
                        x: fin_lp(x),
                        y: fin_lp(y),
                        rx: fin_lp(rx),
                        ry: fin_lp(ry),
                        clockwise: *clockwise,
                        large: *large,
                        rotate: fin(*rotate),
                    },
                    C::Close => C::Close,
                })
                .collect(),
        },
    }
}

fn fin_clip_path(c: &crate::ClipPath) -> crate::ClipPath {
    crate::ClipPath {
        shape: c.shape.as_ref().map(fin_shape),
        geometry_box: c.geometry_box,
    }
}

fn fin_scalc(c: &crate::calc::SCalc) -> crate::calc::SCalc {
    use crate::calc::{Lin, SCalc, SHypot, SNl};
    let lin = |l: &Lin| -> Lin {
        Lin {
            px: f64::from(fin(l.px as f32)),
            pct: f64::from(fin(l.pct as f32)),
            sz: f64::from(fin(l.sz as f32)),
            pct_seen: f64::from(fin(l.pct_seen as f32).abs()),
            anchor: l.anchor.map(|a| f64::from(fin(a as f32))),
            ..Lin::default()
        }
    };
    SCalc {
        value: lin(&c.value),
        lo: c.lo.iter().map(lin).collect(),
        hi: c.hi.iter().map(lin).collect(),
        nl: c.nl.as_ref().map(|n| {
            Box::new(SNl {
                op: n.op,
                k: f64::from(fin(n.k as f32)),
                a: lin(&n.a),
                b: lin(&n.b),
            })
        }),
        hypot: c.hypot.as_ref().map(|h| {
            Box::new(SHypot {
                k: f64::from(fin(h.k as f32)),
                args: h.args.iter().map(lin).collect(),
            })
        }),
        term: c.term.as_ref().map(|t| {
            Box::new(crate::calc::STerm {
                op: t.op,
                k: f64::from(fin(t.k as f32)),
                args: t.args.iter().map(fin_scalc).collect(),
            })
        }),
        anchors: c.anchors.clone(),
        pct_only: c.pct_only,
    }
}

fn fin_calc_size(c: &CalcSize) -> CalcSize {
    let basis = match &c.basis {
        CalcSizeBasis::CalcSize(inner) => CalcSizeBasis::CalcSize(Arc::new(fin_calc_size(inner))),
        b => b.clone(),
    };
    CalcSize {
        basis,
        calc: fin_scalc(&c.calc),
    }
}

fn fin_size(s: &AnimSize) -> AnimSize {
    match s {
        AnimSize::Length(l) => AnimSize::Length(lpa_non_negative(&fin_lpa(l))),
        AnimSize::CalcSize(c) => AnimSize::CalcSize(Arc::new(fin_calc_size(c))),
        o => o.clone(),
    }
}

/// The `(length-percentage, keyword)` a computed sizing value writes to a style.
fn size_parts(s: &AnimSize) -> (LengthPercentageAuto, SizeKeyword) {
    match s {
        AnimSize::Length(l) => (l.clone(), SizeKeyword::None),
        AnimSize::Auto | AnimSize::None => (LengthPercentageAuto::Auto, SizeKeyword::None),
        AnimSize::Keyword(k) => (LengthPercentageAuto::Auto, k.clone()),
        AnimSize::CalcSize(c) => (LengthPercentageAuto::Auto, SizeKeyword::CalcSize(c.clone())),
    }
}

/// Interpolates colours in sRGB premultiplied by alpha (CSS Color 4 §12.3 for legacy colours).
pub fn interpolate_color(a: Color, b: Color, p: f32) -> Color {
    let (aa, ba) = (a.a as f32 / 255.0, b.a as f32 / 255.0);
    let alpha = lerp(aa, ba, p).clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| {
        if alpha <= 0.0 {
            return 0u8;
        }
        let v = lerp(x as f32 * aa, y as f32 * ba, p) / alpha;
        v.round().clamp(0.0, 255.0) as u8
    };
    Color {
        r: ch(a.r, b.r),
        g: ch(a.g, b.g),
        b: ch(a.b, b.b),
        a: (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
    }
}

/// `px + percent`, for a length, a percentage or a `calc()` without functions.
fn linear_of_lp(l: &LengthPercentage) -> Option<(Linear, bool)> {
    match l {
        LengthPercentage::Px(x) => Some((
            Linear {
                px: *x,
                percent: 0.0,
                ..Default::default()
            },
            false,
        )),
        LengthPercentage::Percent(x) => Some((
            Linear {
                px: 0.0,
                percent: *x,
                ..Default::default()
            },
            true,
        )),
        LengthPercentage::Calc(c) => plain_calc(c),
    }
}

fn linear_of_lpa(l: &LengthPercentageAuto) -> Option<(Linear, bool)> {
    match l {
        LengthPercentageAuto::Px(x) => Some((
            Linear {
                px: *x,
                percent: 0.0,
                ..Default::default()
            },
            false,
        )),
        LengthPercentageAuto::Percent(x) => Some((
            Linear {
                px: 0.0,
                percent: *x,
                ..Default::default()
            },
            true,
        )),
        LengthPercentageAuto::Calc(c) => plain_calc(c),
        LengthPercentageAuto::Auto
        | LengthPercentageAuto::Anchor(_)
        | LengthPercentageAuto::AnchorSize(_) => None,
    }
}

fn plain_calc(c: &Calc) -> Option<(Linear, bool)> {
    c.is_linear().then_some((c.value, true))
}

fn calc_of(l: Linear) -> Calc {
    Calc {
        value: l,
        lo: [None, None],
        hi: [None, None],
        nl: None,
        hypot: None,
        term: None,
        anchors: Vec::new(),
    }
}

/// Interpolated lengths: px if both are px, a percentage if both are percentages, else a
/// `calc()` of both.
fn lerp_linear(a: (Linear, bool), b: (Linear, bool), p: f32) -> (Linear, u8) {
    let v = Linear {
        px: lerp(a.0.px, b.0.px, p),
        percent: lerp(a.0.percent, b.0.percent, p),
        ..Default::default()
    };
    let pure_px = !a.1 && !b.1;
    let pure_pct = a.1 && b.1 && a.0.px == 0.0 && b.0.px == 0.0;
    (
        v,
        if pure_px {
            0
        } else if pure_pct {
            1
        } else {
            2
        },
    )
}

/// The value `p` of the way from `a` to `b`, `None` when the two cannot be interpolated,
/// with `interpolate-size: numeric-only`.
pub fn interpolate(a: &AnimValue, b: &AnimValue, p: f32) -> Option<AnimValue> {
    interpolate_with(a, b, p, false)
}

/// [`interpolate`], with `interpolate-size: allow-keywords` when `allow_keywords` is set
/// (CSS Box Sizing 4 §7.3): a sizing keyword and a `<length-percentage>` then interpolate
/// through `calc-size()`.
fn interpolate_with(
    a: &AnimValue,
    b: &AnimValue,
    p: f32,
    allow_keywords: bool,
) -> Option<AnimValue> {
    use AnimValue as V;
    Some(match (a, b) {
        (V::Color(x), V::Color(y)) => V::Color(interpolate_color(*x, *y, p)),
        (V::Number(x), V::Number(y)) => V::Number(lerp(*x, *y, p)),
        (V::Integer(x), V::Integer(y)) => V::Integer(lerp_integer(*x, *y, p)),
        (V::ZIndex(Some(x)), V::ZIndex(Some(y))) => V::ZIndex(Some(lerp_integer(*x, *y, p))),
        (V::Lpa(x), V::Lpa(y)) => {
            let (v, kind) = lerp_linear(linear_of_lpa(x)?, linear_of_lpa(y)?, p);
            V::Lpa(match kind {
                0 => LengthPercentageAuto::Px(v.px),
                1 => LengthPercentageAuto::Percent(v.percent),
                _ => LengthPercentageAuto::calc(calc_of(v)),
            })
        }
        (V::Lp(x), V::Lp(y)) => {
            let (v, kind) = lerp_linear(linear_of_lp(x)?, linear_of_lp(y)?, p);
            V::Lp(match kind {
                0 => LengthPercentage::Px(v.px),
                1 => LengthPercentage::Percent(v.percent),
                _ => LengthPercentage::calc(calc_of(v)),
            })
        }
        (V::TextIndent(x, xh, xe), V::TextIndent(y, yh, ye)) => {
            // The keywords must match to interpolate the length; otherwise it is discrete.
            if xh != yh || xe != ye {
                return None;
            }
            let (v, kind) = lerp_linear(linear_of_lp(x)?, linear_of_lp(y)?, p);
            V::TextIndent(
                match kind {
                    0 => LengthPercentage::Px(v.px),
                    1 => LengthPercentage::Percent(v.percent),
                    _ => LengthPercentage::calc(calc_of(v)),
                },
                *xh,
                *xe,
            )
        }
        (V::Visibility(x), V::Visibility(y)) => {
            // CSS Values 4 / Web Animations: `visible` wins strictly between the ends.
            if *x != Visibility::Visible && *y != Visibility::Visible {
                return None;
            }
            V::Visibility(if p <= 0.0 {
                *x
            } else if p >= 1.0 {
                *y
            } else {
                Visibility::Visible
            })
        }
        (V::Size(x), V::Size(y)) => V::Size(interpolate_size(x, y, p, allow_keywords)?),
        (V::Filters(x), V::Filters(y)) => V::Filters(interpolate_filters(x, y, p)?),
        (V::Transform(x), V::Transform(y)) => V::Transform(interpolate_transform(x, y, p)?),
        (V::Translate(None), V::Translate(None))
        | (V::Rotate(None), V::Rotate(None))
        | (V::Scale(None), V::Scale(None)) => a.clone(),
        // `none` is the value that changes nothing.
        (V::Translate(x), V::Translate(y)) => {
            let still = crate::Translate {
                x: LengthPercentage::Px(0.0),
                y: LengthPercentage::Px(0.0),
                z: 0.0,
            };
            let (x, y) = (x.as_ref().unwrap_or(&still), y.as_ref().unwrap_or(&still));
            V::Translate(Some(crate::Translate {
                x: lerp_lp(&x.x, &y.x, p)?,
                y: lerp_lp(&x.y, &y.y, p)?,
                z: lerp(x.z, y.z, p),
            }))
        }
        (V::Rotate(x), V::Rotate(y)) => {
            let still = |o: &crate::Rotate| crate::Rotate { angle: 0.0, ..*o };
            let (x, y) = match (x, y) {
                (Some(x), Some(y)) => (*x, *y),
                (Some(x), None) => (*x, still(x)),
                (None, Some(y)) => (still(y), *y),
                (None, None) => return None,
            };
            V::Rotate(Some(crate::individual::mix_rotate(x, y, p)))
        }
        (V::Scale(x), V::Scale(y)) => {
            let (x, y) = (x.unwrap_or([1.0; 3]), y.unwrap_or([1.0; 3]));
            V::Scale(Some(std::array::from_fn(|i| lerp(x[i], y[i], p))))
        }
        (V::Shadows(x), V::Shadows(y)) => V::Shadows(interpolate_shadows(x, y, p)?),
        (V::ClipPath(x), V::ClipPath(y)) => V::ClipPath(interpolate_clip_path(x, y, p)?),
        (V::ShapeOutside(x), V::ShapeOutside(y)) => {
            V::ShapeOutside(interpolate_shape_outside(x, y, p)?)
        }
        (V::GapColor(x), V::GapColor(y)) => match (x.0.as_slice(), y.0.as_slice()) {
            ([crate::GapItem::Value(x)], [crate::GapItem::Value(y)]) => {
                V::GapColor(crate::GapList::single(interpolate_color(*x, *y, p)))
            }
            _ => return None,
        },
        (V::CaretColor(Some(x)), V::CaretColor(Some(y))) => {
            V::CaretColor(Some(interpolate_color(*x, *y, p)))
        }
        (V::Radius(xa, ya), V::Radius(xb, yb)) => {
            V::Radius(lerp_non_negative(xa, xb, p)?, lerp_non_negative(ya, yb, p)?)
        }
        (V::CornerShape(a), V::CornerShape(b)) => {
            V::CornerShape(crate::CornerShape::mix(*a, *b, p))
        }
        (V::LineHeight(crate::LineHeight::Px(x)), V::LineHeight(crate::LineHeight::Px(y))) => {
            V::LineHeight(crate::LineHeight::Px(lerp(*x, *y, p).max(0.)))
        }
        (V::Gap(crate::Gap::Size(x)), V::Gap(crate::Gap::Size(y))) => {
            V::Gap(crate::Gap::Size(lerp_non_negative(x, y, p)?))
        }
        (V::Origin(x), V::Origin(y)) => V::Origin(crate::TransformOrigin {
            x: lerp_lp(&x.x, &y.x, p)?,
            y: lerp_lp(&x.y, &y.y, p)?,
        }),
        (V::Positions(x), V::Positions(y)) => {
            let n = repeated_len(x.len(), y.len())?;
            V::Positions(
                (0..n)
                    .map(|i| {
                        let (a, b) = (x[i % x.len()], y[i % y.len()]);
                        (lerp(a.0, b.0, p), lerp(a.1, b.1, p))
                    })
                    .collect(),
            )
        }
        (V::Paint(crate::svg::SvgPaint::Color(x)), V::Paint(crate::svg::SvgPaint::Color(y))) => {
            use crate::svg::SvgColor;
            // Mixing with `currentcolor` needs the element's colour: discrete.
            let (SvgColor::Color(x), SvgColor::Color(y)) = (x, y) else {
                return None;
            };
            V::Paint(crate::svg::SvgPaint::Color(SvgColor::Color(
                interpolate_color(*x, *y, p),
            )))
        }
        (V::Dashes(x), V::Dashes(y)) => {
            let n = repeated_len(x.len(), y.len())?;
            V::Dashes(
                (0..n)
                    .map(|i| lerp_non_negative(&x[i % x.len()], &y[i % y.len()], p))
                    .collect::<Option<_>>()?,
            )
        }
        (V::FlexBasis(crate::FlexBasis::Size(x)), V::FlexBasis(crate::FlexBasis::Size(y))) => {
            V::FlexBasis(crate::FlexBasis::Size(lerp_non_negative(x, y, p)?))
        }
        (
            V::VerticalAlign(crate::VerticalAlign::Length(x)),
            V::VerticalAlign(crate::VerticalAlign::Length(y)),
        ) => V::VerticalAlign(crate::VerticalAlign::Length(lerp_lp(x, y, p)?)),
        (V::Clip(Some(x)), V::Clip(Some(y))) => {
            let mut out = [None; 4];
            for (o, sides) in out.iter_mut().zip(x.iter().zip(y)) {
                *o = match sides {
                    (Some(x), Some(y)) => Some(lerp(*x, *y, p)),
                    (None, None) => None,
                    _ => return None,
                };
            }
            V::Clip(Some(out))
        }
        _ => return None,
    })
}

/// A prepared `calc-size()` for interpolation (CSS Box Sizing 4 §7.2.1): its basis is
/// either `any` or one keyword or `100%`, and its calculation has units resolved and no
/// `min()` / `max()` / `round()` bounds.
#[derive(Clone, Debug, PartialEq)]
enum PrepBasis {
    Any,
    Basis(CalcSizeBasis),
}

impl PrepBasis {
    fn into_basis(self) -> CalcSizeBasis {
        match self {
            PrepBasis::Any => CalcSizeBasis::Any,
            PrepBasis::Basis(b) => b,
        }
    }
}

fn size_calc() -> crate::calc::SCalc {
    crate::calc::SCalc::plain(crate::calc::Lin {
        sz: 1.0,
        ..crate::calc::Lin::default()
    })
}

fn linear_to_lin(l: &Linear) -> crate::calc::Lin {
    let pct = f64::from(l.percent);
    crate::calc::Lin {
        px: f64::from(l.px),
        pct,
        pct_seen: if pct == 0.0 { 0.0 } else { pct.abs() },
        anchor: l.anchor.map(f64::from),
        ..crate::calc::Lin::default()
    }
}

fn public_calc_scalc(c: &Calc) -> crate::calc::SCalc {
    let pair = |v: &[Option<Linear>; 2]| -> Vec<crate::calc::Lin> {
        v.iter().flatten().map(linear_to_lin).collect()
    };
    crate::calc::SCalc {
        value: linear_to_lin(&c.value),
        lo: pair(&c.lo),
        hi: pair(&c.hi),
        nl: c.nl.as_ref().map(|n| {
            Box::new(crate::calc::SNl {
                op: n.op,
                k: f64::from(n.k),
                a: linear_to_lin(&n.a),
                b: linear_to_lin(&n.b),
            })
        }),
        hypot: c.hypot.as_ref().map(|h| {
            Box::new(crate::calc::SHypot {
                k: f64::from(h.k),
                args: h.args.iter().map(linear_to_lin).collect(),
            })
        }),
        term: c.term.as_ref().map(|t| {
            Box::new(crate::calc::STerm {
                op: t.op,
                k: f64::from(t.k),
                args: t.args.iter().map(public_calc_scalc).collect(),
            })
        }),
        anchors: Vec::new(),
        pct_only: false,
    }
}

/// A computed `<length-percentage>` as a `calc-size()` calculation, or `None` for `auto`
/// and the layout-resolved `anchor()` / `anchor-size()` functions.
fn lp_to_scalc(l: &LengthPercentage) -> Option<crate::calc::SCalc> {
    use crate::calc::{Lin, SCalc};
    match l {
        LengthPercentage::Px(x) => Some(SCalc::plain(Lin {
            px: f64::from(*x),
            ..Lin::default()
        })),
        LengthPercentage::Percent(x) => {
            let p = f64::from(*x);
            Some(SCalc::plain(Lin {
                pct: p,
                pct_seen: p.abs().max(f64::MIN_POSITIVE),
                ..Lin::default()
            }))
        }
        // A `calc()` with an `anchor-size()` term is layout-resolved like the function
        // itself; dropping its anchor table here would lose the term while interpolating.
        LengthPercentage::Calc(c) if !c.has_anchors() => Some(public_calc_scalc(c)),
        LengthPercentage::Calc(_) => None,
    }
}

/// `c` with `size` replaced by `basis` (a plain linear expression), or as it is when it
/// does not use `size`.
fn substitute_lin(c: &crate::calc::SCalc, basis: &crate::calc::Lin) -> Option<crate::calc::SCalc> {
    crate::calc::substitute_size(c, basis)
}

/// `c` with `size` replaced by `inner` (a simplified calculation); `None` when `inner` is
/// bounded or has a `round()`-like term and `c` uses `size`.
fn substitute_calc(
    c: &crate::calc::SCalc,
    inner: &crate::calc::SCalc,
) -> Option<crate::calc::SCalc> {
    if !c.has_size() {
        return Some(c.clone());
    }
    if !inner.is_plain() {
        return None;
    }
    crate::calc::substitute_size(c, &inner.value)
}

/// Prepares a computed `calc-size()` for interpolation (CSS Box Sizing 4 §7.2.1): a nested
/// basis is folded in, a length basis is substituted into the calculation (`any`, or `100%`
/// with the basis de-percentified), and a keyword basis stays. `None` for a bounded basis
/// (not substituted) or a keyword whose `fit-content()` / `stretch()` form has no
/// `calc-size()` basis form.
fn prepare_calc_size(c: &CalcSize) -> Option<(PrepBasis, crate::calc::SCalc)> {
    match &c.basis {
        CalcSizeBasis::Any => Some((PrepBasis::Any, c.calc.clone())),
        CalcSizeBasis::Auto
        | CalcSizeBasis::MinContent
        | CalcSizeBasis::MaxContent
        | CalcSizeBasis::FitContent
        | CalcSizeBasis::Stretch => Some((PrepBasis::Basis(c.basis.clone()), c.calc.clone())),
        CalcSizeBasis::CalcSize(inner) => {
            let (ib, ic) = prepare_calc_size(inner)?;
            Some((ib, substitute_calc(&c.calc, &ic)?))
        }
        CalcSizeBasis::Length(l) => {
            let b = lp_to_scalc(l)?;
            if !b.is_plain() {
                return None;
            }
            let lin = b.value;
            if !lin.has_pct() {
                // A length basis (no percentage): replace the basis with `any` and
                // substitute the basis into the calculation.
                Some((PrepBasis::Any, substitute_lin(&c.calc, &lin)?))
            } else {
                // A percentage basis: replace it with `100%` and substitute the
                // de-percentified basis (`size * pct`) into the calculation.
                let de = crate::calc::Lin {
                    sz: lin.sz + lin.pct / 100.0,
                    pct: 0.0,
                    pct_seen: 0.0,
                    ..lin
                };
                let calc = substitute_lin(&c.calc, &de)?;
                Some((
                    PrepBasis::Basis(CalcSizeBasis::Length(LengthPercentage::Percent(100.0))),
                    calc,
                ))
            }
        }
    }
}

/// Prepares a computed sizing value for interpolation: a `<length-percentage>` becomes
/// `calc-size(any, value)`, a size keyword becomes `calc-size(keyword, size)`.
fn prepare_size(s: &AnimSize) -> Option<(PrepBasis, crate::calc::SCalc)> {
    match s {
        AnimSize::Length(LengthPercentageAuto::Px(x)) => Some((
            PrepBasis::Any,
            crate::calc::SCalc::plain(crate::calc::Lin {
                px: f64::from(*x),
                ..crate::calc::Lin::default()
            }),
        )),
        AnimSize::Length(LengthPercentageAuto::Percent(x)) => {
            let p = f64::from(*x);
            Some((
                PrepBasis::Any,
                crate::calc::SCalc::plain(crate::calc::Lin {
                    pct: p,
                    pct_seen: p.abs().max(f64::MIN_POSITIVE),
                    ..crate::calc::Lin::default()
                }),
            ))
        }
        AnimSize::Length(LengthPercentageAuto::Calc(c)) if !c.has_anchors() => {
            Some((PrepBasis::Any, public_calc_scalc(c)))
        }
        AnimSize::Length(_) => None,
        AnimSize::None => None,
        AnimSize::Auto => Some((PrepBasis::Basis(CalcSizeBasis::Auto), size_calc())),
        AnimSize::Keyword(k) => {
            let basis = match k {
                SizeKeyword::MinContent => CalcSizeBasis::MinContent,
                SizeKeyword::MaxContent => CalcSizeBasis::MaxContent,
                SizeKeyword::FitContent => CalcSizeBasis::FitContent,
                SizeKeyword::Stretch => CalcSizeBasis::Stretch,
                SizeKeyword::None | SizeKeyword::FitContentLp(_) | SizeKeyword::StretchLp(_) => {
                    return None;
                }
                SizeKeyword::CalcSize(c) => return prepare_calc_size(c),
            };
            Some((PrepBasis::Basis(basis), size_calc()))
        }
        AnimSize::CalcSize(c) => prepare_calc_size(c),
    }
}

fn lerp_f64(a: f64, b: f64, p: f64) -> Option<f64> {
    let v = a + (b - a) * p;
    v.is_finite().then(|| v.clamp(-1e30, 1e30))
}

/// The interpolation of two simplified `calc-size()` calculations, `None` when either has
/// bounds or a `round()`-like term.
fn interpolate_scalc(
    a: &crate::calc::SCalc,
    b: &crate::calc::SCalc,
    p: f32,
) -> Option<crate::calc::SCalc> {
    if !a.is_plain() || !b.is_plain() {
        return None;
    }
    let (av, bv) = (&a.value, &b.value);
    // Computed calculations have only px, percentage and `size` terms.
    if [
        av.em, av.rem, av.vw, av.vh, av.vmin, av.vmax, av.ch, av.ex, av.cqw, av.cqh, av.cqi,
        av.cqb, av.cqmin, av.cqmax, bv.em, bv.rem, bv.vw, bv.vh, bv.vmin, bv.vmax, bv.ch, bv.ex,
        bv.cqw, bv.cqh, bv.cqi, bv.cqb, bv.cqmin, bv.cqmax,
    ]
    .iter()
    .any(|&v| v != 0.0)
    {
        return None;
    }
    let p = f64::from(p);
    let mut pct_seen = lerp_f64(av.pct_seen, bv.pct_seen, p)?;
    if pct_seen < 0.0 {
        pct_seen = -pct_seen;
    }
    let value = crate::calc::Lin {
        px: lerp_f64(av.px, bv.px, p)?,
        pct: lerp_f64(av.pct, bv.pct, p)?,
        sz: lerp_f64(av.sz, bv.sz, p)?,
        pct_seen,
        ..crate::calc::Lin::default()
    };
    Some(crate::calc::SCalc {
        value,
        lo: Vec::new(),
        hi: Vec::new(),
        nl: None,
        hypot: None,
        term: None,
        anchors: Vec::new(),
        pct_only: false,
    })
}

/// A plain computed `calc-size()` calculation without `size` as a `<length-percentage>`.
fn scalc_to_lpa(c: &crate::calc::SCalc) -> Option<LengthPercentageAuto> {
    if c.has_size() || !c.is_plain() {
        return None;
    }
    let v = c.value;
    if !v.has_pct() {
        return Some(LengthPercentageAuto::Px(fin(v.px as f32)));
    }
    if v.px == 0.0 {
        return Some(LengthPercentageAuto::Percent(fin(v.pct as f32)));
    }
    Some(LengthPercentageAuto::calc(calc_of(Linear {
        px: fin(v.px as f32),
        percent: fin(v.pct as f32),
        ..Linear::default()
    })))
}

/// Simplifies an interpolated `calc-size()` as a computed `calc-size()` is simplified (see
/// `cascade::resolve_calc_size`): a calculation without `size` becomes its value, and a
/// calculation that is exactly `size` becomes its basis.
fn simplify_calc_size(basis: CalcSizeBasis, calc: crate::calc::SCalc) -> AnimSize {
    if !calc.has_size() {
        if let Some(l) = scalc_to_lpa(&calc) {
            return AnimSize::Length(l);
        }
    } else if calc.is_size_only() {
        match basis {
            CalcSizeBasis::Auto => return AnimSize::Auto,
            CalcSizeBasis::MinContent => return AnimSize::Keyword(SizeKeyword::MinContent),
            CalcSizeBasis::MaxContent => return AnimSize::Keyword(SizeKeyword::MaxContent),
            CalcSizeBasis::FitContent => return AnimSize::Keyword(SizeKeyword::FitContent),
            CalcSizeBasis::Stretch => return AnimSize::Keyword(SizeKeyword::Stretch),
            CalcSizeBasis::Length(l) => {
                return AnimSize::Length(match l {
                    LengthPercentage::Px(x) => LengthPercentageAuto::Px(x),
                    LengthPercentage::Percent(x) => LengthPercentageAuto::Percent(x),
                    LengthPercentage::Calc(c) => LengthPercentageAuto::Calc(c),
                });
            }
            CalcSizeBasis::CalcSize(inner) => return AnimSize::CalcSize(inner),
            CalcSizeBasis::Any => {}
        }
    }
    AnimSize::CalcSize(Arc::new(CalcSize { basis, calc }))
}

fn interpolate_size(a: &AnimSize, b: &AnimSize, p: f32, allow_keywords: bool) -> Option<AnimSize> {
    match (a, b) {
        (AnimSize::Length(x), AnimSize::Length(y)) => {
            let (v, kind) = lerp_linear(linear_of_lpa(x)?, linear_of_lpa(y)?, p);
            Some(AnimSize::Length(match kind {
                0 => LengthPercentageAuto::Px(v.px),
                1 => LengthPercentageAuto::Percent(v.percent),
                _ => LengthPercentageAuto::calc(calc_of(v)),
            }))
        }
        (AnimSize::None, _) | (_, AnimSize::None) => None,
        _ => {
            let kw = |s: &AnimSize| matches!(s, AnimSize::Auto | AnimSize::Keyword(_));
            let len = |s: &AnimSize| matches!(s, AnimSize::Length(_));
            if ((kw(a) && len(b)) || (len(a) && kw(b))) && !allow_keywords {
                return None;
            }
            let (ab, ac) = prepare_size(a)?;
            let (bb, bc) = prepare_size(b)?;
            let basis = match (&ab, &bb) {
                (PrepBasis::Any, PrepBasis::Any) => PrepBasis::Any,
                (PrepBasis::Any, other) => other.clone(),
                (other, PrepBasis::Any) => other.clone(),
                (x, y) if x == y => x.clone(),
                _ => return None,
            };
            let calc = interpolate_scalc(&ac, &bc, p)?;
            Some(simplify_calc_size(basis.into_basis(), calc))
        }
    }
}

/// The value that shows strictly between `a` and `b` when one of them hides the element or its
/// contents: CSS Display 4 §2.9 (as Web Animations interpolates it), between `display: none`
/// and another value the other value; CSS Contain 2 §4.1, between `content-visibility: hidden`
/// and another value "p values between 0 and 1 map to the non-hidden value". `None` for other
/// pairs.
fn shown_between(a: &AnimValue, b: &AnimValue) -> Option<AnimValue> {
    use crate::ContentVisibility as Cv;
    match (a, b) {
        (AnimValue::Display(x), AnimValue::Display(y))
            if (*x == Display::None) != (*y == Display::None) =>
        {
            Some(AnimValue::Display(if *x == Display::None {
                *y
            } else {
                *x
            }))
        }
        (AnimValue::ContentVisibility(x), AnimValue::ContentVisibility(y))
            if (*x == Cv::Hidden) != (*y == Cv::Hidden) =>
        {
            Some(AnimValue::ContentVisibility(if *x == Cv::Hidden {
                *y
            } else {
                *x
            }))
        }
        _ => None,
    }
}

fn identity_like(f: &TransformFunction) -> TransformFunction {
    match f {
        TransformFunction::Matrix(_) => TransformFunction::Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        TransformFunction::Translate(..) => {
            TransformFunction::Translate(LengthPercentage::Px(0.0), LengthPercentage::Px(0.0))
        }
        TransformFunction::Scale(..) => TransformFunction::Scale(1.0, 1.0),
        TransformFunction::Rotate(_) => TransformFunction::Rotate(0.0),
        TransformFunction::Skew(..) => TransformFunction::Skew(0.0, 0.0),
        TransformFunction::Matrix3d(_) => TransformFunction::Matrix3d([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]),
    }
}

fn lerp_lp(a: &LengthPercentage, b: &LengthPercentage, p: f32) -> Option<LengthPercentage> {
    match interpolate(&AnimValue::Lp(a.clone()), &AnimValue::Lp(b.clone()), p)? {
        // Between `0px` and a percentage only the percentage is left.
        AnimValue::Lp(LengthPercentage::Calc(c)) => Some(match plain_calc(&c) {
            Some((l, true)) if l.px == 0.0 => LengthPercentage::Percent(l.percent),
            _ => LengthPercentage::Calc(c),
        }),
        AnimValue::Lp(l) => Some(l),
        _ => None,
    }
}

/// CSS Transforms 1 §9: matching lists interpolate per function; otherwise both lists become
/// matrices that are decomposed, interpolated and recomposed (only when neither list has a
/// percentage, which needs the box).
fn interpolate_transform(
    a: &[TransformFunction],
    b: &[TransformFunction],
    p: f32,
) -> Option<Vec<TransformFunction>> {
    use TransformFunction as F;
    let (a, b): (Vec<F>, Vec<F>) = if a.is_empty() && !b.is_empty() {
        (b.iter().map(identity_like).collect(), b.to_vec())
    } else if b.is_empty() && !a.is_empty() {
        (a.to_vec(), a.iter().map(identity_like).collect())
    } else {
        (a.to_vec(), b.to_vec())
    };
    let matching = a.len() == b.len()
        && a.iter()
            .zip(&b)
            .all(|(x, y)| std::mem::discriminant(x) == std::mem::discriminant(y));
    if matching {
        let mut out = Vec::with_capacity(a.len());
        for (x, y) in a.iter().zip(&b) {
            out.push(match (x, y) {
                (F::Translate(x1, y1), F::Translate(x2, y2)) => {
                    F::Translate(lerp_lp(x1, x2, p)?, lerp_lp(y1, y2, p)?)
                }
                (F::Scale(x1, y1), F::Scale(x2, y2)) => {
                    F::Scale(lerp(*x1, *x2, p), lerp(*y1, *y2, p))
                }
                (F::Rotate(r1), F::Rotate(r2)) => F::Rotate(lerp(*r1, *r2, p)),
                (F::Skew(x1, y1), F::Skew(x2, y2)) => F::Skew(lerp(*x1, *x2, p), lerp(*y1, *y2, p)),
                (F::Matrix3d(m1), F::Matrix3d(m2)) => {
                    F::Matrix3d(matrix3d::interpolate(*m1, *m2, p)?)
                }
                (F::Matrix(m1), F::Matrix(m2)) => F::Matrix(interpolate_matrix(*m1, *m2, p)?),
                _ => return None,
            });
        }
        return Some(out);
    }
    if a.iter().chain(&b).any(|f| matches!(f, F::Matrix3d(_))) {
        return Some(vec![F::Matrix3d(matrix3d::interpolate(
            matrix3d::flatten(&a)?,
            matrix3d::flatten(&b)?,
            p,
        )?)]);
    }
    let (m1, m2) = (to_matrix(&a)?, to_matrix(&b)?);
    Some(vec![F::Matrix(interpolate_matrix(m1, m2, p)?)])
}

fn mul(m: [f32; 6], n: [f32; 6]) -> [f32; 6] {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

/// The matrix of a list without percentages.
fn to_matrix(list: &[TransformFunction]) -> Option<[f32; 6]> {
    use TransformFunction as F;
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for f in list {
        let n = match f {
            F::Matrix(n) => *n,
            F::Translate(LengthPercentage::Px(x), LengthPercentage::Px(y)) => {
                [1.0, 0.0, 0.0, 1.0, *x, *y]
            }
            // 3D lists go through matrix3d::flatten instead.
            F::Translate(..) | F::Matrix3d(_) => return None,
            F::Scale(x, y) => [*x, 0.0, 0.0, *y, 0.0, 0.0],
            F::Rotate(d) => {
                let (s, c) = d.to_radians().sin_cos();
                [c, s, -s, c, 0.0, 0.0]
            }
            F::Skew(x, y) => [
                1.0,
                y.to_radians().tan(),
                x.to_radians().tan(),
                1.0,
                0.0,
                0.0,
            ],
        };
        m = mul(m, n);
    }
    Some(m)
}

/// `[a b c d e f]` as translate, rotation (radians), scale x / y and shear: M = T·R·K·S with
/// K = [[1, k], [0, 1]].
fn decompose(m: [f32; 6]) -> Option<[f32; 6]> {
    let sx = (m[0] * m[0] + m[1] * m[1]).sqrt();
    if sx.is_nan() || sx <= 1e-12 {
        return None;
    }
    let angle = m[1].atan2(m[0]);
    let (s, c) = angle.sin_cos();
    let det = m[0] * m[3] - m[1] * m[2];
    let sy = det / sx;
    // v · u_hat = k * sy
    let k = if sy.abs() > 1e-12 {
        (m[2] * c + m[3] * s) / sy
    } else {
        return None;
    };
    Some([m[4], m[5], angle, sx, sy, k])
}

fn recompose(d: [f32; 6]) -> [f32; 6] {
    let [tx, ty, angle, sx, sy, k] = d;
    let (s, c) = angle.sin_cos();
    [
        sx * c,
        sx * s,
        c * k * sy - s * sy,
        s * k * sy + c * sy,
        tx,
        ty,
    ]
}

/// Accumulation of two lists that do not match function for function: as matrices, part by
/// part (CSS Transforms 2).
fn accumulate_matrices(a: &[TransformFunction], b: &[TransformFunction]) -> Option<[f32; 6]> {
    let (a, b) = (decompose(to_matrix(a)?)?, decompose(to_matrix(b)?)?);
    let mut d: [f32; 6] = std::array::from_fn(|i| a[i] + b[i]);
    // A scale accumulates from 1.
    d[3] -= 1.;
    d[4] -= 1.;
    Some(recompose(d))
}

fn interpolate_matrix(a: [f32; 6], b: [f32; 6], p: f32) -> Option<[f32; 6]> {
    let (mut x, y) = (decompose(a)?, decompose(b)?);
    // The shorter way round.
    let pi = std::f32::consts::PI;
    if x[2] - y[2] > pi {
        x[2] -= 2.0 * pi;
    } else if y[2] - x[2] > pi {
        x[2] += 2.0 * pi;
    }
    let mut d = [0.0; 6];
    for ((o, a), b) in d.iter_mut().zip(x).zip(y) {
        *o = lerp(a, b, p);
    }
    Some(recompose(d))
}

/// Filter Effects 1, interpolation of filter lists. Pad only missing suffixes.
/// A change of function at the same index requires discrete interpolation.
fn interpolate_filters(
    a: &[crate::FilterFunction],
    b: &[crate::FilterFunction],
    p: f32,
) -> Option<Vec<crate::FilterFunction>> {
    use crate::FilterFunction::*;
    let identity = |f| match f {
        Brightness(_) => Brightness(1.),
        Contrast(_) => Contrast(1.),
        Opacity(_) => Opacity(1.),
        Saturate(_) => Saturate(1.),
        Blur(_) => Blur(0.),
        HueRotate(_) => HueRotate(0.),
        Grayscale(_) => Grayscale(0.),
        Invert(_) => Invert(0.),
        Sepia(_) => Sepia(0.),
        DropShadow { .. } => DropShadow {
            offset_x: 0.,
            offset_y: 0.,
            blur: 0.,
            color: Some(Color::TRANSPARENT),
        },
    };
    let mix = |a, b| fin(lerp(a, b, p));
    let unit = |a, b| mix(a, b).clamp(0., 1.);
    let positive = |a, b| mix(a, b).max(0.);
    (0..a.len().max(b.len()))
        .map(|i| {
            let x = a.get(i).copied().unwrap_or_else(|| identity(b[i]));
            let y = b.get(i).copied().unwrap_or_else(|| identity(a[i]));
            Some(match (x, y) {
                (Brightness(x), Brightness(y)) => Brightness(positive(x, y)),
                (Contrast(x), Contrast(y)) => Contrast(positive(x, y)),
                (Opacity(x), Opacity(y)) => Opacity(unit(x, y)),
                (Saturate(x), Saturate(y)) => Saturate(positive(x, y)),
                (Blur(x), Blur(y)) => Blur(positive(x, y)),
                (HueRotate(x), HueRotate(y)) => HueRotate(mix(x, y)),
                (Grayscale(x), Grayscale(y)) => Grayscale(unit(x, y)),
                (Invert(x), Invert(y)) => Invert(unit(x, y)),
                (Sepia(x), Sepia(y)) => Sepia(unit(x, y)),
                (
                    DropShadow {
                        offset_x: x,
                        offset_y: y,
                        blur: r,
                        color: c,
                    },
                    DropShadow {
                        offset_x: u,
                        offset_y: v,
                        blur: s,
                        color: d,
                    },
                ) => DropShadow {
                    offset_x: mix(x, u),
                    offset_y: mix(y, v),
                    blur: positive(r, s),
                    color: match (c, d) {
                        (Some(c), Some(d)) => Some(interpolate_color(c, d, p)),
                        (None, None) => None,
                        _ => return None,
                    },
                },
                _ => return None,
            })
        })
        .collect()
}

fn interpolate_shadows(a: &[BoxShadow], b: &[BoxShadow], p: f32) -> Option<Vec<BoxShadow>> {
    let n = a.len().max(b.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let pad = |other: &BoxShadow| BoxShadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.0,
            spread: 0.0,
            color: Some(Color::TRANSPARENT),
            inset: other.inset,
        };
        let (x, y) = match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => (*x, *y),
            (Some(x), None) => (*x, pad(x)),
            (None, Some(y)) => (pad(y), *y),
            (None, None) => return None,
        };
        if x.inset != y.inset {
            return None;
        }
        let c = |s: &BoxShadow| s.color.unwrap_or(Color::TRANSPARENT);
        out.push(BoxShadow {
            offset_x: lerp(x.offset_x, y.offset_x, p),
            offset_y: lerp(x.offset_y, y.offset_y, p),
            blur: lerp(x.blur, y.blur, p).max(0.0),
            spread: lerp(x.spread, y.spread, p),
            color: Some(interpolate_color(c(&x), c(&y), p)),
            inset: x.inset,
        });
    }
    Some(out)
}

// ---- running transitions ----

/// The animated values of the elements and generated boxes with running transitions or
/// scroll-driven animations, for the cascade.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overrides {
    pub(crate) variables: HashMap<Target, VariableSamples>,
    map: lode_dom::NodeMap<Vec<(Prop, AnimValue)>>,
    pseudo: HashMap<(NodeId, PseudoElement), Vec<(Prop, AnimValue)>, lode_dom::NodeHashing>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        self.map.is_empty() && self.pseudo.is_empty() && self.variables.is_empty()
    }
    /// The elements with an animated value, their generated boxes' included; some more than once.
    pub fn elements(&self) -> impl Iterator<Item = NodeId> + '_ {
        let boxes = self.pseudo.keys().map(|k| k.0);
        let variables = self.variables.keys().map(|k| k.0);
        self.map.keys().copied().chain(boxes).chain(variables)
    }
    /// The animated value of `property` (its CSS name) on `el`, if any.
    pub fn value(&self, el: NodeId, property: &str) -> Option<&AnimValue> {
        self.get(el)?
            .iter()
            .find(|(p, _)| prop_name(*p) == property)
            .map(|(_, v)| v)
    }
    pub(crate) fn get(&self, el: NodeId) -> Option<&[(Prop, AnimValue)]> {
        if self.map.is_empty() {
            return None;
        }
        self.map.get(&el).map(|v| v.as_slice())
    }
    /// The animated values of the generated box `which` of `el`.
    pub(crate) fn get_pseudo(
        &self,
        el: NodeId,
        which: PseudoElement,
    ) -> Option<&[(Prop, AnimValue)]> {
        if self.pseudo.is_empty() {
            return None;
        }
        self.pseudo.get(&(el, which)).map(|v| v.as_slice())
    }
    /// Whether anything of the generated box `which` of `el` is animated.
    pub(crate) fn has_pseudo(&self, el: NodeId, which: PseudoElement) -> bool {
        self.pseudo.contains_key(&(el, which))
    }
    /// Whether anything of a generated box of `el` is animated.
    pub(crate) fn has_pseudos(&self, el: NodeId) -> bool {
        !self.pseudo.is_empty()
            && TRANSITION_PSEUDOS
                .into_iter()
                .any(|which| self.has_pseudo(el, which))
    }
    /// Whether a custom property is animated on `el` or one of its generated boxes.
    pub(crate) fn has_variables(&self, el: NodeId) -> bool {
        !self.variables.is_empty()
            && (self.variables.contains_key(&(el, None))
                || TRANSITION_PSEUDOS
                    .into_iter()
                    .any(|w| self.variables.contains_key(&(el, Some(w)))))
    }
    /// Whether the generated box `which` of `el` is hiding with a `display` transition: its
    /// animated `display` is not `none` (it stays generated with that value).
    pub(crate) fn shows_pseudo(&self, el: NodeId, which: PseudoElement) -> bool {
        self.get_pseudo(el, which).is_some_and(|v| {
            v.iter()
                .any(|(p, v)| *p == Prop::Display && *v != AnimValue::Display(Display::None))
        })
    }
    /// Sets all animated properties of the element `el` (for animation modules).
    fn set(&mut self, t: Target, values: Option<Vec<(Prop, AnimValue)>>) {
        match (t.1, values) {
            (None, Some(v)) => {
                self.map.insert(t.0, v);
            }
            (None, None) => {
                self.map.remove(&t.0);
            }
            (Some(w), Some(v)) => {
                self.pseudo.insert((t.0, w), v);
            }
            (Some(w), None) => {
                self.pseudo.remove(&(t.0, w));
            }
        }
    }
}

/// What a CSS transition or keyframe animation event reports.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TransitionEventKind {
    Run,
    Start,
    End,
    Cancel,
    AnimationStart,
    AnimationIteration,
    AnimationEnd,
    AnimationCancel,
}

impl TransitionEventKind {
    /// The DOM event type.
    pub fn event_type(self) -> &'static str {
        match self {
            TransitionEventKind::Run => "transitionrun",
            TransitionEventKind::Start => "transitionstart",
            TransitionEventKind::End => "transitionend",
            TransitionEventKind::Cancel => "transitioncancel",
            Self::AnimationStart => "animationstart",
            Self::AnimationIteration => "animationiteration",
            Self::AnimationEnd => "animationend",
            Self::AnimationCancel => "animationcancel",
        }
    }
}

/// One queued transition or animation event, dispatched at `node`.
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionEvent {
    pub node: NodeId,
    /// The generated box that transitions (`pseudoElement`), `None` for the element itself.
    pub pseudo: Option<PseudoElement>,
    pub kind: TransitionEventKind,
    pub property: &'static str,
    pub custom_property: Option<Arc<str>>,
    /// Name for animation events, absent for transition events.
    pub animation_name: Option<Arc<str>>,
    /// Seconds.
    pub elapsed: f32,
    /// The `CSSAnimation` or `CSSTransition` snapshot the event's `animation` attribute
    /// returns (CSS Animations 2; CSS Transitions 2 §6.1).
    pub animation: Box<lode_dom::WebAnimation>,
}

#[derive(Clone, Debug)]
struct Run<P = Prop, V = AnimValue> {
    prop: P,
    from: V,
    to: V,
    reversing_start: V,
    factor: f32,
    /// The time of the style change that started it; `None` until the next [`Transitions::tick`]
    /// when it was started outside a frame.
    start: Option<Instant>,
    delay: f32,
    duration: f32,
    timing: TimingFunction,
    /// Not interpolable: flips half way (`allow-discrete`).
    discrete: bool,
    /// The after-change style had `interpolate-size: allow-keywords` when it started (an
    /// animation is not stopped or started later because `interpolate-size` changes).
    allow_keywords: bool,
    current: V,
    run_sent: bool,
    start_sent: bool,
    serial: u32,
    control: Option<playback::Playback>,
}

impl<P, V> Run<P, V> {
    fn elapsed(&self, now: Instant) -> f32 {
        if let Some(c) = &self.control {
            return c.local(now) - self.delay;
        }
        match self.start {
            Some(s) => now.saturating_duration_since(s).as_secs_f32() - self.delay,
            // Not anchored to a frame yet: the style change event stands at its origin, so a
            // negative delay has already elapsed.
            None => -self.delay,
        }
    }

    /// The output progress at `now` (before the delay: 0, the start value).
    fn output(&self, now: Option<Instant>) -> f32 {
        let e = now.map_or_else(
            || {
                self.control
                    .as_ref()
                    .map_or(-self.delay, |c| c.hold - self.delay)
            },
            |n| self.elapsed(n),
        );
        if e < 0.0 {
            return 0.0;
        }
        let x = if self.duration > 0.0 {
            (e / self.duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let y = self.timing.apply(x);
        // An overshooting easing is kept within a sane range (`write` clamps the values too).
        if y.is_finite() {
            y.clamp(-1e6, 1e6)
        } else {
            0.0
        }
    }

    /// The active time at `now` (local time minus the delay): before the active interval when
    /// negative. Unlike [`Run::elapsed`] it also gives the held value of a paused transition
    /// when no frame time is known yet.
    fn active_at(&self, now: Option<Instant>) -> f32 {
        match &self.control {
            Some(c) => now.map_or(c.hold, |n| c.local(n)) - self.delay,
            None => match self.start {
                Some(s) => match now {
                    Some(n) => n.saturating_duration_since(s).as_secs_f32() - self.delay,
                    None => -self.delay,
                },
                None => -self.delay,
            },
        }
    }
    /// The elapsed time a `transitionrun` / `transitionstart` event reports when the transition
    /// is created (CSS Transitions 1 §6, Web Animations 1 §5.5): the active time clamped to the
    /// active interval, so a negative delay starts part way in.
    fn at_start(&self) -> f32 {
        (-self.delay).max(0.0).min(self.duration)
    }
    fn cancel_elapsed(&self, now: Option<Instant>) -> f32 {
        self.active_at(now).clamp(0.0, self.duration)
    }
}
impl Run {
    /// The local time, in seconds, at `at` (the active time plus the delay).
    fn local_time(&self, at: Option<Instant>) -> f64 {
        f64::from(self.active_at(at) + self.delay)
    }
    /// The `CSSTransition` snapshot an event carries, at local time `time`.
    fn transition_snapshot(&self, time: f64) -> Box<lode_dom::WebAnimation> {
        self.event_snapshot(
            prop_name(self.prop),
            time,
            [
                playback::text(self.prop, &self.from),
                playback::text(self.prop, &self.to),
            ],
        )
    }
    fn transition_event(
        &self,
        (el, which): Target,
        kind: TransitionEventKind,
        elapsed: f32,
        time: f64,
    ) -> TransitionEvent {
        let mut animation = self.transition_snapshot(time);
        animation.pseudo = crate::animation::pseudo_name(which).into();
        TransitionEvent {
            custom_property: None,
            animation_name: None,
            node: el,
            pseudo: which,
            kind,
            property: prop_name(self.prop),
            elapsed,
            animation,
        }
    }
    fn value(&self, now: Option<Instant>) -> AnimValue {
        let p = self.output(now);
        if let Some(shown) = shown_between(&self.from, &self.to) {
            return if p <= 0.0 {
                self.from.clone()
            } else if p >= 1.0 {
                self.to.clone()
            } else {
                shown
            };
        }
        if self.discrete {
            return if p < 0.5 {
                self.from.clone()
            } else {
                self.to.clone()
            };
        }
        interpolate_with(&self.from, &self.to, p, self.allow_keywords)
            .unwrap_or_else(|| self.to.clone())
    }
    /// Queues the events of a newly created transition and marks them sent: `transitionrun`
    /// always, and `transitionstart` when it already is in its active phase (a negative delay).
    fn queue_start(&mut self, (el, which): Target, starts: &mut Vec<TransitionEvent>) {
        let at_start = self.at_start();
        if !self.run_sent {
            self.run_sent = true;
            let event = self.transition_event((el, which), TransitionEventKind::Run, at_start, 0.0);
            starts.push(event);
        }
        if self.delay <= 0.0 && !self.start_sent {
            self.start_sent = true;
            let event =
                self.transition_event((el, which), TransitionEventKind::Start, at_start, 0.0);
            starts.push(event);
        }
    }
    /// Queues the events of a Web Animations control change (`old_e` and `new_e` are the
    /// active times before and after): entering or leaving the active interval, seeking
    /// backwards (Web Animations 1 §5.5). Returns whether the transition still runs.
    fn control_events(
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
                self.transition_event((el, which), TransitionEventKind::Run, self.at_start(), time);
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
            let event = self.transition_event(
                (el, which),
                TransitionEventKind::Start,
                self.at_start(),
                time,
            );
            events.push(event);
        } else if old == 2 && new <= 1 {
            // Seeking back out of the after phase enters the active interval at its end.
            let event =
                self.transition_event((el, which), TransitionEventKind::Start, self.duration, time);
            events.push(event);
        }
        if new == 2 {
            let event =
                self.transition_event((el, which), TransitionEventKind::End, self.duration, time);
            events.push(event);
            return false;
        }
        if new == 0 && old >= 1 {
            // Seeking back out of the active interval before its start ends it.
            let event = self.transition_event((el, which), TransitionEventKind::End, 0.0, time);
            events.push(event);
        }
        true
    }
}
/// One queued phase event of a transition run, with its `CSSTransition` snapshot.
#[allow(clippy::too_many_arguments)]
fn run_event<P, V>(
    run: &Run<P, V>,
    (el, which): Target,
    name: &'static str,
    custom: Option<Arc<str>>,
    kind: TransitionEventKind,
    elapsed: f32,
    time: f64,
    values: &[String; 2],
) -> TransitionEvent {
    let mut animation = run.event_snapshot(custom.as_deref().unwrap_or(name), time, values.clone());
    animation.pseudo = crate::animation::pseudo_name(which).into();
    TransitionEvent {
        custom_property: custom.clone(),
        animation_name: None,
        node: el,
        pseudo: which,
        kind,
        property: name,
        elapsed,
        animation,
    }
}
impl<P, V> Run<P, V> {
    fn advance(
        &mut self,
        now: Instant,
        (el, which): Target,
        name: &'static str,
        custom: Option<Arc<str>>,
        events: &mut Vec<TransitionEvent>,
        values: &[String; 2],
    ) -> bool {
        if self.start.is_none() {
            self.start = Some(now);
        }

        if let Some(c) = &mut self.control {
            c.anchor.get_or_insert(now);
        }
        let at_start = (-self.delay).max(0.0).min(self.duration);
        let time = f64::from(self.active_at(Some(now)) + self.delay);
        if !self.run_sent {
            self.run_sent = true;
            events.push(run_event(
                self,
                (el, which),
                name,
                custom.clone(),
                TransitionEventKind::Run,
                at_start,
                time,
                values,
            ));
        }
        let e = self.elapsed(now);
        if e >= 0.0 && !self.start_sent {
            self.start_sent = true;
            events.push(run_event(
                self,
                (el, which),
                name,
                custom.clone(),
                TransitionEventKind::Start,
                at_start,
                time,
                values,
            ));
        }
        if self.control.as_ref().map_or(e >= self.duration, |c| {
            if c.rate < 0. {
                e + self.delay <= 0.
            } else {
                c.rate > 0. && e >= self.duration
            }
        }) {
            events.push(run_event(
                self,
                (el, which),
                name,
                custom,
                TransitionEventKind::End,
                self.duration,
                time,
                values,
            ));

            return false;
        }
        true
    }
}

/// The before-change styles of one rendering update (see [`Transitions::after_style`]): the
/// ones the cascade noted, then the styles of the document a full restyle replaced.
pub(crate) struct BeforeChange {
    noted: lode_dom::NodeMap<crate::SharedStyle>,
    noted_pseudo: HashMap<(NodeId, PseudoElement), crate::SharedStyle, lode_dom::NodeHashing>,
    /// The before-change custom property values of the transitions the cascade newly lists (see
    /// `TransitionStyle::before_values`), by element.
    noted_vars: lode_dom::NodeMap<BeforeValues>,
    prior: Vec<Option<(u32, crate::SharedStyle)>>,
    prior_pseudo: HashMap<(NodeId, PseudoElement), crate::SharedStyle, lode_dom::NodeHashing>,
    starting: lode_dom::NodeMap<crate::SharedStyle>,
    starting_pseudo: HashMap<(NodeId, PseudoElement), crate::SharedStyle, lode_dom::NodeHashing>,
    /// The generated boxes computed with `display: none` that can hide with a `display`
    /// transition (not generated, so not in the styles).
    hidden_pseudo: HashMap<(NodeId, PseudoElement), crate::SharedStyle, lode_dom::NodeHashing>,
    /// The elements an incremental restyle showed from `display: none`.
    shown: lode_dom::NodeSet,
}

/// Before-change styles of elements, and of generated boxes.
type NotedStyles = (
    lode_dom::NodeMap<crate::SharedStyle>,
    HashMap<(NodeId, PseudoElement), crate::SharedStyle, lode_dom::NodeHashing>,
);
/// The styles of a replaced document: of elements by arena slot, and of generated boxes.
type PriorStyles = (
    Vec<Option<(u32, crate::SharedStyle)>>,
    HashMap<(NodeId, PseudoElement), crate::SharedStyle, lode_dom::NodeHashing>,
);

impl BeforeChange {
    pub(crate) fn new(
        (noted, noted_pseudo): NotedStyles,
        noted_vars: lode_dom::NodeMap<BeforeValues>,
        (prior, prior_pseudo): PriorStyles,
        (starting, starting_pseudo): NotedStyles,
        hidden_pseudo: HashMap<(NodeId, PseudoElement), crate::SharedStyle, lode_dom::NodeHashing>,
        shown: lode_dom::NodeSet,
    ) -> Self {
        BeforeChange {
            noted,
            noted_pseudo,
            noted_vars,
            prior,
            prior_pseudo,
            starting,
            starting_pseudo,
            hidden_pseudo,
            shown,
        }
    }

    /// The before-change values of the custom properties `el`'s new transition style snapshots.
    fn vars(&self, el: NodeId) -> Option<&BeforeValues> {
        self.noted_vars.get(&el)
    }

    /// The style of the generated box `t` when the cascade computed it with `display: none`
    /// and a `display` transition with `allow-discrete` (see `StyledDocument::pseudo_hidden`).
    fn hidden_box(&self, t: Target) -> Option<&ComputedStyle> {
        let w = t.1?;
        if self.hidden_pseudo.is_empty() {
            return None;
        }
        self.hidden_pseudo.get(&(t.0, w)).map(|s| &**s)
    }

    /// Whether no element can have been shown from `display: none` (see
    /// [`BeforeChange::was_hidden`]).
    fn is_empty(&self) -> bool {
        self.shown.is_empty() && self.prior.is_empty()
    }

    /// Whether `el` had `display: none` as rendered at the last style change: an incremental
    /// restyle noted it shown, or the styles a full restyle replaced say so. Not the noted
    /// before-change styles: an animated restyle can note a style that was never rendered
    /// (an element starting to hide with a `display` transition).
    fn was_hidden(&self, el: NodeId) -> bool {
        self.shown.contains(&el)
            || matches!(self.prior.get(el.index()),
                Some(Some((g, s))) if *g == el.generation() && s.display == Display::None)
    }

    /// The starting style of `t` (CSS Transitions 2 §3.3), when the cascade computed one.
    fn starting(&self, t: Target) -> Option<&ComputedStyle> {
        match t.1 {
            None => self.starting.get(&t.0).map(|s| &**s),
            Some(w) => self.starting_pseudo.get(&(t.0, w)).map(|s| &**s),
        }
    }

    fn get(&self, t: Target) -> Option<&ComputedStyle> {
        let (el, which) = t;
        if let Some(w) = which {
            return self
                .noted_pseudo
                .get(&(el, w))
                .or_else(|| self.prior_pseudo.get(&(el, w)))
                .map(|s| &**s);
        }
        if let Some(s) = self.noted.get(&el) {
            return Some(&**s);
        }
        match self.prior.get(el.index()) {
            Some(Some((g, s))) if *g == el.generation() => Some(&**s),
            _ => None,
        }
    }
}

#[derive(Default, Debug)]
struct Rec {
    /// The after-change values of the tracked properties, as of the last style change.
    after: Vec<(Prop, AnimValue)>,
    running: Vec<Run>,
    custom: Vec<custom_properties::Variable>,
}

/// The running transitions of one document (see the module documentation).
#[derive(Default, Debug)]
pub struct Transitions {
    /// By element, and by generated box.
    records: HashMap<Target, Rec>,
    animations: keyframes::Animations,
    /// The values that the running animations and transitions show now.
    values: Overrides,
    running: usize,
    events: Vec<TransitionEvent>,
    /// Elements examined by the last `after_style`.
    scanned: usize,
    /// The roots of the subtrees inserted into a tree since the last `after_style` (see
    /// [`Transitions::note_mutations`]): their elements were not in the document at the last
    /// style change, so they have no before-change style.
    inserted: lode_dom::NodeSet,
    /// Insertions happened that were not noted (an overflowed mutation log): every element is
    /// treated as inserted at the next `after_style`.
    inserted_unknown: bool,
    /// The time of the last frame (the last [`Transitions::tick`], or `after_style` in a
    /// frame): the time of the running transitions' current values. A style change outside a
    /// frame measures how far a transition it cancels or reverses got at that time.
    last_frame: Option<Instant>,
}

impl Transitions {
    pub fn new() -> Self {
        Self::default()
    }

    /// The current animated values, for the cascade.
    pub fn overrides(&self) -> &Overrides {
        &self.values
    }

    /// Whether an animation follows a scroll or view timeline, so layout and scrolling can
    /// change its values.
    pub fn has_scroll_timelines(&self) -> bool {
        !self.animations.driven.is_empty()
    }

    /// Whether such an animation started or changed since the last
    /// [`Transitions::set_timelines`].
    pub fn scroll_timelines_stale(&self) -> bool {
        self.animations.unplaced
    }

    /// The elements whose boxes the `view()` and named view timelines watch.
    pub fn view_subjects(&self, doc: &Document, styles: &StyledDocument) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = self
            .animations
            .driven_effects()
            .filter_map(|((el, pseudo), driven)| {
                crate::animation::view_subject(doc, styles, (el, pseudo.is_some()), driven)
            })
            .collect();
        out.sort_by_key(|n| (n.index(), n.generation()));
        out.dedup();
        out
    }

    /// Moves every scroll-driven animation to where its timeline is now, as `timelines` (the
    /// scrollers) and `views` (the subjects of [`Transitions::view_subjects`]) give it. Returns
    /// the elements whose animated values changed, which must be restyled.
    pub fn set_timelines(
        &mut self,
        doc: &Document,
        styles: &StyledDocument,
        timelines: &[crate::ScrollTimelineState],
        views: &[crate::ViewTimelineState],
    ) -> Vec<NodeId> {
        let changed =
            self.animations
                .place(self.last_frame, &mut self.events, |(el, pseudo), driven| {
                    crate::animation::timeline_progress(
                        doc,
                        styles,
                        (el, pseudo.is_some()),
                        driven,
                        timelines,
                        views,
                    )
                });
        for &t in &changed {
            self.refresh_override(t);
        }
        self.events.truncate(MAX_QUEUED_EVENTS);
        let mut out: Vec<NodeId> = changed.into_iter().map(|t| t.0).collect();
        out.dedup();
        out
    }

    /// Running transitions and advancing animations, including their delays.
    pub fn running(&self) -> usize {
        let held: usize = if self.running > 0 {
            self.records
                .values()
                .map(|r| {
                    r.running.iter().filter(|v| v.paused()).count()
                        + r.custom.iter().filter(|v| v.paused()).count()
                })
                .sum()
        } else {
            0
        };
        self.running - held + self.animations.running
    }

    /// Takes the queued events, in order.
    pub fn take_events(&mut self) -> Vec<TransitionEvent> {
        std::mem::take(&mut self.events)
    }

    /// Puts back events taken with [`Transitions::take_events`] that were not dispatched (a
    /// budget ran out): they come first at the next take, in their order.
    pub fn requeue_events(&mut self, rest: Vec<TransitionEvent>) {
        if !rest.is_empty() {
            self.events.splice(0..0, rest);
            self.events.truncate(MAX_QUEUED_EVENTS);
        }
    }

    /// How many elements the last [`Transitions::after_style`] examined (for tests: an edit on
    /// a page with many transition styles examines only what was restyled).
    pub fn last_scanned(&self) -> usize {
        self.scanned
    }

    /// Notes the subtrees a mutation batch inserted (see [`Transitions::note_inserted`]); an
    /// overflowed batch, whose records are gone, counts as an insertion of every element.
    pub fn note_mutations(&mut self, batch: &lode_dom::MutationBatch) {
        if batch.overflowed {
            self.inserted_unknown = true;
        }
        for m in &batch.records {
            if let lode_dom::Mutation::Children { added, .. } = m {
                self.note_inserted(added.iter().copied());
            }
        }
    }

    /// Notes that `roots` and their subtrees were inserted into a tree (a new node, one that was
    /// taken out earlier, or a move). An element in them was not in the document at the last
    /// style change, so it has no before-change style (CSS Transitions 1 §3): at the next
    /// [`Transitions::after_style`] its stored style is not compared with its new one, and its
    /// running transitions and record from before are dropped. Costs one set entry per root,
    /// whatever the subtree's size; the set is emptied by every `after_style`.
    pub fn note_inserted(&mut self, roots: impl IntoIterator<Item = NodeId>) {
        if self.inserted_unknown {
            return;
        }
        self.inserted.extend(roots);
    }

    /// Drops every record, running transition and animated value without events, and forgets
    /// noted insertions: a style change that is still part of the document's first styles
    /// (a sheet that arrives before the first paint while the first paint waits for the
    /// sheets pending at the build) has no before-change style and compares with nothing, as
    /// the document's first style does (see [`Transitions::after_style`]).
    pub fn clear_for_first_style(&mut self) {
        self.records.clear();
        self.animations = keyframes::Animations::default();
        self.values = Overrides::default();
        self.running = 0;
        self.events.clear();
        self.scanned = 0;
        self.inserted.clear();
        self.inserted_unknown = false;
    }

    /// Forgets the insertions noted since the last [`Transitions::after_style`] (an update that
    /// has nothing to examine, see [`Transitions::needs_scan`]).
    pub fn clear_inserted(&mut self) {
        if !self.inserted.is_empty() {
            self.inserted = Default::default();
        }
        self.inserted_unknown = false;
    }

    /// Forgets the elements that are not in `doc` any more (freed nodes), and their generated
    /// boxes.
    pub fn forget_dead(&mut self, doc: &Document) {
        self.animations.forget_dead(doc);
        let before: usize = self.records.values().map(Rec::count).sum();
        self.records.retain(|(id, _), _| doc.contains(*id));
        let after: usize = self.records.values().map(Rec::count).sum();
        self.running -= before - after;
        self.values.variables.retain(|(id, _), _| doc.contains(*id));
        self.values.map.retain(|id, _| doc.contains(*id));
        self.values.pseudo.retain(|(id, _), _| doc.contains(*id));
        self.inserted.retain(|id| doc.contains(*id));
    }

    /// Whether events wait for [`Transitions::take_events`].
    pub fn has_events(&self) -> bool {
        !self.events.is_empty()
    }

    /// Whether [`Transitions::after_style`] has anything to do for `styles`.
    pub fn needs_scan(&self, styles: &StyledDocument) -> bool {
        styles.has_transitions()
            || !self.animations.targets.is_empty()
            || !self.records.is_empty()
            || styles.has_shown()
    }

    /// Brings the values of `t` up to date.
    fn refresh_override(&mut self, t: Target) {
        let animations = self
            .animations
            .targets
            .get(&t)
            .map(|s| s.variables.clone())
            .unwrap_or_default();
        let transitions: Samples = self
            .records
            .get(&t)
            .into_iter()
            .flat_map(|r| &r.custom)
            .map(|v| (v.prop.0.clone(), v.current.clone()))
            .collect();
        if !animations.is_empty() || !transitions.is_empty() {
            self.values.variables.insert(t, (animations, transitions));
        } else {
            self.values.variables.remove(&t);
        }
        let mut values = self
            .animations
            .targets
            .get(&t)
            .map(|s| s.values.clone())
            .unwrap_or_default();
        // Transitions override keyframes in the cascade.
        if let Some(record) = self.records.get(&t) {
            for run in &record.running {
                if let Some((_, v)) = values.iter_mut().find(|(p, _)| *p == run.prop) {
                    *v = run.current.clone();
                } else {
                    values.push((run.prop, run.current.clone()));
                }
            }
        }
        self.values.set(t, (!values.is_empty()).then_some(values));
    }

    /// Compares the after-change styles in `styles` with the last ones and starts, reverses or
    /// cancels transitions (CSS Transitions 1 §3), of elements and of their generated boxes
    /// (`::before`, `::after`, `::marker`). `now` is the time of the style change, `None`
    /// outside a frame (the transitions then start at the next [`Transitions::tick`]). Returns
    /// the elements whose animated values, or whose generated boxes' animated values, changed
    /// (a restyle of the element computes its generated boxes again).
    pub fn after_style(
        &mut self,
        doc: &Document,
        styles: &mut StyledDocument,
        now: Option<Instant>,
    ) -> Vec<NodeId> {
        let mut changed: Vec<Target> = Vec::new();
        if now.is_some() {
            self.last_frame = now;
        }
        if !self.needs_scan(styles) {
            self.clear_inserted();
            return Vec::new();
        }
        // The styles that elements with a transition style had before this update, for the
        // properties whose before-change value is not recorded yet (a transition declared only
        // in the new style, or a newly listed property).
        let previous = styles.take_before_change();
        let (restyled, everything) = styles.take_restyled();
        // The subtrees inserted since the last style change: their elements have no
        // before-change style.
        let inserted = std::mem::take(&mut self.inserted);
        let all_inserted = std::mem::take(&mut self.inserted_unknown);
        let mut gone = Vec::new();
        let styles = &*styles;
        // A style change can only start or cancel a transition on an element whose style was
        // recomputed (an inherited change recomputes the children it reaches): the elements the
        // cascade visited with a transition style before or after (on the element or one of its
        // generated boxes), and the elements with running transitions (they may have left the
        // tree or been hidden). After a full restyle (a new `StyledDocument`) every element with
        // a transition style or a record.
        let mut candidates: Vec<NodeId> = if everything {
            doc.descendants(doc.root())
                .filter(|&n| {
                    styles.get(n).is_some_and(|s| s.has_motion()) || styles.pseudo_has_transition(n)
                })
                .chain(self.records.keys().map(|k| k.0))
                .chain(previous.hidden_pseudo.keys().map(|k| k.0))
                .collect()
        } else {
            restyled
        };
        candidates.extend(
            self.records
                .iter()
                .filter(|(_, r)| r.count() != 0)
                .map(|(k, _)| k.0),
        );
        candidates.extend(self.animations.targets.keys().map(|k| k.0));
        candidates.sort_by_key(|n| (n.index(), n.generation()));
        candidates.dedup();
        self.scanned = candidates.len();
        let mut tracked = Vec::new();
        // Events of the transitions this style change starts wait until every cancellation of
        // this change is queued, so that old transitions' events come before new ones'.
        let mut starts = Vec::new();
        for el in candidates {
            let (connected, fresh, rendered) = if doc.element(el).is_some() {
                placement(doc, (styles, &previous), el, &inserted)
            } else {
                (false, (false, false), false)
            };
            // The element, then its generated boxes with a transition style or a record.
            let mut targets = [Some((el, None)), None, None, None];
            for (slot, w) in targets[1..].iter_mut().zip(TRANSITION_PSEUDOS) {
                if self.animations.targets.contains_key(&(el, Some(w)))
                    || self.records.contains_key(&(el, Some(w)))
                    || pseudo_style(styles, el, w).is_some_and(|s| s.has_motion())
                    || previous.hidden_box((el, Some(w))).is_some()
                {
                    *slot = Some((el, Some(w)));
                }
            }
            for key in targets.into_iter().flatten() {
                self.decide(
                    key,
                    (doc, styles, &previous),
                    (connected, fresh, all_inserted, rendered),
                    now,
                    &mut tracked,
                    (&mut gone, &mut changed, &mut starts),
                );
            }
        }
        // Elements that left the tree or are `display: none`, and boxes no longer generated.
        self.forget_gone(doc, &mut gone, now, &mut changed);
        changed.sort_by_key(target_order);
        changed.dedup();
        for &t in &changed {
            if let (Some(r), Some(_)) = (self.records.get_mut(&t), now) {
                for run in &mut r.running {
                    run.current = run.value(now);
                }
            }
            self.refresh_override(t);
        }
        self.events.extend(starts);
        self.events.truncate(MAX_QUEUED_EVENTS);
        let mut out: Vec<NodeId> = changed.into_iter().map(|t| t.0).collect();
        out.dedup();
        out
    }

    /// [`Transitions::after_style`] for one element or generated box `key`. `connected`: the
    /// element is in the tree; `inserted`: it was inserted since the last style change;
    /// `fresh`: that, or it was shown from `display: none`;
    /// `all_inserted`: the mutation log overflowed; `rendered`: no ancestor has
    /// `display: none`.
    fn decide(
        &mut self,
        key: Target,
        (doc, styles, previous): (&Document, &StyledDocument, &BeforeChange),
        (connected, (inserted, fresh), all_inserted, rendered): (bool, (bool, bool), bool, bool),
        now: Option<Instant>,
        tracked: &mut Vec<Prop>,
        (gone, changed, starts): (
            &mut Vec<Target>,
            &mut Vec<Target>,
            &mut Vec<TransitionEvent>,
        ),
    ) {
        let (el, which) = key;
        // How far running transitions got: at `now`, or, outside a frame (a transition started
        // there starts at the next frame), at the last frame, where their current values are.
        let at = now.or(self.last_frame);
        // Inserted since the last style change: no before-change style, and what ran before
        // it left its old place is cancelled (it gets a fresh record below). After an
        // overflowed log, elements with running transitions keep them (most were not moved).
        let running_here = || self.records.get(&key).is_some_and(|r| r.count() != 0);
        let back = connected && (fresh || (all_inserted && !running_here()));
        if back && self.records.contains_key(&key) {
            gone.push(key);
            self.forget_gone(doc, gone, now, changed);
        }
        // A generated box takes part while its element is rendered (as shown: an element
        // hiding with a `display` transition still is) and the box is generated (`content`
        // other than `none`, `display` other than `none`), or set to `display: none` with a
        // `display` transition that may keep it generated (it then hides like an element).
        let style = match which {
            _ if !connected => None,
            None => styles.get(el),
            Some(w) => styles
                .get(el)
                .filter(|s| s.display != Display::None)
                .and_then(|_| pseudo_style(styles, el, w).or_else(|| previous.hidden_box(key))),
        };
        let anim_base = |p: Prop| match which {
            None => styles.anim_base(el, p),
            Some(w) => styles.pseudo_anim_base(el, w, p),
        };
        // An element whose after-change `display` is `none` takes no part in transitions,
        // unless it is hiding with a `display` transition (`allow-discrete`): it was shown at
        // the last style change, or its `display` transition still runs.
        let shown_before = !back
            && previous
                .get(key)
                .is_some_and(|s| s.display != Display::None);
        let hidden = |s: &&ComputedStyle| {
            let display = match anim_base(Prop::Display) {
                Some(AnimValue::Display(d)) => *d,
                _ => s.display,
            };
            display == Display::None && !self.hiding(key, s, shown_before)
        };
        let visible = style.filter(|s| !hidden(s));
        if self.animations.update(
            key,
            visible.filter(|_| rendered),
            // One that has animations and was hidden was hidden by them: they go on.
            inserted,
            now,
            self.last_frame,
            &mut self.events,
        ) {
            changed.push(key);
        }
        let Some(style) = visible else {
            if self.records.contains_key(&key) {
                gone.push(key);
            }
            return;
        };
        let ts = style.transition.as_deref();
        if ts.is_none() && !self.records.contains_key(&key) {
            return;
        }
        tracked.clear();
        if let Some(ts) = ts {
            ts.tracked(tracked);
            for p in ANIMATABLE_LISTS {
                if ts.params(p).is_some() {
                    tracked.push(p);
                }
            }
        }
        let base = |p: Prop| anim_base(p).cloned().or_else(|| read(style, p));
        let hides = base(Prop::Display) == Some(AnimValue::Display(Display::None));
        // A style with `display: none` (as shown, the animated values applied) is not a
        // before-change style: the element was not rendered.
        let stored = previous.get(key);
        let mut prev = stored.filter(|s| !back && s.display != Display::None);
        let had_before = prev.is_some();
        // CSS Transitions 2 §3.3: "If an element does not have a before-change style for a
        // given style change event, the starting style is used instead of the before-change
        // style to compare with the after-change style to start transitions". Without a record
        // and without a rendered previous style, the element (or box) was not rendered or not in
        // the tree at the last style change: inserted, shown, or present at the document's first
        // style (the spec's `h1` example transitions "when it is initially rendered"). An
        // element only taken for inserted because the mutation log overflowed uses it only when
        // it really had no rendered style.
        let overflow_only = back && !fresh;
        // An element in a `display: none` subtree is not rendered: it does not start from a
        // starting style (it would animate unseen).
        if rendered
            && prev.is_none()
            && !self.records.contains_key(&key)
            && (!overflow_only || stored.is_none_or(|s| s.display == Display::None))
        {
            prev = previous.starting(key);
        }
        let before_vars = had_before.then(|| previous.vars(el)).flatten();
        let allow_keywords = style.interpolate_size == InterpolateSize::AllowKeywords;
        let rec = self.records.entry(key).or_default();
        let mut new_after = Vec::with_capacity(tracked.len());
        let mut touched = false;
        for &p in tracked.iter() {
            let Some(after) = base(p) else { continue };
            let old_after = rec
                .after
                .iter()
                .find(|(q, _)| *q == p)
                .map(|(_, v)| v.clone())
                .or_else(|| prev.and_then(|s| read(s, p)));
            let params = ts.and_then(|t| t.params(p));
            let ri = rec.running.iter().position(|r| r.prop == p);
            let old_after_differs = old_after.as_ref().is_some_and(|o| *o != after);
            match ri {
                None => {
                    if let (true, Some(before), Some(params)) =
                        (old_after_differs, old_after.as_ref(), params.as_ref())
                        && let Some(mut run) =
                            new_run(p, before, &after, params, now, allow_keywords)
                        && rec.count() < MAX_RUNNING_PER_ELEMENT
                        && self.running < MAX_RUNNING_PER_DOCUMENT
                    {
                        run.queue_start(key, starts);
                        rec.running.push(run);
                        self.running += 1;
                        touched = true;
                    }
                }
                Some(i) if rec.running[i].to != after => {
                    let old = rec.running.remove(i);
                    self.running -= 1;
                    touched = true;
                    let event = old.transition_event(
                        (el, which),
                        TransitionEventKind::Cancel,
                        old.cancel_elapsed(at),
                        old.local_time(at),
                    );
                    self.events.push(event);
                    let current = old.current.clone();
                    if current == after {
                        new_after.push((p, after));
                        continue;
                    }
                    let Some(params) = params.as_ref() else {
                        new_after.push((p, after));
                        continue;
                    };
                    let run = if old.reversing_start == after {
                        // Reversing (§3.1 step 4.3): shortened by how far the old one got.
                        let factor = (old.output(at) * old.factor + 1.0 - old.factor)
                            .abs()
                            .clamp(0.0, 1.0);
                        let mut adj = params.clone();
                        adj.duration *= factor;
                        if adj.delay < 0.0 {
                            adj.delay *= factor;
                        }
                        new_run(p, &current, &after, &adj, now, allow_keywords).map(|mut r| {
                            r.factor = factor;
                            r.reversing_start = old.to.clone();
                            r
                        })
                    } else {
                        new_run(p, &current, &after, params, now, allow_keywords)
                    };
                    if let Some(mut run) = run
                        && self.running < MAX_RUNNING_PER_DOCUMENT
                    {
                        run.queue_start(key, starts);
                        rec.running.push(run);
                        self.running += 1;
                    }
                }
                Some(_) => {}
            }
            new_after.push((p, after));
        }
        // Transitions of properties no longer listed are cancelled.
        let before = rec.running.len();
        let events = &mut self.events;
        rec.running.retain(|r| {
            let keep = tracked.contains(&r.prop);
            if !keep {
                let event = r.transition_event(
                    (el, which),
                    TransitionEventKind::Cancel,
                    r.cancel_elapsed(at),
                    r.local_time(at),
                );
                events.push(event);
            }
            keep
        });
        self.running -= before - rec.running.len();
        touched |= before != rec.running.len();
        rec.after = new_after;
        touched |= rec.update_custom(
            key,
            ts,
            prev,
            before_vars,
            (now, at),
            &mut self.running,
            &mut self.events,
            starts,
        );
        if which.is_none() && rec.count() != 0 && !doc.web_animations(el).is_empty() {
            let size = rec.count();
            touched |= rec.control(key, doc.web_animations(el), at, &mut self.events);
            self.running -= size - rec.count();
        }
        // Hidden without a running `display` transition (none started: no duration, a
        // cap): it leaves the transitions now, as any `display: none` element.
        if hides && !rec.running.iter().any(|r| r.prop == Prop::Display) {
            gone.push(key);
        }
        // An element without a transition style and without running transitions needs no
        // record.
        if ts.is_none() && rec.count() == 0 {
            self.records.remove(&key);
        }
        if touched {
            changed.push(key);
        }
    }

    /// Whether `key`, whose after-change `display` is `none`, keeps its transitions while a
    /// `display` transition with `allow-discrete` hides it (CSS Transitions 2 §3.1): it has one
    /// running, or it was shown at the last style change and its style transitions `display`.
    /// `shown_before`: the element's before-change style (when it has no record, or the record
    /// does not track `display`) was rendered.
    fn hiding(&self, key: Target, style: &ComputedStyle, shown_before: bool) -> bool {
        let rec = self.records.get(&key);
        if rec.is_some_and(|r| r.running.iter().any(|t| t.prop == Prop::Display)) {
            return true;
        }
        let allowed = style
            .transition
            .as_deref()
            .and_then(|t| t.params(Prop::Display))
            .is_some_and(|p| p.allow_discrete);
        let recorded = rec.and_then(|r| r.after.iter().find(|(p, _)| *p == Prop::Display));
        allowed
            && match recorded {
                Some((_, v)) => *v != AnimValue::Display(Display::None),
                None => shown_before,
            }
    }

    /// Drops the records of `gone` and cancels their running transitions.
    fn forget_gone(
        &mut self,
        doc: &Document,
        gone: &mut Vec<Target>,
        now: Option<Instant>,
        changed: &mut Vec<Target>,
    ) {
        let at = now.or(self.last_frame);
        for key in gone.drain(..) {
            if let Some(rec) = self.records.remove(&key) {
                self.running -= rec.count();
                if rec.count() != 0 {
                    if doc.contains(key.0) {
                        for r in &rec.custom {
                            r.cancel(key, at, &mut self.events);
                        }
                        for r in &rec.running {
                            let event = r.transition_event(
                                key,
                                TransitionEventKind::Cancel,
                                r.cancel_elapsed(at),
                                r.local_time(at),
                            );
                            self.events.push(event);
                        }
                    }
                    changed.push(key);
                }
            }
        }
    }

    /// Advances the running transitions to `now`: queues their events, drops the finished ones
    /// and updates the animated values. Returns the elements whose values, or whose generated
    /// boxes' values, changed.
    pub fn tick(&mut self, now: Instant) -> Vec<NodeId> {
        self.advance(now, None)
    }

    /// [`Transitions::tick`], in which the animations that nobody sees may rest: they get new
    /// values once a second (see [`Transitions::next_wakeup`]).
    pub fn tick_seen(&mut self, now: Instant, unseen: Unseen<'_>) -> Vec<NodeId> {
        self.advance(now, Some(unseen))
    }

    /// Gives the resting animations of the elements that `of` names the values of the last tick.
    /// Returns the elements whose values changed.
    pub fn catch_up(&mut self, of: impl FnMut(NodeId) -> bool) -> Vec<NodeId> {
        let Some(now) = self.last_frame else {
            return Vec::new();
        };
        let changed = self.animations.catch_up(now, of, &mut self.events);
        for &t in &changed {
            self.refresh_override(t);
        }
        changed.into_iter().map(|t| t.0).collect()
    }

    fn advance(&mut self, now: Instant, unseen: Option<Unseen<'_>>) -> Vec<NodeId> {
        self.last_frame = Some(now);
        let mut changed = Vec::new();
        let mut finished = 0;
        // In tree-arena order, an element before its generated boxes, so that events of
        // different targets come in a fixed order.
        let mut order: Vec<Target> = self
            .records
            .iter()
            .filter(|(_, r)| r.count() != 0)
            .map(|(k, _)| *k)
            .collect();
        order.sort_by_key(target_order);
        for key in order {
            let Some(rec) = self.records.get_mut(&key) else {
                continue;
            };
            let (el, which) = key;
            let mut touched = false;
            let events = &mut self.events;
            rec.custom.retain_mut(|r| {
                let values = [playback::variable(&r.from), playback::variable(&r.to)];
                if !r.advance(now, key, "", Some(r.prop.0.clone()), events, &values) {
                    touched = true;
                    finished += 1;
                    return false;
                }
                let v = r.sample(Some(now));
                if v != r.current {
                    r.current = v;
                    touched = true;
                }
                true
            });
            rec.running.retain_mut(|r| {
                let values = [
                    playback::text(r.prop, &r.from),
                    playback::text(r.prop, &r.to),
                ];
                if !r.advance(now, (el, which), prop_name(r.prop), None, events, &values) {
                    touched = true;
                    finished += 1;
                    return false;
                }
                let v = r.value(Some(now));
                if v != r.current {
                    r.current = v;
                    touched = true;
                }
                true
            });
            if touched {
                changed.push(key);
            }
        }
        self.running -= finished;
        let (animations, events) = (&mut self.animations, &mut self.events);
        animations.tick(now, events, &mut changed, unseen);
        changed.sort_by_key(target_order);
        changed.dedup();
        self.events.truncate(MAX_QUEUED_EVENTS);
        for &t in &changed {
            self.refresh_override(t);
        }
        // Elements in a deterministic order (events within an element keep their order).
        let mut out: Vec<NodeId> = changed.into_iter().map(|t| t.0).collect();
        out.dedup();
        out
    }

    /// When the next frame is wanted: `now` plus `frame` while transitions run or events wait,
    /// when the first is due if all that run rest, `None` otherwise.
    pub fn next_wakeup(&self, now: Instant, frame: std::time::Duration) -> Option<Instant> {
        let transitions = self.running() > self.animations.running;
        let first = now + frame;
        let awake = self.animations.awake && self.animations.running > 0;
        if transitions || awake || self.has_events() {
            return Some(first);
        }
        (self.animations.running > 0).then(|| self.animations.due().unwrap_or(first).max(first))
    }
}

/// Whether `el` is in the document tree, whether it or an ancestor is in `inserted`, whether it
/// has no before-change style (that, or one of them was `display: none` in the before-change
/// styles and is shown now), and whether no ancestor has `display: none` in `styles` (one walk up the tree).
fn placement(
    doc: &Document,
    (styles, previous): (&StyledDocument, &BeforeChange),
    el: NodeId,
    inserted: &lode_dom::NodeSet,
) -> (bool, (bool, bool), bool) {
    let root = doc.root();
    let (mut moved, mut fresh) = (false, false);
    let mut rendered = true;
    let mut cur = Some(el);
    while let Some(n) = cur {
        moved = moved || (!inserted.is_empty() && inserted.contains(&n));
        let style = styles.get(n);
        if n != el && style.is_some_and(|s| s.display == Display::None) {
            rendered = false;
        }
        // Shown from `display: none` (the before-change style as rendered: an element hiding
        // with a `display` transition was stored with its animated `display`; the after-change
        // `display` now): neither it nor anything below it had a style at the last style change
        // (CSS Transitions 2 §3.3).
        let after_none = match styles.anim_base(n, Prop::Display) {
            Some(AnimValue::Display(d)) => *d == Display::None,
            _ => style.is_some_and(|s| s.display == Display::None),
        };
        fresh = fresh || (!after_none && !previous.is_empty() && previous.was_hidden(n));
        if n == root {
            return (true, (moved, moved || fresh), rendered);
        }
        cur = doc.flat_parent(n);
    }
    (false, (moved, moved || fresh), rendered)
}

fn new_run(
    p: Prop,
    before: &AnimValue,
    after: &AnimValue,
    params: &Params,
    now: Option<Instant>,
    allow_keywords: bool,
) -> Option<Run> {
    if params.duration.max(0.0) + params.delay <= 0.0 || !is_animatable(p) {
        return None;
    }
    let interpolable = interpolate_with(before, after, 0.5, allow_keywords).is_some();
    if !interpolable && !params.allow_discrete {
        return None;
    }
    let mut run = Run {
        prop: p,
        from: before.clone(),
        to: after.clone(),
        reversing_start: before.clone(),
        factor: 1.0,
        start: now,
        delay: params.delay,
        duration: params.duration,
        timing: params.timing.clone(),
        discrete: !interpolable,
        allow_keywords,
        current: before.clone(),
        run_sent: false,
        start_sent: false,
        serial: playback::serial(),
        control: None,
    };
    run.current = run.value(now);
    Some(run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;
    use lode_dom::{Document, NodeId};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn timing_functions() {
        assert!(close(TimingFunction::Linear.apply(0.3), 0.3));
        let ease = TimingFunction::EASE;
        assert!(close(ease.apply(0.0), 0.0));
        assert!(close(ease.apply(1.0), 1.0));
        // ease(0.5) is about 0.8024.
        assert!(
            (ease.apply(0.5) - 0.8024).abs() < 1e-3,
            "{}",
            ease.apply(0.5)
        );
        let ease_in = TimingFunction::CubicBezier(0.42, 0.0, 1.0, 1.0);
        assert!(
            (ease_in.apply(0.5) - 0.3153).abs() < 1e-3,
            "{}",
            ease_in.apply(0.5)
        );
        let s = TimingFunction::Steps(4, StepPosition::JumpEnd);
        assert_eq!(s.apply(0.0), 0.0);
        assert_eq!(s.apply(0.26), 0.25);
        assert_eq!(s.apply(0.99), 0.75);
        assert_eq!(s.apply(1.0), 1.0);
        let s = TimingFunction::Steps(4, StepPosition::JumpStart);
        assert_eq!(s.apply(0.0), 0.25);
        assert_eq!(s.apply(0.8), 1.0);
        let s = TimingFunction::Steps(2, StepPosition::JumpNone);
        assert_eq!(s.apply(0.4), 0.0);
        assert_eq!(s.apply(0.6), 1.0);
        let s = TimingFunction::Steps(3, StepPosition::JumpBoth);
        assert_eq!(s.apply(0.0), 0.25);
        assert_eq!(s.apply(0.5), 0.5);
    }

    #[test]
    fn parses_linear_easing() {
        let t = parse_timing(components(&tokenize("linear(0, 0.25 75%, 1)"))[0]).unwrap();
        assert!(close(t.apply(0.75), 0.25));
        assert!(close(t.apply(0.375), 0.125));
        assert!(close(t.apply(0.875), 0.625));
        // The points of a sampled curve; one input with two outputs is a jump.
        let sampled = |n: usize| {
            let points: Vec<_> = (0..n).map(|i| format!("{}", i % 7)).collect();
            parse_timing(components(&tokenize(&format!("linear({})", points.join(","))))[0])
        };
        let t = sampled(2001).unwrap();
        for i in 0..2000 {
            let (from, to) = ((i % 7) as f32, ((i + 1) % 7) as f32);
            let at = t.apply((i as f32 + 0.25) / 2000.0);
            assert!((at - (from + (to - from) * 0.25)).abs() < 0.01, "{i}: {at}");
        }
        assert!(sampled(MAX_LINEAR_POINTS + 1).is_none());
        let t = parse_timing(components(&tokenize("linear(0, 0.2 50%, 0.8 50%, 1)"))[0]).unwrap();
        assert!((t.apply(0.49) - 0.196).abs() < 1e-4 && (t.apply(0.51) - 0.804).abs() < 1e-4);
        assert!((t.apply(0.5) - 0.8).abs() < 1e-4);
        assert_eq!(t.apply(f32::NAN), 1.0);
        let t = parse_timing(components(&tokenize("linear(0, 0.5, 1)"))[0]).unwrap();
        assert!(close(t.apply(0.25), 0.25));
    }

    #[test]
    fn parses_the_shorthand() {
        let v = parse(
            "transition",
            &tokenize("opacity 1s ease-in 200ms, margin 2s steps(2, jump-both) allow-discrete"),
        )
        .unwrap();
        assert_eq!(v.len(), 5);
        let mut s = TransitionStyle::default();
        for (i, (_, x)) in v.iter().enumerate() {
            s.set(i, x);
        }
        assert_eq!(s.duration, vec![1.0, 2.0]);
        assert!(close(s.delay[0], 0.2));
        assert_eq!(s.allow_discrete, vec![false, true]);
        assert_eq!(
            s.timing[1],
            TimingFunction::Steps(2, StepPosition::JumpBoth)
        );
        let m = s.params(Prop::MarginLeft).unwrap();
        assert_eq!(m.duration, 2.0);
        assert!(s.params(Prop::Width).is_none());
        assert!(parse("transition", &tokenize("1s 2s 3s")).is_none());
        assert!(parse("transition", &tokenize("none 1s, opacity 1s")).is_none());
        assert!(parse("transition-duration", &tokenize("-1s")).is_none());
        assert!(
            parse(
                "transition-timing-function",
                &tokenize("cubic-bezier(2, 0, 0, 1)")
            )
            .is_none()
        );
    }

    #[test]
    fn colours_interpolate_premultiplied() {
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let clear_blue = Color {
            r: 0,
            g: 0,
            b: 255,
            a: 0,
        };
        // Premultiplied: a transparent end contributes no colour, so the hue stays red.
        let c = interpolate_color(red, clear_blue, 0.5);
        assert_eq!((c.r, c.g, c.b, c.a), (255, 0, 0, 128));
        let blue = Color {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        let c = interpolate_color(red, blue, 0.5);
        assert_eq!((c.r, c.g, c.b, c.a), (128, 0, 128, 255));
    }

    fn size_len(v: LengthPercentageAuto) -> AnimValue {
        AnimValue::Size(AnimSize::Length(v))
    }

    #[test]
    fn anchored_calc_in_size_is_not_interpolated() {
        // A `calc()` with an `anchor-size()` term is layout-resolved like the function
        // itself, so it must not be interpolated as a plain linear calculation (which
        // would drop the anchor table).
        let anchored = LengthPercentageAuto::Calc(Arc::new(Calc {
            value: Linear {
                anchor: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                ..Default::default()
            },
            anchors: vec![crate::AnchorTerm::AnchorSize(crate::AnchorSizeFunction {
                name: None,
                size: None,
                fallback: None,
            })],
            ..Default::default()
        }));
        let a = size_len(anchored.clone());
        assert!(interpolate(&a, &size_len(LengthPercentageAuto::Px(10.0)), 0.5).is_none());
        assert!(interpolate(&a, &size_len(anchored.clone()), 0.5).is_none());
        assert!(interpolate(&a, &AnimValue::Size(AnimSize::Auto), 0.5).is_none());
    }

    fn size_calc_size(basis: CalcSizeBasis, calc: crate::calc::SCalc) -> AnimValue {
        AnimValue::Size(AnimSize::CalcSize(std::sync::Arc::new(CalcSize {
            basis,
            calc,
        })))
    }

    fn plain_px(px: f64) -> crate::calc::SCalc {
        crate::calc::SCalc::plain(crate::calc::Lin {
            px,
            ..crate::calc::Lin::default()
        })
    }

    fn plain_size(k: f64) -> crate::calc::SCalc {
        crate::calc::SCalc::plain(crate::calc::Lin {
            sz: k,
            ..crate::calc::Lin::default()
        })
    }

    fn resolved_size(v: &AnimValue, base: Option<f32>, size: f32) -> Option<f32> {
        match v {
            AnimValue::Size(AnimSize::CalcSize(c)) => c.resolve(base, size),
            _ => None,
        }
    }

    #[test]
    fn sizing_keywords_interpolate_with_lengths_only_with_allow_keywords() {
        let len = size_len(LengthPercentageAuto::Px(100.0));
        let auto = AnimValue::Size(AnimSize::Auto);
        assert!(interpolate_with(&len, &auto, 0.5, false).is_none());
        for (a, b) in [(&len, &auto), (&auto, &len)] {
            let v = interpolate_with(a, b, 0.5, true).unwrap();
            let AnimValue::Size(AnimSize::CalcSize(c)) = &v else {
                panic!("{v:?}");
            };
            assert_eq!(c.basis, CalcSizeBasis::Auto);
            assert_eq!(resolved_size(&v, Some(200.0), 200.0), Some(150.0));
        }
        // Each intrinsic keyword uses its own basis.
        for (kw, basis, size, half) in [
            (
                SizeKeyword::MinContent,
                CalcSizeBasis::MinContent,
                40.0,
                70.0,
            ),
            (
                SizeKeyword::MaxContent,
                CalcSizeBasis::MaxContent,
                80.0,
                90.0,
            ),
            (
                SizeKeyword::FitContent,
                CalcSizeBasis::FitContent,
                80.0,
                90.0,
            ),
        ] {
            let kwv = AnimValue::Size(AnimSize::Keyword(kw));
            let v = interpolate_with(&len, &kwv, 0.5, true).unwrap();
            let AnimValue::Size(AnimSize::CalcSize(c)) = &v else {
                panic!("{v:?}");
            };
            assert_eq!(c.basis, basis);
            assert_eq!(resolved_size(&v, Some(200.0), size), Some(half));
        }
        // Different keywords do not interpolate even with allow-keywords.
        let min = AnimValue::Size(AnimSize::Keyword(SizeKeyword::MinContent));
        let max = AnimValue::Size(AnimSize::Keyword(SizeKeyword::MaxContent));
        assert!(interpolate_with(&min, &max, 0.5, true).is_none());
        // `none` (max-*) is not a size keyword.
        let none = AnimValue::Size(AnimSize::None);
        assert!(interpolate_with(&len, &none, 0.5, true).is_none());
        // A percentage length goes into the calculation and resolves against the
        // property's percentage basis.
        let pct = size_len(LengthPercentageAuto::Percent(50.0));
        let v = interpolate_with(&pct, &auto, 0.5, true).unwrap();
        assert_eq!(resolved_size(&v, Some(200.0), 200.0), Some(150.0));
    }

    #[test]
    fn calc_size_interpolates_with_lengths_and_keywords() {
        // A calc-size() with a keyword basis interpolates with a length even numeric-only.
        // A calculation without `size` simplifies to a length, as at computed-value time.
        let cs = size_calc_size(CalcSizeBasis::MinContent, plain_px(0.0));
        let len = size_len(LengthPercentageAuto::Px(100.0));
        let v = interpolate_with(&cs, &len, 0.5, false).unwrap();
        assert_eq!(v, size_len(LengthPercentageAuto::Px(50.0)));

        // A keyword interpolates with a compatible calc-size().
        let min = AnimValue::Size(AnimSize::Auto);
        let cs = size_calc_size(CalcSizeBasis::Auto, plain_size(2.0));
        let v = interpolate_with(&min, &cs, 0.5, false).unwrap();
        assert_eq!(resolved_size(&v, Some(200.0), 200.0), Some(300.0));
        let other = size_calc_size(CalcSizeBasis::MinContent, plain_size(2.0));
        assert!(interpolate_with(&min, &other, 0.5, false).is_none());

        // Two calc-size() values with the same basis.
        let a = size_calc_size(CalcSizeBasis::Auto, plain_size(1.0));
        let b = size_calc_size(CalcSizeBasis::Auto, plain_size(2.0));
        let v = interpolate_with(&a, &b, 0.5, false).unwrap();
        assert_eq!(resolved_size(&v, Some(200.0), 200.0), Some(300.0));

        // A bounded calculation is discrete.
        let bounded = crate::calc::SCalc {
            value: crate::calc::Lin {
                sz: 1.0,
                ..crate::calc::Lin::default()
            },
            lo: Vec::new(),
            hi: vec![crate::calc::Lin {
                px: 50.0,
                ..crate::calc::Lin::default()
            }],
            nl: None,
            hypot: None,
            term: None,
            anchors: Vec::new(),
            pct_only: false,
        };
        let b = size_calc_size(CalcSizeBasis::Auto, bounded);
        assert!(interpolate_with(&a, &b, 0.5, false).is_none());
    }

    #[test]
    fn a_percentage_basis_is_de_percentified_and_nested_bases_fold() {
        // `calc-size(50%, size)` (100px of 200px) to `calc-size(60px, size)` (60px):
        // the 50% basis becomes 100% and `size * 0.5`; half way is 80px.
        let a = size_calc_size(
            CalcSizeBasis::Length(LengthPercentage::Percent(50.0)),
            plain_size(1.0),
        );
        let b = size_calc_size(
            CalcSizeBasis::Length(LengthPercentage::Px(60.0)),
            plain_size(1.0),
        );
        let v = interpolate_with(&a, &b, 0.5, false).unwrap();
        let AnimValue::Size(AnimSize::CalcSize(c)) = &v else {
            panic!("{v:?}");
        };
        assert_eq!(
            c.basis,
            CalcSizeBasis::Length(LengthPercentage::Percent(100.0))
        );
        assert_eq!(resolved_size(&v, Some(200.0), 200.0), Some(80.0));

        // calc-size(calc-size(min-content, size / 2), size + 10px) is
        // calc-size(min-content, size / 2 + 10px); half way to min-content is 35px.
        let inner = CalcSize {
            basis: CalcSizeBasis::MinContent,
            calc: crate::calc::SCalc::plain(crate::calc::Lin {
                sz: 0.5,
                ..crate::calc::Lin::default()
            }),
        };
        let nested = size_calc_size(CalcSizeBasis::CalcSize(std::sync::Arc::new(inner)), {
            crate::calc::SCalc::plain(crate::calc::Lin {
                sz: 1.0,
                px: 10.0,
                ..crate::calc::Lin::default()
            })
        });
        let min = AnimValue::Size(AnimSize::Keyword(SizeKeyword::MinContent));
        let v = interpolate_with(&nested, &min, 0.5, false).unwrap();
        assert_eq!(resolved_size(&v, None, 40.0), Some(35.0));
    }

    #[test]
    fn lengths_interpolate() {
        let a = AnimValue::Lpa(LengthPercentageAuto::Px(10.0));
        let b = AnimValue::Lpa(LengthPercentageAuto::Percent(50.0));
        match interpolate(&a, &b, 0.5).unwrap() {
            AnimValue::Lpa(LengthPercentageAuto::Calc(c)) => {
                assert_eq!(
                    c.value,
                    Linear {
                        px: 5.0,
                        percent: 25.0,
                        ..Default::default()
                    }
                )
            }
            v => panic!("{v:?}"),
        }
        let auto = AnimValue::Lpa(LengthPercentageAuto::Auto);
        assert!(interpolate(&a, &auto, 0.5).is_none());
        let c = AnimValue::Lpa(LengthPercentageAuto::Px(30.0));
        assert_eq!(
            interpolate(&a, &c, 0.25),
            Some(AnimValue::Lpa(LengthPercentageAuto::Px(15.0)))
        );
    }

    #[test]
    fn text_indent_interpolates_with_matching_keywords() {
        let a = AnimValue::TextIndent(LengthPercentage::Px(10.0), false, false);
        let b = AnimValue::TextIndent(LengthPercentage::Px(30.0), false, false);
        assert_eq!(
            interpolate(&a, &b, 0.5),
            Some(AnimValue::TextIndent(
                LengthPercentage::Px(20.0),
                false,
                false
            ))
        );
        let hang = AnimValue::TextIndent(LengthPercentage::Px(30.0), true, false);
        assert!(interpolate(&a, &hang, 0.5).is_none());
        let each = AnimValue::TextIndent(LengthPercentage::Px(30.0), false, true);
        let each_b = AnimValue::TextIndent(LengthPercentage::Px(50.0), false, true);
        assert_eq!(
            interpolate(&each, &each_b, 0.5),
            Some(AnimValue::TextIndent(
                LengthPercentage::Px(40.0),
                false,
                true
            ))
        );
        let both = AnimValue::TextIndent(LengthPercentage::Px(30.0), true, true);
        assert!(interpolate(&a, &both, 0.25).is_none());
        assert!(interpolate(&each, &both, 0.25).is_none());
        assert!(
            interpolate(
                &AnimValue::TextIndent(LengthPercentage::Px(10.0), true, false),
                &AnimValue::TextIndent(LengthPercentage::Px(10.0), false, false),
                0.5,
            )
            .is_none()
        );
    }

    #[test]
    fn visibility_and_integers() {
        let v = AnimValue::Visibility(Visibility::Visible);
        let h = AnimValue::Visibility(Visibility::Hidden);
        assert_eq!(interpolate(&v, &h, 0.9), Some(v.clone()));
        assert_eq!(interpolate(&v, &h, 1.0), Some(h.clone()));
        assert_eq!(interpolate(&h, &v, 0.0), Some(h.clone()));
        assert_eq!(interpolate(&h, &v, 0.1), Some(v.clone()));
        assert_eq!(
            interpolate(&AnimValue::Integer(1), &AnimValue::Integer(4), 0.5),
            Some(AnimValue::Integer(3))
        );
        assert!(interpolate(&AnimValue::ZIndex(None), &AnimValue::ZIndex(Some(3)), 0.5).is_none());
    }

    #[test]
    fn math_depth_is_an_animatable_integer() {
        let mut s = ComputedStyle {
            math_depth: 2,
            ..ComputedStyle::default()
        };
        assert_eq!(read(&s, Prop::MathDepth), Some(AnimValue::Integer(2)));
        write(&mut s, Prop::MathDepth, &AnimValue::Integer(-3));
        assert_eq!(s.math_depth, -3);
        // A mismatched value leaves the property alone and does not interpolate.
        write(&mut s, Prop::MathDepth, &AnimValue::Number(1.0));
        assert_eq!(s.math_depth, -3);
        assert!(interpolate(&AnimValue::Integer(1), &AnimValue::Number(2.0), 0.5).is_none());
        assert!(interpolate(&AnimValue::Integer(1), &AnimValue::ZIndex(Some(2)), 0.5).is_none());
        // Midpoints, values beyond the exact range of `f32`, and saturation at the bounds.
        assert_eq!(
            interpolate(&AnimValue::Integer(1), &AnimValue::Integer(4), 0.5),
            Some(AnimValue::Integer(3))
        );
        assert_eq!(
            interpolate(
                &AnimValue::Integer(16_777_217),
                &AnimValue::Integer(16_777_218),
                0.25
            ),
            Some(AnimValue::Integer(16_777_217))
        );
        assert_eq!(
            interpolate(
                &AnimValue::Integer(i32::MAX),
                &AnimValue::Integer(i32::MIN),
                0.5
            ),
            Some(AnimValue::Integer(0))
        );
        // Ties round towards +∞: -0.5 -> 0 and -2.5 -> -2.
        assert_eq!(
            interpolate(&AnimValue::Integer(-1), &AnimValue::Integer(0), 0.5),
            Some(AnimValue::Integer(0))
        );
        assert_eq!(
            interpolate(&AnimValue::Integer(-3), &AnimValue::Integer(-2), 0.5),
            Some(AnimValue::Integer(-2))
        );
        assert_eq!(
            interpolate(
                &AnimValue::Integer(i32::MAX),
                &AnimValue::Integer(i32::MIN),
                -2.0
            ),
            Some(AnimValue::Integer(i32::MAX))
        );
        assert_eq!(
            interpolate(
                &AnimValue::Integer(i32::MAX),
                &AnimValue::Integer(i32::MIN),
                2.0
            ),
            Some(AnimValue::Integer(i32::MIN))
        );
    }

    #[test]
    fn math_depth_transitions_from_every_specified_form() {
        let sheet = crate::parse_stylesheet(
            ".t { transition: math-depth 1s linear } .z { math-depth: 0 }              .add { math-depth: add(4) } .auto { math-depth: auto-add }              .lo { math-depth: 2147483645 } .hi { math-depth: 2147483647 }              body { math-style: compact; math-depth: 3 }",
            crate::Origin::Author,
        );
        let (mut doc, els) = divs(3);
        for (el, class) in [(els[0], "t z"), (els[1], "t z"), (els[2], "t lo")] {
            doc.set_attribute(el, "class", class);
        }
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let style = |doc: &Document, tr: &Transitions, old: Option<&mut StyledDocument>| {
            let mut s = crate::compute_styles_animated(
                doc,
                &[crate::user_agent_stylesheet(), &sheet],
                vp,
                &crate::ContainerSizes::default(),
                &crate::NoFontMetrics,
                tr.overrides(),
            );
            if let Some(old) = old {
                s.keep_before_change(old);
            }
            s
        };
        let mut tr = Transitions::new();
        let t0 = Instant::now();
        let mut styles = style(&doc, &tr, None);
        tr.after_style(&doc, &mut styles, Some(t0));
        for (el, class) in [
            (els[0], "t z add"),
            (els[1], "t z auto"),
            (els[2], "t lo hi"),
        ] {
            doc.set_attribute(el, "class", class);
        }
        let mut next = style(&doc, &tr, Some(&mut styles));
        let changed = tr.after_style(&doc, &mut next, Some(t0));
        assert_eq!(changed, els);
        assert_eq!(tr.running(), 3);
        styles = next;
        let at = t0 + std::time::Duration::from_millis(500);
        tr.tick(at);
        let mut next = style(&doc, &tr, Some(&mut styles));
        let _ = tr.after_style(&doc, &mut next, Some(at));
        styles = next;
        assert_eq!(
            tr.overrides().value(els[0], "math-depth"),
            Some(&AnimValue::Integer(4))
        );
        assert_eq!(
            tr.overrides().value(els[1], "math-depth"),
            Some(&AnimValue::Integer(2))
        );
        assert_eq!(
            tr.overrides().value(els[2], "math-depth"),
            Some(&AnimValue::Integer(2147483646))
        );
        for (el, want) in [(els[0], 4), (els[1], 2), (els[2], 2147483646)] {
            assert_eq!(styles.get(el).unwrap().math_depth, want);
        }
        let at = t0 + std::time::Duration::from_millis(1000);
        tr.tick(at);
        let mut next = style(&doc, &tr, Some(&mut styles));
        let _ = tr.after_style(&doc, &mut next, Some(at));
        styles = next;
        assert_eq!(tr.running(), 0);
        for (el, want) in [(els[0], 7), (els[1], 4), (els[2], 2147483647)] {
            assert_eq!(styles.get(el).unwrap().math_depth, want);
        }
    }

    #[test]
    fn an_animated_font_size_wins_over_font_size_math() {
        let sheet = crate::parse_stylesheet(
            "body { font-size: 16px } .a { font-size: math; transition: font-size 1s linear } .b { font-size: 40px }",
            crate::Origin::Author,
        );
        let (mut doc, els) = divs(1);
        doc.set_attribute(els[0], "class", "a b");
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let style = |doc: &Document, tr: &Transitions, old: Option<&mut StyledDocument>| {
            let mut s = crate::compute_styles_animated(
                doc,
                &[crate::user_agent_stylesheet(), &sheet],
                vp,
                &crate::ContainerSizes::default(),
                &crate::NoFontMetrics,
                tr.overrides(),
            );
            if let Some(old) = old {
                s.keep_before_change(old);
            }
            s
        };
        let mut tr = Transitions::new();
        let t0 = Instant::now();
        let mut styles = style(&doc, &tr, None);
        assert!(close(styles.get(els[0]).unwrap().font_size, 40.0));
        tr.after_style(&doc, &mut styles, Some(t0));
        doc.set_attribute(els[0], "class", "a");
        let mut next = style(&doc, &tr, Some(&mut styles));
        assert_eq!(tr.after_style(&doc, &mut next, Some(t0)), els);
        styles = next;
        let at = t0 + std::time::Duration::from_millis(500);
        tr.tick(at);
        let mut next = style(&doc, &tr, Some(&mut styles));
        let _ = tr.after_style(&doc, &mut next, Some(at));
        styles = next;
        assert!(close(styles.get(els[0]).unwrap().font_size, 28.0));
    }

    #[test]
    fn a_math_depth_transition_rescales_font_size_math() {
        let sheet = crate::parse_stylesheet(
            "body { font-size: 16px }              .a { font-size: math; math-depth: 0; transition: math-depth 1s linear }              .b { math-depth: 2 }",
            crate::Origin::Author,
        );
        let (mut doc, els) = divs(1);
        doc.set_attribute(els[0], "class", "a");
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let style = |doc: &Document, tr: &Transitions, old: Option<&mut StyledDocument>| {
            let mut s = crate::compute_styles_animated(
                doc,
                &[crate::user_agent_stylesheet(), &sheet],
                vp,
                &crate::ContainerSizes::default(),
                &crate::NoFontMetrics,
                tr.overrides(),
            );
            if let Some(old) = old {
                s.keep_before_change(old);
            }
            s
        };
        let mut tr = Transitions::new();
        let t0 = Instant::now();
        let mut styles = style(&doc, &tr, None);
        assert!(close(styles.get(els[0]).unwrap().font_size, 16.0));
        tr.after_style(&doc, &mut styles, Some(t0));
        doc.set_attribute(els[0], "class", "a b");
        let mut next = style(&doc, &tr, Some(&mut styles));
        assert_eq!(tr.after_style(&doc, &mut next, Some(t0)), els);
        styles = next;
        let at = t0 + std::time::Duration::from_millis(500);
        tr.tick(at);
        let mut next = style(&doc, &tr, Some(&mut styles));
        let _ = tr.after_style(&doc, &mut next, Some(at));
        styles = next;
        assert!(
            close(styles.get(els[0]).unwrap().font_size, 16.0 * 0.71),
            "{}",
            styles.get(els[0]).unwrap().font_size
        );
        let at = t0 + std::time::Duration::from_millis(1000);
        tr.tick(at);
        let mut next = style(&doc, &tr, Some(&mut styles));
        let _ = tr.after_style(&doc, &mut next, Some(at));
        styles = next;
        assert!(
            close(styles.get(els[0]).unwrap().font_size, 16.0 * 0.71 * 0.71),
            "{}",
            styles.get(els[0]).unwrap().font_size
        );
    }

    #[test]
    fn transforms_interpolate() {
        use TransformFunction as F;
        let a = vec![F::Rotate(0.0)];
        let b = vec![F::Rotate(90.0)];
        assert_eq!(
            interpolate_transform(&a, &b, 0.5),
            Some(vec![F::Rotate(45.0)])
        );
        // `none` to a list interpolates from the identity functions.
        let s = vec![F::Scale(3.0, 3.0)];
        assert_eq!(
            interpolate_transform(&[], &s, 0.5),
            Some(vec![F::Scale(2.0, 2.0)])
        );
        // Mismatched lists go through matrices; the ends are exact.
        let a = vec![F::Rotate(30.0), F::Scale(2.0, 1.0)];
        let b = vec![F::Translate(
            LengthPercentage::Px(10.0),
            LengthPercentage::Px(0.0),
        )];
        let ma = to_matrix(&a).unwrap();
        let F::Matrix(m0) = interpolate_transform(&a, &b, 0.0).unwrap()[0] else {
            panic!()
        };
        assert!(
            m0.iter().zip(ma).all(|(a, b)| close(*a, b)),
            "{m0:?} {ma:?}"
        );
        let skewed = [1.0, 0.2, 0.7, 1.3, 4.0, 5.0];
        let r = recompose(decompose(skewed).unwrap());
        assert!(r.iter().zip(skewed).all(|(a, b)| close(*a, b)), "{r:?}");
        // Percentages cannot become a matrix.
        let pct = vec![F::Translate(
            LengthPercentage::Percent(50.0),
            LengthPercentage::Px(0.0),
        )];
        assert!(interpolate_transform(&a, &pct, 0.5).is_none());
    }

    fn sheet_doc() -> (Document, Vec<NodeId>) {
        use lode_dom::Attribute;
        let mut d = Document::new();
        let root = d.root();
        let add = |d: &mut Document, parent: NodeId, name: &str, class: &str| {
            let n = d.create_element(name, vec![Attribute::new("class", class)]);
            d.append_child(parent, n).unwrap();
            n
        };
        let html = add(&mut d, root, "html", "");
        let body = add(&mut d, html, "body", "");
        let mut out = Vec::new();
        // Four siblings with the same inputs, each with a child: they would all share.
        for _ in 0..4 {
            let p = add(&mut d, body, "div", "a");
            let c = add(&mut d, p, "span", "b");
            out.push(p);
            out.push(c);
        }
        (d, out)
    }

    /// An element with animated values never takes or gives a shared result, and its children
    /// (which inherit the animated colour) never share with the children of a twin without it.
    #[test]
    fn animated_elements_do_not_share_styles() {
        let (doc, els) = sheet_doc();
        let sheet = crate::parse_stylesheet(
            ".a { color: rgb(0, 0, 0); width: 10px; transition: all 1s }",
            crate::Origin::Author,
        );
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        for animated in [0usize, 1, 3] {
            let mut ov = Overrides::default();
            ov.map.insert(
                els[animated * 2],
                vec![
                    (Prop::Color, AnimValue::Color(red)),
                    (
                        Prop::Width,
                        AnimValue::Size(AnimSize::Length(LengthPercentageAuto::Px(50.0))),
                    ),
                ],
            );
            let styles = crate::compute_styles_animated(
                &doc,
                &[crate::user_agent_stylesheet(), &sheet],
                vp,
                &crate::ContainerSizes::default(),
                &crate::NoFontMetrics,
                &ov,
            );
            assert!(styles.has_transitions());
            for i in 0..4 {
                let (p, c) = (els[i * 2], els[i * 2 + 1]);
                let want = if i == animated { red } else { Color::BLACK };
                assert_eq!(
                    styles.get(p).unwrap().color,
                    want,
                    "div {i}, animated {animated}"
                );
                assert_eq!(
                    styles.get(c).unwrap().color,
                    want,
                    "span {i}, animated {animated}"
                );
                let w = if i == animated { 50.0 } else { 10.0 };
                assert_eq!(styles.get(p).unwrap().width, LengthPercentageAuto::Px(w));
                // The after-change values are kept for the animated element only.
                assert_eq!(
                    styles.anim_base(p, Prop::Color).is_some(),
                    i == animated,
                    "div {i}"
                );
            }
            let el = els[animated * 2];
            assert_eq!(
                styles.anim_base(el, Prop::Color),
                Some(&AnimValue::Color(Color::BLACK))
            );
        }
    }

    /// A frame in which only animated values changed gives what a full restyle gives, and an
    /// element is matched and cascaded again only where something else is computed from them.
    #[test]
    fn a_frame_writes_the_animated_values_and_cascades_nothing() {
        use lode_dom::Attribute;
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        // What is declared for the animated element and around it, and how many of the elements a
        // frame recomputes only get another animated value.
        for (css, recomputed, animated) in [
            (".m { opacity: .1 } .m.to { opacity: .9 }", 1, 1),
            (".m { width: 10px } .m.to { width: 90px }", 1, 1),
            (
                ".m { width: 10px } .m.to { width: 90px } span { width: inherit }",
                3,
                1,
            ),
            // `span` reads it, and `em` is asked since something reads it.
            (
                ".m { opacity: .1 } .m.to { opacity: .9 } span { opacity: inherit }",
                3,
                1,
            ),
            // A child inherits the colour.
            (
                ".m { color: rgb(0, 0, 0) } .m.to { color: rgb(200, 100, 0) }",
                3,
                1,
            ),
            // The box is not animated, and takes nothing from the element.
            (
                ".m { opacity: .1 } .m.to { opacity: .9 } .m::before { content: 'x' }",
                1,
                1,
            ),
            (
                ".m { background: #000 } .m.to { background: #888 } \
                 .m::before { content: 'x'; background: inherit }",
                1,
                0,
            ),
            (
                ".m { width: 10px } .m.to { width: 90px } .m::after { content: 'x'; width: inherit }",
                1,
                0,
            ),
            (
                ".m { opacity: .1 } .m.to { opacity: .9 } .m::before { content: 'x'; opacity: 0; \
                 transition: opacity 1s linear } .m.to::before { opacity: 1 }",
                1,
                0,
            ),
            // A custom property that `width` is computed from.
            (
                "@property --w { syntax: '<length>'; inherits: false; initial-value: 1px } \
                 .m { transition-property: --w, opacity; --w: 10px; \
                 width: var(--w); opacity: .1 } .m.to { --w: 90px; opacity: .9 }",
                2,
                0,
            ),
        ] {
            let mut doc = Document::new();
            let mut parent = doc.root();
            let mut m = parent;
            for (name, class) in [("html", ""), ("body", ""), ("div", "m"), ("span", "")] {
                let n = doc.create_element(name, vec![Attribute::new("class", class)]);
                doc.append_child(parent, n).unwrap();
                parent = n;
                if class == "m" {
                    m = n;
                }
            }
            let em = doc.create_element("em", Vec::new());
            doc.append_child(parent, em).unwrap();
            let css = format!(".m {{ transition: all 1s linear }} {css}");
            let sheet = crate::parse_stylesheet(&css, crate::Origin::Author);
            let sheets = [crate::user_agent_stylesheet(), &sheet];
            let full = |doc: &Document, tr: &Transitions| {
                crate::compute_styles_animated(
                    doc,
                    &sheets,
                    vp,
                    &crate::ContainerSizes::default(),
                    &crate::NoFontMetrics,
                    tr.overrides(),
                )
            };
            let mut tr = Transitions::new();
            let t0 = Instant::now();
            let mut styles = full(&doc, &tr);
            tr.after_style(&doc, &mut styles, Some(t0));
            doc.set_attribute(m, "class", "m to");
            let mut next = full(&doc, &tr);
            next.keep_before_change(&mut styles);
            styles = next;
            let mut roots = tr.after_style(&doc, &mut styles, Some(t0));
            assert_eq!(roots, [m], "{css}");
            for (i, ms) in [0u64, 100, 250, 250, 900, 1000].into_iter().enumerate() {
                let at = t0 + std::time::Duration::from_millis(ms);
                if i > 0 {
                    roots = tr.tick(at);
                }
                let dirty: Vec<_> = roots
                    .iter()
                    .map(|&n| crate::DirtyRoot::new(n).with(crate::DirtyKind::Animated))
                    .collect();
                let out = crate::restyle_animated_with_environment(
                    &doc,
                    &sheets,
                    vp,
                    &mut styles,
                    &dirty,
                    &crate::NoFontMetrics,
                    tr.overrides(),
                    &crate::Environment::default(),
                )
                .unwrap();
                let want = full(&doc, &tr);
                if let Some((n, what, [got, want])) = styles.first_difference(&want, &doc) {
                    panic!("{css}: {what} of {n:?} at {ms} ms: {got} for {want}");
                }
                for n in [m, parent, em] {
                    for p in [Prop::Opacity, Prop::Width, Prop::Color] {
                        assert_eq!(styles.anim_base(n, p), want.anim_base(n, p), "{css} {ms}");
                    }
                }
                let at_all = |n| if roots.is_empty() { 0 } else { n };
                match ms {
                    // The first and the last frame change what is animated.
                    0 | 1000 => assert_eq!(out.animated, 0, "{css}"),
                    _ => assert_eq!(
                        (out.recomputed, out.animated),
                        (at_all(recomputed), at_all(animated)),
                        "{css} at {ms} ms"
                    ),
                }
                let again = tr.after_style(&doc, &mut styles, Some(at));
                assert!(again.is_empty(), "{css} at {ms} ms");
            }
            assert_eq!(tr.running(), 0, "{css}");
        }
    }

    /// An element whose generated box has a transition style is not computed again when nothing
    /// changed for it, before and after its transition; and the transition runs from what it had.
    #[test]
    fn a_box_with_a_transition_style_keeps_it_until_something_changes() {
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let sheet = crate::parse_stylesheet(
            "div::before { content: 'x'; color: rgb(0, 0, 0); transition: color 1s linear }\
             .to::before { color: rgb(200, 0, 0) }",
            crate::Origin::Author,
        );
        let sheets = [crate::user_agent_stylesheet(), &sheet];
        let (mut doc, els) = divs(1);
        let el = els[0];
        let mut tr = Transitions::new();
        let t0 = Instant::now();
        let mut styles = crate::compute_styles_animated(
            &doc,
            &sheets,
            vp,
            &crate::ContainerSizes::default(),
            &crate::NoFontMetrics,
            tr.overrides(),
        );
        tr.after_style(&doc, &mut styles, Some(t0));
        for (ms, class, color, running, kept) in [
            (0, "a", 0, 0, true),
            (0, "a to", 0, 1, false),
            (500, "a to", 100, 1, false),
            (1000, "a to", 200, 0, false),
            (1000, "a to", 200, 0, true),
            (1000, "a", 200, 1, false),
            (1500, "a", 100, 1, false),
            (2000, "a", 0, 0, false),
            (2000, "a", 0, 0, true),
        ] {
            let at = t0 + std::time::Duration::from_millis(ms);
            let mut roots: Vec<_> = tr
                .tick(at)
                .into_iter()
                .map(|n| crate::DirtyRoot::new(n).with(crate::DirtyKind::Animated))
                .collect();
            doc.set_attribute(el, "class", class);
            roots.push(crate::DirtyRoot::new(el));
            // The second round is for what the transitions say after the first.
            for round in 0..2 {
                let out = crate::restyle_animated_with_environment(
                    &doc,
                    &sheets,
                    vp,
                    &mut styles,
                    &roots,
                    &crate::NoFontMetrics,
                    tr.overrides(),
                    &crate::Environment::default(),
                )
                .unwrap();
                if round == 0 {
                    assert_eq!(out.kept == out.recomputed, kept, "{class} at {ms} ms");
                }
                roots = tr
                    .after_style(&doc, &mut styles, Some(at))
                    .into_iter()
                    .map(|n| crate::DirtyRoot::new(n).with(crate::DirtyKind::Animated))
                    .collect();
            }
            let before = styles.pseudo(el, PseudoElement::Before).unwrap();
            assert_eq!(before.color.r, color, "{class} at {ms} ms");
            assert_eq!(tr.running(), running, "{class} at {ms} ms");
        }
    }

    /// A generated box that loses its transition while that runs: the values of the last frame are
    /// in the style that the change computes, and must not stay as those of unchanged rules.
    #[test]
    fn a_box_whose_transition_is_cancelled_gets_its_own_values() {
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let sheet = crate::parse_stylesheet(
            "div::before { content: 'x'; color: rgb(0, 0, 0) }\
             .on::before { transition: color 1s linear } .on.to::before { color: rgb(200, 0, 0) }",
            crate::Origin::Author,
        );
        let sheets = [crate::user_agent_stylesheet(), &sheet];
        let (mut doc, els) = divs(1);
        let el = els[0];
        let mut tr = Transitions::new();
        let t0 = Instant::now();
        let mut styles = StyledDocument::default();
        for (ms, class, color) in [
            (0, "on", 0),
            (0, "on to", 0),
            (500, "on to", 100),
            (500, "", 0),
        ] {
            let at = t0 + std::time::Duration::from_millis(ms);
            let mut roots: Vec<_> = tr
                .tick(at)
                .into_iter()
                .map(|n| crate::DirtyRoot::new(n).with(crate::DirtyKind::Animated))
                .collect();
            if doc.element(el).unwrap().attr("class") != Some(class) {
                doc.set_attribute(el, "class", class);
                roots.push(crate::DirtyRoot::new(el));
            }
            // The second round is for what the transitions say after the first.
            for _ in 0..2 {
                if ms == 0 && class == "on" {
                    styles = crate::compute_styles_animated(
                        &doc,
                        &sheets,
                        vp,
                        &crate::ContainerSizes::default(),
                        &crate::NoFontMetrics,
                        tr.overrides(),
                    );
                } else if !roots.is_empty() {
                    crate::restyle_animated_with_environment(
                        &doc,
                        &sheets,
                        vp,
                        &mut styles,
                        &roots,
                        &crate::NoFontMetrics,
                        tr.overrides(),
                        &crate::Environment::default(),
                    )
                    .unwrap();
                }
                roots = (tr.after_style(&doc, &mut styles, Some(at)).into_iter())
                    .map(|n| crate::DirtyRoot::new(n).with(crate::DirtyKind::Animated))
                    .collect();
            }
            let before = styles.pseudo(el, PseudoElement::Before).unwrap();
            assert_eq!(before.color.r, color, "{class:?} at {ms} ms");
        }
        assert_eq!(tr.running(), 0);
    }

    /// A child transitioning `color`, which it inherits through an element without a
    /// transition from a parent whose `color` transitions, transitions to the parent's
    /// after-change colour: it is not cancelled and restarted toward the parent's animated
    /// colour every frame, and it keeps pace with the parent.
    #[test]
    fn an_inherited_property_transitions_to_the_parents_after_change_value() {
        use lode_dom::Attribute;
        let mut doc = Document::new();
        let root = doc.root();
        let add = |d: &mut Document, parent: NodeId, name: &str, class: &str| {
            let n = d.create_element(name, vec![Attribute::new("class", class)]);
            d.append_child(parent, n).unwrap();
            n
        };
        let html = add(&mut doc, root, "html", "");
        let body = add(&mut doc, html, "body", "");
        let div = add(&mut doc, body, "div", "p");
        let span = add(&mut doc, div, "span", "");
        let em = add(&mut doc, span, "em", "");
        let sheet = crate::parse_stylesheet(
            ".p { color: rgb(255, 0, 0); transition: color 1s linear } .blue { color: rgb(0, 0, \
             255) } em { transition: color 1s linear }",
            crate::Origin::Author,
        );
        let sheets = [crate::user_agent_stylesheet(), &sheet];
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let mut tr = Transitions::new();
        let style = |doc: &Document, tr: &Transitions, old: Option<&mut StyledDocument>| {
            let mut s = crate::compute_styles_animated(
                doc,
                &sheets,
                vp,
                &crate::ContainerSizes::default(),
                &crate::NoFontMetrics,
                tr.overrides(),
            );
            if let Some(old) = old {
                s.keep_before_change(old);
            }
            s
        };
        let t0 = Instant::now();
        let mut styles = style(&doc, &tr, None);
        tr.after_style(&doc, &mut styles, Some(t0));
        doc.set_attribute(div, "class", "p blue");
        let mut next = style(&doc, &tr, Some(&mut styles));
        let changed = tr.after_style(&doc, &mut next, Some(t0));
        assert_eq!(changed, [div, em]);
        assert_eq!(tr.running(), 2);
        let frame = |tr: &mut Transitions, styles: &mut StyledDocument, at: Instant| {
            tr.tick(at);
            let mut next = style(&doc, tr, Some(styles));
            let changed = tr.after_style(&doc, &mut next, Some(at));
            *styles = next;
            changed
        };
        styles = next;
        let blue = AnimValue::Color(Color {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        });
        for ms in [0u64, 100, 250, 500] {
            let at = t0 + std::time::Duration::from_millis(ms);
            assert_eq!(
                frame(&mut tr, &mut styles, at),
                [] as [NodeId; 0],
                "{ms} ms"
            );
            // The after-change colour of the child is the parent's.
            assert_eq!(styles.anim_base(em, Prop::Color), Some(&blue), "{ms} ms");
            assert_eq!(styles.anim_base(span, Prop::Color), Some(&blue), "{ms} ms");
            assert_eq!(
                styles.get(em).unwrap().color,
                styles.get(div).unwrap().color,
                "{ms} ms"
            );
        }
        let half = styles.get(em).unwrap().color;
        assert!(
            half.r.abs_diff(128) <= 2 && half.b.abs_diff(128) <= 2,
            "{half:?}"
        );
        assert!(
            !tr.take_events()
                .iter()
                .any(|e| e.kind == TransitionEventKind::Cancel)
        );
        // At the end both are blue and nothing runs.
        frame(
            &mut tr,
            &mut styles,
            t0 + std::time::Duration::from_millis(1000),
        );
        assert_eq!(tr.running(), 0);
        assert_eq!(
            styles.get(em).unwrap().color,
            styles.get(div).unwrap().color
        );
        assert_eq!(styles.anim_base(em, Prop::Color), None);
    }

    /// `count` divs of class `a` in a body.
    fn divs(count: usize) -> (Document, Vec<NodeId>) {
        use lode_dom::Attribute;
        let mut d = Document::new();
        let root = d.root();
        let html = d.create_element("html", Vec::new());
        d.append_child(root, html).unwrap();
        let body = d.create_element("body", Vec::new());
        d.append_child(html, body).unwrap();
        let els = (0..count)
            .map(|_| {
                let n = d.create_element("div", vec![Attribute::new("class", "a")]);
                d.append_child(body, n).unwrap();
                n
            })
            .collect();
        (d, els)
    }

    const PSEUDO_SHEET: &str = ".a, .a::before, .a::after { color: rgb(0, 0, 0); opacity: 0; \
        transition: color 1s linear, opacity 1s linear } .a::before, .a::after { content: 'x' } \
        .go, .go::before, .go::after { color: rgb(255, 0, 0); opacity: 1 } \
        .none::before { content: none }";

    /// Styles `doc` with `PSEUDO_SHEET` and the animated values of `tr`, keeping `old` as the
    /// before-change styles.
    fn pseudo_styles(
        doc: &Document,
        tr: &Transitions,
        old: Option<&mut StyledDocument>,
    ) -> StyledDocument {
        let sheet = crate::parse_stylesheet(PSEUDO_SHEET, crate::Origin::Author);
        let vp = crate::Viewport {
            width: 800.0,
            height: 600.0,
            device_pixel_ratio: 1.0,
        };
        let mut s = crate::compute_styles_animated(
            doc,
            &[crate::user_agent_stylesheet(), &sheet],
            vp,
            &crate::ContainerSizes::default(),
            &crate::NoFontMetrics,
            tr.overrides(),
        );
        if let Some(old) = old {
            s.keep_before_change(old);
        }
        s
    }

    /// The transitions of `::before` and `::after` run with their element's, show their
    /// animated values in the boxes' styles, report their pseudo-element in their events and
    /// are cancelled when the box is no longer generated (`content: none`).
    #[test]
    fn generated_boxes_transition_and_cancel_when_they_go() {
        let (mut doc, els) = divs(1);
        let el = els[0];
        let mut tr = Transitions::new();
        let t0 = Instant::now();
        let mut styles = pseudo_styles(&doc, &tr, None);
        assert!(tr.after_style(&doc, &mut styles, Some(t0)).is_empty());
        doc.set_attribute(el, "class", "a go");
        let mut next = pseudo_styles(&doc, &tr, Some(&mut styles));
        assert_eq!(tr.after_style(&doc, &mut next, Some(t0)), [el]);
        assert_eq!(tr.running(), 6);
        let at = t0 + std::time::Duration::from_millis(500);
        assert_eq!(tr.tick(at), [el]);
        let styles = pseudo_styles(&doc, &tr, Some(&mut next));
        for which in [PseudoElement::Before, PseudoElement::After] {
            let s = styles.pseudo(el, which).unwrap();
            assert!(close(s.opacity, 0.5), "{which:?} {}", s.opacity);
            assert!(s.color.r.abs_diff(128) <= 1, "{which:?} {:?}", s.color);
            assert_eq!(
                styles.pseudo_anim_base(el, which, Prop::Opacity),
                Some(&AnimValue::Number(1.0))
            );
        }
        let events = tr.take_events();
        assert_eq!(events.len(), 12, "run and start of six transitions");
        let pseudos: Vec<_> = events.iter().map(|e| e.pseudo).collect();
        assert_eq!(
            pseudos,
            [
                [None; 4],
                [Some(PseudoElement::Before); 4],
                [Some(PseudoElement::After); 4]
            ]
            .concat()
        );
        // `::before` is no longer generated: its two transitions are cancelled.
        let mut styles = styles;
        tr.after_style(&doc, &mut styles, Some(at));
        doc.set_attribute(el, "class", "a go none");
        let mut next = pseudo_styles(&doc, &tr, Some(&mut styles));
        assert_eq!(tr.after_style(&doc, &mut next, Some(at)), [el]);
        assert_eq!(tr.running(), 4);
        let events = tr.take_events();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.kind == TransitionEventKind::Cancel
            && e.pseudo == Some(PseudoElement::Before)
            && close(e.elapsed, 0.5)));
        assert!(
            tr.overrides()
                .get_pseudo(el, PseudoElement::Before)
                .is_none()
        );
        assert!(
            tr.overrides()
                .get_pseudo(el, PseudoElement::After)
                .is_some()
        );
        // A freed element takes its boxes' transitions with it.
        doc.detach(el);
        doc.collect();
        tr.forget_dead(&doc);
        assert_eq!(tr.running(), 0);
        assert!(tr.overrides().is_empty());
    }

    /// Starting styles (`@starting-style`) are computed only for targets with a transition
    /// style that a starting rule matches, at most `MAX_STARTING_STYLES_PER_PASS` per cascade
    /// pass, and start transitions only for targets without a before-change style.
    #[test]
    fn starting_styles_are_bounded_and_used_without_a_before_change_style() {
        let sheet = crate::parse_stylesheet(
            ".a { opacity: 1; transition: opacity 1s } .a::before { content: 'x'; opacity: 1; \
             transition: opacity 1s } @starting-style { .a, .a::before { opacity: 0 } } \
             @starting-style { body { opacity: 0 } }",
            crate::Origin::Author,
        );
        let style =
            |doc: &Document| crate::compute_styles(doc, &[crate::user_agent_stylesheet(), &sheet]);
        // Two targets per div: 3000 divs want 6000 starting styles; `body` (no transition
        // style) gets none.
        let (doc, els) = divs(3000);
        let mut styles = style(&doc);
        assert_eq!(
            styles.starting.len() + styles.pseudo_starting.len(),
            crate::cascade::MAX_STARTING_STYLES_PER_PASS
        );
        let body = doc.node(els[0]).parent().unwrap();
        assert!(!styles.starting.contains_key(&body));
        // The after-change style does not see the starting rules.
        assert_eq!(styles.get(body).unwrap().opacity, 1.0);
        let mut tr = Transitions::new();
        tr.after_style(&doc, &mut styles, None);
        assert_eq!(tr.running(), MAX_RUNNING_PER_DOCUMENT);
        // The next style change: everything had a before-change style, nothing starts anew.
        let (doc, _) = divs(2);
        let mut tr = Transitions::new();
        let mut styles = style(&doc);
        tr.after_style(&doc, &mut styles, None);
        assert_eq!(tr.running(), 4);
        // Started outside a frame: they start at the first tick.
        let t0 = Instant::now();
        tr.tick(t0);
        tr.tick(t0 + std::time::Duration::from_secs(2));
        assert_eq!(tr.running(), 0);
        let mut next = style(&doc);
        next.keep_before_change(&mut styles);
        tr.after_style(&doc, &mut next, None);
        assert_eq!(tr.running(), 0);
    }

    /// A sheet that comes with an element is there for its first style, and restyles the others
    /// without starting anything for them.
    #[test]
    fn a_new_sheet_has_starting_styles_for_what_comes_with_it() {
        let ua = crate::user_agent_stylesheet();
        let sheet = crate::parse_stylesheet(
            ".a { transition: opacity 1s } @starting-style { .a { opacity: 0 } }",
            crate::Origin::Author,
        );
        let (mut doc, els) = divs(3);
        let new = els[2];
        let parent = doc.node(new).parent().unwrap();
        doc.detach(new);
        let mut styles = crate::compute_styles(&doc, &[ua]);
        let mut tr = Transitions::new();
        tr.after_style(&doc, &mut styles, None);
        doc.enable_mutation_log();
        doc.append_child(parent, new).unwrap();
        let batch = doc.take_mutations();
        let roots = crate::roots_from_mutations(&doc, &batch).unwrap();
        tr.note_mutations(&batch);
        let vp = crate::Viewport::default();
        crate::restyle(&doc, &[ua, &sheet], vp, &mut styles, &roots).unwrap();
        tr.after_style(&doc, &mut styles, None);
        assert_eq!(tr.running(), 1);
        assert!(tr.records.contains_key(&(new, None)));
    }

    /// After an overflowed mutation log every element counts as inserted, but only one that
    /// really had no rendered style starts from its starting style.
    #[test]
    fn an_overflowed_log_uses_starting_styles_only_for_unrendered_elements() {
        let sheet = crate::parse_stylesheet(
            ".a { opacity: 1; transition: opacity 1s } .h { display: none } \
             @starting-style { .a { opacity: 0 } }",
            crate::Origin::Author,
        );
        let style =
            |doc: &Document| crate::compute_styles(doc, &[crate::user_agent_stylesheet(), &sheet]);
        let (mut doc, els) = divs(3);
        doc.set_attribute(els[2], "class", "a h");
        let mut tr = Transitions::new();
        let mut styles = style(&doc);
        tr.after_style(&doc, &mut styles, None);
        // The two rendered ones fade in from the first style; the hidden one does not.
        assert_eq!(tr.running(), 2);
        let t0 = Instant::now();
        tr.tick(t0);
        tr.tick(t0 + std::time::Duration::from_secs(2));
        assert_eq!(tr.running(), 0);
        // Shown, in an update whose mutation log overflowed.
        doc.set_attribute(els[2], "class", "a");
        tr.note_mutations(&lode_dom::MutationBatch {
            records: Vec::new(),
            overflowed: true,
        });
        let mut next = style(&doc);
        next.keep_before_change(&mut styles);
        tr.after_style(&doc, &mut next, None);
        assert_eq!(tr.running(), 1);
        assert!(
            tr.records
                .get(&(els[2], None))
                .is_some_and(|r| r.running.len() == 1)
        );
    }

    /// The root element's starting style is blockified like its after-change style: a
    /// `display` transition from it never shows an inline or table-internal root.
    #[test]
    fn the_roots_starting_style_is_blockified() {
        let (doc, _) = divs(1);
        let root = doc.document_element().unwrap();
        for (start, want) in [
            ("table-row", Display::Block),
            ("contents", Display::Block),
            ("inline", Display::Block),
            ("inline-flex", Display::Flex),
        ] {
            let sheet = crate::parse_stylesheet(
                &format!(
                    "html {{ transition: display 1s allow-discrete }} \
                     @starting-style {{ html {{ display: {start} }} }}"
                ),
                crate::Origin::Author,
            );
            let styles = crate::compute_styles(&doc, &[crate::user_agent_stylesheet(), &sheet]);
            assert_eq!(styles.starting.get(&root).unwrap().display, want, "{start}");
        }
    }

    /// The transitions of generated boxes count toward the document's cap.
    #[test]
    fn generated_boxes_count_toward_the_document_cap() {
        // Six transitions per div (two on the element, two on each box): 700 divs want 4200.
        let (mut doc, els) = divs(700);
        let mut tr = Transitions::new();
        let t0 = Instant::now();
        let mut styles = pseudo_styles(&doc, &tr, None);
        tr.after_style(&doc, &mut styles, Some(t0));
        for &el in &els {
            doc.set_attribute(el, "class", "a go");
        }
        let mut next = pseudo_styles(&doc, &tr, Some(&mut styles));
        tr.after_style(&doc, &mut next, Some(t0));
        assert_eq!(tr.running(), MAX_RUNNING_PER_DOCUMENT);
        let on_boxes: usize = tr
            .records
            .iter()
            .filter(|(k, _)| k.1.is_some())
            .map(|(_, r)| r.running.len())
            .sum();
        // 682 divs in full (4092), then the 683rd's element and `::before`.
        assert_eq!(on_boxes, 682 * 4 + 2);
        // Finished: nothing left running, no box overrides.
        tr.tick(t0 + std::time::Duration::from_secs(2));
        assert_eq!(tr.running(), 0);
        assert!(tr.overrides().is_empty());
    }

    #[test]
    fn huge_easing_overshoot_stays_finite() {
        let t =
            parse_timing(components(&tokenize("cubic-bezier(0.5, 3e38, 0.5, 3e38)"))[0]).unwrap();
        let mut run = new_run(
            Prop::MarginLeft,
            &AnimValue::Lpa(LengthPercentageAuto::Px(0.0)),
            &AnimValue::Lpa(LengthPercentageAuto::Px(100.0)),
            &Params {
                duration: 1.0,
                delay: 0.0,
                timing: t,
                allow_discrete: false,
            },
            None,
            false,
        )
        .unwrap();
        let t0 = Instant::now();
        run.start = Some(t0);
        let v = run.value(Some(t0 + std::time::Duration::from_millis(500)));
        let mut s = ComputedStyle::default();
        write(&mut s, Prop::MarginLeft, &v);
        match s.margin.left {
            LengthPercentageAuto::Px(x) => assert!(x.is_finite() && x.abs() <= 1e7, "{x}"),
            o => panic!("{o:?}"),
        }
        let huge = AnimValue::Transform(vec![TransformFunction::Scale(f32::INFINITY, f32::NAN)]);
        write(&mut s, Prop::Transform, &huge);
        assert_eq!(s.transform, vec![TransformFunction::Scale(1e7, 0.0)]);
    }

    #[test]
    fn filter_interpolation_pads_neutral_suffixes_and_clamps_overshoot() {
        use crate::FilterFunction::*;
        let a = [Brightness(0.)];
        let b = [
            Brightness(2.),
            Opacity(0.),
            Blur(4.),
            HueRotate(-60.),
            Saturate(3.),
        ];
        assert_eq!(
            interpolate_filters(&a, &b, 0.5).unwrap(),
            [
                Brightness(1.),
                Opacity(0.5),
                Blur(2.),
                HueRotate(-30.),
                Saturate(2.)
            ]
        );
        assert_eq!(
            interpolate_filters(&[], &[Invert(1.), Blur(10.)], -0.5).unwrap(),
            [Invert(0.), Blur(0.)]
        );
        assert!(interpolate_filters(&a, &[Sepia(1.)], 0.5).is_none());
        let shadow = DropShadow {
            offset_x: 4.,
            offset_y: -2.,
            blur: 2.,
            color: Some(Color {
                r: 200,
                g: 0,
                b: 0,
                a: 200,
            }),
        };
        let mid = interpolate_filters(&[], &[shadow], 0.5).unwrap();
        assert!(matches!(
            mid[0],
            DropShadow {
                offset_x: 2.,
                offset_y: -1.,
                blur: 1.,
                color: Some(Color { a: 100, .. })
            }
        ));
    }

    #[test]
    fn shadows_pad_with_transparent() {
        let s = BoxShadow {
            offset_x: 10.0,
            offset_y: 10.0,
            blur: 4.0,
            spread: 0.0,
            color: Some(Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            }),
            inset: false,
        };
        let out = interpolate_shadows(&[s], &[], 0.5).unwrap();
        assert_eq!(out[0].offset_x, 5.0);
        assert_eq!(out[0].color.unwrap().a, 128);
        let mut inset = s;
        inset.inset = true;
        assert!(interpolate_shadows(&[s], &[inset], 0.5).is_none());
    }

    #[test]
    fn shapes_interpolate_when_commands_match() {
        use crate::{BasicShape, ClipPath, GeometryBox, LengthPercentage as LP, ShapeCommand as C};
        let shape = |commands: Vec<C>, box_: GeometryBox| {
            Arc::new(ClipPath {
                shape: Some(BasicShape::Shape {
                    evenodd: false,
                    from: (LP::Percent(0.0), LP::Percent(0.0)),
                    commands,
                }),
                geometry_box: box_,
            })
        };
        let px = |v: f32| LP::Px(v);
        let a = shape(
            vec![
                C::Line {
                    to: false,
                    x: px(10.0),
                    y: px(0.0),
                },
                C::HLine {
                    to: false,
                    x: px(10.0),
                },
                C::Arc {
                    to: true,
                    x: px(100.0),
                    y: px(100.0),
                    rx: px(50.0),
                    ry: px(25.0),
                    clockwise: true,
                    large: false,
                    rotate: 10.0,
                },
                C::Close,
            ],
            GeometryBox::BorderBox,
        );
        let b = shape(
            vec![
                C::Line {
                    to: false,
                    x: px(30.0),
                    y: px(20.0),
                },
                C::HLine {
                    to: false,
                    x: px(30.0),
                },
                C::Arc {
                    to: true,
                    x: px(100.0),
                    y: px(100.0),
                    rx: px(50.0),
                    ry: px(25.0),
                    clockwise: true,
                    large: false,
                    rotate: 30.0,
                },
                C::Close,
            ],
            GeometryBox::BorderBox,
        );
        let Some(Some(out)) = interpolate(
            &AnimValue::ClipPath(Some(a.clone())),
            &AnimValue::ClipPath(Some(b.clone())),
            0.5,
        )
        .and_then(|v| match v {
            AnimValue::ClipPath(c) => Some(c),
            _ => None,
        }) else {
            panic!("shape did not interpolate");
        };
        let Some(BasicShape::Shape { commands, .. }) = &out.shape else {
            panic!("not a shape");
        };
        assert_eq!(
            commands[0],
            C::Line {
                to: false,
                x: px(20.0),
                y: px(10.0)
            }
        );
        assert_eq!(
            commands[1],
            C::HLine {
                to: false,
                x: px(20.0)
            }
        );
        let C::Arc { x, rotate, .. } = &commands[2] else {
            panic!("not an arc");
        };
        assert_eq!(*x, px(100.0));
        assert!(close(*rotate, 20.0));
        // A differing flag or a different command list makes the clip-path discrete.
        let other = shape(
            vec![C::Line {
                to: true,
                x: px(10.0),
                y: px(0.0),
            }],
            GeometryBox::BorderBox,
        );
        assert!(
            interpolate(
                &AnimValue::ClipPath(Some(a.clone())),
                &AnimValue::ClipPath(Some(other)),
                0.5
            )
            .is_none()
        );
        let c = shape(
            vec![
                C::Line {
                    to: false,
                    x: px(10.0),
                    y: px(0.0),
                },
                C::HLine {
                    to: false,
                    x: px(10.0),
                },
                C::Arc {
                    to: true,
                    x: px(100.0),
                    y: px(100.0),
                    rx: px(50.0),
                    ry: px(25.0),
                    clockwise: false,
                    large: false,
                    rotate: 10.0,
                },
                C::Close,
            ],
            GeometryBox::BorderBox,
        );
        assert!(
            interpolate(
                &AnimValue::ClipPath(Some(b)),
                &AnimValue::ClipPath(Some(c)),
                0.5
            )
            .is_none()
        );
    }
}
