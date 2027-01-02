//! Media Queries 4 (the subset Lodestone supports): parsing of `@media` preludes and
//! evaluation against a [`Viewport`](crate::Viewport).
//!
//! Supported media types are `all` and `screen` (true) and `print` (false; every other type
//! name is false too). Supported features: `width`, `height` and `aspect-ratio` (plain,
//! `min-`/`max-` and range syntax), `orientation`, `prefers-color-scheme` (the environment is
//! `light`), `prefers-reduced-motion` (`no-preference`), `hover`/`any-hover` (`hover`) and
//! `pointer`/`any-pointer` (`fine`), `prefers-contrast` (`no-preference`), `forced-colors`
//! (`none`), `inverted-colors` (`none`), `dynamic-range` / `video-dynamic-range` (`standard`),
//! `update` (`fast`), `display-mode` (`browser`), `prefers-reduced-transparency` (`no-preference`),
//! `color-gamut` (`srgb`), `color` (8 bits per channel), `color-index` (0), `monochrome` (0;
//! the three of them plain, `min-`/`max-` and range syntax with an `<integer>`) and
//! `resolution` (the view's device pixel ratio; `dpi`, `dpcm`, `dppx`, `x` and `infinite`,
//! plain, `min-`/`max-` and range syntax). Conditions combine with `and`, `or`, `not` and
//! parentheses. Anything else (unknown features, bad values, malformed queries) evaluates
//! to false, as the specification requires.
//!
//! The same condition grammar serves `@container` preludes (CSS Containment 3 §5, see
//! [`parse_container_prelude`]): there `width`, `height`, `inline-size`, `block-size`,
//! `aspect-ratio` and `orientation` are evaluated against a query container's content box,
//! `style()` queries are evaluated against its computed custom properties (reusing the `if()`
//! `style()` matching), and every other feature is unknown (false). A feature whose axis the
//! container does not contain (`height` on an `inline-size` container) is unknown too.
//!
//! Queries are parsed once into a small tree; evaluating them allocates nothing. Parsing is
//! bounded: [`MAX_QUERIES_PER_LIST`] queries per list, [`MAX_PRELUDE_TOKENS`] tokens per
//! prelude and [`MAX_CONDITION_DEPTH`] levels of parentheses.

use std::hash::RandomState;
use std::sync::Arc;

use crate::Viewport;
use crate::calc::{CalcValue, Lin, parse_math};
use crate::custom::StyleQuery;
use crate::env::Environment;
use crate::parser::skip_block;
use crate::registered::Registry;
use crate::tokenizer::Token;
use crate::values::{Ctx, Length, parse_length};
use crate::varmap::VarMap;
use crate::{ScrollState, WritingMode};

/// Queries allowed in one comma-separated list; longer lists drop the whole `@media` rule.
pub(crate) const MAX_QUERIES_PER_LIST: usize = 64;
/// Tokens allowed in one prelude; longer preludes drop the whole `@media` rule.
pub(crate) const MAX_PRELUDE_TOKENS: usize = 4096;
/// Nesting depth of parenthesised conditions; deeper queries are malformed (false).
pub(crate) const MAX_CONDITION_DEPTH: usize = 32;

/// The initial font size that `em` and `rem` resolve against in queries.
const INITIAL_FONT_SIZE: f32 = 16.0;
/// Deepest nesting of `env()` fallbacks in a media feature value.
const MAX_ENV_DEPTH: usize = crate::custom::MAX_VAR_NESTING;
const EPS: f64 = 1e-4;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Tri {
    True,
    False,
    Unknown,
}

impl Tri {
    fn of(b: bool) -> Tri {
        if b { Tri::True } else { Tri::False }
    }
    fn not(self) -> Tri {
        match self {
            Tri::True => Tri::False,
            Tri::False => Tri::True,
            Tri::Unknown => Tri::Unknown,
        }
    }
    fn and(self, o: Tri) -> Tri {
        match (self, o) {
            (Tri::False, _) | (_, Tri::False) => Tri::False,
            (Tri::True, Tri::True) => Tri::True,
            _ => Tri::Unknown,
        }
    }
    fn or(self, o: Tri) -> Tri {
        match (self, o) {
            (Tri::True, _) | (_, Tri::True) => Tri::True,
            (Tri::False, Tri::False) => Tri::False,
            _ => Tri::Unknown,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Feature {
    Width,
    Height,
    /// `inline-size` / `block-size` (container queries only; horizontal writing mode, so
    /// they are the width and the height).
    InlineSize,
    BlockSize,
    AspectRatio,
    Orientation,
    Hover,
    AnyHover,
    Pointer,
    AnyPointer,
    ColorScheme,
    ReducedMotion,
    ReducedTransparency,
    Update,
    Scripting,
    DisplayMode,
    Contrast,
    ForcedColors,
    InvertedColors,
    DynamicRange,
    VideoDynamicRange,
    ColorGamut,
    Color,
    ColorIndex,
    Monochrome,
    Resolution,
}

impl Feature {
    fn from_name(n: &str) -> Option<Feature> {
        Some(match n {
            "width" => Feature::Width,
            "height" => Feature::Height,
            "inline-size" => Feature::InlineSize,
            "block-size" => Feature::BlockSize,
            "aspect-ratio" => Feature::AspectRatio,
            "orientation" => Feature::Orientation,
            "hover" => Feature::Hover,
            "any-hover" => Feature::AnyHover,
            "pointer" => Feature::Pointer,
            "any-pointer" => Feature::AnyPointer,
            "prefers-color-scheme" => Feature::ColorScheme,
            "prefers-reduced-transparency" => Feature::ReducedTransparency,
            "scripting" => Feature::Scripting,
            "update" => Feature::Update,
            "display-mode" => Feature::DisplayMode,
            "prefers-reduced-motion" => Feature::ReducedMotion,
            "prefers-contrast" => Feature::Contrast,
            "forced-colors" => Feature::ForcedColors,
            "inverted-colors" => Feature::InvertedColors,
            "dynamic-range" => Feature::DynamicRange,
            "video-dynamic-range" => Feature::VideoDynamicRange,
            "color-gamut" => Feature::ColorGamut,
            "color" => Feature::Color,
            "color-index" => Feature::ColorIndex,
            "monochrome" => Feature::Monochrome,
            "resolution" => Feature::Resolution,
            _ => return None,
        })
    }
    fn is_range(self) -> bool {
        matches!(
            self,
            Feature::Width
                | Feature::Height
                | Feature::InlineSize
                | Feature::BlockSize
                | Feature::AspectRatio
                | Feature::Color
                | Feature::ColorIndex
                | Feature::Monochrome
                | Feature::Resolution
        )
    }
    /// Features that exist only for `@media` (the display, not a container).
    fn viewport_only(self) -> bool {
        !matches!(
            self,
            Feature::Width
                | Feature::Height
                | Feature::InlineSize
                | Feature::BlockSize
                | Feature::AspectRatio
                | Feature::Orientation
        )
    }
    /// The accepted keywords of a discrete feature.
    fn keywords(self) -> &'static [&'static str] {
        match self {
            Feature::Orientation => &["portrait", "landscape"],
            Feature::Hover | Feature::AnyHover => &["none", "hover"],
            Feature::Pointer | Feature::AnyPointer => &["none", "coarse", "fine"],
            Feature::ColorScheme => &["light", "dark"],
            Feature::ReducedMotion | Feature::ReducedTransparency => &["no-preference", "reduce"],
            Feature::Scripting => &["none", "initial-only", "enabled"],
            Feature::Update => &["none", "slow", "fast"],
            Feature::DisplayMode => &[
                "browser",
                "fullscreen",
                "standalone",
                "minimal-ui",
                "picture-in-picture",
                "window-controls-overlay",
            ],
            Feature::Contrast => &["no-preference", "more", "less", "custom"],
            Feature::ForcedColors => &["none", "active"],
            Feature::InvertedColors => &["none", "inverted"],
            Feature::DynamicRange | Feature::VideoDynamicRange => &["standard", "high"],
            Feature::ColorGamut => &["srgb", "p3", "rec2020"],
            _ => &[],
        }
    }
    /// The environment's value of a discrete feature (media queries).
    fn current(self, vp: Viewport, ua: Environment) -> &'static str {
        match self {
            Feature::Orientation => orientation(vp.width, vp.height),
            Feature::Hover | Feature::AnyHover => "hover",
            Feature::Pointer | Feature::AnyPointer => "fine",
            Feature::ColorScheme => "light",
            Feature::DisplayMode => "browser",
            Feature::Scripting => {
                if ua.scripting {
                    "enabled"
                } else {
                    "none"
                }
            }
            Feature::Update => "fast",
            Feature::ForcedColors | Feature::InvertedColors => "none",
            Feature::DynamicRange | Feature::VideoDynamicRange => "standard",
            Feature::ColorGamut => "srgb",
            _ => "no-preference",
        }
    }
    /// The environment's value of a numeric feature: bits per colour channel, colour table
    /// entries, bits per pixel of a monochrome display (a colour display: 0) and the
    /// resolution in dppx.
    fn number(self, vp: Viewport) -> f64 {
        match self {
            Feature::Color => 8.0,
            Feature::Resolution => dppx(vp),
            _ => 0.0,
        }
    }
    /// Whether the feature is true in the boolean context `(feature)`.
    fn boolean(self, env: Env<'_>) -> Tri {
        match self {
            _ if self.viewport_only() && matches!(env, Env::Container(_)) => Tri::Unknown,
            Feature::Color | Feature::ColorIndex | Feature::Monochrome | Feature::Resolution => {
                match env {
                    Env::Viewport(vp, _) => Tri::of(self.number(vp) != 0.0),
                    Env::Container(_) => Tri::Unknown,
                }
            }
            // `no-preference` is the "off" value of these.
            Feature::Contrast | Feature::ReducedTransparency => Tri::False,
            Feature::Width | Feature::Height | Feature::InlineSize | Feature::BlockSize => {
                env.size(self).map_or(Tri::Unknown, |s| Tri::of(s > 0.0))
            }
            Feature::AspectRatio => match env.both() {
                Some((w, h)) => Tri::of(w > 0.0 && h > 0.0),
                None => Tri::Unknown,
            },
            _ => match env {
                Env::Viewport(_, _) if self == Feature::ReducedMotion => Tri::False,
                Env::Viewport(vp, ua) => Tri::of(self.current(vp, ua) != "none"),
                Env::Container(_) if self == Feature::Orientation && env.both().is_some() => {
                    Tri::True
                }
                Env::Container(_) => Tri::Unknown,
            },
        }
    }
}

/// The device pixel ratio of the view in dppx (a non-finite or non-positive one counts as 1).
fn dppx(vp: Viewport) -> f64 {
    let r = f64::from(vp.device_pixel_ratio);
    if r.is_finite() && r > 0.0 { r } else { 1.0 }
}

fn orientation(w: f32, h: f32) -> &'static str {
    if h >= w { "portrait" } else { "landscape" }
}

/// What a condition is evaluated against.
#[derive(Copy, Clone, Debug)]
pub(crate) enum Env<'a> {
    /// `@media`: the viewport and the environment variables (`env()`).
    Viewport(Viewport, Environment),
    /// `@container`: a query container.
    Container(ContainerEnv<'a>),
}

/// A query container as seen by a container condition: its content-box size along the axes
/// it contains (`None`: not contained or not measured, so features on that axis are unknown), the
/// font sizes that `em` / `rem` resolve against, the viewport for viewport units, and its
/// computed custom properties for `style()` queries.
#[derive(Copy, Clone, Debug)]
pub(crate) struct ContainerEnv<'a> {
    pub vertical: bool,
    pub wm: WritingMode,
    pub rtl: bool,
    pub environment: Environment,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub font_size: f32,
    pub root_font_size: f32,
    pub viewport: Viewport,
    pub vars: &'a VarMap,
    pub reg: &'a Registry,
    pub hasher: &'a RandomState,
    pub scroll: ScrollState,
}

impl Env<'_> {
    /// The size the size feature `f` measures, if this environment has it.
    fn size(self, f: Feature) -> Option<f32> {
        match (self, f) {
            (Env::Viewport(vp, _), Feature::Width) => Some(vp.width),
            (Env::Viewport(vp, _), Feature::Height) => Some(vp.height),
            (Env::Container(c), Feature::InlineSize) if c.vertical => c.height,
            (Env::Container(c), Feature::BlockSize) if c.vertical => c.width,
            (Env::Container(c), Feature::Width | Feature::InlineSize) => c.width,
            (Env::Container(c), Feature::Height | Feature::BlockSize) => c.height,
            _ => None,
        }
    }
    /// Both sizes, for features that need both axes (`aspect-ratio`, `orientation`).
    fn both(self) -> Option<(f32, f32)> {
        Some((self.size(Feature::Width)?, self.size(Feature::Height)?))
    }
    /// The length resolution context of the environment.
    fn ctx(self) -> Ctx {
        match self {
            Env::Viewport(vp, _) => Ctx::new(INITIAL_FONT_SIZE, INITIAL_FONT_SIZE, vp),
            Env::Container(c) => Ctx::new(c.font_size, c.root_font_size, c.viewport),
        }
    }
    /// The px value of the environment variable `name` (`None`: undefined).
    fn env_var(self, name: &str, indices: bool) -> Option<f32> {
        match self {
            Env::Viewport(_, ua) => ua.lookup(name, indices),
            Env::Container(c) => c.environment.lookup(name, indices),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

impl Cmp {
    fn flip(self) -> Cmp {
        match self {
            Cmp::Lt => Cmp::Gt,
            Cmp::Le => Cmp::Ge,
            Cmp::Gt => Cmp::Lt,
            Cmp::Ge => Cmp::Le,
            Cmp::Eq => Cmp::Eq,
        }
    }
    fn holds(self, lhs: f64, rhs: f64) -> bool {
        match self {
            Cmp::Lt => lhs < rhs - EPS,
            Cmp::Le => lhs <= rhs + EPS,
            Cmp::Gt => lhs > rhs + EPS,
            Cmp::Ge => lhs >= rhs - EPS,
            Cmp::Eq => (lhs - rhs).abs() <= EPS,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
enum Operand {
    Dim(Length),
    /// A `calc()` of lengths, resolved like a length and clamped to be non-negative.
    Calc(Lin),
    /// `env(name <integer>* [, fallback]?)` in a size feature: resolved at evaluation time
    /// against the environment of the view (never copied, so not `Copy`).
    Env(Box<EnvOperand>),
    /// The environment is view-specific, so substitute before evaluating the math.
    EnvMath(Arc<[Token]>),
    Ratio(f64, f64),
    /// A non-negative `<integer>` (`color`, `color-index`, `monochrome`).
    Int(f64),
    /// A `<resolution>` in dppx; `infinite` is positive infinity.
    Res(f64),
}

#[derive(Clone, Debug, PartialEq)]
struct EnvOperand {
    name: Arc<str>,
    indices: bool,
    fallback: EnvFallback,
}

/// The fallback of an `env()` in a media feature value.
#[derive(Clone, Debug, PartialEq)]
enum EnvFallback {
    /// No comma: the query is unknown when the variable is undefined.
    None,
    /// A length operand (absent, or invalid at computed-value time when used, for an empty
    /// or malformed fallback).
    Operand(Option<Box<Operand>>),
}

/// A `<scroll-state-query>` inside `scroll-state( ... )` (CSS Conditional Rules 5 §6.3): a
/// boolean combination of the `stuck`, `snapped`, `scrollable` and `scrolled` features.
/// `Unknown` is a malformed or unknown feature and is false under negation too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScrollQuery {
    Unknown,
    Stuck(Option<ScrollEdge>),
    Snapped(Option<SnappedAxis>),
    Scrollable(Option<ScrollableValue>),
    Scrolled(Option<ScrollableValue>),
    Not(Box<ScrollQuery>),
    And(Vec<ScrollQuery>),
    Or(Vec<ScrollQuery>),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScrollEdge {
    None,
    Top,
    Right,
    Bottom,
    Left,
    BlockStart,
    InlineStart,
    BlockEnd,
    InlineEnd,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SnappedAxis {
    None,
    X,
    Y,
    Block,
    Inline,
    Both,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScrollableValue {
    None,
    Top,
    Right,
    Bottom,
    Left,
    BlockStart,
    InlineStart,
    BlockEnd,
    InlineEnd,
    X,
    Y,
    Block,
    Inline,
}

/// The physical edge bit for a physical or logical edge against the query container's writing
/// mode and direction.
fn physical_edge(edge: ScrollEdge, env: ContainerEnv<'_>) -> u8 {
    let vertical = env.wm.is_vertical();
    let rtl = env.rtl;
    match edge {
        ScrollEdge::None => 0,
        ScrollEdge::Top => ScrollState::EDGE_TOP,
        ScrollEdge::Right => ScrollState::EDGE_RIGHT,
        ScrollEdge::Bottom => ScrollState::EDGE_BOTTOM,
        ScrollEdge::Left => ScrollState::EDGE_LEFT,
        ScrollEdge::BlockStart => {
            if vertical {
                if env.wm == WritingMode::VerticalLr {
                    ScrollState::EDGE_LEFT
                } else {
                    ScrollState::EDGE_RIGHT
                }
            } else {
                ScrollState::EDGE_TOP
            }
        }
        ScrollEdge::BlockEnd => {
            if vertical {
                if env.wm == WritingMode::VerticalLr {
                    ScrollState::EDGE_RIGHT
                } else {
                    ScrollState::EDGE_LEFT
                }
            } else {
                ScrollState::EDGE_BOTTOM
            }
        }
        ScrollEdge::InlineStart => {
            if vertical {
                if rtl {
                    ScrollState::EDGE_BOTTOM
                } else {
                    ScrollState::EDGE_TOP
                }
            } else if rtl {
                ScrollState::EDGE_RIGHT
            } else {
                ScrollState::EDGE_LEFT
            }
        }
        ScrollEdge::InlineEnd => {
            if vertical {
                if rtl {
                    ScrollState::EDGE_TOP
                } else {
                    ScrollState::EDGE_BOTTOM
                }
            } else if rtl {
                ScrollState::EDGE_LEFT
            } else {
                ScrollState::EDGE_RIGHT
            }
        }
    }
}

impl ScrollQuery {
    fn eval(&self, env: ContainerEnv<'_>) -> Tri {
        match self {
            ScrollQuery::Unknown => Tri::Unknown,
            ScrollQuery::Stuck(v) => match v {
                None => Tri::of(env.scroll.stuck != 0),
                Some(ScrollEdge::None) => Tri::of(env.scroll.stuck == 0),
                Some(e) => Tri::of(env.scroll.stuck & physical_edge(*e, env) != 0),
            },
            ScrollQuery::Snapped(v) => match v {
                None => Tri::of(
                    env.scroll.snapped & (ScrollState::SNAPPED_X | ScrollState::SNAPPED_Y) != 0,
                ),
                Some(SnappedAxis::None) => Tri::of(
                    env.scroll.snapped & (ScrollState::SNAPPED_X | ScrollState::SNAPPED_Y) == 0,
                ),
                Some(a) => {
                    let x = ScrollState::SNAPPED_X;
                    let y = ScrollState::SNAPPED_Y;
                    let bit = match a {
                        SnappedAxis::None => 0,
                        SnappedAxis::X => x,
                        SnappedAxis::Y => y,
                        SnappedAxis::Block => ScrollState::SNAPPED_BLOCK,
                        SnappedAxis::Inline => ScrollState::SNAPPED_INLINE,
                        SnappedAxis::Both => {
                            return Tri::of(env.scroll.snapped & (x | y) == (x | y));
                        }
                    };
                    Tri::of(env.scroll.snapped & bit != 0)
                }
            },
            ScrollQuery::Scrollable(v) => {
                let s = env.scroll.scrollable;
                let r = match v {
                    None => s != 0,
                    Some(ScrollableValue::None) => s == 0,
                    Some(value) => direction_matches(s, value, env),
                };
                Tri::of(r)
            }
            ScrollQuery::Scrolled(v) => {
                let s = env.scroll.scrolled;
                let r = match v {
                    None => s & ScrollQuery::ALL_DIRECTIONS != 0,
                    Some(ScrollableValue::None) => s & ScrollState::SCROLLED_NONE != 0,
                    Some(value) => direction_matches(s, value, env),
                };
                Tri::of(r)
            }
            ScrollQuery::Not(c) => c.eval(env).not(),
            ScrollQuery::And(cs) => cs.iter().fold(Tri::True, |a, c| a.and(c.eval(env))),
            ScrollQuery::Or(cs) => cs.iter().fold(Tri::False, |a, c| a.or(c.eval(env))),
        }
    }

    /// The physical edges of any direction a scroll was toward (`top`, `right`, `bottom`,
    /// `left`).
    const ALL_DIRECTIONS: u8 = ScrollState::EDGE_TOP
        | ScrollState::EDGE_RIGHT
        | ScrollState::EDGE_BOTTOM
        | ScrollState::EDGE_LEFT;

    /// Whether a container with `state` can answer this scroll-state query (CSS Conditional
    /// Rules 5 §6.3): a `scrollable` query needs a user-scrollable axis in each queried
    /// direction, and a `scrolled` query needs a scroll container (a non-scroll container
    /// matches none of its values, not even `none`).
    fn can_answer(&self, wm: WritingMode, state: &ScrollState) -> bool {
        let block_axis = if wm.is_vertical() {
            ScrollState::AXIS_X
        } else {
            ScrollState::AXIS_Y
        };
        let inline_axis = if wm.is_vertical() {
            ScrollState::AXIS_Y
        } else {
            ScrollState::AXIS_X
        };
        match self {
            ScrollQuery::Scrollable(v) => {
                let axes = state.scroll_axes;
                match v {
                    None | Some(ScrollableValue::None) => axes != 0,
                    Some(
                        ScrollableValue::Block
                        | ScrollableValue::BlockStart
                        | ScrollableValue::BlockEnd,
                    ) => axes & block_axis != 0,
                    Some(
                        ScrollableValue::Inline
                        | ScrollableValue::InlineStart
                        | ScrollableValue::InlineEnd,
                    ) => axes & inline_axis != 0,
                    Some(ScrollableValue::Top | ScrollableValue::Bottom | ScrollableValue::Y) => {
                        axes & ScrollState::AXIS_Y != 0
                    }
                    Some(ScrollableValue::Left | ScrollableValue::Right | ScrollableValue::X) => {
                        axes & ScrollState::AXIS_X != 0
                    }
                }
            }
            ScrollQuery::Scrolled(_) => state.scrolled != 0,
            ScrollQuery::Not(c) => c.can_answer(wm, state),
            ScrollQuery::And(cs) | ScrollQuery::Or(cs) => {
                cs.iter().all(|c| c.can_answer(wm, state))
            }
            ScrollQuery::Unknown | ScrollQuery::Stuck(_) | ScrollQuery::Snapped(_) => {
                !matches!(self, ScrollQuery::Unknown)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Cond {
    /// General-enclosed, an unknown feature or an invalid value.
    Unknown,
    Bool(Feature),
    Keyword(Feature, &'static str),
    /// `feature <op> operand`
    Compare(Feature, Cmp, Operand),
    /// `style()` over a query container's computed custom properties (CSS Containment 3 §5).
    Style(StyleQuery),
    /// `scroll-state()` over a query container's scroll state (CSS Conditional Rules 5 §6.3).
    Scroll(ScrollQuery),
    Not(Box<Cond>),
    And(Vec<Cond>),
    Or(Vec<Cond>),
}

impl Cond {
    // All queried axes must be contained, even in a negation or disjunction. Cache both
    // writing orientations at parse time so lookup stays linear in the bounded stack.
    fn inline_only(&self, vertical: bool) -> bool {
        match self {
            Cond::Unknown => true,
            Cond::Style(_) | Cond::Scroll(_) => true,
            Cond::Not(c) => c.inline_only(vertical),
            Cond::And(cs) | Cond::Or(cs) => cs.iter().all(|c| c.inline_only(vertical)),
            Cond::Bool(f) | Cond::Keyword(f, _) | Cond::Compare(f, ..) => match f {
                Feature::Width => !vertical,
                Feature::Height => vertical,
                Feature::InlineSize => true,
                _ => false,
            },
        }
    }

    /// Whether a `style()` query is in the condition.
    fn has_style(&self) -> bool {
        match self {
            Cond::Style(_) => true,
            Cond::Not(c) => c.has_style(),
            Cond::And(cs) | Cond::Or(cs) => cs.iter().any(Cond::has_style),
            Cond::Unknown
            | Cond::Bool(_)
            | Cond::Keyword(..)
            | Cond::Compare(..)
            | Cond::Scroll(_) => false,
        }
    }

    /// Whether the condition has a `scroll-state()` query.
    fn has_scroll(&self) -> bool {
        match self {
            Cond::Scroll(_) => true,
            Cond::Not(c) => c.has_scroll(),
            Cond::And(cs) | Cond::Or(cs) => cs.iter().any(Cond::has_scroll),
            _ => false,
        }
    }

    /// Whether the condition has a size feature.
    fn has_size(&self) -> bool {
        match self {
            Cond::Bool(f) | Cond::Keyword(f, _) | Cond::Compare(f, ..) => matches!(
                f,
                Feature::Width
                    | Feature::Height
                    | Feature::InlineSize
                    | Feature::BlockSize
                    | Feature::AspectRatio
                    | Feature::Orientation
            ),
            Cond::Not(c) => c.has_size(),
            Cond::And(cs) | Cond::Or(cs) => cs.iter().any(Cond::has_size),
            Cond::Unknown | Cond::Style(_) | Cond::Scroll(_) => false,
        }
    }

    /// Whether a candidate with writing mode `wm` and `state` answers every `scroll-state()`
    /// feature in the condition.
    fn scroll_ok(&self, wm: WritingMode, state: &ScrollState) -> bool {
        match self {
            Cond::Scroll(q) => {
                if matches!(q, ScrollQuery::Unknown) {
                    return false;
                }
                q.can_answer(wm, state)
            }
            Cond::Not(c) => c.scroll_ok(wm, state),
            Cond::And(cs) | Cond::Or(cs) => cs.iter().all(|c| c.scroll_ok(wm, state)),
            _ => true,
        }
    }

    /// Whether the condition is made of `style()` queries alone: only then does it select any
    /// ancestor element as its query container. A condition with a size feature selects only a
    /// container with a `container-type` other than `normal`.
    fn is_style_only(&self) -> bool {
        match self {
            Cond::Style(_) => true,
            Cond::Not(c) => c.is_style_only(),
            Cond::And(cs) | Cond::Or(cs) => cs.iter().all(Cond::is_style_only),
            Cond::Unknown
            | Cond::Bool(_)
            | Cond::Keyword(..)
            | Cond::Compare(..)
            | Cond::Scroll(_) => false,
        }
    }

    fn eval(&self, env: Env<'_>) -> Tri {
        match self {
            Cond::Unknown => Tri::Unknown,
            Cond::Bool(f) => f.boolean(env),
            Cond::Keyword(f, k) => match env {
                Env::Viewport(vp, ua) => Tri::of(f.current(vp, ua) == *k),
                Env::Container(_) if *f == Feature::Orientation => env
                    .both()
                    .map_or(Tri::Unknown, |(w, h)| Tri::of(orientation(w, h) == *k)),
                Env::Container(_) => Tri::Unknown,
            },
            Cond::Compare(f, op, o) => eval_compare(*f, *op, o, env),
            Cond::Style(q) => match env {
                Env::Container(c) => Tri::of(crate::custom::container_style_holds(
                    q, c.vars, c.reg, c.hasher,
                )),
                Env::Viewport(..) => Tri::Unknown,
            },
            Cond::Scroll(q) => match env {
                Env::Container(c) => q.eval(c),
                Env::Viewport(..) => Tri::Unknown,
            },
            Cond::Not(c) => c.eval(env).not(),
            Cond::And(cs) => cs.iter().fold(Tri::True, |a, c| a.and(c.eval(env))),
            Cond::Or(cs) => cs.iter().fold(Tri::False, |a, c| a.or(c.eval(env))),
        }
    }
}

fn eval_compare(f: Feature, op: Cmp, o: &Operand, env: Env<'_>) -> Tri {
    match (f, o) {
        (
            Feature::Width | Feature::Height | Feature::InlineSize | Feature::BlockSize,
            Operand::Env(_) | Operand::EnvMath(_),
        ) => {
            let Some(side) = env.size(f) else {
                return Tri::Unknown;
            };
            match eval_length_operand(o, env, 0) {
                Some(v) => Tri::of(op.holds(f64::from(side), v)),
                None => Tri::Unknown,
            }
        }
        (
            Feature::Width | Feature::Height | Feature::InlineSize | Feature::BlockSize,
            Operand::Dim(l),
        ) => {
            let Some(side) = env.size(f) else {
                return Tri::Unknown;
            };
            // Lengths resolve through the cascade's own unit logic (against the initial font
            // in media queries, the container's font in container queries).
            Tri::of(op.holds(f64::from(side), f64::from(l.resolve(&env.ctx()))))
        }
        (
            Feature::Width | Feature::Height | Feature::InlineSize | Feature::BlockSize,
            Operand::Calc(l),
        ) => {
            let Some(side) = env.size(f) else {
                return Tri::Unknown;
            };
            // A negative `calc()` is clamped to 0 (CSS Values 4 §10.1, range clamping).
            let v = crate::cascade::lin_px(l, &env.ctx()).max(0.0);
            Tri::of(op.holds(f64::from(side), f64::from(v)))
        }
        (Feature::AspectRatio, Operand::Ratio(n, d)) => {
            // w/h against n/d by cross-multiplication, so a zero part needs no special case
            // (both sides are positive here).
            let Some((w, h)) = env.both() else {
                return Tri::Unknown;
            };
            let (w, h) = (f64::from(w), f64::from(h));
            if (*n == 0.0 && *d == 0.0) || w <= 0.0 || h <= 0.0 {
                return Tri::Unknown;
            }
            Tri::of(op.holds(w * *d, *n * h))
        }
        (Feature::Color | Feature::ColorIndex | Feature::Monochrome, Operand::Int(n)) => {
            match env {
                Env::Viewport(vp, _) => Tri::of(op.holds(f.number(vp), *n)),
                Env::Container(_) => Tri::Unknown,
            }
        }
        (Feature::Resolution, Operand::Res(r)) => match env {
            Env::Viewport(vp, _) => Tri::of(op.holds(dppx(vp), *r)),
            Env::Container(_) => Tri::Unknown,
        },
        _ => Tri::Unknown,
    }
}

/// The px a length operand stands for: a length, a `calc()` (clamped to 0), or `env()`.
/// `None` when undefined or negative (an invalid media value).
fn eval_env_length(e: &EnvOperand, env: Env<'_>, depth: usize) -> Option<f64> {
    if depth > MAX_ENV_DEPTH {
        return None;
    }
    if let Some(v) = env.env_var(&e.name, e.indices) {
        let v = f64::from(v);
        return (v.is_finite() && v >= 0.0).then_some(v);
    }
    match &e.fallback {
        EnvFallback::Operand(Some(f)) => eval_length_operand(f, env, depth + 1),
        EnvFallback::Operand(None) | EnvFallback::None => None,
    }
}

/// A fallback is a slice of the prelude, visited only when the name is
/// unknown. Each call consumes its full input span and emits at most that
/// many tokens, so the existing prelude and nesting limits still apply.
fn expand_env(mut t: &[Token], env: Env<'_>, depth: usize, out: &mut Vec<Token>) -> Option<()> {
    while let Some(tok) = t.first() {
        if matches!(tok, Token::Function(n) if n.eq_ignore_ascii_case("env")) {
            if depth >= MAX_ENV_DEPTH {
                return None;
            }
            let (name, indices, fallback, end) = crate::env::parse_env_call(t)?;
            if let Some(px) = env.env_var(&name, indices) {
                out.push(crate::env::px_token(px));
            } else {
                expand_env(fallback?, env, depth + 1, out)?;
            }
            t = &t[end..];
        } else {
            out.push(tok.clone());
            t = &t[1..];
        }
    }
    Some(())
}

fn eval_length_operand(o: &Operand, env: Env<'_>, depth: usize) -> Option<f64> {
    match o {
        Operand::Dim(l) => {
            let v = f64::from(l.resolve(&env.ctx()));
            (v.is_finite() && v >= 0.0).then_some(v)
        }
        Operand::Calc(l) => {
            let v = f64::from(crate::cascade::lin_px(l, &env.ctx()).max(0.0));
            v.is_finite().then_some(v)
        }
        Operand::Env(e) => eval_env_length(e, env, depth),
        Operand::EnvMath(t) => {
            let mut expanded = Vec::with_capacity(t.len());
            expand_env(t, env, depth, &mut expanded)?;
            let CalcValue::Dim(c) = parse_math(&expanded)? else {
                return None;
            };
            if !c.is_plain() || c.has_percent() {
                return None;
            }
            eval_length_operand(&Operand::Calc(c.value), env, depth)
        }
        _ => None,
    }
}

/// One query of a list.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
enum Query {
    /// Malformed: always false (`not all`).
    NotAll,
    Q {
        negate: bool,
        /// `None` when the query is a bare condition.
        type_matches: Option<bool>,
        cond: Option<Cond>,
    },
}

impl Query {
    fn matches(&self, vp: Viewport, ua: &Environment) -> bool {
        let env = Env::Viewport(vp, *ua);
        match self {
            Query::NotAll => false,
            Query::Q {
                negate,
                type_matches,
                cond,
            } => {
                let t = type_matches.map_or(Tri::True, Tri::of);
                let c = cond.as_ref().map_or(Tri::True, |c| c.eval(env));
                let r = t.and(c);
                (if *negate { r.not() } else { r }) == Tri::True
            }
        }
    }
}

/// A parsed media query list; the empty list matches everything.
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct MediaQueryList {
    queries: Vec<Query>,
}

impl MediaQueryList {
    pub(crate) fn is_empty(&self) -> bool {
        self.queries.is_empty()
    }

    /// A list that never matches (`not all`).
    pub(crate) fn never() -> MediaQueryList {
        MediaQueryList {
            queries: vec![Query::NotAll],
        }
    }

    pub(crate) fn matches(&self, vp: Viewport) -> bool {
        self.matches_with_env(vp, &Environment::default())
    }

    /// Whether the list matches `vp` with the environment variables `ua` (`env()`).
    pub(crate) fn matches_with_env(&self, vp: Viewport, ua: &Environment) -> bool {
        self.queries.is_empty() || self.queries.iter().any(|q| q.matches(vp, ua))
    }
}

/// Parses an `@media` prelude (any tokens, whitespace included). Returns an error message
/// when the list exceeds the caps; malformed individual queries become `not all`.
pub(crate) fn parse_media_query_list(prelude: &[Token]) -> Result<MediaQueryList, String> {
    parse_list_for(prelude, "screen")
}
// Use the very same grammar and quotas as the cascade. Keep positions
// and duplicates in the input, replacing each invalid query separately.
pub(crate) fn cssom_queries(source: &str) -> Option<Vec<String>> {
    if source.len() > crate::MAX_RULE_LIST_BYTES {
        return None;
    }
    let tokens = crate::tokenizer::tokenize(source);
    if tokens.iter().all(|t| *t == Token::Whitespace) {
        return Some(Vec::new());
    }
    let list = parse_media_query_list(&tokens).ok()?;
    let parts = crate::InlineStyle::value_parts(source, false, MAX_QUERIES_PER_LIST)?;
    if parts.len() != list.queries.len() {
        return None;
    }
    let mut result = Vec::with_capacity(parts.len());
    let mut bytes = 0;
    for (part, q) in parts.into_iter().zip(list.queries) {
        let text = match q {
            Query::NotAll => "not all".into(),
            // General-enclosed terms are preserved, including case and
            // punctuation inside an unfamiliar function. A malformed
            // value must never swallow the surrounding group.
            Query::Q {
                cond: Some(Cond::Unknown),
                ..
            } => {
                let t = crate::tokenizer::tokenize(&part);
                if t.iter().any(|t| {
                    matches!(
                        t,
                        Token::BadUrl
                            | Token::BadString
                            | Token::LBrace
                            | Token::RBrace
                            | Token::Semicolon
                    )
                }) || !crate::rule_text::is_ended(&part)
                {
                    "not all".into()
                } else {
                    part
                }
            }
            _ => {
                let text = crate::cssom_prelude(&format!("@media {part}"))?;
                text.strip_prefix("@media ")?.to_owned()
            }
        };
        bytes += text.len() + if result.is_empty() { 0 } else { 2 };
        if bytes > crate::MAX_RULE_LIST_BYTES {
            return None;
        }
        result.push(text);
    }
    Some(result)
}

#[cfg(test)]
mod cssom_tests {
    use super::*;
    #[test]
    fn list_preserves_positions_and_uses_the_screen_query_limits() {
        let q =
            cssom_queries("screen, bad$, (width>=10PX), SCREEN, foo(x,y),, (aspect-ratio:16/9)")
                .unwrap();
        assert_eq!(
            q,
            [
                "screen",
                "not all",
                "(width >= 10px)",
                "screen",
                "foo(x,y)",
                "not all",
                "(aspect-ratio: 16 / 9)"
            ]
        );
        assert_eq!(cssom_queries(&q.join(", ")).unwrap(), q);
        assert!(cssom_queries("/**/ ").unwrap().is_empty());
        assert!(cssom_queries(&"a,".repeat(MAX_QUERIES_PER_LIST)).is_none());
        assert!(cssom_queries(&"a ".repeat(MAX_PRELUDE_TOKENS)).is_none());
        assert_eq!(cssom_queries("foo(x").unwrap(), ["foo(x)"]);
    }
}

pub(crate) fn parse_list_for(prelude: &[Token], medium: &str) -> Result<MediaQueryList, String> {
    if prelude.len() > MAX_PRELUDE_TOKENS {
        return Err(format!(
            "@media rule dropped: prelude longer than {MAX_PRELUDE_TOKENS} tokens"
        ));
    }
    let toks: Vec<Token> = prelude
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    if toks.is_empty() {
        return Ok(MediaQueryList::default());
    }
    // Split on top-level commas.
    let mut parts: Vec<&[Token]> = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < toks.len() {
        match &toks[i] {
            Token::Comma => {
                parts.push(&toks[start..i]);
                i += 1;
                start = i;
            }
            Token::LParen | Token::LBracket | Token::LBrace | Token::Function(_) => {
                i = skip_block(&toks, i).0;
            }
            _ => i += 1,
        }
    }
    parts.push(&toks[start..]);
    if parts.len() > MAX_QUERIES_PER_LIST {
        return Err(format!(
            "@media rule dropped: more than {MAX_QUERIES_PER_LIST} queries in the list"
        ));
    }
    Ok(MediaQueryList {
        queries: parts
            .into_iter()
            .map(|p| parse_query(p, medium).unwrap_or(Query::NotAll))
            .collect(),
    })
}

/// A parsed `@container` prelude: the optional container name and the condition.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContainerQuery {
    /// `<container-name>`: only containers with this name qualify.
    pub name: Option<Arc<str>>,
    cond: Cond,
    pub inline_only: [bool; 2],
    /// The condition has no size feature: `style()` queries then select the nearest ancestor
    /// element, also one with `container-type: normal`.
    pub style_only: bool,
    /// The condition has a `style()` query: it depends on the custom properties of the container.
    pub has_style: bool,
    /// The condition has a size feature: only size containers can answer it.
    pub has_size: bool,
    /// The condition has a `scroll-state()` query: only `scroll-state` containers can answer it.
    pub has_scroll: bool,
}

impl ContainerQuery {
    /// Whether the condition is true for the container `env` (unknown counts as false).
    pub(crate) fn matches(&self, env: ContainerEnv<'_>) -> bool {
        self.cond.eval(Env::Container(env)) == Tri::True
    }
    /// Whether a candidate with writing mode `wm` and scroll `state` can answer every
    /// `scroll-state()` feature of the condition.
    pub(crate) fn scroll_axes_ok(&self, wm: WritingMode, state: &ScrollState) -> bool {
        self.cond.scroll_ok(wm, state)
    }
}

/// Longest container name, in bytes.
pub(crate) const MAX_CONTAINER_NAME_BYTES: usize = 256;

/// Parses an `@container` prelude, `[<container-name>]? <container-condition>` (CSS Containment
/// 3 §5.1). The condition is a media-condition of size features, so `and` / `or` / `not`, nesting
/// and the range syntax work as in `@media`; `style()` parses the `<style-query>` grammar of
/// `if()` and the other functions (`scroll-state()` and unknown ones) are general-enclosed
/// (unknown, so false). A malformed prelude (no condition, a reserved name, mixed `and`/`or`)
/// is an error and the whole rule is dropped.
pub(crate) fn parse_container_prelude(prelude: &[Token]) -> Result<ContainerQuery, String> {
    if prelude.len() > MAX_PRELUDE_TOKENS {
        return Err(format!(
            "@container rule dropped: prelude longer than {MAX_PRELUDE_TOKENS} tokens"
        ));
    }
    let toks: Vec<Token> = prelude
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    let bad = |why: &str| format!("@container rule dropped: {why}");
    let mut name = None;
    let mut rest: &[Token] = &toks;
    if let Some(Token::Ident(n)) = toks.first()
        && !n.eq_ignore_ascii_case("not")
    {
        // A <custom-ident>: not a CSS-wide keyword, `none` or a condition keyword.
        if is_reserved_container_name(n) || n.len() > MAX_CONTAINER_NAME_BYTES {
            return Err(bad("invalid container name"));
        }
        name = Some(Arc::from(n.as_str()));
        rest = &toks[1..];
    }
    if rest.is_empty() {
        return Err(bad("no condition"));
    }
    match parse_condition(rest, 0, true, true) {
        Some(cond) => Ok(ContainerQuery {
            name,
            inline_only: [cond.inline_only(false), cond.inline_only(true)],
            style_only: cond.is_style_only(),
            has_style: cond.has_style(),
            has_size: cond.has_size(),
            has_scroll: cond.has_scroll(),
            cond,
        }),
        None => Err(bad("invalid condition")),
    }
}

/// Words that are not a `<custom-ident>` for `container-name` and `@container`.
pub(crate) fn is_reserved_container_name(n: &str) -> bool {
    matches!(
        n.to_ascii_lowercase().as_str(),
        "none"
            | "and"
            | "or"
            | "not"
            | "initial"
            | "inherit"
            | "unset"
            | "revert"
            | "revert-layer"
            | "default"
    )
}

fn ident_lc(t: &Token) -> Option<String> {
    match t {
        Token::Ident(s) => Some(s.to_ascii_lowercase()),
        _ => None,
    }
}

fn opens_condition(toks: &[Token]) -> bool {
    let paren = |t: Option<&Token>| matches!(t, Some(Token::LParen | Token::Function(_)));
    paren(toks.first())
        || (toks.first().and_then(ident_lc).as_deref() == Some("not") && paren(toks.get(1)))
}

fn parse_query(toks: &[Token], medium: &str) -> Option<Query> {
    if opens_condition(toks) {
        return Some(Query::Q {
            negate: false,
            type_matches: None,
            cond: Some(parse_condition(toks, 0, true, false)?),
        });
    }
    let mut i = 0;
    let mut negate = false;
    match ident_lc(toks.first()?).as_deref() {
        Some("not") => {
            negate = true;
            i = 1;
        }
        // `only` hides the query from legacy browsers; it changes nothing here.
        Some("only") => i = 1,
        _ => {}
    }
    let ty = ident_lc(toks.get(i)?)?;
    if matches!(ty.as_str(), "not" | "only" | "and" | "or") {
        return None;
    }
    i += 1;
    let cond = if i == toks.len() {
        None
    } else {
        if ident_lc(&toks[i]).as_deref() != Some("and") {
            return None;
        }
        // After `and`: a condition without `or` / `not` at its top level.
        Some(parse_condition(&toks[i + 1..], 0, false, false)?)
    };
    Some(Query::Q {
        negate,
        type_matches: Some(ty == "all" || ty == medium),
        cond,
    })
}

/// `<media-condition>`: `not <in-parens>`, or `<in-parens>` joined by one kind of `and`/`or`
/// (`allow_or` false forbids `or` and `not`, as after a media type).
fn parse_condition(toks: &[Token], depth: usize, allow_or: bool, container: bool) -> Option<Cond> {
    if depth > MAX_CONDITION_DEPTH {
        return None;
    }
    if ident_lc(toks.first()?).as_deref() == Some("not") {
        if !allow_or {
            return None;
        }
        let (c, n) = parse_in_parens(&toks[1..], depth, container)?;
        return (n == toks.len() - 1).then(|| Cond::Not(Box::new(c)));
    }
    let (first, mut i) = parse_in_parens(toks, depth, container)?;
    if i == toks.len() {
        return Some(first);
    }
    let op = ident_lc(&toks[i])?;
    if !(op == "and" || (op == "or" && allow_or)) {
        return None;
    }
    let mut items = vec![first];
    while i < toks.len() {
        if ident_lc(&toks[i])? != op {
            return None;
        }
        let (c, n) = parse_in_parens(&toks[i + 1..], depth, container)?;
        items.push(c);
        i += 1 + n;
    }
    Some(if op == "and" {
        Cond::And(items)
    } else {
        Cond::Or(items)
    })
}

/// Parses one `( ... )` or general-enclosed function at the start of `toks`; returns it and
/// the number of tokens consumed. In a `@container` prelude `style()` is a `<style-query>`
/// (unknown when malformed); elsewhere functions are general-enclosed.
fn parse_in_parens(toks: &[Token], depth: usize, container: bool) -> Option<(Cond, usize)> {
    let first = toks.first()?;
    if !matches!(first, Token::LParen | Token::Function(_)) {
        return None;
    }
    let (end, closed) = skip_block(toks, 0);
    if !closed {
        return None;
    }
    if let Token::Function(name) = first {
        if container && name.eq_ignore_ascii_case("style") {
            let inner = &toks[1..end - 1];
            let c =
                crate::custom::parse_style_query(inner, depth).map_or(Cond::Unknown, Cond::Style);
            return Some((c, end));
        }
        if container && name.eq_ignore_ascii_case("scroll-state") {
            let inner = &toks[1..end - 1];
            let c = parse_scroll_state_query(inner, depth).map_or(Cond::Unknown, Cond::Scroll);
            return Some((c, end));
        }
        return Some((Cond::Unknown, end));
    }
    let inner = &toks[1..end - 1];
    let c = if opens_condition(inner) {
        parse_condition(inner, depth + 1, true, container)?
    } else {
        parse_feature(inner).unwrap_or(Cond::Unknown)
    };
    Some((c, end))
}

/// Parses the inside of `scroll-state( ... )` (CSS Conditional Rules 5 §6.3). `None` when empty
/// or unbalanced; malformed or unsupported features become [`ScrollQuery::Unknown`].
fn parse_scroll_state_query(toks: &[Token], depth: usize) -> Option<ScrollQuery> {
    let t: Vec<Token> = toks
        .iter()
        .filter(|t| **t != Token::Whitespace)
        .cloned()
        .collect();
    if t.is_empty() {
        return None;
    }
    parse_scroll_expr(&t, depth)
}

fn parse_scroll_expr(toks: &[Token], depth: usize) -> Option<ScrollQuery> {
    if depth > MAX_CONDITION_DEPTH || toks.is_empty() {
        return None;
    }
    if ident_lc(toks.first()?).as_deref() == Some("not") {
        let (c, n) = parse_scroll_primary(toks, 1, depth)?;
        return (n == toks.len()).then(|| ScrollQuery::Not(Box::new(c)));
    }
    let (first, mut i) = parse_scroll_primary(toks, 0, depth)?;
    if i == toks.len() {
        return Some(first);
    }
    let is_and = match ident_lc(toks.get(i)?).as_deref() {
        Some("and") => true,
        Some("or") => false,
        _ => return None,
    };
    let mut items = vec![first];
    while i < toks.len() {
        let op = ident_lc(toks.get(i)?)?;
        if op != if is_and { "and" } else { "or" } {
            return None;
        }
        let (c, n) = parse_scroll_primary(toks, i + 1, depth)?;
        items.push(c);
        i = n;
    }
    Some(if is_and {
        ScrollQuery::And(items)
    } else {
        ScrollQuery::Or(items)
    })
}

/// Parses one `<scroll-state-in-parens>` from `toks` at `i`; returns it and the next index.
fn parse_scroll_primary(toks: &[Token], i: usize, depth: usize) -> Option<(ScrollQuery, usize)> {
    let tok = toks.get(i)?;
    match tok {
        Token::LParen => {
            let (end, closed) = skip_block(&toks[i..], 0);
            if !closed || end < 2 {
                return None;
            }
            let end = i + end;
            let inner = &toks[i + 1..end - 1];
            if inner.is_empty() {
                return Some((ScrollQuery::Unknown, end));
            }
            let nested = match inner.first() {
                Some(Token::LParen | Token::Function(_)) => true,
                Some(Token::Ident(s)) => s.eq_ignore_ascii_case("not"),
                _ => false,
            };
            let q = if nested {
                parse_scroll_expr(inner, depth + 1)?
            } else {
                parse_scroll_feature(inner)
            };
            Some((q, end))
        }
        Token::Function(_) => {
            let (end, closed) = skip_block(&toks[i..], 0);
            if !closed {
                return None;
            }
            Some((ScrollQuery::Unknown, i + end))
        }
        _ => Some((parse_scroll_feature(&toks[i..]), toks.len())),
    }
}

/// Whether a physical or logical direction bit set `s` matches the direction `value` under
/// the query container's writing mode and direction.
fn direction_matches(s: u8, value: &ScrollableValue, env: ContainerEnv<'_>) -> bool {
    let top = ScrollState::EDGE_TOP;
    let right = ScrollState::EDGE_RIGHT;
    let bottom = ScrollState::EDGE_BOTTOM;
    let left = ScrollState::EDGE_LEFT;
    match value {
        ScrollableValue::None => false,
        ScrollableValue::Top => s & top != 0,
        ScrollableValue::Right => s & right != 0,
        ScrollableValue::Bottom => s & bottom != 0,
        ScrollableValue::Left => s & left != 0,
        ScrollableValue::BlockStart => s & physical_edge(ScrollEdge::BlockStart, env) != 0,
        ScrollableValue::BlockEnd => s & physical_edge(ScrollEdge::BlockEnd, env) != 0,
        ScrollableValue::InlineStart => s & physical_edge(ScrollEdge::InlineStart, env) != 0,
        ScrollableValue::InlineEnd => s & physical_edge(ScrollEdge::InlineEnd, env) != 0,
        ScrollableValue::X => s & (left | right) != 0,
        ScrollableValue::Y => s & (top | bottom) != 0,
        ScrollableValue::Block => {
            if env.wm.is_vertical() {
                s & (left | right) != 0
            } else {
                s & (top | bottom) != 0
            }
        }
        ScrollableValue::Inline => {
            if env.wm.is_vertical() {
                s & (top | bottom) != 0
            } else {
                s & (left | right) != 0
            }
        }
    }
}

/// Parses a direction keyword of `scrollable` or `scrolled`.
fn parse_direction_value(v: &str) -> Option<ScrollableValue> {
    Some(match v {
        "none" => ScrollableValue::None,
        "top" => ScrollableValue::Top,
        "right" => ScrollableValue::Right,
        "bottom" => ScrollableValue::Bottom,
        "left" => ScrollableValue::Left,
        "block-start" => ScrollableValue::BlockStart,
        "inline-start" => ScrollableValue::InlineStart,
        "block-end" => ScrollableValue::BlockEnd,
        "inline-end" => ScrollableValue::InlineEnd,
        "x" => ScrollableValue::X,
        "y" => ScrollableValue::Y,
        "block" => ScrollableValue::Block,
        "inline" => ScrollableValue::Inline,
        _ => return None,
    })
}

fn parse_scroll_feature(toks: &[Token]) -> ScrollQuery {
    let t: Vec<&Token> = toks.iter().filter(|t| **t != Token::Whitespace).collect();
    let kw_value = |t: &[&Token]| match t {
        [Token::Ident(name)] => Some((name.to_ascii_lowercase(), None)),
        [Token::Ident(name), Token::Colon, Token::Ident(v)] => {
            Some((name.to_ascii_lowercase(), Some(v.to_ascii_lowercase())))
        }
        _ => None,
    };
    let Some((name, value)) = kw_value(&t) else {
        return ScrollQuery::Unknown;
    };
    match (name.as_str(), value.as_deref()) {
        ("stuck", None) => ScrollQuery::Stuck(None),
        ("stuck", Some(v)) => {
            let e = match v {
                "none" => ScrollEdge::None,
                "top" => ScrollEdge::Top,
                "right" => ScrollEdge::Right,
                "bottom" => ScrollEdge::Bottom,
                "left" => ScrollEdge::Left,
                "block-start" => ScrollEdge::BlockStart,
                "inline-start" => ScrollEdge::InlineStart,
                "block-end" => ScrollEdge::BlockEnd,
                "inline-end" => ScrollEdge::InlineEnd,
                _ => return ScrollQuery::Unknown,
            };
            ScrollQuery::Stuck(Some(e))
        }
        ("snapped", None) => ScrollQuery::Snapped(None),
        ("snapped", Some(v)) => {
            let a = match v {
                "none" => SnappedAxis::None,
                "x" => SnappedAxis::X,
                "y" => SnappedAxis::Y,
                "block" => SnappedAxis::Block,
                "inline" => SnappedAxis::Inline,
                "both" => SnappedAxis::Both,
                _ => return ScrollQuery::Unknown,
            };
            ScrollQuery::Snapped(Some(a))
        }
        ("scrollable", None) => ScrollQuery::Scrollable(None),
        ("scrollable", Some(v)) => match parse_direction_value(v) {
            Some(e) => ScrollQuery::Scrollable(Some(e)),
            None => ScrollQuery::Unknown,
        },
        ("scrolled", None) => ScrollQuery::Scrolled(None),
        ("scrolled", Some(v)) => match parse_direction_value(v) {
            Some(e) => ScrollQuery::Scrolled(Some(e)),
            None => ScrollQuery::Unknown,
        },
        _ => ScrollQuery::Unknown,
    }
}

fn parse_operand(feature: Feature, t: &[Token]) -> Option<Operand> {
    parse_operand_at(feature, t, 0)
}

/// [`parse_operand`] with the `env()` fallback nesting depth `depth`.
fn parse_operand_at(feature: Feature, t: &[Token], depth: usize) -> Option<Operand> {
    match feature {
        Feature::Width | Feature::Height | Feature::InlineSize | Feature::BlockSize => {
            if matches!(t.first(), Some(Token::Function(n)) if n.eq_ignore_ascii_case("env")) {
                return parse_env_operand(feature, t, depth);
            }
            match t {
                [Token::Function(_), ..]
                    if t.iter().any(
                        |tok| matches!(tok, Token::Function(n) if n.eq_ignore_ascii_case("env")),
                    ) =>
                {
                    Some(Operand::EnvMath(t.into()))
                }
                [Token::Function(_), ..] => match parse_math(t)? {
                    CalcValue::Dim(c) if c.is_plain() && !c.has_percent() => {
                        Some(Operand::Calc(c.value))
                    }
                    _ => None,
                },
                [tok] => parse_length(tok).map(Operand::Dim),
                _ => None,
            }
        }
        Feature::AspectRatio => {
            let num = |t: &Token| match t {
                Token::Number { value, .. } if *value >= 0.0 && value.is_finite() => Some(*value),
                _ => None,
            };
            match t {
                [n] => Some(Operand::Ratio(num(n)?, 1.0)),
                [a, Token::Delim('/'), b] => Some(Operand::Ratio(num(a)?, num(b)?)),
                _ => None,
            }
        }
        Feature::Color | Feature::ColorIndex | Feature::Monochrome => match t {
            [Token::Number { value, is_int }] if *is_int && *value >= 0.0 => {
                Some(Operand::Int(*value))
            }
            _ => None,
        },
        Feature::Resolution => match t {
            [Token::Ident(k)] if k.eq_ignore_ascii_case("infinite") => {
                Some(Operand::Res(f64::INFINITY))
            }
            [Token::Dimension { value, unit, .. }] if *value >= 0.0 && value.is_finite() => {
                let per = match unit.to_ascii_lowercase().as_str() {
                    "dppx" | "x" => 1.0,
                    "dpi" => 1.0 / 96.0,
                    "dpcm" => 2.54 / 96.0,
                    _ => return None,
                };
                Some(Operand::Res(*value * per))
            }
            _ => None,
        },
        _ => None,
    }
}

/// `env( <custom-ident> <integer>* [, <fallback>]? )` as a size-feature value. The fallback
/// is parsed as one more length operand (an `env()`, length or `calc()`); a malformed one
/// only makes the `env()` invalid when it is used. Nesting deeper than [`MAX_ENV_DEPTH`] is
/// invalid.
fn parse_env_operand(feature: Feature, t: &[Token], depth: usize) -> Option<Operand> {
    if depth >= MAX_ENV_DEPTH {
        return None;
    }
    let (name, indices, fallback, end) = crate::env::parse_env_call(t)?;
    if end != t.len() {
        return None;
    }
    let fallback = match fallback {
        None => EnvFallback::None,
        Some(f) => EnvFallback::Operand(parse_operand_at(feature, f, depth + 1).map(Box::new)),
    };
    Some(Operand::Env(Box::new(EnvOperand {
        name,
        indices,
        fallback,
    })))
}

fn cmp_of(toks: &[Token], i: usize) -> Option<(Cmp, usize)> {
    let eq_next = matches!(toks.get(i + 1), Some(Token::Delim('=')));
    match toks.get(i)? {
        Token::Delim('<') => Some(if eq_next { (Cmp::Le, 2) } else { (Cmp::Lt, 1) }),
        Token::Delim('>') => Some(if eq_next { (Cmp::Ge, 2) } else { (Cmp::Gt, 1) }),
        Token::Delim('=') => Some((Cmp::Eq, 1)),
        _ => None,
    }
}

/// The inside of `( ... )` as a feature test; `None` when it is not a valid one (the caller
/// then treats it as unknown).
fn parse_feature(inner: &[Token]) -> Option<Cond> {
    if let [Token::Ident(n)] = inner {
        return Some(Cond::Bool(Feature::from_name(&n.to_ascii_lowercase())?));
    }
    if let (Some(Token::Ident(n)), Some(Token::Colon)) = (inner.first(), inner.get(1)) {
        return parse_plain(&n.to_ascii_lowercase(), &inner[2..]);
    }
    parse_range(inner)
}

fn parse_plain(name: &str, value: &[Token]) -> Option<Cond> {
    let (base, op) = if let Some(b) = name.strip_prefix("min-") {
        (b, Cmp::Ge)
    } else if let Some(b) = name.strip_prefix("max-") {
        (b, Cmp::Le)
    } else {
        (name, Cmp::Eq)
    };
    let f = Feature::from_name(base)?;
    if f.is_range() {
        let o = parse_operand(f, value)?;
        if matches!(o, Operand::Dim(l) if l.is_negative()) {
            return None;
        }
        return Some(Cond::Compare(f, op, o));
    }
    if op != Cmp::Eq {
        return None;
    }
    let [Token::Ident(k)] = value else {
        return None;
    };
    let k = k.to_ascii_lowercase();
    let kw = f.keywords().iter().find(|w| **w == k)?;
    Some(Cond::Keyword(f, kw))
}

fn parse_range(inner: &[Token]) -> Option<Cond> {
    // Split into operand slices and comparison operators.
    let mut operands: Vec<&[Token]> = Vec::new();
    let mut ops: Vec<Cmp> = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < inner.len() {
        if let Some((c, n)) = cmp_of(inner, i) {
            operands.push(&inner[start..i]);
            ops.push(c);
            i += n;
            start = i;
        } else {
            i += 1;
        }
    }
    operands.push(&inner[start..]);
    if operands.iter().any(|o| o.is_empty()) {
        return None;
    }
    let name = |o: &[Token]| match o {
        [Token::Ident(n)] => Feature::from_name(&n.to_ascii_lowercase()).filter(|f| f.is_range()),
        _ => None,
    };
    match (operands.as_slice(), ops.as_slice()) {
        ([a, b], [op]) => {
            if let Some(f) = name(a) {
                Some(Cond::Compare(f, *op, parse_operand(f, b)?))
            } else {
                let f = name(b)?;
                Some(Cond::Compare(f, op.flip(), parse_operand(f, a)?))
            }
        }
        ([a, m, b], [o1, o2]) => {
            let f = name(m)?;
            let lt = |c: &Cmp| matches!(c, Cmp::Lt | Cmp::Le);
            let gt = |c: &Cmp| matches!(c, Cmp::Gt | Cmp::Ge);
            if !((lt(o1) && lt(o2)) || (gt(o1) && gt(o2))) {
                return None;
            }
            // `a o1 f o2 b` reads `f flip(o1) a` and `f o2 b`.
            Some(Cond::And(vec![
                Cond::Compare(f, o1.flip(), parse_operand(f, a)?),
                Cond::Compare(f, *o2, parse_operand(f, b)?),
            ]))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::tokenize;

    fn vp(w: f32, h: f32) -> Viewport {
        Viewport {
            width: w,
            height: h,
            device_pixel_ratio: 1.0,
        }
    }

    fn m(q: &str, v: Viewport) -> bool {
        parse_media_query_list(&tokenize(q)).is_ok_and(|l| l.matches(v))
    }

    fn me(q: &str, vp: Viewport, env: &Environment) -> bool {
        parse_media_query_list(&tokenize(q)).is_ok_and(|l| l.matches_with_env(vp, env))
    }

    fn d() -> Viewport {
        vp(800.0, 600.0)
    }

    #[test]
    fn types() {
        assert!(m("", d()));
        assert!(m("all", d()));
        assert!(m("screen", d()));
        assert!(m("SCREEN", d()));
        assert!(!m("print", d()));
        assert!(!m("tv", d()));
        assert!(!m("bogus", d()));
        assert!(m("only screen", d()));
        assert!(!m("only print", d()));
        assert!(!m("not screen", d()));
        assert!(m("not print", d()));
        assert!(m("not all and (width: 1px)", d()));
    }

    #[test]
    fn min_max_and_plain() {
        assert!(m("(min-width: 800px)", d()));
        assert!(!m("(min-width: 801px)", d()));
        assert!(m("(max-width: 800px)", d()));
        assert!(!m("(max-width: 799px)", d()));
        assert!(m("(width: 800px)", d()));
        assert!(!m("(width: 700px)", d()));
        assert!(m("(min-height: 600px) and (max-height: 600px)", d()));
        assert!(m("screen and (min-width: 50em)", d()));
        assert!(!m("screen and (min-width: 51em)", d()));
        assert!(m("(min-width: 50rem)", d()));
        assert!(m("(width: 100vw)", d()));
        assert!(m("(height: 100vh)", d()));
        assert!(m("(min-width: 0)", d()));
        assert!(!m("(min-width: -5px)", d()));
        assert!(!m("(min-width: 800)", d()));
    }

    #[test]
    fn range_syntax() {
        assert!(m("(width >= 600px)", d()));
        assert!(!m("(width > 800px)", d()));
        assert!(m("(width <= 800px)", d()));
        assert!(!m("(width < 800px)", d()));
        assert!(m("(width = 800px)", d()));
        assert!(m("(400px <= width <= 800px)", d()));
        assert!(!m("(400px <= width < 800px)", d()));
        assert!(m("(400px < width < 900px)", d()));
        assert!(m("(900px > width > 400px)", d()));
        assert!(m("(600px < width)", d()));
        assert!(!m("(900px < width)", d()));
        assert!(m("(height >= 50vh)", d()));
        // mixed directions, missing operands and unknown names are never true
        assert!(!m("(400px < width > 100px)", d()));
        assert!(!m("(400px < 500px)", d()));
        assert!(!m("(width >=)", d()));
        assert!(!m("(width = = 5px)", d()));
        assert!(!m("(grid > 1)", d()));
    }

    #[test]
    fn orientation_and_aspect_ratio() {
        assert!(m("(orientation: landscape)", d()));
        assert!(!m("(orientation: portrait)", d()));
        assert!(m("(orientation: portrait)", vp(400.0, 400.0)));
        assert!(m("(orientation: portrait)", vp(300.0, 600.0)));
        assert!(m("(aspect-ratio: 4/3)", d()));
        assert!(m("(aspect-ratio: 4 / 3)", d()));
        assert!(!m("(aspect-ratio: 16/9)", d()));
        assert!(m("(min-aspect-ratio: 1/1)", d()));
        assert!(m("(max-aspect-ratio: 16/9)", d()));
        assert!(!m("(max-aspect-ratio: 1/1)", d()));
        assert!(m("(aspect-ratio >= 1)", d()));
        assert!(m("(1 < aspect-ratio < 2)", d()));
        assert!(!m("(aspect-ratio: 0/0)", d()));
        assert!(!m("(min-aspect-ratio: 1/0)", d()));
        assert!(!m("(orientation: sideways)", d()));
        assert!(!m("(min-orientation: portrait)", d()));
    }

    #[test]
    fn desktop_display_features() {
        for (feature, values, current, boolean) in [
            ("update", &["none", "slow", "fast"][..], "fast", true),
            (
                "display-mode",
                &[
                    "browser",
                    "fullscreen",
                    "standalone",
                    "minimal-ui",
                    "picture-in-picture",
                    "window-controls-overlay",
                ][..],
                "browser",
                true,
            ),
            (
                "prefers-reduced-transparency",
                &["no-preference", "reduce"][..],
                "no-preference",
                false,
            ),
        ] {
            assert_eq!(m(&format!("({feature})"), d()), boolean);
            assert_eq!(m(&format!("not ({feature})"), d()), !boolean);
            for v in values {
                let q = format!("({feature}: {v})");
                assert_eq!(m(&q, d()), *v == current, "{q}");
                assert_eq!(m(&format!("not {q}"), d()), *v != current, "{q}");
            }
            // Unknown values and non-discrete forms are unknown (false), even negated.
            assert!(!m(&format!("({feature}: bogus)"), d()));
            assert!(!m(&format!("not ({feature}: bogus)"), d()));
            assert!(!m(&format!("({feature}: {current} {current})"), d()));
            assert!(!m(&format!("(min-{feature}: {current})"), d()));
            assert!(!m(&format!("(max-{feature}: {current})"), d()));
            assert!(!m(&format!("({feature} >= 1)"), d()));
        }
        assert!(m("(UPDATE: FAST)", d()));
        assert!(m("not (display-mode: standalone)", d()));
        assert!(m("(prefers-reduced-transparency: no-preference)", d()));
    }

    #[test]
    fn scripting_media_feature_follows_the_environment() {
        let off = Environment::default();
        let on = Environment {
            scripting: true,
            ..Environment::default()
        };
        for (env, current, boolean) in [(&off, "none", false), (&on, "enabled", true)] {
            assert_eq!(me("(scripting)", d(), env), boolean);
            assert_eq!(me("not (scripting)", d(), env), !boolean);
            for v in ["none", "initial-only", "enabled"] {
                let q = format!("(scripting: {v})");
                assert_eq!(me(&q, d(), env), v == current, "{q}");
                assert_eq!(me(&format!("not {q}"), d(), env), v != current, "{q}");
            }
            assert!(!me("(scripting: bogus)", d(), env));
            assert!(!me("not (scripting: bogus)", d(), env));
            assert!(!me("(scripting: enabled none)", d(), env));
            assert!(!me("(min-scripting: none)", d(), env));
            assert!(!me("(scripting >= 1)", d(), env));
            assert_eq!(
                me("screen and (scripting: none)", d(), env),
                current == "none"
            );
        }
        assert!(me("(SCRIPTING: ENABLED)", d(), &on));
        assert!(!me("(scripting: enabled)", d(), &off));
        // Container conditions know no scripting feature: unknown, even negated.
        let cenv = cenv(Some(400.0), Some(200.0));
        assert!(!c("(scripting: enabled)", cenv));
        assert!(!c("not (scripting: enabled)", cenv));
    }

    #[test]
    fn user_preferences() {
        assert!(m("(prefers-color-scheme: light)", d()));
        assert!(!m("(prefers-color-scheme: dark)", d()));
        assert!(m("(prefers-reduced-motion: no-preference)", d()));
        assert!(!m("(prefers-reduced-motion: reduce)", d()));
        assert!(m("(hover: hover)", d()));
        assert!(!m("(hover: none)", d()));
        assert!(m("(pointer: fine)", d()));
        assert!(!m("(pointer: coarse)", d()));
        assert!(m("(any-pointer: fine) and (any-hover: hover)", d()));
        assert!(m("(hover)", d()));
        assert!(m("(prefers-color-scheme)", d()));
        assert!(!m("(prefers-reduced-motion)", d()));
    }

    fn at(scale: f32) -> Viewport {
        Viewport {
            device_pixel_ratio: scale,
            ..d()
        }
    }

    #[test]
    fn color_features() {
        // boolean context, plain, min/max and range syntax
        assert!(m("(color)", d()));
        assert!(m("(color: 8)", d()));
        assert!(!m("(color: 10)", d()));
        assert!(m("(min-color: 8)", d()));
        assert!(m("(min-color: 1)", d()));
        assert!(!m("(min-color: 9)", d()));
        assert!(m("(max-color: 8)", d()));
        assert!(!m("(max-color: 7)", d()));
        assert!(m("(color >= 8)", d()));
        assert!(m("(color > 7)", d()));
        assert!(!m("(color > 8)", d()));
        assert!(m("(4 <= color <= 8)", d()));
        assert!(!m("(color < 8)", d()));
        assert!(m("not (color: 0)", d()));
        // monochrome and color-index: a colour display with no colour table
        assert!(!m("(monochrome)", d()));
        assert!(m("(monochrome: 0)", d()));
        assert!(!m("(min-monochrome: 1)", d()));
        assert!(m("(max-monochrome: 0)", d()));
        assert!(m("(monochrome <= 0)", d()));
        assert!(!m("(color-index)", d()));
        assert!(m("(color-index: 0)", d()));
        assert!(!m("(min-color-index: 1)", d()));
        assert!(m("(color-index = 0)", d()));
        assert!(m("not (color-index)", d()));
        // invalid values make the query false, also when negated
        for bad in [
            "(color: 8.5)",
            "(color: -1)",
            "(color: 8px)",
            "(color: red)",
            "(min-color: )",
            "(monochrome: 1.5)",
            "(color-index: bogus)",
        ] {
            assert!(!m(bad, d()), "{bad}");
            assert!(!m(&format!("not {bad}"), d()), "not {bad}");
        }
    }

    #[test]
    fn color_gamut_and_dynamic_range() {
        assert!(m("(color-gamut)", d()));
        assert!(m("(color-gamut: srgb)", d()));
        assert!(m("(COLOR-GAMUT: SRGB)", d()));
        assert!(!m("(color-gamut: p3)", d()));
        assert!(!m("(color-gamut: rec2020)", d()));
        assert!(m("not (color-gamut: p3)", d()));
        assert!(!m("(color-gamut: wide)", d()));
        assert!(!m("(min-color-gamut: srgb)", d()));
        assert!(m("(dynamic-range)", d()));
        assert!(m("(dynamic-range: standard)", d()));
        assert!(!m("(dynamic-range: high)", d()));
        assert!(!m("(dynamic-range: hdr)", d()));
        assert!(m("(video-dynamic-range)", d()));
        assert!(m("(video-dynamic-range: standard)", d()));
        assert!(!m("(video-dynamic-range: high)", d()));
        assert!(!m("(max-dynamic-range: standard)", d()));
        assert!(!m("(dynamic-range > 1)", d()));
    }

    #[test]
    fn contrast_forced_colors_inverted_colors() {
        assert!(!m("(prefers-contrast)", d()));
        assert!(m("(prefers-contrast: no-preference)", d()));
        assert!(!m("(prefers-contrast: more)", d()));
        assert!(!m("(prefers-contrast: less)", d()));
        assert!(!m("(prefers-contrast: custom)", d()));
        assert!(m("not (prefers-contrast: more)", d()));
        assert!(!m("(prefers-contrast: high)", d()));
        assert!(!m("not (prefers-contrast: high)", d()));
        assert!(!m("(forced-colors)", d()));
        assert!(m("(forced-colors: none)", d()));
        assert!(!m("(forced-colors: active)", d()));
        assert!(m("not (forced-colors: active)", d()));
        assert!(!m("(forced-colors: on)", d()));
        assert!(!m("(inverted-colors)", d()));
        assert!(m("(inverted-colors: none)", d()));
        assert!(!m("(inverted-colors: inverted)", d()));
        assert!(m("not (inverted-colors: inverted)", d()));
        assert!(!m("(inverted-colors: yes)", d()));
        assert!(!m("(min-forced-colors: none)", d()));
    }

    #[test]
    fn resolution() {
        assert!(m("(resolution)", d()));
        assert!(m("(resolution: 1dppx)", d()));
        assert!(m("(resolution: 1x)", d()));
        assert!(m("(resolution: 96dpi)", d()));
        assert!(m("(resolution: 1X)", d()));
        assert!(!m("(resolution: 2dppx)", d()));
        assert!(m("(min-resolution: 96dpi)", d()));
        assert!(!m("(min-resolution: 97dpi)", d()));
        assert!(m("(max-resolution: 1dppx)", d()));
        assert!(!m("(max-resolution: 95dpi)", d()));
        assert!(m(
            "(min-resolution: 1dppx) and (max-resolution: 1.5dppx)",
            d()
        ));
        // units: 2dppx = 192dpi = 75.5906dpcm
        assert!(m("(resolution: 192dpi)", at(2.0)));
        assert!(m("(resolution: 2x)", at(2.0)));
        assert!(m("(resolution >= 75dpcm)", at(2.0)));
        assert!(!m("(resolution >= 76dpcm)", at(2.0)));
        assert!(m("(resolution: 1.5dppx)", at(1.5)));
        assert!(m("(min-resolution: 2dppx)", at(2.0)));
        assert!(!m("(min-resolution: 2dppx)", at(1.0)));
        // range syntax
        assert!(m("(resolution >= 2dppx)", at(2.0)));
        assert!(m("(resolution >= 2dppx)", at(3.0)));
        assert!(!m("(resolution >= 2dppx)", d()));
        assert!(m("(resolution < 2dppx)", d()));
        assert!(!m("(resolution > 2dppx)", at(2.0)));
        assert!(m("(1dppx <= resolution <= 2dppx)", at(1.5)));
        assert!(!m("(1dppx < resolution < 2dppx)", at(2.0)));
        assert!(m("(2dppx > resolution)", d()));
        // infinite
        assert!(m("(resolution < infinite)", at(8.0)));
        assert!(!m("(resolution: infinite)", at(8.0)));
        assert!(!m("(min-resolution: infinite)", at(8.0)));
        assert!(m("(max-resolution: infinite)", at(8.0)));
        assert!(m("(resolution <= INFINITE)", d()));
        // an unusable ratio counts as 1
        assert!(m("(resolution: 1dppx)", at(0.0)));
        assert!(m("(resolution: 1dppx)", at(f32::NAN)));
        // invalid values
        for bad in [
            "(resolution: 2)",
            "(resolution: 2px)",
            "(resolution: -1dppx)",
            "(resolution: fast)",
            "(resolution: 1dppx 2dppx)",
            "(resolution >= 2)",
            "(resolution >=)",
            "(min-resolution: )",
        ] {
            assert!(!m(bad, at(2.0)), "{bad}");
            assert!(!m(&format!("not {bad}"), at(2.0)), "not {bad}");
        }
    }

    #[test]
    fn display_features_are_unknown_in_containers() {
        let e = cenv(Some(400.0), Some(200.0));
        for q in [
            "(color)",
            "(color: 8)",
            "(resolution >= 1dppx)",
            "(monochrome)",
            "(prefers-contrast: no-preference)",
            "(forced-colors: none)",
            "(color-gamut: srgb)",
            "(dynamic-range: standard)",
            "not (color: 8)",
        ] {
            assert!(!c(q, e), "{q}");
        }
    }

    #[test]
    fn lists_are_ored() {
        assert!(m("print, (min-width: 100px)", d()));
        assert!(m("(min-width: 5000px), screen", d()));
        assert!(!m("print, (min-width: 5000px)", d()));
        // a malformed member is false, the others still count
        assert!(m("screen and, screen", d()));
        assert!(!m("screen and,", d()));
        assert!(!m(",", d()));
    }

    #[test]
    fn calc_in_length_features() {
        // A negative calc() is clamped to 0, where a negative length is invalid.
        assert!(m("(min-width: calc(-100px))", d()));
        assert!(!m("(max-width: calc(-100px))", d()));
        assert!(m("(max-width: calc(0px - 5px)) or (min-width: 0px)", d()));
        assert!(!m("(min-width: -100px)", d()));
        assert!(m("(width: calc(100px * 8))", d()));
        assert!(m("(width >= calc(50vw + 1em))", d()));
        assert!(m("(min-width: calc(2 * 3em + 100px))", d()));
        assert!(!m("(min-width: calc(1000px - 100px))", d()));
        // Percentages and non-lengths are invalid, so the query is false.
        assert!(!m("(min-width: calc(10% + 1px))", d()));
        assert!(!m("(min-width: calc(1))", d()));
        assert!(!m("(min-width: calc(1px + ))", d()));
    }

    #[test]
    fn boolean_logic() {
        assert!(m("(width >= 100px) and (width <= 900px)", d()));
        assert!(!m("(width >= 100px) and (width <= 700px)", d()));
        assert!(m("(width < 100px) or (height > 500px)", d()));
        assert!(!m("(width < 100px) or (height > 700px)", d()));
        assert!(m("not (width < 100px)", d()));
        assert!(!m("not (width > 100px)", d()));
        assert!(m("(not (width < 100px)) and (height: 600px)", d()));
        assert!(m("((width >= 100px) and (width < 900px)) or (print)", d()));
        assert!(m("not ((width < 100px) or (height < 100px))", d()));
        assert!(m("screen and ((width < 100px) or (height > 500px))", d()));
        // mixing and/or without parentheses is invalid
        assert!(!m("(width > 1px) and (width > 2px) or (width > 3px)", d()));
        assert!(!m("(width > 1px) or (width > 2px) and (width > 3px)", d()));
        // `or`/`not` directly after a media type are invalid
        assert!(!m("screen and (width > 1px) or (width > 2px)", d()));
        assert!(!m("screen and not (width < 1px)", d()));
        assert!(!m("only (width > 1px)", d()));
        assert!(!m("not screen and", d()));
        assert!(!m("screen (width > 1px)", d()));
        assert!(!m("(width > 1px) (width > 2px)", d()));
        assert!(m("(width > 1px", d()));
    }

    #[test]
    fn unknown_features_are_false_even_when_negated() {
        assert!(!m("(grid)", d()));
        assert!(!m("(foo: bar)", d()));
        assert!(!m("not (foo: bar)", d()));
        assert!(!m("screen and (foo: bar)", d()));
        assert!(!m("not screen and (foo: bar)", d()));
        assert!(m("(foo: bar) or (width: 800px)", d()));
        assert!(!m("(foo: bar) and (width: 800px)", d()));
        assert!(!m("foo(bar)", d()));
        assert!(m("foo(bar) or (width: 800px)", d()));
        assert!(!m("(width: bogus)", d()));
        assert!(!m("(width: 10)", d()));
        assert!(!m("(width: 10deg)", d()));
    }

    #[test]
    fn caps() {
        let many = vec!["screen"; MAX_QUERIES_PER_LIST + 1].join(",");
        assert!(parse_media_query_list(&tokenize(&many)).is_err());
        let ok = vec!["screen"; MAX_QUERIES_PER_LIST].join(",");
        assert!(parse_media_query_list(&tokenize(&ok)).is_ok());
        let long = "(width>1px) and ".repeat(MAX_PRELUDE_TOKENS) + "(width>1px)";
        assert!(parse_media_query_list(&tokenize(&long)).is_err());
        let deep = |n: usize| "(".repeat(n) + "width > 1px" + &")".repeat(n);
        assert!(m(&deep(MAX_CONDITION_DEPTH), d()));
        assert!(!m(&deep(MAX_CONDITION_DEPTH + 5), d()));
        assert!(!m(&deep(100_000), d()));
        assert!(!m(&"not (".repeat(100_000), d()));
    }

    fn cenv(w: Option<f32>, h: Option<f32>) -> ContainerEnv<'static> {
        static VARS: std::sync::OnceLock<VarMap> = std::sync::OnceLock::new();
        static REG: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
        static HASHER: std::sync::OnceLock<RandomState> = std::sync::OnceLock::new();
        ContainerEnv {
            vertical: false,
            wm: WritingMode::HorizontalTb,
            rtl: false,
            environment: Environment::default(),
            width: w,
            height: h,
            font_size: 20.0,
            root_font_size: 16.0,
            viewport: Viewport::default(),
            vars: VARS.get_or_init(VarMap::default),
            reg: REG.get_or_init(Registry::default),
            hasher: HASHER.get_or_init(RandomState::default),
            scroll: ScrollState::default(),
        }
    }

    fn c(q: &str, e: ContainerEnv<'_>) -> bool {
        parse_container_prelude(&tokenize(q)).is_ok_and(|q| q.matches(e))
    }

    #[test]
    fn container_conditions() {
        let both = cenv(Some(400.0), Some(200.0));
        let inline = cenv(Some(400.0), None);
        assert!(c("(min-width: 400px)", both));
        assert!(!c("(min-width: 401px)", both));
        assert!(c("(400px <= width <= 800px)", both));
        assert!(c("(width > 399px) and (height < 201px)", both));
        assert!(c("(inline-size = 400px)", both));
        assert!(c("(min-block-size: 200px)", both));
        assert!(c("(orientation: landscape)", both));
        assert!(c("(aspect-ratio: 2/1)", both));
        assert!(c("not (width < 1px)", both));
        assert!(c("(width < 1px) or (height > 1px)", both));
        // em resolves against the container's font (20px), vw against the viewport.
        assert!(c("(width: 20em)", both));
        assert!(c("(width: 50vw)", both));
        // An inline-size container has no block axis: those features are unknown.
        assert!(c("(width > 1px)", inline));
        assert!(!c("(height > 1px)", inline));
        assert!(!c("not (height > 1px)", inline));
        assert!(!c("(block-size)", inline));
        assert!(!c("(aspect-ratio: 2/1)", inline));
        assert!(!c("(orientation: landscape)", inline));
        assert!(!c("not (orientation: landscape)", inline));
        assert!(c("(height > 1px) or (width > 1px)", inline));
        // Features of the viewport and unknown functions are unknown, never true.
        assert!(!c("(hover: hover)", both));
        assert!(!c("(prefers-color-scheme: light)", both));
        // `style()` is a real query against the container's custom properties.
        assert!(!c("style(--a: b)", both));
        assert!(c("not style(--a: b)", both));
        assert!(!c("scroll-state(stuck: top)", both));
        // A name, when given, is parsed off; it does not change the condition.
        let q = parse_container_prelude(&tokenize("card (width > 1px)")).unwrap();
        assert_eq!(q.name.as_deref(), Some("card"));
        let q = parse_container_prelude(&tokenize("(width > 1px)")).unwrap();
        assert!(q.name.is_none());
        let q = parse_container_prelude(&tokenize("not (width > 1px)")).unwrap();
        assert!(q.name.is_none());
    }

    #[test]
    fn inline_size_is_not_a_media_feature() {
        // `inline-size` / `block-size` exist only in container queries.
        assert!(!m("(inline-size > 1px)", d()));
        assert!(!m("(block-size > 1px)", d()));
        assert!(!m("not (inline-size > 1px)", d()));
    }

    #[test]
    fn container_prelude_errors_and_caps() {
        for bad in [
            "",
            "card",
            "none (width>1px)",
            "and (width>1px)",
            "(width>1px) or",
            "(width>1px), (width<5px)",
            "card card (width>1px)",
            "(width>1px) and (height>1px) or (width>3px)",
        ] {
            assert!(parse_container_prelude(&tokenize(bad)).is_err(), "{bad}");
        }
        let long = "(width>1px) and ".repeat(MAX_PRELUDE_TOKENS) + "(width>1px)";
        assert!(parse_container_prelude(&tokenize(&long)).is_err());
        let deep = |n: usize| "(".repeat(n) + "width > 1px" + &")".repeat(n);
        let e = cenv(Some(10.0), None);
        assert!(c(&deep(MAX_CONDITION_DEPTH), e));
        assert!(!c(&deep(MAX_CONDITION_DEPTH + 5), e));
        assert!(!c(&deep(100_000), e));
        assert!(!c(&"not (".repeat(100_000), e));
        let name = "a".repeat(MAX_CONTAINER_NAME_BYTES + 1);
        assert!(parse_container_prelude(&tokenize(&format!("{name} (width>1px)"))).is_err());
    }
}
