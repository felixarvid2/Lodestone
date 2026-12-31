//! Value animation from SVG SMIL (`<animate>` and `<set>`) for the document's animation clock.
//!
//! This is the part of SMIL Animation 1 that turns the clock (`Document::smil_time`) and the
//! animation elements into the animated value of an attribute. The clock never advances on its
//! own: script sets it with `SVGSVGElement.setCurrentTime()`, so the pause state recorded by
//! `pauseAnimations()` is reported but does not freeze a running clock. It supports the SMIL
//! sandwich for `replace` animations with a simple `begin` offset, a simple `dur`, `repeatCount`
//! and `repeatDur`, `fill` (`remove` or `freeze`), `calcMode` `linear` and `discrete`, `values`,
//! `from`, `to` and `by`, and interpolation of numbers, lengths and colours. Animations apply in
//! activation order (ascending `begin`, document order for equal `begin`), each later one
//! replacing the value of the earlier ones.
//!
//! Not supported here (separate tasks): only `<animate>` and `<set>` (not `<animateMotion>`,
//! `<animateTransform>` or `<animateColor>`), `calcMode` `spline` and `paced`, `keyTimes`,
//! `keySplines`, `additive="sum"`, `accumulate`, `min`/`max`, `end`, `restart`, event and syncbase
//! timing, `beginElement()` and animation events, and full or partial clock values (`hh:mm:ss`,
//! `mm:ss`). `spline` and `paced` behave as `linear`; `attributeType="CSS"` is sampled like
//! `XML` because CSS properties are not animated here. Animations are attached to the target as
//! children, or anywhere in the document with an `href="#id"` reference.
//!
//! All work is bounded: at most [`MAX_ANIMATIONS`] animations per lookup, [`MAX_VALUES`] values
//! per animation, [`MAX_VALUE_BYTES`] per value and [`MAX_SCAN_NODES`] nodes visited when scanning
//! children or the document for animation elements. The document scan for `href` animations is
//! done once per [`SmilHrefIndex`]: a pass over many elements (the cascade, an SVG snapshot)
//! builds one index and looks every element up in it, so its cost does not grow with the number
//! of elements times the size of the document.

use std::collections::HashMap;

use lode_dom::{Document, ElementData, Namespace, NodeId};

/// Most animation elements evaluated for one attribute lookup.
pub const MAX_ANIMATIONS: usize = 64;
/// Most values in one `values` list.
pub const MAX_VALUES: usize = 1024;
/// Longest value text that is parsed.
pub const MAX_VALUE_BYTES: usize = 4096;
/// Most children or document nodes visited when looking for animation elements.
pub const MAX_SCAN_NODES: usize = 16_384;
/// Largest clock value accepted, in seconds (also the clock's own cap).
const MAX_CLOCK: f64 = 1e9;

/// The animated values of every attribute of `el` at the document's current SMIL time, ordered
/// by attribute name. An attribute without an animation is absent (the base attribute applies).
pub fn animated_attributes(doc: &Document, el: NodeId) -> Vec<(String, String)> {
    if !doc.may_have_smil_animations() {
        return Vec::new();
    }
    animated_attributes_in(doc, el, &SmilHrefIndex::new(doc))
}

/// The animation elements of a document that point at their target with `href="#id"`, by that
/// id, in document order: one scan of at most [`MAX_SCAN_NODES`] nodes, and at most
/// [`MAX_ANIMATIONS`] animations kept per id. Build it once for a pass over many elements of
/// an unchanged document and look them up with [`animated_attributes_in`].
#[derive(Debug, Default)]
pub struct SmilHrefIndex {
    by_id: HashMap<String, Vec<NodeId>>,
}

impl SmilHrefIndex {
    /// Scans `doc` (nothing when it cannot have SMIL animation elements).
    pub fn new(doc: &Document) -> Self {
        let mut by_id: HashMap<String, Vec<NodeId>> = HashMap::new();
        if !doc.may_have_smil_animations() {
            return Self { by_id };
        }
        for (seen, node) in doc.descendants(doc.root()).enumerate() {
            if seen >= MAX_SCAN_NODES {
                break;
            }
            let Some(e) = doc.element(node) else { continue };
            if !is_animation(e) || animation_name(doc, node).is_none() {
                continue;
            }
            let Some(id) = href(e).and_then(|link| link.trim().strip_prefix('#')) else {
                continue;
            };
            let list = by_id.entry(id.to_owned()).or_default();
            if list.len() < MAX_ANIMATIONS {
                list.push(node);
            }
        }
        Self { by_id }
    }
}

/// [`animated_attributes`] with the `href` animations of the document taken from `index`
/// (built from the same, unchanged document).
pub fn animated_attributes_in(
    doc: &Document,
    el: NodeId,
    index: &SmilHrefIndex,
) -> Vec<(String, String)> {
    if !doc.may_have_smil_animations() {
        return Vec::new();
    }
    let Some(target) = doc.element(el) else {
        return Vec::new();
    };
    if target.namespace != Namespace::Svg {
        return Vec::new();
    }
    let time = doc.smil_time();
    if !time.is_finite() || time < 0.0 {
        return Vec::new();
    }
    let id = target.id();
    let mut found = Vec::new();
    collect_animations(doc, el, id, index, &mut found);
    if found.is_empty() {
        return Vec::new();
    }
    let mut parsed: Vec<(String, Animation)> = Vec::with_capacity(found.len());
    for (name, node) in found {
        if let Some(e) = doc.element(node)
            && let Some(animation) = parse_animation(e)
        {
            parsed.push((name, animation));
        }
    }
    // The sandwich is ordered by activation: later begin (or later in document order for equal
    // begin) has higher priority, and the stable sort keeps document order for ties.
    parsed.sort_by(|a, b| a.1.begin_time().total_cmp(&b.1.begin_time()));
    let mut names: Vec<String> = Vec::new();
    let mut groups: Vec<Vec<Animation>> = Vec::new();
    for (name, animation) in parsed {
        match names.iter().position(|n| n == &name) {
            Some(at) => groups[at].push(animation),
            None => {
                names.push(name);
                groups.push(vec![animation]);
            }
        }
    }
    let mut out = Vec::with_capacity(names.len());
    for (name, group) in names.iter().zip(groups) {
        let base = target.attr(name);
        let mut result = None;
        for animation in &group {
            if let Some(value) = sample(animation, base, time) {
                result = Some(value);
            }
        }
        if let Some(value) = result {
            out.push((name.clone(), value));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The animated value of the attribute `name` of `el` at the document's current SMIL time, or
/// `None` when no animation element affects it (the base attribute applies).
pub fn animated_attribute(doc: &Document, el: NodeId, name: &str) -> Option<String> {
    if name.is_empty() || name.len() > 256 {
        return None;
    }
    animated_attributes(doc, el)
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, value)| value)
}

/// Whether `e` is an animation element this module samples.
fn is_animation(e: &ElementData) -> bool {
    e.namespace == Namespace::Svg && matches!(e.name.as_str(), "animate" | "set")
}

/// The `href` (or `xlink:href`) of `e`.
fn href(e: &ElementData) -> Option<&str> {
    e.attr("href").or_else(|| {
        e.attrs
            .iter()
            .find(|a| {
                a.name == "href"
                    && (a.prefix.as_deref() == Some("xlink")
                        || a.namespace.as_deref() == Some("http://www.w3.org/1999/xlink"))
            })
            .map(|a| a.value.as_str())
    })
}

/// Whether the animation element `anim` targets the element `el`.
fn targets(doc: &Document, anim: NodeId, el: NodeId, id: Option<&str>) -> bool {
    let Some(e) = doc.element(anim) else {
        return false;
    };
    if !is_animation(e) {
        return false;
    }
    match href(e) {
        Some(link) => id.is_some() && link.trim().strip_prefix('#') == id,
        None => doc.node(anim).parent() == Some(el),
    }
}

/// The `attributeName` of the animation element `anim`, when it is one this module samples.
fn animation_name(doc: &Document, anim: NodeId) -> Option<&str> {
    let e = doc.element(anim)?;
    let name = e.attr("attributeName")?;
    (!name.is_empty() && name.len() <= 256).then_some(name)
}

/// Adds the animation elements that target `el`, in document order, with their attribute names.
fn collect_animations(
    doc: &Document,
    el: NodeId,
    id: Option<&str>,
    index: &SmilHrefIndex,
    out: &mut Vec<(String, NodeId)>,
) {
    for (seen, child) in doc.children(el).enumerate() {
        if seen >= MAX_SCAN_NODES || out.len() >= MAX_ANIMATIONS {
            return;
        }
        if targets(doc, child, el, id)
            && let Some(name) = animation_name(doc, child)
        {
            out.push((name.to_owned(), child));
        }
    }
    let Some(id) = id else { return };
    if out.len() >= MAX_ANIMATIONS {
        return;
    }
    for &node in index.by_id.get(id).map_or(&[][..], Vec::as_slice) {
        if out.len() >= MAX_ANIMATIONS {
            break;
        }
        if node == el || doc.node(node).parent() == Some(el) {
            continue;
        }
        if targets(doc, node, el, Some(id))
            && let Some(name) = animation_name(doc, node)
        {
            out.push((name.to_owned(), node));
        }
    }
}

/// A clock value from an attribute such as `begin`, `dur` or `repeatDur`. SMIL clock numbers
/// have no exponent (`1e3` is invalid), unlike the numbers of other SVG attributes.
fn parse_clock(text: &str) -> Option<f64> {
    let s = text.trim();
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-')))
        .unwrap_or(s.len());
    let (number, unit) = s.split_at(split);
    let value = parse_number(number)?;
    if value < 0.0 {
        return None;
    }
    let factor = match unit.trim() {
        "" | "s" => 1.0,
        "ms" => 0.001,
        "min" => 60.0,
        "h" => 3600.0,
        _ => return None,
    };
    let seconds = value * factor;
    (seconds.is_finite() && seconds <= MAX_CLOCK).then_some(seconds)
}

/// A `begin` list: the earliest simple offset, or never when every entry is `indefinite`.
enum Begin {
    At(f64),
    Never,
}

fn parse_begin(text: &str) -> Option<Begin> {
    if text.len() > 1024 {
        return None;
    }
    let mut earliest: Option<f64> = None;
    let mut count = 0usize;
    for item in text.split(';') {
        let item = item.trim();
        if item.is_empty() && count > 0 {
            continue;
        }
        count += 1;
        if count > MAX_VALUES {
            return None;
        }
        if item == "indefinite" {
            continue;
        }
        let value = parse_clock(item)?;
        earliest = Some(earliest.map_or(value, |old| old.min(value)));
    }
    match earliest {
        Some(value) => Some(Begin::At(value)),
        // An empty list never begins either.
        None => Some(Begin::Never),
    }
}

/// The simple duration of an animation.
enum Dur {
    Finite(f64),
    Indefinite,
}

fn parse_dur(text: Option<&str>) -> Option<Dur> {
    match text.map(str::trim) {
        None | Some("") | Some("indefinite") => Some(Dur::Indefinite),
        Some(value) => parse_clock(value).map(Dur::Finite),
    }
}

/// Repetition of an animation.
enum Rep {
    Finite(f64),
    Infinite,
}

fn parse_repeat(text: Option<&str>) -> Option<Rep> {
    match text.map(str::trim) {
        None | Some("") => Some(Rep::Finite(1.0)),
        Some("indefinite") => Some(Rep::Infinite),
        Some(value) => {
            let n = parse_number(value)?;
            (n >= 0.0).then_some(Rep::Finite(n.min(1e9)))
        }
    }
}

fn parse_repeat_dur(text: Option<&str>) -> Option<f64> {
    match text.map(str::trim) {
        None | Some("") | Some("indefinite") => Some(f64::INFINITY),
        Some(value) => parse_clock(value),
    }
}

/// How a value is sampled across the animation's values.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CalcMode {
    Linear,
    Discrete,
}

/// The values an animation interpolates.
enum Source {
    List(Vec<String>),
    /// A `by` animation: the effective values are `[base, base + by]`.
    By(String),
    /// A `<set>`: its `to` value while active.
    Set(String),
}

struct Animation {
    begin: Begin,
    dur: Dur,
    repeat: Rep,
    repeat_dur: f64,
    freeze: bool,
    mode: CalcMode,
    source: Source,
}

impl Animation {
    /// The activation time for sandwich ordering; `Never` sorts last.
    fn begin_time(&self) -> f64 {
        match self.begin {
            Begin::At(t) => t,
            Begin::Never => f64::INFINITY,
        }
    }
}

fn parse_animation(e: &ElementData) -> Option<Animation> {
    let is_set = e.name == "set";
    if let Some(kind) = e.attr("attributeType").map(str::trim)
        && !kind.is_empty()
        && kind != "auto"
        && kind != "XML"
        && kind != "CSS"
    {
        return None;
    }
    let begin = match e.attr("begin") {
        Some(text) => parse_begin(text)?,
        None => Begin::At(0.0),
    };
    let dur = parse_dur(e.attr("dur"))?;
    let mut repeat = parse_repeat(e.attr("repeatCount"))?;
    // SMIL: with `repeatDur` and no `repeatCount`, the active duration is `repeatDur` alone.
    if e.attr("repeatCount").is_none_or(|t| t.trim().is_empty())
        && e.attr("repeatDur").is_some_and(|t| !t.trim().is_empty())
    {
        repeat = Rep::Infinite;
    }
    let repeat_dur = parse_repeat_dur(e.attr("repeatDur"))?;
    let freeze = e.attr("fill").map(str::trim) == Some("freeze");
    let mode = if is_set {
        e.attr("to")?;
        CalcMode::Discrete
    } else {
        match e.attr("calcMode").map(str::trim) {
            Some("discrete") => CalcMode::Discrete,
            _ => CalcMode::Linear,
        }
    };
    let source = if is_set {
        let to = e.attr("to")?.trim();
        if to.is_empty() || to.len() > MAX_VALUE_BYTES {
            return None;
        }
        Source::Set(to.to_owned())
    } else if let Some(values) = e.attr("values") {
        if values.len() > MAX_VALUES * MAX_VALUE_BYTES {
            return None;
        }
        // A trailing semicolon is ignored; an empty value in the middle is invalid.
        let trimmed = values.trim();
        let body = trimmed.strip_suffix(';').unwrap_or(trimmed);
        if body.is_empty() {
            return None;
        }
        let mut list = Vec::new();
        for item in body.split(';') {
            let item = item.trim();
            if list.len() >= MAX_VALUES || item.is_empty() || item.len() > MAX_VALUE_BYTES {
                return None;
            }
            list.push(item.to_owned());
        }
        Source::List(list)
    } else {
        let from = e.attr("from").map(str::trim).filter(|s| !s.is_empty());
        let to = e.attr("to").map(str::trim).filter(|s| !s.is_empty());
        let by = e.attr("by").map(str::trim).filter(|s| !s.is_empty());
        for v in [from, to, by].into_iter().flatten() {
            if v.len() > MAX_VALUE_BYTES {
                return None;
            }
        }
        match (from, to, by) {
            (Some(from), Some(to), _) => Source::List(vec![from.to_owned(), to.to_owned()]),
            (Some(from), None, Some(by)) => {
                let end = add_values(from, by)?;
                Source::List(vec![from.to_owned(), end])
            }
            // `from` alone has no end value and is not a valid animation.
            (Some(_), None, None) => return None,
            (None, Some(to), _) => Source::List(vec![String::new(), to.to_owned()]),
            (None, None, Some(by)) => Source::By(by.to_owned()),
            (None, None, None) => return None,
        }
    };
    Some(Animation {
        begin,
        dur,
        repeat,
        repeat_dur,
        freeze,
        mode,
        source,
    })
}

/// Evaluates `animation` at `time`: `Some(text)` for an active or frozen value.
fn sample(animation: &Animation, base: Option<&str>, time: f64) -> Option<String> {
    let begin = match animation.begin {
        Begin::At(t) => t,
        Begin::Never => return None,
    };
    if time < begin {
        return None;
    }
    let local = time - begin;
    let (active, progress) = match animation.dur {
        Dur::Finite(d) => {
            let (by_count, count) = match animation.repeat {
                Rep::Finite(n) => (d * n, Some(n)),
                Rep::Infinite => (f64::INFINITY, None),
            };
            let active = by_count.min(animation.repeat_dur);
            if local >= active {
                // A frozen animation holds the value at the end of its active duration, which is
                // the end of the last simple interval only when the active duration is a whole
                // multiple of `dur`; otherwise it is the progress reached inside the last repeat.
                (active, freeze_progress(active, d, count, by_count))
            } else {
                let progress = if d > 0.0 {
                    (local % d) / d
                } else {
                    // A zero-length simple duration has no interpolation: its first value holds.
                    0.0
                };
                (active, progress.clamp(0.0, 1.0))
            }
        }
        Dur::Indefinite => {
            // With no simple duration the active time is the local time, cut by `repeatDur`, and
            // the animation stays at its first value (progress 0), including while frozen.
            (animation.repeat_dur, 0.0)
        }
    };
    if local >= active && !animation.freeze {
        return None;
    }
    let values = resolve_values(&animation.source, base)?;
    Some(sample_progress(&values, animation.mode, progress))
}

/// The progress an animation freezes at after an active duration of `active` seconds, for a
/// finite simple duration `d`, an optional repeat count and the repeat-count duration.
fn freeze_progress(active: f64, d: f64, count: Option<f64>, by_count: f64) -> f64 {
    if d <= 0.0 {
        // A zero-length simple duration has no interpolation: its first value holds.
        return 0.0;
    }
    if active >= by_count
        && let Some(n) = count
    {
        // The active duration is bounded by repeatCount, so use the count itself to avoid the
        // rounding of `d * n`.
        let frac = n - n.floor();
        return if frac == 0.0 { 1.0 } else { frac };
    }
    let rem = active % d;
    if rem == 0.0 { 1.0 } else { rem / d }
}

/// The concrete list of values, filling in the underlying value `base` where a `to`- or
/// `from`-only list leaves a gap.
fn resolve_values(source: &Source, base: Option<&str>) -> Option<Vec<String>> {
    match source {
        Source::Set(to) => Some(vec![to.clone()]),
        Source::List(list) => {
            let mut out = Vec::with_capacity(list.len());
            for item in list {
                if item.is_empty() {
                    if let Some(base) = base {
                        out.push(base.to_owned());
                    } else {
                        out.push(String::new());
                    }
                } else {
                    out.push(item.clone());
                }
            }
            // A missing value with no attribute to fall back to holds the other value, which
            // is what a `to`-only animation does without an underlying value.
            if out.iter().any(String::is_empty) {
                if list.len() == 2 && list[0].is_empty() && !list[1].is_empty() {
                    out[0] = list[1].clone();
                } else if list.len() == 2 && list[1].is_empty() && !list[0].is_empty() {
                    out[1] = list[0].clone();
                } else {
                    return None;
                }
            }
            Some(out)
        }
        Source::By(by) => {
            let from = match base {
                Some(base) => base.to_owned(),
                None => zero_like(by)?,
            };
            let to = add_values(&from, by)?;
            Some(vec![from, to])
        }
    }
}

/// The zero of the value type of `v`, for a `by` animation without an underlying value.
fn zero_like(v: &str) -> Option<String> {
    if parse_number(v).is_some() {
        Some("0".to_owned())
    } else if let Some((_, _, suffix)) = parse_length(v) {
        Some(format!("0{suffix}"))
    } else if parse_color(v).is_some() {
        Some("#000000".to_owned())
    } else {
        None
    }
}

/// Picks or interpolates the value at `progress` (`0..=1`).
fn sample_progress(values: &[String], mode: CalcMode, progress: f64) -> String {
    let n = values.len();
    if n == 0 {
        return String::new();
    }
    if n == 1 {
        return values[0].clone();
    }
    let progress = progress.clamp(0.0, 1.0);
    match mode {
        CalcMode::Discrete => {
            let index = (progress * n as f64).floor() as usize;
            values[index.min(n - 1)].clone()
        }
        CalcMode::Linear => {
            let position = progress * (n - 1) as f64;
            let index = (position.floor() as usize).min(n - 2);
            let fraction = (position - index as f64).clamp(0.0, 1.0);
            if fraction == 0.0 {
                return values[index].clone();
            }
            if fraction == 1.0 {
                return values[index + 1].clone();
            }
            match interpolate(&values[index], &values[index + 1], fraction) {
                Some(value) => value,
                // Values that do not interpolate switch at the half-way point.
                None => {
                    if fraction < 0.5 {
                        values[index].clone()
                    } else {
                        values[index + 1].clone()
                    }
                }
            }
        }
    }
}

/// A strict number (`[+-]?(digits[.digits]|.digits)([eE][+-]?digits)?`).
fn parse_number(text: &str) -> Option<f64> {
    let b = text.as_bytes();
    let mut i = 0usize;
    let len = b.len();
    if i < len && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let whole = i;
    while i < len && b[i].is_ascii_digit() {
        i += 1;
    }
    let digits = i - whole;
    let mut fraction = 0usize;
    if i < len && b[i] == b'.' {
        i += 1;
        let start = i;
        while i < len && b[i].is_ascii_digit() {
            i += 1;
        }
        fraction = i - start;
    }
    if digits == 0 && fraction == 0 {
        return None;
    }
    if i < len && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < len && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let start = i;
        while i < len && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
    }
    if i != len {
        return None;
    }
    let value: f64 = text.parse().ok()?;
    value.is_finite().then_some(value)
}

/// The units of a length SMIL can interpolate.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Number,
    Px,
    Em,
    Ex,
    Cm,
    Mm,
    In,
    Pt,
    Pc,
    Percent,
    /// A unit this module does not represent: only equal unit strings interpolate.
    Other,
}

impl Unit {
    /// The size of one unit in px for absolute units, else `None`.
    fn px(self) -> Option<f64> {
        Some(match self {
            Unit::Number | Unit::Px => 1.0,
            Unit::In => 96.0,
            Unit::Cm => 96.0 / 2.54,
            Unit::Mm => 96.0 / 25.4,
            Unit::Pt => 96.0 / 72.0,
            Unit::Pc => 16.0,
            _ => return None,
        })
    }
}

fn parse_length(text: &str) -> Option<(f64, Unit, &str)> {
    let s = text.trim();
    if let Some(value) = parse_number(s) {
        return Some((value, Unit::Number, ""));
    }
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | 'e' | 'E')))
        .unwrap_or(s.len());
    let (number, unit) = s.split_at(split);
    let value = parse_number(number)?;
    let lower = unit.to_ascii_lowercase();
    let (kind, suffix) = match lower.as_str() {
        "px" => (Unit::Px, "px"),
        "em" => (Unit::Em, "em"),
        "ex" => (Unit::Ex, "ex"),
        "cm" => (Unit::Cm, "cm"),
        "mm" => (Unit::Mm, "mm"),
        "in" => (Unit::In, "in"),
        "pt" => (Unit::Pt, "pt"),
        "pc" => (Unit::Pc, "pc"),
        "%" => (Unit::Percent, "%"),
        _ => (Unit::Other, unit),
    };
    Some((value, kind, suffix))
}

/// Parses a colour (not `none` or `currentcolor`).
fn parse_color(text: &str) -> Option<crate::Color> {
    let s = text.trim();
    if s.is_empty()
        || s.eq_ignore_ascii_case("none")
        || s.eq_ignore_ascii_case("currentcolor")
        || s.len() > 1024
    {
        return None;
    }
    crate::canvas_color(s)
}

fn number_text(value: f64) -> String {
    let v = value as f32;
    if v == 0.0 || !v.is_finite() {
        "0".to_owned()
    } else {
        format!("{v}")
    }
}

fn color_text(c: crate::Color) -> String {
    if c.a == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        format!(
            "rgba({},{},{},{})",
            c.r,
            c.g,
            c.b,
            number_text(f64::from(c.a) / 255.0)
        )
    }
}

fn mix(a: f64, b: f64, p: f64) -> f64 {
    a + (b - a) * p
}

fn mix_u8(a: u8, b: u8, p: f64) -> u8 {
    mix(f64::from(a), f64::from(b), p).round().clamp(0.0, 255.0) as u8
}

/// Interpolates two attribute values. `None` when they do not interpolate; the caller then
/// switches discretely.
fn interpolate(a: &str, b: &str, p: f64) -> Option<String> {
    let a = a.trim();
    let b = b.trim();
    if a == b {
        return Some(a.to_owned());
    }
    if let (Some(x), Some(y)) = (parse_number(a), parse_number(b)) {
        return Some(number_text(mix(x, y, p)));
    }
    if let (Some((x, ua, sa)), Some((y, ub, sb))) = (parse_length(a), parse_length(b)) {
        if ua == ub && sa.eq_ignore_ascii_case(sb) {
            return Some(format!("{}{}", number_text(mix(x, y, p)), sa));
        }
        if let (Some(fa), Some(fb)) = (ua.px(), ub.px()) {
            return Some(format!("{}px", number_text(mix(x * fa, y * fb, p))));
        }
        return None;
    }
    if let (Some(x), Some(y)) = (parse_color(a), parse_color(b)) {
        return Some(color_text(crate::Color {
            r: mix_u8(x.r, y.r, p),
            g: mix_u8(x.g, y.g, p),
            b: mix_u8(x.b, y.b, p),
            a: mix_u8(x.a, y.a, p),
        }));
    }
    None
}

/// Adds `by` to `base` for a `by` animation.
fn add_values(base: &str, by: &str) -> Option<String> {
    let base = base.trim();
    let by = by.trim();
    if let (Some(x), Some(y)) = (parse_number(base), parse_number(by)) {
        return Some(number_text(x + y));
    }
    if let (Some((x, ua, sa)), Some((y, ub, sb))) = (parse_length(base), parse_length(by))
        && (ua == ub && sa.eq_ignore_ascii_case(sb) || ua.px().is_some() && ub.px().is_some())
    {
        let (x, y, suffix) = match (ua.px(), ub.px()) {
            (Some(fa), Some(fb)) if ua != ub => (x * fa, y * fb, "px"),
            _ => (x, y, sa),
        };
        return Some(format!("{}{}", number_text(x + y), suffix));
    }
    if let (Some(x), Some(y)) = (parse_color(base), parse_color(by)) {
        return Some(color_text(crate::Color {
            r: x.r.saturating_add(y.r),
            g: x.g.saturating_add(y.g),
            b: x.b.saturating_add(y.b),
            a: x.a.saturating_add(y.a),
        }));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_with(body: &str) -> Document {
        lode_html::parse_document(&format!("<!doctype html><html><body>{body}</body></html>"))
            .document
    }

    fn find(doc: &Document, name: &str) -> NodeId {
        doc.descendants(doc.root())
            .find(|&n| doc.element(n).is_some_and(|e| e.name == name))
            .expect("element")
    }

    #[test]
    fn linear_and_freeze_animation() {
        let mut doc = doc_with(
            r#"<svg><rect id="r" width="10"><animate attributeName="width" dur="2s"
               values="10;20" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("10"));
        doc.set_smil_time(0.5);
        assert_eq!(
            animated_attribute(&doc, r, "width").as_deref(),
            Some("12.5")
        );
        doc.set_smil_time(1.5);
        assert_eq!(
            animated_attribute(&doc, r, "width").as_deref(),
            Some("17.5")
        );
        doc.set_smil_time(2.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("20"));
        doc.set_smil_time(3.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("20"));
    }

    #[test]
    fn remove_fill_leaves_the_base_value_after_the_end() {
        let mut doc = doc_with(
            r#"<svg><rect id="r" width="10"><animate attributeName="width" dur="1s"
               from="0" to="10"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.5);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("5"));
        doc.set_smil_time(1.5);
        assert_eq!(animated_attribute(&doc, r, "width"), None);
    }

    #[test]
    fn set_holds_its_to_value_while_active() {
        let mut doc = doc_with(
            r#"<svg><rect id="r" width="1"><set attributeName="width" to="30"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("30"));
        doc.set_smil_time(100.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("30"));
    }

    #[test]
    fn discrete_and_repeats() {
        let mut doc = doc_with(
            r#"<svg><rect id="r" width="0"><animate attributeName="width" dur="3s"
               calcMode="discrete" values="1;2;3" repeatCount="2" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        for (time, want) in [(0.0, "1"), (1.0, "2"), (2.0, "3"), (3.0, "1"), (4.5, "2")] {
            doc.set_smil_time(time);
            assert_eq!(
                animated_attribute(&doc, r, "width").as_deref(),
                Some(want),
                "at {time}"
            );
        }
        doc.set_smil_time(7.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("3"));
    }

    #[test]
    fn indefinite_repeat_and_repeat_dur() {
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="r" dur="1s" values="0;10"
               repeatCount="indefinite"/><set attributeName="cx" to="5" repeatDur="2s"
               fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(1.5);
        assert_eq!(animated_attribute(&doc, r, "r").as_deref(), Some("5"));
        doc.set_smil_time(2.5);
        assert_eq!(animated_attribute(&doc, r, "cx").as_deref(), Some("5"));
    }

    #[test]
    fn freeze_holds_the_value_at_the_end_of_the_active_duration() {
        // A fractional repeatCount freezes at the progress reached when the active duration ends.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="2s" repeatCount="1.5"
               values="0;10" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(2.5);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("2.5"));
        doc.set_smil_time(3.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("5"));
        doc.set_smil_time(10.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("5"));

        // A repeatDur that cuts a repeat freezes at the cut; an exact multiple freezes at the end.
        for (repeat_dur, want) in [("3s", "5"), ("4s", "10")] {
            let mut doc = doc_with(&format!(
                r#"<svg><rect id="r"><animate attributeName="width" dur="2s"
                   repeatCount="indefinite" repeatDur="{repeat_dur}" values="0;10"
                   fill="freeze"/></rect></svg>"#
            ));
            let r = find(&doc, "rect");
            doc.set_smil_time(10.0);
            assert_eq!(
                animated_attribute(&doc, r, "width").as_deref(),
                Some(want),
                "repeatDur {repeat_dur}"
            );
        }

        // An indefinite simple duration with a finite repeatDur holds its first value when frozen.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="indefinite"
               repeatDur="2s" values="0;10" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(1.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("0"));
        doc.set_smil_time(5.0);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("0"));
    }

    #[test]
    fn later_activation_overrides_earlier_animations() {
        // The second animation in document order begins earlier, so the first has priority while
        // both are active.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="10s" begin="2s"
               values="5;5" fill="freeze"/><animate attributeName="width" dur="10s" begin="0s"
               values="1;1" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(1.5);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("1"));
        doc.set_smil_time(2.5);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("5"));
    }

    #[test]
    fn lengths_and_colours_interpolate() {
        assert_eq!(interpolate("10px", "20px", 0.25).as_deref(), Some("12.5px"));
        assert_eq!(interpolate("1in", "2in", 0.5).as_deref(), Some("1.5in"));
        assert_eq!(interpolate("1in", "96px", 0.5).as_deref(), Some("96px"));
        assert_eq!(interpolate("1%", "2%", 0.5).as_deref(), Some("1.5%"));
        assert_eq!(
            interpolate("#000000", "#ffffff", 0.5).as_deref(),
            Some("#808080")
        );
        assert_eq!(interpolate("red", "blue", 0.5).as_deref(), Some("#800080"));
    }

    #[test]
    fn by_adds_to_the_underlying_value() {
        let mut doc = doc_with(
            r#"<svg><rect id="r" x="5"><animate attributeName="x" dur="2s" by="10"
               fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(1.0);
        assert_eq!(animated_attribute(&doc, r, "x").as_deref(), Some("10"));
    }

    #[test]
    fn href_targeted_animation_is_found() {
        let mut doc = doc_with(
            r##"<svg><rect id="r" width="1"/><animate href="#r" attributeName="width"
               dur="1s" from="2" to="4" fill="freeze"/></svg>"##,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.5);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("3"));
    }

    #[test]
    fn malformed_animations_are_ignored() {
        for body in [
            r#"<rect id="r"><animate attributeName="width" dur="nope" to="1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values=";"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" begin="bad" to="1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1e3s" to="1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" begin="1e1s" to="1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" repeatCount="-1" to="1"/></rect>"#,
            r#"<rect id="r"><set attributeName="width"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="1;;2"/></rect>"#,
        ] {
            let mut doc = doc_with(&format!("<svg>{body}</svg>"));
            let r = find(&doc, "rect");
            doc.set_smil_time(0.25);
            assert_eq!(animated_attribute(&doc, r, "width"), None, "{body}");
        }
    }

    #[test]
    fn bounds_are_enforced_on_hostile_values() {
        let values = (0..5000)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(";");
        let body = format!(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s" values="{values}"/></rect></svg>"#
        );
        let mut doc = doc_with(&body);
        let r = find(&doc, "rect");
        doc.set_smil_time(0.5);
        // More values than MAX_VALUES: the animation is ignored, bounded work.
        assert_eq!(animated_attribute(&doc, r, "width"), None);
    }

    #[test]
    fn clock_is_clamped() {
        let mut doc = Document::new();
        doc.set_smil_time(-5.0);
        assert_eq!(doc.smil_time(), 0.0);
        doc.set_smil_time(1e30);
        assert_eq!(doc.smil_time(), 1e9);
        doc.set_smil_time(f64::NAN);
        assert_eq!(doc.smil_time(), 1e9);
        assert!(!doc.smil_paused());
        doc.set_smil_paused(true);
        assert!(doc.smil_paused());
    }
}
