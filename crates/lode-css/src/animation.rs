//! CSS Animations 1. Keep lists independent until matching them to animation-name.
pub(crate) mod variables;
use crate::AnimValue;
use crate::properties::{Declaration, Prop};
use crate::tokenizer::Token;
use crate::transition::{TimingFunction, components, parse_seconds, parse_timing};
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
        d.retain(|d| !d.important);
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
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AnimationStyle {
    pub(crate) lists: [Option<Arc<[Part]>>; 8],
    pub(crate) effects: Vec<Effect>,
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
