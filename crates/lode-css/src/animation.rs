//! CSS Animations 1. Keep lists independent until matching them to animation-name.
pub(crate) mod variables;
use crate::AnimValue;
use crate::LengthPercentage;
use crate::properties::{Declaration, Prop};
use crate::tokenizer::Token;
use crate::transition::{TimingFunction, components, parse_timing};
use crate::values::{Ctx, Length, Lp, SpecNumber, parse_time_spec};
use std::sync::Arc;

pub(crate) const PROPS: [Prop; 8] = [
    Prop::AnimationName,
    Prop::AnimationDuration,
    Prop::AnimationTimingFunction,
    Prop::AnimationDelay,
    Prop::AnimationIterationCount,
    Prop::AnimationDirection,
    Prop::AnimationFillMode,
    Prop::AnimationPlayState,
];
const KEYWORDS: [&[&str]; 3] = [
    &["normal", "reverse", "alternate", "alternate-reverse"],
    &["none", "forwards", "backwards", "both"],
    &["running", "paused"],
];
pub(crate) const MAX_LIST: usize = 32;
const MAX_OFFSETS: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    Name(Option<Arc<str>>),
    Auto,
    Seconds(f64),
    /// A time over relative units, resolved to [`Part::Seconds`] at computed-value time.
    CalcSeconds(SpecNumber),
    Timing(TimingFunction),
    Count(f64),
    /// An iteration count over relative units, resolved at computed-value time.
    CalcCount(SpecNumber),
    Keyword(&'static str),
}
/// The parse-time value for serializing a specified value that has not been resolved.
fn spec_value(n: &SpecNumber) -> f64 {
    match n {
        SpecNumber::Known(v) => *v,
        SpecNumber::Deferred(_) | SpecNumber::DeferredPercent(_) => 0.0,
    }
}

impl Part {
    /// This part with a math function's units resolved against `ctx`. `non_negative` is set for
    /// `animation-duration` (its computed value is clamped to `0..`).
    pub(crate) fn resolve(&self, ctx: &Ctx, non_negative: bool) -> Part {
        match self {
            Part::CalcSeconds(n) => {
                let v = n.resolve_f64(ctx).unwrap_or(0.0);
                let v = if v.is_nan() {
                    0.0
                } else {
                    v.clamp(
                        -f64::from(crate::transition::MAX_TIME_S),
                        f64::from(crate::transition::MAX_TIME_S),
                    )
                };
                Part::Seconds(if non_negative { v.max(0.0) } else { v })
            }
            Part::CalcCount(n) => {
                let v = n.resolve_f64(ctx).unwrap_or(0.0);
                Part::Count(if v.is_nan() { 0.0 } else { v.max(0.0) })
            }
            Part::Seconds(t) if non_negative => Part::Seconds(t.max(0.0)),
            other => other.clone(),
        }
    }

    fn css(&self) -> String {
        match self {
            Self::Name(None) => "none".into(),
            Self::Name(Some(n)) if reserved(n) || n.is_empty() => crate::computed_value::string(n),
            Self::Name(Some(n)) => crate::computed_value::ident(n),
            Self::Auto => "0s".into(),
            Self::Seconds(v) => format!("{}s", crate::computed_value::number(*v)),
            Self::CalcSeconds(n) => format!("{}s", crate::computed_value::number(spec_value(n))),
            Self::CalcCount(n) => crate::computed_value::number(spec_value(n)),
            Self::Timing(TimingFunction::Steps(n, crate::StepPosition::JumpStart)) => {
                format!("steps({n}, start)")
            }
            Self::Timing(t) => t.to_css(),
            Self::Count(c) if c.is_infinite() => "infinite".into(),
            Self::Count(c) => crate::computed_value::number(*c),
            Self::Keyword(k) => k.to_string(),
        }
    }
}
fn initial(i: usize) -> Part {
    match i {
        0 => Part::Name(None),
        1 => Part::Auto,
        3 => Part::Seconds(0.),
        2 => Part::Timing(TimingFunction::EASE),
        4 => Part::Count(1.),
        _ => Part::Keyword(KEYWORDS[i - 5][0]),
    }
}
fn reserved(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "none" | "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
    )
}
fn name(t: &[Token]) -> Option<Arc<str>> {
    let n = match t {
        [Token::Ident(n)] if !reserved(n) => n,
        [Token::String(n)] => n,
        _ => return None,
    };
    (n.len() <= 1024).then(|| Arc::from(n.as_str()))
}
/// A time clamped to the computed range: NaN becomes 0 and infinities saturate.
fn clamp_time(v: f64) -> f64 {
    let max = f64::from(crate::transition::MAX_TIME_S);
    if v.is_nan() {
        0.0
    } else if v.is_infinite() {
        v.signum() * max
    } else {
        v.clamp(-max, max)
    }
}

fn part(i: usize, t: &[Token]) -> Option<Part> {
    match (i, t) {
        (0, [Token::Ident(n)]) if n.eq_ignore_ascii_case("none") => Some(Part::Name(None)),
        (0, _) => Some(Part::Name(Some(name(t)?))),
        (1, [Token::Ident(n)]) if n.eq_ignore_ascii_case("auto") => Some(Part::Auto),
        (1 | 3, _) => {
            let literal = matches!(t, [Token::Dimension { .. }]);
            match parse_time_spec(t)? {
                SpecNumber::Known(v) => {
                    let v = clamp_time(v);
                    (i == 3 || !literal || v >= 0.).then_some(Part::Seconds(v))
                }
                d => Some(Part::CalcSeconds(d)),
            }
        }
        (2, _) => parse_timing(t).map(Part::Timing),
        (4, [Token::Number { value, .. }]) if *value >= 0. && value.is_finite() => {
            Some(Part::Count(*value))
        }
        (4, [Token::Ident(n)]) if n.eq_ignore_ascii_case("infinite") => {
            Some(Part::Count(f64::INFINITY))
        }
        (4, [Token::Function(_), ..]) => SpecNumber::from_math(t).map(Part::CalcCount),
        (5..=7, [Token::Ident(n)]) => KEYWORDS[i - 5]
            .iter()
            .find(|k| k.eq_ignore_ascii_case(n))
            .map(|k| Part::Keyword(k)),
        _ => None,
    }
}
pub(crate) fn parse(property: &str, toks: &[Token]) -> Option<Vec<(Prop, Arc<[Part]>)>> {
    let groups = crate::gradient::split_commas(toks);
    if groups.is_empty() || groups.len() > MAX_LIST {
        return None;
    }
    let props = crate::properties::longhands_of(property)?;
    let mut lists: [Vec<Part>; 8] = Default::default();
    for group in groups {
        let chunks = components(group);
        if chunks.is_empty() || chunks.len() > props.len() {
            return None;
        }
        if let [prop] = props.as_slice() {
            let i = PROPS.iter().position(|p| p == prop)?;
            lists[i].push(part(i, chunks[0])?);
            continue;
        }
        let mut slots: [Option<Part>; 8] = Default::default();
        for chunk in chunks {
            // Times must be duration then delay. Other components get priority over a name.
            let (i, value) = [1, 3, 2, 4, 5, 6, 7, 0].into_iter().find_map(|i| {
                if slots[i].is_some() || (i == 3 && slots[1].is_none()) {
                    return None;
                }
                part(i, chunk).map(|p| (i, p))
            })?;
            slots[i] = Some(value);
        }
        for (i, p) in slots.into_iter().enumerate() {
            lists[i].push(p.unwrap_or_else(|| initial(i)));
        }
    }
    Some(
        PROPS
            .into_iter()
            .zip(lists)
            .filter(|(_, l)| !l.is_empty())
            .map(|(p, l)| (p, l.into()))
            .collect(),
    )
}

#[derive(Clone, Debug)]
pub(crate) struct Keyframes {
    pub name: Arc<str>,
    pub media: Option<usize>,
    pub layer: Option<usize>,
    pub frames: Vec<(f32, Arc<[Declaration]>)>,
}

fn offsets(selectors: &[Token]) -> Option<Vec<f64>> {
    use crate::custom::trim_whitespace as trim;
    let parts = crate::gradient::split_commas(selectors);
    if parts.is_empty() || parts.len() > MAX_OFFSETS {
        return None;
    }
    parts
        .into_iter()
        .map(|t| match trim(t) {
            [Token::Ident(n)] if n.eq_ignore_ascii_case("from") => Some(0.),
            [Token::Ident(n)] if n.eq_ignore_ascii_case("to") => Some(100.),
            [Token::Percentage(p)] if (0.0..=100.0).contains(p) => Some(*p),
            _ => None,
        })
        .collect()
}

/// Parse and serialize a CSSKeyframeRule selector list with the stylesheet grammar.
pub fn keyframe_selector(source: &str) -> Option<String> {
    let offsets = offsets(&crate::tokenizer::tokenize(source))?;
    Some(
        offsets
            .into_iter()
            .map(|p| format!("{}%", crate::computed_value::number(p)))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// Decode a keyframes rule's name (possibly quoted).
pub fn keyframes_name(source: &str) -> Option<String> {
    name(crate::custom::trim_whitespace(&crate::tokenizer::tokenize(
        source,
    )))
    .map(|n| n.to_string())
}

/// Serialize a CSSKeyframesRule name without introducing new CSS syntax.
pub fn serialize_keyframes_name(name: &str) -> Option<String> {
    (name.len() <= 1024).then(|| Part::Name(Some(Arc::from(name))).css())
}

/// Parse the prelude and block contents of one `@keyframes` rule.
pub(crate) fn keyframes(
    prelude: &[Token],
    body: &[Token],
    media: Option<usize>,
    layer: Option<usize>,
    ns: &crate::selector::Namespaces,
    diags: &mut Vec<String>,
) -> Option<Keyframes> {
    use crate::custom::trim_whitespace as trim;
    let name = name(trim(prelude))?;
    let mut frames = Vec::new();
    let mut i = 0;
    while i < body.len() {
        if matches!(body[i], Token::Whitespace | Token::Semicolon) {
            i += 1;
            continue;
        }
        let start = i;
        while i < body.len() && !matches!(body[i], Token::LBrace | Token::Semicolon) {
            i += 1;
        }
        if i == body.len() {
            break;
        }
        if body[i] == Token::Semicolon {
            i += 1;
            continue;
        }
        let selectors = &body[start..i];
        let (end, closed) = crate::parser::skip_block(body, i);
        let block = &body[i + 1..end - usize::from(closed)];
        i = end;
        let Some(offsets) = offsets(selectors) else {
            continue;
        };
        if frames.len() + offsets.len() > MAX_OFFSETS {
            return None;
        }
        let mut d = crate::parser::parse_declarations_with(block, diags, ns);
        d.retain(|d| !d.important && !d.quirk);
        let d: Arc<[_]> = d.into();
        frames.extend(offsets.into_iter().map(|p| ((p / 100.) as f32, d.clone())));
    }
    if frames.iter().map(|(_, ds)| ds.len()).sum::<usize>() > 512 {
        return None;
    }
    frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(Keyframes {
        name,
        media,
        layer,
        frames,
    })
}

/// A sparse property track. Missing endpoints interpolate against the underlying style.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Track<P = Prop, V = AnimValue> {
    pub prop: P,
    pub base: Option<Arc<V>>,
    pub implicit_start: bool,
    pub implicit_end: bool,
    pub points: Vec<(f32, V, Option<TimingFunction>)>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Effect {
    pub control: Option<Control>,
    pub slot: usize,
    pub end_delay: f64,
    pub iteration_start: f64,
    pub name: Arc<str>,
    pub duration: f64,
    pub delay: f64,
    pub timing: TimingFunction,
    pub iterations: f64,
    pub direction: &'static str,
    pub fill: &'static str,
    pub paused: bool,
    pub tracks: Arc<[Track]>,
    pub variables: Arc<[variables::VariableTrack]>,
    /// The composite operation, and the keyframes that have one of their own, by offset.
    pub composite: Composite,
    pub composition: Arc<[(f32, Composite)]>,
    /// Set when a scroll or view timeline, not the clock, drives the effect.
    pub scroll: Option<Arc<ScrollDriven>>,
    /// Whether the element's `interpolate-size` is `allow-keywords` (CSS Box Sizing 4 §7.3):
    /// keyframe interpolation between a sizing keyword and a `<length-percentage>` then goes
    /// through `calc-size()`.
    pub allow_keywords: bool,
}
/// The CSS name of a generated box (`"::before"` and so on), empty for the element itself.
pub(crate) fn pseudo_name(which: Option<crate::PseudoElement>) -> &'static str {
    match which {
        None => "",
        Some(crate::PseudoElement::Before) => "::before",
        Some(crate::PseudoElement::After) => "::after",
        Some(crate::PseudoElement::Marker) => "::marker",
        Some(crate::PseudoElement::DetailsContent) => "::details-content",
        Some(crate::PseudoElement::FirstLetter) => "::first-letter",
        Some(crate::PseudoElement::FirstLine) => "::first-line",
        Some(crate::PseudoElement::Selection) => "::selection",
        Some(crate::PseudoElement::TargetText) => "::target-text",
        Some(crate::PseudoElement::Placeholder) => "::placeholder",
        Some(crate::PseudoElement::FileSelectorButton) => "::file-selector-button",
        Some(crate::PseudoElement::Highlight(_)) => "::highlight",
        Some(crate::PseudoElement::Backdrop) => "::backdrop",
    }
}

/// Where the progress of one scroll-driven animation comes from.
#[derive(Debug, PartialEq)]
pub(crate) struct ScrollDriven {
    pub timeline: AnimationTimeline,
    pub range_start: AnimationRange,
    pub range_end: AnimationRange,
}
/// Computed lists plus the keyframes resolved for this element.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationStyle {
    pub(crate) lists: [Option<Arc<[Part]>>; 8],
    pub(crate) effects: Vec<Effect>,
    /// `animation-composition` (CSS Animations 2); the shorthand does not reset it.
    pub(crate) composition: Vec<Composite>,
    /// `animation-timeline` (CSS Scroll-driven Animations 1 §3).
    pub timeline: Vec<AnimationTimeline>,
    /// `animation-range-start` (CSS Scroll-driven Animations 1 §4).
    pub range_start: Vec<AnimationRange>,
    /// `animation-range-end` (CSS Scroll-driven Animations 1 §4).
    pub range_end: Vec<AnimationRange>,
}
impl Default for AnimationStyle {
    fn default() -> Self {
        AnimationStyle {
            lists: Default::default(),
            effects: Vec::new(),
            composition: vec![Composite::Replace],
            timeline: vec![AnimationTimeline::Auto],
            range_start: vec![AnimationRange::Normal],
            range_end: vec![AnimationRange::Normal],
        }
    }
}
impl AnimationStyle {
    fn item(&self, i: usize, j: usize) -> Part {
        self.lists[i]
            .as_ref()
            .map(|l| l[j % l.len()].clone())
            .unwrap_or_else(|| initial(i))
    }
    fn scroll_driven(&self, j: usize) -> Option<Arc<ScrollDriven>> {
        let pick = |v: &[AnimationRange]| v.get(j % v.len().max(1)).cloned().unwrap_or_default();
        let timeline = self.timeline.get(j % self.timeline.len().max(1))?;
        (*timeline != AnimationTimeline::Auto).then(|| {
            Arc::new(ScrollDriven {
                timeline: timeline.clone(),
                range_start: pick(&self.range_start),
                range_end: pick(&self.range_end),
            })
        })
    }
    pub(crate) fn specs(&self) -> impl Iterator<Item = Effect> + '_ {
        (0..self.lists[0].as_ref().map_or(0, |l| l.len())).filter_map(|j| {
            let Part::Name(Some(name)) = self.item(0, j) else {
                return None;
            };
            let seconds = |i| {
                if let Part::Seconds(t) = self.item(i, j) {
                    t
                } else {
                    0.
                }
            };
            let keyword = |i| {
                if let Part::Keyword(k) = self.item(i, j) {
                    k
                } else {
                    ""
                }
            };
            let Part::Timing(timing) = self.item(2, j) else {
                return None;
            };
            let iterations = match self.item(4, j) {
                Part::Count(n) => n,
                _ => 1.0,
            };
            let scroll = self.scroll_driven(j);
            if scroll.is_some() && j >= MAX_ANIMATIONS_PER_ELEMENT {
                return None;
            }
            Some(Effect {
                scroll,
                composite: self.composition[j % self.composition.len()],
                composition: Arc::default(),
                control: None,
                slot: j,
                end_delay: 0.,
                iteration_start: 0.,
                name,
                duration: seconds(1),
                delay: seconds(3),
                timing,
                iterations,
                direction: keyword(5),
                fill: keyword(6),
                paused: keyword(7) == "paused",
                tracks: Arc::default(),
                variables: Arc::default(),
                allow_keywords: false,
            })
        })
    }
}
pub(crate) fn serialize(s: &crate::ComputedStyle, i: usize) -> String {
    let Some(a) = s.animation.as_deref() else {
        return initial(i).css();
    };
    let Some(l) = &a.lists[i] else {
        return initial(i).css();
    };
    l.iter().map(Part::css).collect::<Vec<_>>().join(", ")
}
pub(crate) fn shorthand(s: &crate::ComputedStyle) -> String {
    let d = AnimationStyle::default();
    let a = s.animation.as_deref().unwrap_or(&d);
    let n = a.lists[0].as_ref().map_or(1, |l| l.len());

    (0..n)
        .map(|j| {
            let name = a.item(0, j);
            let keyword = if let Part::Name(Some(n)) = &name {
                Some([Token::Ident(n.to_string())])
            } else {
                None
            };
            let mut out = Vec::new();
            for i in 1..8 {
                let value = a.item(i, j);
                // Preserve a placeholder when the name itself would parse as a keyword.
                if value != initial(i)
                    || (i == 1 && a.item(3, j) != initial(3))
                    || keyword.as_ref().is_some_and(|k| part(i, k).is_some())
                {
                    out.push(value.css());
                }
            }
            if out.is_empty() || name != initial(0) {
                out.push(name.css());
            }
            out.join(" ")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Control {
    pub id: u32,
    pub revision: u32,
    pub default_op: u8,
    pub iteration_accumulate: bool,
    pub composition: Arc<[(f32, u8)]>,
    pub script: bool,
    pub rate: f64,
    pub time: f64,
}

impl Effect {
    pub(crate) fn script(&self) -> bool {
        self.control.as_ref().is_some_and(|c| c.script)
    }
    pub(crate) fn rate(&self) -> f64 {
        self.control.as_ref().map_or(1., |c| c.rate)
    }
    pub(crate) fn apply_control(&mut self, a: &lode_dom::WebAnimation) {
        self.control = Some(Control {
            id: a.id,
            revision: a.revision,
            rate: a.rate,
            default_op: a.default_op,
            iteration_accumulate: a.iteration_accumulate,
            composition: a.composition.clone().into(),
            script: a.css.is_none(),
            time: a.time,
        });
        // Script's effect has the composite operations; an untouched author animation keeps
        // those of its keyframes.
        self.composite = Composite::from_code(a.default_op);
        if a.css.is_none() || a.edited {
            self.composition = a
                .composition
                .iter()
                .map(|&(offset, op)| (offset, Composite::from_code(op)))
                .collect();
        }
        self.paused = a.paused || a.rate == 0.;
        self.duration = a.duration;
        self.delay = a.delay;
        self.iterations = a.iterations;
        self.iteration_start = a.iteration_start;
        self.end_delay = a.end_delay;
        self.fill = match a.fill.as_str() {
            "both" => "both",
            "backwards" => "backwards",
            "forwards" => "forwards",
            _ => "none",
        };
        self.direction = match a.direction.as_str() {
            "reverse" => "reverse",
            "alternate" => "alternate",
            "alternate-reverse" => "alternate-reverse",
            _ => "normal",
        };
        self.timing = parse_timing(crate::custom::trim_whitespace(&crate::tokenizer::tokenize(
            &a.easing,
        )))
        .unwrap_or(TimingFunction::Linear);
    }
}
pub(crate) fn web_effect(a: &lode_dom::WebAnimation) -> (Effect, Keyframes) {
    let name: Arc<str> = Arc::from(format!("web-{}", a.id));
    let mut effect = Effect {
        name: name.clone(),
        control: None,
        slot: 0,
        end_delay: 0.,
        iteration_start: 0.,
        duration: 0.,
        delay: 0.,
        iterations: 1.,
        timing: TimingFunction::Linear,
        paused: false,
        direction: "normal",
        fill: "none",
        scroll: None,
        composite: Composite::Replace,
        composition: Arc::default(),
        tracks: Arc::default(),
        variables: Arc::default(),
        allow_keywords: false,
    };
    effect.apply_control(a);
    let mut frames = Vec::new();
    let mut expanded = 0;
    for (offset, block) in &a.frames {
        let mut ds = crate::parse_declaration_list(block).declarations;
        ds.retain(|d| !d.important);
        expanded += ds.len();
        if expanded > 512 {
            frames.clear();
            break;
        }
        frames.push((*offset, ds.into()));
    }
    (
        effect,
        Keyframes {
            name,
            frames,
            media: None,
            layer: None,
        },
    )
}

// ===== scroll-driven animations and timelines =====

/// Most items in one `animation-*` list of the scroll-driven longhands.
pub const MAX_ANIMATION_LIST: usize = 32;
/// Most scroll timeline names in one `scroll-timeline-name` value.
pub const MAX_SCROLL_TIMELINE_NAMES: usize = 16;
/// Most scroll-driven animations of one element.
pub const MAX_ANIMATIONS_PER_ELEMENT: usize = 16;

/// How a keyframe's value combines with the underlying one (Web Animations "composite").
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Composite {
    #[default]
    Replace,
    Add,
    Accumulate,
}

impl Composite {
    /// The number that script and the document use for it.
    pub(crate) fn code(self) -> u8 {
        self as u8
    }
    pub(crate) fn from_code(code: u8) -> Self {
        match code {
            1 => Composite::Add,
            2 => Composite::Accumulate,
            _ => Composite::Replace,
        }
    }
    pub(crate) fn css(self) -> &'static str {
        match self {
            Composite::Replace => "replace",
            Composite::Add => "add",
            Composite::Accumulate => "accumulate",
        }
    }
}

/// A scroll axis of a scroll timeline.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScrollAxis {
    X,
    Y,
    Block,
    Inline,
}

/// What scroller a `scroll()` timeline attaches to.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScrollScroller {
    Nearest,
    Root,
    SelfScroller,
    Closest,
}

/// One `view-timeline-inset` value (CSS Scroll-driven Animations 1 §3.1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ViewTimelineInsetValue {
    /// No inset on this side.
    #[default]
    Auto,
    /// A length in px (relative units and `calc()` are not supported).
    Px(f32),
    /// A percentage of the scrollport size on the timeline's axis.
    Percent(f32),
}

impl ViewTimelineInsetValue {
    fn is_auto(&self) -> bool {
        matches!(self, ViewTimelineInsetValue::Auto)
    }

    fn css(&self) -> String {
        match self {
            ViewTimelineInsetValue::Auto => "auto".into(),
            ViewTimelineInsetValue::Px(v) => {
                format!("{}px", crate::computed_value::number(f64::from(*v)))
            }
            ViewTimelineInsetValue::Percent(v) => {
                format!("{}%", crate::computed_value::number(f64::from(*v)))
            }
        }
    }
}

/// The start and end inset of a view timeline (initial `auto auto`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ViewTimelineInset {
    pub start: ViewTimelineInsetValue,
    pub end: ViewTimelineInsetValue,
}

impl ViewTimelineInset {
    fn is_auto(&self) -> bool {
        self.start.is_auto() && self.end.is_auto()
    }

    fn css(&self) -> String {
        if self.start == self.end {
            self.start.css()
        } else {
            format!("{} {}", self.start.css(), self.end.css())
        }
    }
}

/// A named `animation-range` point.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnimationRangeName {
    Cover,
    Contain,
    Entry,
    Exit,
    EntryCrossing,
    ExitCrossing,
}

impl AnimationRangeName {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "cover" => AnimationRangeName::Cover,
            "contain" => AnimationRangeName::Contain,
            "entry" => AnimationRangeName::Entry,
            "exit" => AnimationRangeName::Exit,
            "entry-crossing" => AnimationRangeName::EntryCrossing,
            "exit-crossing" => AnimationRangeName::ExitCrossing,
            _ => return None,
        })
    }

    fn css(self) -> &'static str {
        match self {
            AnimationRangeName::Cover => "cover",
            AnimationRangeName::Contain => "contain",
            AnimationRangeName::Entry => "entry",
            AnimationRangeName::Exit => "exit",
            AnimationRangeName::EntryCrossing => "entry-crossing",
            AnimationRangeName::ExitCrossing => "exit-crossing",
        }
    }
}

/// One `animation-range-start` / `animation-range-end` value. `T` is the length-percentage as
/// specified or, by default, as computed.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum AnimationRange<T = LengthPercentage> {
    /// The initial value: start of `cover` for a range start, end of `cover` for a range end.
    #[default]
    Normal,
    /// A named range, optionally at an offset from its start.
    Named {
        name: AnimationRangeName,
        offset: Option<T>,
    },
    /// An offset into the whole timeline (the `cover` range).
    Offset(T),
}

impl<T> AnimationRange<T> {
    pub(crate) fn map<U>(&self, f: impl Fn(&T) -> U) -> AnimationRange<U> {
        match self {
            AnimationRange::Normal => AnimationRange::Normal,
            AnimationRange::Named { name, offset } => AnimationRange::Named {
                name: *name,
                offset: offset.as_ref().map(f),
            },
            AnimationRange::Offset(v) => AnimationRange::Offset(f(v)),
        }
    }
}

impl AnimationRange {
    fn css(&self) -> String {
        match self {
            AnimationRange::Normal => "normal".into(),
            AnimationRange::Named { name, offset } => match offset {
                Some(v) => format!("{} {}", name.css(), crate::computed_value::lp(v.clone())),
                None => name.css().into(),
            },
            AnimationRange::Offset(v) => crate::computed_value::lp(v.clone()),
        }
    }
}

/// `animation-timeline` (CSS Scroll-driven Animations 1 §3).
#[derive(Clone, Debug, PartialEq)]
pub enum AnimationTimeline {
    /// The document timeline: the animation follows the clock.
    Auto,
    /// No timeline: the animation stays at its start.
    None,
    Scroll {
        scroller: ScrollScroller,
        axis: Option<ScrollAxis>,
    },
    /// A view progress timeline of the element itself.
    View {
        axis: Option<ScrollAxis>,
        inset: ViewTimelineInset,
    },
    /// A named `scroll-timeline-name` or `view-timeline-name`.
    Named(Arc<str>),
}

/// The specified value of one scroll-driven animation or timeline longhand.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AnimationValue {
    Composition(Vec<Composite>),
    Timeline(Vec<AnimationTimeline>),
    RangeStart(Vec<AnimationRange<Lp>>),
    RangeEnd(Vec<AnimationRange<Lp>>),
    /// `scroll-timeline-name` (not an animation longhand; kept in this value enum for parsing).
    ScrollNames(Vec<Arc<str>>),
    /// `scroll-timeline-axis`.
    ScrollAxes(Vec<ScrollAxis>),
    /// `view-timeline-name`.
    ViewNames(Vec<Arc<str>>),
    /// `timeline-scope`.
    Scope(TimelineScope),
    /// `view-timeline-axis`.
    ViewAxes(Vec<ScrollAxis>),
    /// `view-timeline-inset`.
    ViewInsets(Vec<ViewTimelineInset>),
}

/// A scroller's timeline state passed to [`crate::Transitions::set_timelines`]. `node: None` is
/// the viewport (root) scroller.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScrollTimelineState {
    pub node: Option<crate::NodeId>,
    pub offset_x: f32,
    pub offset_y: f32,
    pub range_x: f32,
    pub range_y: f32,
}

/// The geometry of one element for a `view()` / named view timeline: the element's border box
/// and its nearest scroll container's scrollport (both in unscrolled document px), the scroller's
/// offsets and ranges. `scroller: None` is the viewport.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ViewTimelineState {
    pub subject: crate::NodeId,
    pub scroller: Option<crate::NodeId>,
    pub offset_x: f32,
    pub offset_y: f32,
    pub range_x: f32,
    pub range_y: f32,
    pub port_x: f32,
    pub port_y: f32,
    pub port_width: f32,
    pub port_height: f32,
    pub subject_x: f32,
    pub subject_y: f32,
    pub subject_width: f32,
    pub subject_height: f32,
}

/// A computed `scroll-timeline-*` style, not inherited.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollTimelineStyle {
    pub names: Vec<Arc<str>>,
    pub axes: Vec<ScrollAxis>,
}

impl Default for ScrollTimelineStyle {
    fn default() -> Self {
        ScrollTimelineStyle {
            names: Vec::new(),
            axes: vec![ScrollAxis::Block],
        }
    }
}

/// `timeline-scope`: the names that the animations below the element can use for timelines of
/// other elements below it. No names is `none`.
#[derive(Clone, Debug, PartialEq)]
pub enum TimelineScope {
    All,
    Names(Vec<Arc<str>>),
}

impl TimelineScope {
    fn has(&self, name: &str) -> bool {
        match self {
            TimelineScope::All => true,
            TimelineScope::Names(names) => names.iter().any(|n| n.as_ref() == name),
        }
    }
}

/// A computed `view-timeline-*` style and `timeline-scope` (not inherited).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewTimelineStyle {
    pub scope: TimelineScope,
    pub names: Vec<Arc<str>>,
    pub axes: Vec<ScrollAxis>,
    pub insets: Vec<ViewTimelineInset>,
}

impl Default for ViewTimelineStyle {
    fn default() -> Self {
        ViewTimelineStyle {
            scope: TimelineScope::Names(Vec::new()),
            names: Vec::new(),
            axes: vec![ScrollAxis::Block],
            insets: vec![ViewTimelineInset::default()],
        }
    }
}

// ---- parsing helpers ----

fn ident_of(c: &[Token]) -> Option<String> {
    match c {
        [Token::Ident(s)] | [Token::Whitespace, Token::Ident(s), Token::Whitespace] => {
            Some(s.to_ascii_lowercase())
        }
        _ => None,
    }
}

fn trim(mut toks: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = toks {
        toks = rest;
    }
    while let [rest @ .., Token::Whitespace] = toks {
        toks = rest;
    }
    toks
}

fn parse_axis_word(s: &str) -> Option<ScrollAxis> {
    Some(match s {
        "x" | "horizontal" => ScrollAxis::X,
        "y" | "vertical" => ScrollAxis::Y,
        "block" => ScrollAxis::Block,
        "inline" => ScrollAxis::Inline,
        _ => return None,
    })
}

fn parse_inset_value(t: &[Token]) -> Option<ViewTimelineInsetValue> {
    let [tok] = t else {
        return None;
    };
    match tok {
        Token::Ident(s) if s.eq_ignore_ascii_case("auto") => Some(ViewTimelineInsetValue::Auto),
        Token::Percentage(p) if p.is_finite() => Some(ViewTimelineInsetValue::Percent(
            (*p as f32).clamp(-1.0e7, 1.0e7),
        )),
        _ => match crate::values::parse_length(tok)? {
            Length::Px(v) => Some(ViewTimelineInsetValue::Px(v.clamp(-1.0e7, 1.0e7))),
            _ => None,
        },
    }
}

fn parse_inset_tokens(parts: &[&[Token]]) -> Option<ViewTimelineInset> {
    match parts {
        [] => Some(ViewTimelineInset::default()),
        [a] => {
            let v = parse_inset_value(a)?;
            Some(ViewTimelineInset { start: v, end: v })
        }
        [a, b] => Some(ViewTimelineInset {
            start: parse_inset_value(a)?,
            end: parse_inset_value(b)?,
        }),
        _ => None,
    }
}

fn parse_timeline(c: &[Token]) -> Option<AnimationTimeline> {
    let c = trim(c);
    if let [Token::Ident(s)] = c {
        if s.eq_ignore_ascii_case("auto") {
            return Some(AnimationTimeline::Auto);
        }
        if s.eq_ignore_ascii_case("none") {
            return Some(AnimationTimeline::None);
        }
        // A dashed-ident names a timeline; preserve its case.
        return (s.starts_with("--") && s.len() <= 256)
            .then(|| AnimationTimeline::Named(Arc::from(s.as_str())));
    }
    let [Token::Function(name), rest @ ..] = c else {
        return None;
    };
    if rest.last() != Some(&Token::RParen) {
        return None;
    }
    let inner = trim(&rest[..rest.len() - 1]);
    let parts = crate::values::components(inner)?;
    if name.eq_ignore_ascii_case("scroll") {
        let mut scroller = None;
        let mut axis = None;
        for part in parts {
            let k = ident_of(part)?;
            if let Some(s) = match k.as_str() {
                "nearest" => Some(ScrollScroller::Nearest),
                "root" => Some(ScrollScroller::Root),
                "self" => Some(ScrollScroller::SelfScroller),
                "closest" => Some(ScrollScroller::Closest),
                _ => None,
            } {
                if scroller.replace(s).is_some() {
                    return None;
                }
            } else if axis.replace(parse_axis_word(&k)?).is_some() {
                return None;
            }
        }
        return Some(AnimationTimeline::Scroll {
            scroller: scroller.unwrap_or(ScrollScroller::Nearest),
            axis,
        });
    }
    if name.eq_ignore_ascii_case("view") {
        let mut axis = None;
        let mut insets = Vec::new();
        for part in parts {
            if let Some(k) = ident_of(part)
                && let Some(a) = parse_axis_word(&k)
            {
                if axis.replace(a).is_some() {
                    return None;
                }
                continue;
            }
            if insets.len() < 2 && parse_inset_value(part).is_some() {
                insets.push(part);
            } else {
                return None;
            }
        }
        let inset = parse_inset_tokens(&insets)?;
        return Some(AnimationTimeline::View { axis, inset });
    }
    None
}

/// `[ normal | <length-percentage> | <timeline-range-name> <length-percentage>? ]`, once, or
/// twice for the shorthand.
fn parse_range_item(
    toks: &[Token],
    most: usize,
) -> Option<(AnimationRange<Lp>, Option<AnimationRange<Lp>>)> {
    let parts = crate::values::components(toks)?;
    let mut parts = parts.into_iter().peekable();
    let mut ranges = Vec::new();
    while let Some(part) = parts.next() {
        if ranges.len() == most {
            return None;
        }
        let range = match part {
            [Token::Ident(s)] if s.eq_ignore_ascii_case("normal") => AnimationRange::Normal,
            [Token::Ident(s)] => {
                let name = AnimationRangeName::parse(&s.to_ascii_lowercase())?;
                let offset = parts.peek().and_then(|p| crate::values::parse_lp(p, true));
                if offset.is_some() {
                    parts.next();
                }
                AnimationRange::Named { name, offset }
            }
            part => AnimationRange::Offset(crate::values::parse_lp(part, true)?),
        };
        ranges.push(range);
    }
    let mut ranges = ranges.into_iter();
    Some((ranges.next()?, ranges.next()))
}

fn parse_range_list(toks: &[Token]) -> Option<Vec<AnimationRange<Lp>>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    items
        .into_iter()
        .map(|item| Some(parse_range_item(trim(item), 1)?.0))
        .collect()
}

type RangeLists = (Vec<AnimationRange<Lp>>, Vec<AnimationRange<Lp>>);

fn parse_range_shorthand(toks: &[Token]) -> Option<RangeLists> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    let mut starts = Vec::with_capacity(items.len());
    let mut ends = Vec::with_capacity(items.len());
    for item in items {
        let (start, end) = parse_range_item(trim(item), 2)?;
        let end = end.unwrap_or(match &start {
            // A single named range sets the end to the end of the same range; anything else
            // leaves it `normal`.
            AnimationRange::Named { name, .. } => AnimationRange::Named {
                name: *name,
                offset: None,
            },
            _ => AnimationRange::Normal,
        });
        starts.push(start);
        ends.push(end);
    }
    Some((starts, ends))
}

fn parse_composition_list(toks: &[Token]) -> Option<Vec<Composite>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    items
        .iter()
        .map(|item| match ident_of(trim(item))?.as_str() {
            "replace" => Some(Composite::Replace),
            "add" => Some(Composite::Add),
            "accumulate" => Some(Composite::Accumulate),
            _ => None,
        })
        .collect()
}

fn parse_timeline_list(toks: &[Token]) -> Option<Vec<AnimationTimeline>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    items.iter().map(|i| parse_timeline(i)).collect()
}

pub(crate) fn parse_scroll(name: &str, toks: &[Token]) -> Option<Vec<(Prop, AnimationValue)>> {
    let v = match name {
        "animation-composition" => vec![(
            Prop::AnimationComposition,
            AnimationValue::Composition(parse_composition_list(toks)?),
        )],
        "animation-timeline" => vec![(
            Prop::AnimationTimeline,
            AnimationValue::Timeline(parse_timeline_list(toks)?),
        )],
        "animation-range-start" => vec![(
            Prop::AnimationRangeStart,
            AnimationValue::RangeStart(parse_range_list(toks)?),
        )],
        "animation-range-end" => vec![(
            Prop::AnimationRangeEnd,
            AnimationValue::RangeEnd(parse_range_list(toks)?),
        )],
        "animation-range" => {
            let (start, end) = parse_range_shorthand(toks)?;
            vec![
                (Prop::AnimationRangeStart, AnimationValue::RangeStart(start)),
                (Prop::AnimationRangeEnd, AnimationValue::RangeEnd(end)),
            ]
        }
        "scroll-timeline-name" => {
            let items = crate::gradient::split_commas(toks);
            if items.is_empty() || items.len() > MAX_SCROLL_TIMELINE_NAMES {
                return None;
            }
            let mut out = Vec::new();
            for item in &items {
                let t = trim(item);
                let s = match t {
                    [Token::Ident(s)] => s.as_str(),
                    _ => return None,
                };
                if s.eq_ignore_ascii_case("none") {
                    if items.len() > 1 {
                        return None;
                    }
                    continue;
                }
                if !s.starts_with("--") || s.len() > 256 {
                    return None;
                }
                out.push(Arc::<str>::from(s));
            }
            vec![(Prop::ScrollTimelineName, AnimationValue::ScrollNames(out))]
        }
        "scroll-timeline-axis" => {
            let items = crate::gradient::split_commas(toks);
            if items.is_empty() || items.len() > MAX_SCROLL_TIMELINE_NAMES {
                return None;
            }
            let out = items
                .iter()
                .map(|i| parse_axis_word(&ident_of(trim(i))?))
                .collect::<Option<Vec<_>>>()?;
            vec![(Prop::ScrollTimelineAxis, AnimationValue::ScrollAxes(out))]
        }
        "scroll-timeline" => parse_scroll_timeline_shorthand(toks)?,
        "view-timeline-name" => vec![(
            Prop::ViewTimelineName,
            AnimationValue::ViewNames(parse_timeline_names(toks)?),
        )],
        "timeline-scope" => {
            let scope = if ident_of(trim(toks)).is_some_and(|w| w == "all") {
                TimelineScope::All
            } else {
                TimelineScope::Names(parse_timeline_names(toks)?)
            };
            vec![(Prop::TimelineScope, AnimationValue::Scope(scope))]
        }
        "view-timeline-axis" => {
            let items = crate::gradient::split_commas(toks);
            if items.is_empty() || items.len() > MAX_SCROLL_TIMELINE_NAMES {
                return None;
            }
            let out = items
                .iter()
                .map(|i| parse_axis_word(&ident_of(trim(i))?))
                .collect::<Option<Vec<_>>>()?;
            vec![(Prop::ViewTimelineAxis, AnimationValue::ViewAxes(out))]
        }
        "view-timeline-inset" => {
            let items = crate::gradient::split_commas(toks);
            if items.is_empty() || items.len() > MAX_SCROLL_TIMELINE_NAMES {
                return None;
            }
            let mut out = Vec::new();
            for item in &items {
                let parts = crate::values::components(trim(item))?;
                out.push(parse_inset_tokens(&parts)?);
            }
            vec![(Prop::ViewTimelineInset, AnimationValue::ViewInsets(out))]
        }
        "view-timeline" => parse_view_timeline_shorthand(toks)?,
        _ => return None,
    };
    Some(v)
}

/// `none` (no names) or a list of dashed idents.
fn parse_timeline_names(toks: &[Token]) -> Option<Vec<Arc<str>>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_SCROLL_TIMELINE_NAMES {
        return None;
    }
    let mut out = Vec::new();
    for item in &items {
        let [Token::Ident(s)] = trim(item) else {
            return None;
        };
        if s.eq_ignore_ascii_case("none") {
            if items.len() > 1 {
                return None;
            }
            continue;
        }
        if !s.starts_with("--") || s.len() > 256 {
            return None;
        }
        out.push(Arc::<str>::from(s.as_str()));
    }
    Some(out)
}

fn parse_scroll_timeline_shorthand(toks: &[Token]) -> Option<Vec<(Prop, AnimationValue)>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_SCROLL_TIMELINE_NAMES {
        return None;
    }
    let mut names = Vec::new();
    let mut axes = Vec::new();
    for item in &items {
        let parts = crate::values::components(trim(item))?;
        if parts.is_empty() {
            return None;
        }
        let mut name = None;
        let mut axis = None;
        for part in &parts {
            let raw = match trim(part) {
                [Token::Ident(s)] => s.as_str(),
                _ => return None,
            };
            if raw.eq_ignore_ascii_case("none") {
                if parts.len() != 1 || items.len() > 1 {
                    return None;
                }
            } else if let Some(a) = parse_axis_word(&raw.to_ascii_lowercase()) {
                if axis.replace(a).is_some() {
                    return None;
                }
            } else if raw.starts_with("--") && raw.len() <= 256 {
                if name.replace(Arc::<str>::from(raw)).is_some() {
                    return None;
                }
            } else {
                return None;
            }
        }
        if let Some(n) = name {
            names.push(n);
        } else if axis.is_some() {
            return None;
        }
        axes.push(axis.unwrap_or(ScrollAxis::Block));
    }
    Some(vec![
        (Prop::ScrollTimelineName, AnimationValue::ScrollNames(names)),
        (Prop::ScrollTimelineAxis, AnimationValue::ScrollAxes(axes)),
    ])
}

fn parse_view_timeline_shorthand(toks: &[Token]) -> Option<Vec<(Prop, AnimationValue)>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_SCROLL_TIMELINE_NAMES {
        return None;
    }
    let mut names = Vec::new();
    let mut axes = Vec::new();
    let mut insets = Vec::new();
    for item in &items {
        let parts = crate::values::components(trim(item))?;
        if parts.is_empty() {
            return None;
        }
        let mut name = None;
        let mut axis = None;
        let mut inset_parts = Vec::new();
        let mut is_none = false;
        for part in &parts {
            let t = trim(part);
            if let [Token::Ident(s)] = t {
                if s.eq_ignore_ascii_case("none") {
                    if parts.len() != 1 || items.len() > 1 {
                        return None;
                    }
                    is_none = true;
                    continue;
                }
                if let Some(a) = parse_axis_word(&s.to_ascii_lowercase()) {
                    if axis.replace(a).is_some() {
                        return None;
                    }
                    continue;
                }
                if s.starts_with("--") && s.len() <= 256 {
                    if name.replace(Arc::<str>::from(s.as_str())).is_some() {
                        return None;
                    }
                    continue;
                }
            }
            if inset_parts.len() < 2 && parse_inset_value(part).is_some() {
                inset_parts.push(*part);
            } else {
                return None;
            }
        }
        if is_none {
            axes.push(ScrollAxis::Block);
            insets.push(ViewTimelineInset::default());
        } else {
            let name = name?;
            names.push(name);
            axes.push(axis.unwrap_or(ScrollAxis::Block));
            insets.push(parse_inset_tokens(&inset_parts)?);
        }
    }
    Some(vec![
        (Prop::ViewTimelineName, AnimationValue::ViewNames(names)),
        (Prop::ViewTimelineAxis, AnimationValue::ViewAxes(axes)),
        (Prop::ViewTimelineInset, AnimationValue::ViewInsets(insets)),
    ])
}

fn list<T>(v: &[T], f: impl Fn(&T) -> String) -> String {
    v.iter().map(f).collect::<Vec<_>>().join(", ")
}

fn axis_css(a: ScrollAxis) -> &'static str {
    match a {
        ScrollAxis::X => "x",
        ScrollAxis::Y => "y",
        ScrollAxis::Block => "block",
        ScrollAxis::Inline => "inline",
    }
}

pub(crate) fn timeline_css(t: &AnimationTimeline) -> String {
    match t {
        AnimationTimeline::Auto => "auto".into(),
        AnimationTimeline::None => "none".into(),
        AnimationTimeline::Named(n) => n.to_string(),
        AnimationTimeline::Scroll { scroller, axis } => {
            let sc = match scroller {
                ScrollScroller::Nearest => "nearest",
                ScrollScroller::Root => "root",
                ScrollScroller::SelfScroller => "self",
                ScrollScroller::Closest => "closest",
            };
            match axis {
                None => format!("scroll({sc})"),
                Some(a) => format!("scroll({sc} {})", axis_css(*a)),
            }
        }
        AnimationTimeline::View { axis, inset } => {
            let mut parts = Vec::new();
            if let Some(a) = axis {
                parts.push(axis_css(*a).to_string());
            }
            if !inset.is_auto() {
                parts.push(inset.css());
            }
            if parts.is_empty() {
                "view()".into()
            } else {
                format!("view({})", parts.join(" "))
            }
        }
    }
}

pub(crate) fn serialize_animation_composition(s: &crate::ComputedStyle) -> String {
    let d = AnimationStyle::default();
    let a = s.animation.as_deref().unwrap_or(&d);
    list(&a.composition, |c| c.css().into())
}

pub(crate) fn serialize_animation_timeline(s: &crate::ComputedStyle) -> String {
    let d = AnimationStyle::default();
    let a = s.animation.as_deref().unwrap_or(&d);
    list(&a.timeline, timeline_css)
}

pub(crate) fn serialize_animation_range(s: &crate::ComputedStyle, which: usize) -> String {
    let d = AnimationStyle::default();
    let a = s.animation.as_deref().unwrap_or(&d);
    let list = if which == 0 {
        &a.range_start
    } else {
        &a.range_end
    };
    list_items(list, AnimationRange::css)
}

/// `animation-range` leaves out an end that the start already implies.
pub(crate) fn serialize_animation_range_shorthand(s: &crate::ComputedStyle) -> String {
    let d = AnimationStyle::default();
    let a = s.animation.as_deref().unwrap_or(&d);
    let n = a.range_start.len();
    if n != a.range_end.len() {
        return String::new();
    }
    let items = a.range_start.iter().zip(&a.range_end).map(|(start, end)| {
        let implied = match (start, end) {
            (_, AnimationRange::Normal) => true,
            (
                AnimationRange::Named { name, .. },
                AnimationRange::Named {
                    name: end,
                    offset: None,
                },
            ) => name == end,
            _ => false,
        };
        if implied {
            start.css()
        } else {
            format!("{} {}", start.css(), end.css())
        }
    });
    items.collect::<Vec<_>>().join(", ")
}

fn list_items<T>(v: &[T], f: impl Fn(&T) -> String) -> String {
    if v.is_empty() {
        return "normal".into();
    }
    v.iter().map(f).collect::<Vec<_>>().join(", ")
}

pub(crate) fn serialize_timeline_scope(s: &computed_style::ComputedStyle) -> String {
    match s.view_timeline.as_deref().map(|t| &t.scope) {
        Some(TimelineScope::All) => "all".into(),
        Some(TimelineScope::Names(names)) if !names.is_empty() => list(names, |n| n.to_string()),
        _ => "none".into(),
    }
}

pub(crate) fn serialize_view_timeline(
    s: &computed_style::ComputedStyle,
    longhand: usize,
) -> String {
    let d = ViewTimelineStyle::default();
    let t = s.view_timeline.as_deref().unwrap_or(&d);
    match longhand {
        0 => {
            if t.names.is_empty() {
                "none".into()
            } else {
                list(&t.names, |n| n.to_string())
            }
        }
        1 => list(&t.axes, |a| axis_css(*a).into()),
        _ => list(&t.insets, |i| i.css()),
    }
}

pub(crate) fn serialize_view_timeline_shorthand(s: &computed_style::ComputedStyle) -> String {
    let d = ViewTimelineStyle::default();
    let t = s.view_timeline.as_deref().unwrap_or(&d);
    if t.names.is_empty() {
        return "none".into();
    }
    let mut out = Vec::new();
    for (i, n) in t.names.iter().enumerate() {
        let axis = t.axes.get(i).copied().unwrap_or(ScrollAxis::Block);
        let inset = t.insets.get(i).copied().unwrap_or_default();
        let mut parts = vec![n.to_string(), axis_css(axis).into()];
        if !inset.is_auto() {
            parts.push(inset.css());
        }
        out.push(parts.join(" "));
    }
    out.join(", ")
}

pub(crate) fn serialize_scroll_timeline(
    s: &computed_style::ComputedStyle,
    longhand: usize,
) -> String {
    let d = ScrollTimelineStyle::default();
    let t = s.scroll_timeline.as_deref().unwrap_or(&d);
    match longhand {
        0 => {
            if t.names.is_empty() {
                "none".into()
            } else {
                list(&t.names, |n| n.to_string())
            }
        }
        _ => list(&t.axes, |a| axis_css(*a).into()),
    }
}

pub(crate) fn serialize_scroll_timeline_shorthand(s: &computed_style::ComputedStyle) -> String {
    let d = ScrollTimelineStyle::default();
    let t = s.scroll_timeline.as_deref().unwrap_or(&d);
    if t.names.is_empty() {
        return "none".into();
    }
    let mut out = Vec::new();
    for (i, n) in t.names.iter().enumerate() {
        let axis = t.axes.get(i).copied().unwrap_or(ScrollAxis::Block);
        out.push(format!("{n} {}", axis_css(axis)));
    }
    out.join(", ")
}

fn writing_axis(style: &crate::ComputedStyle, axis: Option<ScrollAxis>) -> usize {
    match axis.unwrap_or(ScrollAxis::Block) {
        ScrollAxis::X => 0,
        ScrollAxis::Y => 1,
        ScrollAxis::Inline => match style.writing_mode {
            crate::WritingMode::HorizontalTb => 0,
            _ => 1,
        },
        ScrollAxis::Block => match style.writing_mode {
            crate::WritingMode::HorizontalTb => 1,
            _ => 0,
        },
    }
}

fn timeline_for_scroller(
    doc: &crate::Document,
    target: crate::NodeId,
    scroller: ScrollScroller,
    timelines: &[ScrollTimelineState],
) -> Option<ScrollTimelineState> {
    let find = |node: Option<crate::NodeId>| timelines.iter().copied().find(|t| t.node == node);
    let root = find(None);
    if scroller == ScrollScroller::Root {
        return root;
    }
    let mut cur = Some(target);
    let mut guard = 0;
    while let Some(n) = cur {
        guard += 1;
        if guard > 4096 {
            break;
        }
        if let Some(s) = find(Some(n))
            && (scroller != ScrollScroller::SelfScroller || n == target)
        {
            return Some(s);
        }
        if scroller == ScrollScroller::SelfScroller && n == target {
            return None;
        }
        cur = doc.flat_parent(n);
    }
    if matches!(scroller, ScrollScroller::Nearest | ScrollScroller::Closest) {
        root
    } else {
        None
    }
}

/// The element whose timeline `name` an animation of `target` follows: the nearest one that has
/// it (`has`) among `target` and its ancestors, or below the first of those that has the name in
/// its `timeline-scope` (Scroll-driven Animations 1 §4.2). There only a single one counts.
fn named_source(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    target: crate::NodeId,
    name: &str,
    has: impl Fn(crate::NodeId) -> bool,
) -> Option<crate::NodeId> {
    let scopes = |n: crate::NodeId| {
        let style = styles.get(n).and_then(|s| s.view_timeline.as_deref());
        style.is_some_and(|t| t.scope.has(name))
    };
    for n in std::iter::successors(Some(target), |&n| doc.flat_parent(n)).take(4096) {
        if has(n) {
            return Some(n);
        }
        if scopes(n) {
            let mut found = doc.descendants(n).filter(|&d| {
                has(d)
                    && std::iter::successors(doc.flat_parent(d), |&a| doc.flat_parent(a))
                        .take(4096)
                        .take_while(|&a| a != n)
                        .all(|a| !scopes(a))
            });
            let first = found.next();
            return first.filter(|_| found.next().is_none());
        }
    }
    None
}

fn named_timeline(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    target: crate::NodeId,
    name: &str,
    timelines: &[ScrollTimelineState],
) -> Option<ScrollTimelineState> {
    let has_name = |n: crate::NodeId| {
        styles.get(n).is_some_and(|s| {
            s.scroll_timeline
                .as_ref()
                .is_some_and(|t| t.names.iter().any(|x| x.as_ref() == name))
        })
    };
    if let Some(n) = named_source(doc, styles, target, name, has_name)
        && let Some(s) = timelines.iter().copied().find(|t| t.node == Some(n))
    {
        return Some(s);
    }
    // The viewport root may name a scroll timeline on the root element.
    let root_el = doc.document_element()?;
    if has_name(root_el) {
        return timelines.iter().copied().find(|t| t.node.is_none());
    }
    None
}

#[derive(Clone, Copy, Debug)]
struct ViewSpans {
    cover: (f32, f32),
    contain: Option<(f32, f32)>,
    entry: (f32, f32),
    exit: (f32, f32),
}

fn scroll_spans(range: f32) -> Option<ViewSpans> {
    if range <= 0.0 || !range.is_finite() {
        return None;
    }
    let span = (0.0, range);
    Some(ViewSpans {
        cover: span,
        contain: Some(span),
        entry: span,
        exit: span,
    })
}

fn inset_px(v: ViewTimelineInsetValue, basis: f32) -> f32 {
    match v {
        ViewTimelineInsetValue::Auto => 0.0,
        ViewTimelineInsetValue::Px(p) => p,
        ViewTimelineInsetValue::Percent(p) => p / 100.0 * basis,
    }
}

fn view_spans(
    state: &ViewTimelineState,
    axis: usize,
    inset: ViewTimelineInset,
) -> Option<ViewSpans> {
    let (port_start, port_len, subj_start, subj_len, offset, range) = if axis == 0 {
        (
            state.port_x,
            state.port_width,
            state.subject_x,
            state.subject_width,
            state.offset_x,
            state.range_x,
        )
    } else {
        (
            state.port_y,
            state.port_height,
            state.subject_y,
            state.subject_height,
            state.offset_y,
            state.range_y,
        )
    };
    if !range.is_finite()
        || range <= 0.0
        || !offset.is_finite()
        || !port_len.is_finite()
        || port_len <= 0.0
        || !subj_len.is_finite()
        || !port_start.is_finite()
        || !subj_start.is_finite()
    {
        return None;
    }
    let inset_start = inset_px(inset.start, port_len);
    let inset_end = inset_px(inset.end, port_len);
    let view_len = port_len - inset_start - inset_end;
    if view_len <= 0.0 || !view_len.is_finite() {
        return None;
    }
    let t = subj_start - port_start;
    let end = finite_add(t, subj_len);
    let cover = (t - view_len - inset_start, end - inset_start);
    let entry = (cover.0, end - view_len - inset_start);
    let contain = (end - view_len - inset_start, t - inset_start);
    let exit = (t - inset_start, cover.1);
    if [cover.0, cover.1, entry.1, contain.0, contain.1, exit.0]
        .iter()
        .any(|v| !v.is_finite())
    {
        return None;
    }
    Some(ViewSpans {
        cover,
        contain: (contain.0 <= contain.1).then_some(contain),
        entry,
        exit,
    })
}

fn finite_add(a: f32, b: f32) -> f32 {
    let v = a + b;
    if v.is_finite() { v } else { 0.0 }
}

fn range_point(range: &AnimationRange, is_end: bool, spans: ViewSpans) -> Option<f32> {
    let along = |(a, b): (f32, f32), v: &LengthPercentage| {
        let length = b - a;
        a + match v {
            LengthPercentage::Px(p) => *p,
            LengthPercentage::Percent(p) => p / 100.0 * length,
            LengthPercentage::Calc(c) => c.resolve(length),
        }
    };
    match range {
        AnimationRange::Normal => Some(if is_end { spans.cover.1 } else { spans.cover.0 }),
        AnimationRange::Offset(v) => Some(along(spans.cover, v)),
        AnimationRange::Named { name, offset } => {
            let span = match name {
                AnimationRangeName::Cover => spans.cover,
                AnimationRangeName::Contain => spans.contain?,
                AnimationRangeName::Entry | AnimationRangeName::EntryCrossing => spans.entry,
                AnimationRangeName::Exit | AnimationRangeName::ExitCrossing => spans.exit,
            };
            match offset {
                Some(v) => Some(along(span, v)),
                None => Some(if is_end { span.1 } else { span.0 }),
            }
        }
    }
}

/// How far `offset` is through the range, below 0 before it and above 1 after it.
fn range_progress(offset: f32, spans: ViewSpans, driven: &ScrollDriven) -> Option<f64> {
    let s = range_point(&driven.range_start, false, spans)?;
    let e = range_point(&driven.range_end, true, spans)?;
    if !(e > s && offset.is_finite()) {
        return None;
    }
    let t = f64::from(offset - s) / f64::from(e - s);
    // The ends of the range belong to it, also after rounding.
    let t = if t.abs() < 1e-6 {
        0.
    } else if (t - 1.).abs() < 1e-6 {
        1.
    } else {
        t
    };
    t.is_finite().then_some(t)
}

fn named_view_timeline(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    target: crate::NodeId,
    name: &str,
    views: &[ViewTimelineState],
) -> Option<(ViewTimelineState, ScrollAxis, ViewTimelineInset)> {
    let n = named_source(doc, styles, target, name, |n| {
        names_view(styles, n, name).is_some()
    })?;
    let (t, idx) = names_view(styles, n, name)?;
    let state = views.iter().copied().find(|v| v.subject == n)?;
    let axis = t.axes.get(idx).copied().unwrap_or(ScrollAxis::Block);
    let inset = t.insets.get(idx).copied().unwrap_or_default();
    Some((state, axis, inset))
}

/// The view timelines of `n` and which of them is `name`.
fn names_view<'a>(
    styles: &'a crate::StyledDocument,
    n: crate::NodeId,
    name: &str,
) -> Option<(&'a ViewTimelineStyle, usize)> {
    let t = styles.get(n)?.view_timeline.as_deref()?;
    let idx = t.names.iter().position(|x| x.as_ref() == name)?;
    Some((t, idx))
}

/// Where the timeline of an animation has it.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Progress {
    /// So far through its range.
    At(f64),
    /// There is no timeline (`none` or an unknown name): the animation stays at the time 0 it
    /// starts with (Web Animations 1 §4.5.8).
    Unlinked,
}

/// The progress of one scroll-driven animation of `el` (or its generated box `pseudo`) through
/// its range, `None` while its timeline is inactive.
pub(crate) fn timeline_progress(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    (el, pseudo): (crate::NodeId, bool),
    driven: &ScrollDriven,
    timelines: &[ScrollTimelineState],
    views: &[ViewTimelineState],
) -> Option<Progress> {
    let style = styles.get(el)?;
    let scrolled = |state: ScrollTimelineState, axis: Option<ScrollAxis>| {
        let (off, range) = if writing_axis(style, axis) == 0 {
            (state.offset_x, state.range_x)
        } else {
            (state.offset_y, state.range_y)
        };
        range_progress(off, scroll_spans(range)?, driven).map(Progress::At)
    };
    let viewed = |state: ViewTimelineState, axis, inset| {
        let ax = writing_axis(style, axis);
        let off = if ax == 0 {
            state.offset_x
        } else {
            state.offset_y
        };
        range_progress(off, view_spans(&state, ax, inset)?, driven).map(Progress::At)
    };
    match &driven.timeline {
        // The geometry is that of elements, not of their generated boxes.
        AnimationTimeline::View { axis, inset } if !pseudo => {
            let state = views.iter().copied().find(|v| v.subject == el)?;
            viewed(state, *axis, *inset)
        }
        AnimationTimeline::Named(name) => {
            if let Some((state, axis, inset)) = named_view_timeline(doc, styles, el, name, views) {
                return viewed(state, Some(axis), inset);
            }
            if !is_timeline_name(doc, styles, el, name) {
                return Some(Progress::Unlinked);
            }
            let state = named_timeline(doc, styles, el, name, timelines)?;
            let axis = styles
                .get(state.node.unwrap_or(el))
                .and_then(|s| s.scroll_timeline.as_ref())
                .and_then(|t| t.axes.first().copied());
            scrolled(state, axis)
        }
        AnimationTimeline::Scroll { scroller, axis } => {
            // `nearest` means an ancestor, which for a generated box includes its element.
            let from = match scroller {
                ScrollScroller::Nearest | ScrollScroller::Closest if !pseudo => {
                    doc.flat_parent(el).unwrap_or(el)
                }
                ScrollScroller::SelfScroller if pseudo => return None,
                _ => el,
            };
            scrolled(
                timeline_for_scroller(doc, from, *scroller, timelines)?,
                *axis,
            )
        }
        AnimationTimeline::None => Some(Progress::Unlinked),
        _ => None,
    }
}

/// Whether some timeline can be meant by `name` in an animation of `target`, be it inactive.
fn is_timeline_name(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    target: crate::NodeId,
    name: &str,
) -> bool {
    let known = |n: crate::NodeId| {
        styles.get(n).is_some_and(|s| {
            let views = s.view_timeline.as_deref();
            views.is_some_and(|t| t.scope.has(name) || t.names.iter().any(|x| **x == *name))
                || (s.scroll_timeline.as_deref())
                    .is_some_and(|t| t.names.iter().any(|x| **x == *name))
        })
    };
    std::iter::successors(Some(target), |&n| doc.flat_parent(n))
        .take(4096)
        .any(known)
}

/// The element whose box a `view()` or named view timeline of `el` watches.
pub(crate) fn view_subject(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    (el, pseudo): (crate::NodeId, bool),
    driven: &ScrollDriven,
) -> Option<crate::NodeId> {
    match &driven.timeline {
        AnimationTimeline::View { .. } => (!pseudo).then_some(el),
        AnimationTimeline::Named(name) => named_source(doc, styles, el, name, |n| {
            names_view(styles, n, name).is_some()
        }),
        _ => None,
    }
}

// Small module alias so the serialization signatures above stay short.
mod computed_style {
    pub(crate) type ComputedStyle = crate::ComputedStyle;
}
