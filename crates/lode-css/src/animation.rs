//! CSS Animations 1. Keep lists independent until matching them to animation-name.
pub(crate) mod variables;
use crate::AnimValue;
use crate::properties::{self, DeclKind, DeclValue, Value};
use crate::properties::{Declaration, Prop};
use crate::tokenizer::Token;
use crate::transition::{AnimSize, TimingFunction, components, parse_seconds, parse_timing};
use crate::values::{ColorValue, Length, Lp, Lpa};
use crate::{Color, LengthPercentage, LengthPercentageAuto, TransformFunction};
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
    Timing(TimingFunction),
    Count(f64),
    Keyword(&'static str),
}
impl Part {
    fn css(&self) -> String {
        match self {
            Self::Name(None) => "none".into(),
            Self::Name(Some(n)) if reserved(n) || n.is_empty() => crate::computed_value::string(n),
            Self::Name(Some(n)) => crate::computed_value::ident(n),
            Self::Auto => "0s".into(),
            Self::Seconds(v) => format!("{}s", crate::computed_value::number(*v)),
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
fn part(i: usize, t: &[Token]) -> Option<Part> {
    match (i, t) {
        (0, [Token::Ident(n)]) if n.eq_ignore_ascii_case("none") => Some(Part::Name(None)),
        (0, _) => Some(Part::Name(Some(name(t)?))),
        (1, [Token::Ident(n)]) if n.eq_ignore_ascii_case("auto") => Some(Part::Auto),
        (1 | 3, _) => parse_seconds(t)
            .filter(|v| i == 3 || *v >= 0.)
            .map(Part::Seconds),
        (2, _) => parse_timing(t).map(Part::Timing),
        (4, [Token::Number { value, .. }]) if *value >= 0. && value.is_finite() => {
            Some(Part::Count(*value))
        }
        (4, [Token::Ident(n)]) if n.eq_ignore_ascii_case("infinite") => {
            Some(Part::Count(f64::INFINITY))
        }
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
        let mut d = crate::parser::parse_declarations(block, diags);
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
}
/// Computed lists plus the keyframes resolved for this element.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationStyle {
    pub(crate) lists: [Option<Arc<[Part]>>; 8],
    pub(crate) effects: Vec<Effect>,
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
            let Part::Count(iterations) = self.item(4, j) else {
                return None;
            };
            Some(Effect {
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
        tracks: Arc::default(),
        variables: Arc::default(),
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

/// Most items in one `animation-*` or `scroll-timeline-*` list; a longer value is invalid.
pub const MAX_KEYFRAMES_RULES: usize = 256;
pub const MAX_KEYFRAMES_FRAMES: usize = 256;
pub const MAX_KEYFRAMES_DECLS: usize = 64;
pub const MAX_ANIMATION_LIST: usize = 32;
/// Most scroll timeline names in one `scroll-timeline-name` value.
pub const MAX_SCROLL_TIMELINE_NAMES: usize = 16;
/// Most animations evaluated for one element.
pub const MAX_ANIMATIONS_PER_ELEMENT: usize = 16;

/// `animation-direction` (CSS Animations 1 §4.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnimationDirection {
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

/// `animation-fill-mode` (CSS Animations 1 §4.3).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnimationFillMode {
    None,
    Forwards,
    Backwards,
    Both,
}

/// `animation-play-state` (CSS Animations 1 §4.4).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnimationPlayState {
    Running,
    Paused,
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

/// One `animation-range-start` / `animation-range-end` value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AnimationRange {
    /// The initial value: start of `cover` for a range start, end of `cover` for a range end.
    #[default]
    Normal,
    /// A named range, optionally at a percentage between its start and end.
    Named {
        name: AnimationRangeName,
        percent: Option<f32>,
    },
    /// A bare percentage of the `cover` range.
    Percent(f32),
}

impl AnimationRange {
    fn css(&self) -> String {
        match self {
            AnimationRange::Normal => "normal".into(),
            AnimationRange::Named { name, percent } => match percent {
                Some(p) => format!(
                    "{} {}%",
                    name.css(),
                    crate::computed_value::number(f64::from(*p))
                ),
                None => name.css().into(),
            },
            AnimationRange::Percent(p) => {
                format!("{}%", crate::computed_value::number(f64::from(*p)))
            }
        }
    }
}

/// `animation-timeline` (CSS Scroll-driven Animations 1 §3).
#[derive(Clone, Debug, PartialEq)]
pub enum AnimationTimeline {
    /// The document timeline (time-based animations are not implemented).
    Auto,
    /// No timeline: the animation is inactive.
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

/// The specified value of one `animation-*` longhand.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimationValue {
    Name(Vec<Option<Arc<str>>>),
    /// Seconds.
    Times(Vec<f32>),
    Timing(Vec<TimingFunction>),
    /// Positive repetition counts, or infinite.
    Iterations(Vec<f32>),
    Direction(Vec<AnimationDirection>),
    Fill(Vec<AnimationFillMode>),
    PlayState(Vec<AnimationPlayState>),
    Timeline(Vec<AnimationTimeline>),
    RangeStart(Vec<AnimationRange>),
    RangeEnd(Vec<AnimationRange>),
    /// `scroll-timeline-name` (not an animation longhand; kept in this value enum for parsing).
    ScrollNames(Vec<Arc<str>>),
    /// `scroll-timeline-axis`.
    ScrollAxes(Vec<ScrollAxis>),
    /// `view-timeline-name`.
    ViewNames(Vec<Arc<str>>),
    /// `view-timeline-axis`.
    ViewAxes(Vec<ScrollAxis>),
    /// `view-timeline-inset`.
    ViewInsets(Vec<ViewTimelineInset>),
}

/// One keyframe of a [`KeyframesRule`].
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    /// Offset in 0..=1.
    pub offset: f32,
    /// `animation-timing-function` of this keyframe, if given.
    pub easing: Option<TimingFunction>,
    /// The declarations of this frame.
    pub(crate) decls: Vec<(Prop, AnimValue)>,
}

/// A parsed `@keyframes` rule.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframesRule {
    pub name: Arc<str>,
    /// Frames sorted by offset (stable).
    pub frames: Vec<Keyframe>,
}

/// A scroller's timeline state passed to [`scroll_animation_overrides`]. `node: None` is the
/// viewport (root) scroller.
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

/// A computed `view-timeline-*` style (not inherited).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewTimelineStyle {
    pub names: Vec<Arc<str>>,
    pub axes: Vec<ScrollAxis>,
    pub insets: Vec<ViewTimelineInset>,
}

impl Default for ViewTimelineStyle {
    fn default() -> Self {
        ViewTimelineStyle {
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

#[allow(dead_code)]
fn parse_time(c: &[Token]) -> Option<f32> {
    let c = trim(c);
    match c {
        [Token::Dimension { value, unit, .. }] if value.is_finite() => {
            let v = match unit.to_ascii_lowercase().as_str() {
                "s" => *value,
                "ms" => *value / 1000.0,
                _ => return None,
            };
            Some((v as f32).clamp(-1.0e7, 1.0e7))
        }
        _ => None,
    }
}

#[allow(dead_code)]
fn parse_iteration(c: &[Token]) -> Option<f32> {
    let c = trim(c);
    if ident_of(c).as_deref() == Some("infinite") {
        return Some(f32::INFINITY);
    }
    match c {
        [Token::Number { value, .. }] if value.is_finite() && *value >= 0.0 => {
            Some((*value as f32).min(1.0e6))
        }
        _ => None,
    }
}

#[allow(dead_code)]
fn parse_direction(s: &str) -> Option<AnimationDirection> {
    Some(match s {
        "normal" => AnimationDirection::Normal,
        "reverse" => AnimationDirection::Reverse,
        "alternate" => AnimationDirection::Alternate,
        "alternate-reverse" => AnimationDirection::AlternateReverse,
        _ => return None,
    })
}

#[allow(dead_code)]
fn parse_fill(s: &str) -> Option<AnimationFillMode> {
    Some(match s {
        "none" => AnimationFillMode::None,
        "forwards" => AnimationFillMode::Forwards,
        "backwards" => AnimationFillMode::Backwards,
        "both" => AnimationFillMode::Both,
        _ => return None,
    })
}

#[allow(dead_code)]
fn parse_play(s: &str) -> Option<AnimationPlayState> {
    Some(match s {
        "running" => AnimationPlayState::Running,
        "paused" => AnimationPlayState::Paused,
        _ => return None,
    })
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

fn parse_range_tokens(
    toks: &[Token],
    one_only: bool,
) -> Option<(AnimationRange, Option<AnimationRange>)> {
    let mut i = 0;
    let whitespace = |i: &mut usize| {
        while toks.get(*i) == Some(&Token::Whitespace) {
            *i += 1;
        }
    };
    let comp = |i: &mut usize| -> Option<AnimationRange> {
        whitespace(i);
        match toks.get(*i)? {
            Token::Ident(s) if s.eq_ignore_ascii_case("normal") => {
                *i += 1;
                Some(AnimationRange::Normal)
            }
            Token::Ident(s) => {
                let name = AnimationRangeName::parse(&s.to_ascii_lowercase())?;
                *i += 1;
                whitespace(i);
                let percent = match toks.get(*i) {
                    Some(Token::Percentage(p)) if p.is_finite() => {
                        *i += 1;
                        Some((*p as f32).clamp(-1.0e7, 1.0e7))
                    }
                    _ => None,
                };
                Some(AnimationRange::Named { name, percent })
            }
            Token::Percentage(p) if p.is_finite() => {
                *i += 1;
                Some(AnimationRange::Percent((*p as f32).clamp(-1.0e7, 1.0e7)))
            }
            _ => None,
        }
    };
    let start = comp(&mut i)?;
    let end = if one_only {
        None
    } else {
        let save = i;
        whitespace(&mut i);
        if i >= toks.len() {
            None
        } else {
            i = save;
            Some(comp(&mut i)?)
        }
    };
    whitespace(&mut i);
    if i != toks.len() {
        return None;
    }
    Some((start, end))
}

fn parse_range_list(toks: &[Token], one_only: bool) -> Option<Vec<AnimationRange>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let (start, _) = parse_range_tokens(trim(item), one_only)?;
        out.push(start);
    }
    Some(out)
}

fn parse_range_shorthand(toks: &[Token]) -> Option<(Vec<AnimationRange>, Vec<AnimationRange>)> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    let mut starts = Vec::with_capacity(items.len());
    let mut ends = Vec::with_capacity(items.len());
    for item in items {
        let (start, end) = parse_range_tokens(trim(item), false)?;
        starts.push(start);
        ends.push(end.unwrap_or(match start {
            // A single named range in the shorthand sets both longhands to that range
            // (100% for the end); a single percentage or `normal` leaves the end `normal`.
            AnimationRange::Named { name, .. } => AnimationRange::Named {
                name,
                percent: None,
            },
            _ => AnimationRange::Normal,
        }));
    }
    Some((starts, ends))
}

fn parse_timeline_list(toks: &[Token]) -> Option<Vec<AnimationTimeline>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    items.iter().map(|i| parse_timeline(i)).collect()
}

#[allow(dead_code)]
fn parse_name(toks: &[Token]) -> Option<Vec<Option<Arc<str>>>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    items
        .iter()
        .map(|i| {
            let t = trim(i);
            let s = match t {
                [Token::Ident(s)] => s.as_str(),
                _ => return None,
            };
            if s.eq_ignore_ascii_case("none") {
                Some(None)
            } else if matches!(
                s.to_ascii_lowercase().as_str(),
                "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
            ) || s.len() > 256
            {
                None
            } else {
                Some(Some(Arc::from(s)))
            }
        })
        .collect()
}

#[allow(dead_code)]
fn parse_time_list(toks: &[Token], nonnegative: bool) -> Option<Vec<f32>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    items
        .iter()
        .map(|i| {
            let t = parse_time(i)?;
            if nonnegative && t < 0.0 {
                return None;
            }
            Some(t)
        })
        .collect()
}

#[allow(dead_code)]
fn parse_keyword_list<T: Copy>(toks: &[Token], pick: fn(&str) -> Option<T>) -> Option<Vec<T>> {
    let items = crate::gradient::split_commas(toks);
    if items.is_empty() || items.len() > MAX_ANIMATION_LIST {
        return None;
    }
    items.iter().map(|i| pick(&ident_of(trim(i))?)).collect()
}

pub(crate) fn parse_scroll(name: &str, toks: &[Token]) -> Option<Vec<(Prop, AnimationValue)>> {
    let v = match name {
        "animation-timeline" => vec![(
            Prop::AnimationTimeline,
            AnimationValue::Timeline(parse_timeline_list(toks)?),
        )],
        "animation-range-start" => vec![(
            Prop::AnimationRangeStart,
            AnimationValue::RangeStart(parse_range_list(toks, true)?),
        )],
        "animation-range-end" => vec![(
            Prop::AnimationRangeEnd,
            AnimationValue::RangeEnd(parse_range_list(toks, true)?),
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
        "view-timeline-name" => {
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
            vec![(Prop::ViewTimelineName, AnimationValue::ViewNames(out))]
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

#[allow(dead_code)]
fn time(t: f32) -> String {
    format!("{}s", crate::computed_value::number(f64::from(t)))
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

fn list_items<T>(v: &[T], f: impl Fn(&T) -> String) -> String {
    if v.is_empty() {
        return "normal".into();
    }
    v.iter().map(f).collect::<Vec<_>>().join(", ")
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

fn resolve_len(l: &Length) -> Option<f32> {
    Some(match l {
        Length::Px(v) => *v,
        Length::Em(v) | Length::Rem(v) => *v * 16.0,
        Length::Ch(v) | Length::Ex(v) => *v * 8.0,
        Length::Lh(v) => *v * 18.0,
        _ => return None,
    })
}

fn lp_value(l: &Lp) -> Option<LengthPercentage> {
    Some(match l {
        Lp::Len(l) => LengthPercentage::Px(resolve_len(l)?),
        Lp::Percent(p) => LengthPercentage::Percent(*p),
        Lp::Calc(_) => return None,
    })
}

fn lpa_value(l: &Lpa) -> Option<LengthPercentageAuto> {
    Some(match l {
        Lpa::Len(l) => LengthPercentageAuto::Px(resolve_len(l)?),
        Lpa::Percent(p) => LengthPercentageAuto::Percent(*p),
        Lpa::Calc(_) => return None,
        Lpa::Auto => LengthPercentageAuto::Auto,
    })
}

fn value_to_anim(p: Prop, v: &Value) -> Option<AnimValue> {
    let color = |c: &ColorValue| {
        c.resolve(
            Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            false,
        )
    };
    Some(match (p, v) {
        (
            Prop::Color
            | Prop::BackgroundColor
            | Prop::BorderTopColor
            | Prop::BorderRightColor
            | Prop::BorderBottomColor
            | Prop::BorderLeftColor
            | Prop::OutlineColor
            | Prop::TextDecorationColor,
            Value::Color(c),
        ) => AnimValue::Color(color(c)),
        (Prop::Opacity, Value::Opacity(f)) => AnimValue::Number(*f),
        (
            Prop::Width
            | Prop::Height
            | Prop::MinWidth
            | Prop::MinHeight
            | Prop::MaxWidth
            | Prop::MaxHeight,
            Value::Lpa(l),
        ) => AnimValue::Size(AnimSize::Length(lpa_value(l)?)),
        (
            Prop::Width
            | Prop::Height
            | Prop::MinWidth
            | Prop::MinHeight
            | Prop::MaxWidth
            | Prop::MaxHeight,
            Value::Size(s),
        ) => AnimValue::Size(match s {
            properties::SpecSize::MinContent => AnimSize::Keyword(crate::SizeKeyword::MinContent),
            properties::SpecSize::MaxContent => AnimSize::Keyword(crate::SizeKeyword::MaxContent),
            properties::SpecSize::Stretch => AnimSize::Keyword(crate::SizeKeyword::Stretch),
            properties::SpecSize::FitContent => AnimSize::Keyword(crate::SizeKeyword::FitContent),
            properties::SpecSize::FitContentLp(l) => {
                AnimSize::Keyword(crate::SizeKeyword::FitContentLp(lp_value(l)?))
            }
            properties::SpecSize::StretchLp(l) => {
                AnimSize::Keyword(crate::SizeKeyword::StretchLp(lp_value(l)?))
            }
        }),
        (
            Prop::MarginTop
            | Prop::MarginRight
            | Prop::MarginBottom
            | Prop::MarginLeft
            | Prop::Top
            | Prop::Right
            | Prop::Bottom
            | Prop::Left,
            Value::Lpa(l),
        ) => AnimValue::Lpa(lpa_value(l)?),
        (
            Prop::PaddingTop | Prop::PaddingRight | Prop::PaddingBottom | Prop::PaddingLeft,
            Value::Lp(l),
        ) => AnimValue::Lp(lp_value(l)?),
        (Prop::TextIndent, Value::TextIndent(l, h, e)) => {
            AnimValue::TextIndent(lp_value(l)?, *h, *e)
        }
        (
            Prop::BorderTopWidth
            | Prop::BorderRightWidth
            | Prop::BorderBottomWidth
            | Prop::BorderLeftWidth
            | Prop::OutlineWidth
            | Prop::OutlineOffset
            | Prop::LetterSpacing
            | Prop::WordSpacing,
            Value::BorderWidth(l) | Value::Lp(l),
        ) => {
            let lp = lp_value(l)?;
            AnimValue::Number(match lp {
                LengthPercentage::Px(v) => v,
                LengthPercentage::Percent(p) => p,
                LengthPercentage::Calc(_) => return None,
            })
        }
        (Prop::FlexGrow | Prop::FlexShrink, Value::Number(n)) => AnimValue::Number(*n),
        (Prop::Order, Value::Order(n)) => AnimValue::Integer(*n),
        (Prop::ZIndex, Value::ZIndex(z)) => AnimValue::ZIndex(*z),
        (Prop::Visibility, Value::Visibility(v)) => AnimValue::Visibility(*v),
        (Prop::Filter, Value::Filter(list)) => {
            use crate::{FilterFunction as F, filter::SpecFilter};
            let px = |l: &Lp| match lp_value(l)? {
                LengthPercentage::Px(v) => Some(v),
                _ => None,
            };
            AnimValue::Filters(
                list.iter()
                    .map(|f| {
                        Some(match f {
                            SpecFilter::Plain(f) => *f,
                            SpecFilter::Blur(l) => F::Blur(px(l)?.max(0.)),
                            SpecFilter::DropShadow {
                                color: c,
                                x,
                                y,
                                blur,
                            } => F::DropShadow {
                                offset_x: px(x)?,
                                offset_y: px(y)?,
                                blur: px(blur)?.max(0.),
                                color: Some(color(c)),
                            },
                        })
                    })
                    .collect::<Option<_>>()?,
            )
        }
        (Prop::Translate, Value::Translate(t)) => AnimValue::Translate(match t {
            Some(t) => Some(crate::Translate {
                x: lp_value(&t.0)?,
                y: lp_value(&t.1)?,
                z: resolve_len(&t.2)?,
            }),
            None => None,
        }),
        (Prop::Rotate, Value::Rotate(r)) => AnimValue::Rotate(*r),
        (Prop::Scale, Value::Scale(v)) => AnimValue::Scale(*v),
        (Prop::Transform, Value::Transform(list)) => AnimValue::Transform(
            list.iter()
                .map(|f| match f {
                    crate::transform::SpecFn::Matrix(m) => Some(TransformFunction::Matrix(*m)),
                    crate::transform::SpecFn::Translate(x, y) => {
                        Some(TransformFunction::Translate(lp_value(x)?, lp_value(y)?))
                    }
                    crate::transform::SpecFn::Scale(x, y) => Some(TransformFunction::Scale(*x, *y)),
                    crate::transform::SpecFn::Rotate(a) => Some(TransformFunction::Rotate(*a)),
                    crate::transform::SpecFn::Skew(x, y) => Some(TransformFunction::Skew(*x, *y)),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?,
        ),
        _ => return None,
    })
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
    _styles: &crate::StyledDocument,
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
    let mut cur = Some(target);
    let mut guard = 0;
    while let Some(n) = cur {
        guard += 1;
        if guard > 4096 {
            break;
        }
        if has_name(n)
            && let Some(s) = timelines.iter().copied().find(|t| t.node == Some(n))
        {
            return Some(s);
        }
        cur = doc.flat_parent(n);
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

fn range_point(range: AnimationRange, is_end: bool, spans: ViewSpans) -> Option<f32> {
    let pct = |a: f32, b: f32, p: f32| a + p / 100.0 * (b - a);
    match range {
        AnimationRange::Normal => Some(if is_end { spans.cover.1 } else { spans.cover.0 }),
        AnimationRange::Percent(p) => Some(pct(spans.cover.0, spans.cover.1, p)),
        AnimationRange::Named { name, percent } => {
            let (a, b) = match name {
                AnimationRangeName::Cover => spans.cover,
                AnimationRangeName::Contain => spans.contain?,
                AnimationRangeName::Entry | AnimationRangeName::EntryCrossing => spans.entry,
                AnimationRangeName::Exit | AnimationRangeName::ExitCrossing => spans.exit,
            };
            match percent {
                Some(p) => Some(pct(a, b, p)),
                None => Some(if is_end { b } else { a }),
            }
        }
    }
}

fn range_progress(
    offset: f32,
    spans: ViewSpans,
    start: AnimationRange,
    end: AnimationRange,
) -> Option<f32> {
    let s = range_point(start, false, spans)?;
    let e = range_point(end, true, spans)?;
    if e <= s || !offset.is_finite() || s.is_nan() || e.is_nan() {
        return None;
    }
    Some(((offset - s) / (e - s)).clamp(0.0, 1.0))
}

fn named_view_timeline(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    target: crate::NodeId,
    name: &str,
    views: &[ViewTimelineState],
) -> Option<(ViewTimelineState, ScrollAxis, ViewTimelineInset)> {
    let mut cur = Some(target);
    let mut guard = 0;
    while let Some(n) = cur {
        guard += 1;
        if guard > 4096 {
            break;
        }
        if let Some(t) = styles.get(n).and_then(|s| s.view_timeline.as_deref())
            && let Some(idx) = t.names.iter().position(|x| x.as_ref() == name)
            && let Some(vs) = views.iter().copied().find(|v| v.subject == n)
        {
            let axis = t.axes.get(idx).copied().unwrap_or(ScrollAxis::Block);
            let inset = t.insets.get(idx).copied().unwrap_or_default();
            return Some((vs, axis, inset));
        }
        cur = doc.flat_parent(n);
    }
    None
}

fn sample_property(
    rule: &KeyframesRule,
    prop: Prop,
    progress: f32,
    base: Option<&AnimValue>,
    default_timing: &TimingFunction,
) -> Option<AnimValue> {
    let mut pts: Vec<(f32, AnimValue, Option<TimingFunction>)> = Vec::new();
    for f in &rule.frames {
        if let Some((_, v)) = f.decls.iter().find(|(p, _)| *p == prop) {
            pts.push((f.offset, v.clone(), f.easing.clone()));
        }
    }
    if pts.is_empty() {
        return None;
    }
    if pts[0].0 > 0.0 {
        let v = base?.clone();
        pts.insert(0, (0.0, v, None));
    }
    if pts.last().is_some_and(|p| p.0 < 1.0) {
        let v = base?.clone();
        pts.push((1.0, v, None));
    }
    if progress <= pts[0].0 {
        return Some(pts[0].1.clone());
    }
    if progress >= pts.last().unwrap().0 {
        return Some(pts.last().unwrap().1.clone());
    }
    for w in pts.windows(2) {
        let (o0, v0, e0) = &w[0];
        let (o1, v1, _) = &w[1];
        if progress >= *o0 && progress <= *o1 {
            let span = (*o1 - *o0).max(f32::EPSILON);
            let mut t = ((progress - *o0) / span).clamp(0.0, 1.0);
            let easing = e0.as_ref().unwrap_or(default_timing);
            let eased = easing.apply(t);
            if eased.is_finite() {
                t = eased.clamp(-1e6, 1e6);
            } else {
                t = 0.0;
            }
            if let Some(v) = crate::transition::interpolate(v0, v1, t) {
                return Some(v);
            }
            return Some(if t < 0.5 { v0.clone() } else { v1.clone() });
        }
    }
    None
}

/// Converts one upstream `@keyframes` rule into the frame form the scroll-driven evaluator
/// samples: declarations are reduced to animatable values at parse time, as in the branch's
/// original engine. Rules whose declarations use `var()` or unsupported properties keep those
/// properties out of the scroll evaluation.
fn scroll_keyframes(rule: &Keyframes) -> KeyframesRule {
    let mut frames: Vec<Keyframe> = Vec::new();
    for (offset, decls) in &rule.frames {
        let mut easing = None;
        let mut vals: Vec<(Prop, AnimValue)> = Vec::new();
        for d in decls.iter() {
            let DeclKind::Longhand(p, DeclValue::Specified(v)) = &d.kind else {
                continue;
            };
            if *p == Prop::AnimationTimingFunction {
                if let Value::Animation(parts) = v
                    && let Some(Part::Timing(t)) = parts.first()
                {
                    easing = Some(t.clone());
                }
                continue;
            }
            if vals.len() >= MAX_KEYFRAMES_DECLS {
                break;
            }
            if let Some(av) = value_to_anim(*p, v) {
                if let Some(slot) = vals.iter_mut().find(|(q, _)| q == p) {
                    slot.1 = av;
                } else {
                    vals.push((*p, av));
                }
            }
        }
        frames.push(Keyframe {
            offset: *offset,
            easing,
            decls: vals,
        });
    }
    frames.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    KeyframesRule {
        name: rule.name.clone(),
        frames,
    }
}

fn find_keyframes(
    sheets: &[&crate::Stylesheet],
    name: &str,
    cache: &mut Vec<(Arc<str>, KeyframesRule)>,
) -> Option<KeyframesRule> {
    let mut found = None;
    for sheet in sheets {
        for rule in &sheet.keyframes {
            if rule.name.as_ref() == name {
                found = Some(rule);
            }
        }
    }
    let rule = found?;
    if !cache.iter().any(|(n, _)| n.as_ref() == name) {
        cache.push((rule.name.clone(), scroll_keyframes(rule)));
    }
    cache
        .iter()
        .find(|(n, _)| n.as_ref() == name)
        .map(|(_, r)| r.clone())
}

/// Computes the animated values of every scroll-driven animation in the document at the given
/// scroller offsets. An inactive timeline (`none`, `auto` or no scroller or no range) adds no
/// overrides for that animation.
pub fn scroll_animation_overrides(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    sheets: &[&crate::Stylesheet],
    timelines: &[ScrollTimelineState],
) -> crate::Overrides {
    scroll_animation_overrides_with_views(doc, styles, sheets, timelines, &[])
}

/// [`scroll_animation_overrides`] with the geometry for `view()` and named view timelines.
pub fn scroll_animation_overrides_with_views(
    doc: &crate::Document,
    styles: &crate::StyledDocument,
    sheets: &[&crate::Stylesheet],
    timelines: &[ScrollTimelineState],
    views: &[ViewTimelineState],
) -> crate::Overrides {
    let mut out = crate::Overrides::default();
    let mut elements: Vec<crate::NodeId> = doc
        .descendants(doc.root())
        .filter(|&n| doc.element(n).is_some())
        .collect();
    elements.truncate(1 << 16);
    let mut keyframe_cache: Vec<(Arc<str>, KeyframesRule)> = Vec::new();
    for el in elements {
        let Some(style) = styles.get(el) else {
            continue;
        };
        let Some(anim) = style.animation.as_deref() else {
            continue;
        };
        let specs: Vec<Effect> = anim.specs().take(MAX_ANIMATIONS_PER_ELEMENT).collect();
        if specs.is_empty() {
            continue;
        }
        let mut values: Vec<(Prop, AnimValue)> = Vec::new();
        for spec in specs {
            let i = spec.slot;
            let timeline = anim
                .timeline
                .get(i % anim.timeline.len().max(1))
                .cloned()
                .unwrap_or(AnimationTimeline::Auto);
            let range_start = anim
                .range_start
                .get(i % anim.range_start.len().max(1))
                .copied()
                .unwrap_or(AnimationRange::Normal);
            let range_end = anim
                .range_end
                .get(i % anim.range_end.len().max(1))
                .copied()
                .unwrap_or(AnimationRange::Normal);
            let Some(rule) = find_keyframes(sheets, &spec.name, &mut keyframe_cache) else {
                continue;
            };
            match timeline {
                AnimationTimeline::View { axis, inset } => {
                    let Some(state) = views.iter().copied().find(|v| v.subject == el) else {
                        continue;
                    };
                    let ax = writing_axis(style, axis);
                    let Some(spans) = view_spans(&state, ax, inset) else {
                        continue;
                    };
                    let off = if ax == 0 {
                        state.offset_x
                    } else {
                        state.offset_y
                    };
                    let Some(progress) = range_progress(off, spans, range_start, range_end) else {
                        continue;
                    };
                    apply_animation(&mut values, &rule, style, &spec, i, progress);
                }
                AnimationTimeline::Named(name) => {
                    if let Some((state, axis, inset)) =
                        named_view_timeline(doc, styles, el, &name, views)
                    {
                        let ax = writing_axis(style, Some(axis));
                        let Some(spans) = view_spans(&state, ax, inset) else {
                            continue;
                        };
                        let off = if ax == 0 {
                            state.offset_x
                        } else {
                            state.offset_y
                        };
                        let Some(progress) = range_progress(off, spans, range_start, range_end)
                        else {
                            continue;
                        };
                        apply_animation(&mut values, &rule, style, &spec, i, progress);
                        continue;
                    }
                    let Some(state) = named_timeline(doc, styles, el, &name, timelines) else {
                        continue;
                    };
                    let axis = styles
                        .get(state.node.unwrap_or(el))
                        .and_then(|s| s.scroll_timeline.as_ref())
                        .and_then(|t| t.axes.first().copied());
                    let ax = writing_axis(style, axis);
                    let (off, range) = if ax == 0 {
                        (state.offset_x, state.range_x)
                    } else {
                        (state.offset_y, state.range_y)
                    };
                    let Some(spans) = scroll_spans(range) else {
                        continue;
                    };
                    let Some(progress) = range_progress(off, spans, range_start, range_end) else {
                        continue;
                    };
                    apply_animation(&mut values, &rule, style, &spec, i, progress);
                }
                AnimationTimeline::Scroll { scroller, axis } => {
                    let Some(state) = timeline_for_scroller(doc, styles, el, scroller, timelines)
                    else {
                        continue;
                    };
                    let ax = writing_axis(style, axis);
                    let (off, range) = if ax == 0 {
                        (state.offset_x, state.range_x)
                    } else {
                        (state.offset_y, state.range_y)
                    };
                    let Some(spans) = scroll_spans(range) else {
                        continue;
                    };
                    let Some(progress) = range_progress(off, spans, range_start, range_end) else {
                        continue;
                    };
                    apply_animation(&mut values, &rule, style, &spec, i, progress);
                }
                _ => continue,
            }
        }
        if !values.is_empty() {
            out.set_plain(el, values);
        }
    }
    out
}

fn apply_animation(
    values: &mut Vec<(Prop, AnimValue)>,
    rule: &KeyframesRule,
    style: &crate::ComputedStyle,
    spec: &Effect,
    i: usize,
    timeline_progress: f32,
) {
    let timing = spec.timing.clone();
    let iterations = if spec.iterations.is_finite() {
        (spec.iterations as f32).max(0.0)
    } else {
        1.0
    };
    if iterations <= 0.0 {
        return;
    }
    let total = timeline_progress * iterations;
    let idx = total.floor().min((iterations - 1.0).max(0.0));
    let mut local = (total - idx).clamp(0.0, 1.0);
    let reverse = match spec.direction {
        "reverse" => true,
        "alternate" => (idx as i64) % 2 == 1,
        "alternate-reverse" => (idx as i64) % 2 == 0,
        _ => false,
    };
    if reverse {
        local = 1.0 - local;
    }
    let props: Vec<Prop> = {
        let mut ps = Vec::new();
        for f in &rule.frames {
            for (p, _) in &f.decls {
                if !ps.contains(p) {
                    ps.push(*p);
                }
            }
        }
        ps
    };
    for p in props {
        let base = crate::transition::read(style, p);
        let Some(v) = sample_property(rule, p, local, base.as_ref(), &timing) else {
            continue;
        };
        if let Some(slot) = values.iter_mut().find(|(q, _)| *q == p) {
            slot.1 = v;
        } else {
            values.push((p, v));
        }
    }
    let _ = i;
}

// Small module alias so the serialization signatures above stay short.
mod computed_style {
    pub(crate) type ComputedStyle = crate::ComputedStyle;
}
