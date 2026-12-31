//! Value animation from SVG SMIL (`<animate>` and `<set>`) for the document's animation clock.
//!
//! This is the part of SMIL Animation 1 that turns the clock (`Document::smil_time`) and the
//! animation elements into the animated value of an attribute. The clock never advances on its
//! own: script sets it with `SVGSVGElement.setCurrentTime()`, so the pause state recorded by
//! `pauseAnimations()` is reported but does not freeze a running clock. It supports the SMIL
//! sandwich for `replace` and `sum` animations with a simple `begin` offset, a simple `dur`,
//! `repeatCount` and `repeatDur`, `fill` (`remove` or `freeze`), `calcMode` `linear`, `discrete`,
//! `spline` and `paced`, `keyTimes`, `keySplines`, `values`, `from`, `to` and `by`, and
//! interpolation of numbers, lengths, colours, point lists and simple path data. Animations apply
//! in activation order (ascending `begin`, document order for equal `begin`), each later one
//! replacing or, with `additive="sum"`, adding to the value of the earlier ones (SMIL Animation 1
//! §3.3.5).
//!
//! `keyTimes` and `keySplines` are validated as SMIL Animation 1 §3.2.3 and §3.2.4 require:
//! `keyTimes` has one time per value, starts at 0, is non-decreasing and ends at 1 for `linear`
//! and `spline`; `keySplines` has one cubic Bézier control point set per interval, all in 0..=1,
//! and is required for `spline`. `paced` places the values by the Euclidean distance between
//! consecutive values and ignores `keyTimes`/`keySplines`; when the values have no distance it
//! falls back to `linear` (SMIL Animation 1 §3.2.2). Path data interpolates and adds when both
//! values have the same command sequence and arc flags agree. Values that do not interpolate
//! switch discretely at the half-way point of their interval.
//!
//! Not supported here (separate tasks): only `<animate>` and `<set>` (not `<animateMotion>`,
//! `<animateTransform>` or `<animateColor>`), `accumulate`, `min`/`max`, `end`, `restart`, event
//! and syncbase timing, `beginElement()` and animation events, and full or partial clock values
//! (`hh:mm:ss`, `mm:ss`). `attributeType="CSS"` is sampled like `XML` because CSS properties are
//! not animated here. Animations are attached to the target as children, or anywhere in the
//! document with an `href="#id"` reference.
//!
//! All work is bounded: at most [`MAX_ANIMATIONS`] animations per lookup, [`MAX_VALUES`] values
//! per animation, [`MAX_VALUE_BYTES`] per value, [`MAX_PATH_COMMANDS`] path commands per value and
//! [`MAX_SCAN_NODES`] nodes visited when scanning children or the document for animation elements.
//! Cubic Bézier inversion uses the bounded bisection in [`crate::transition::cubic_bezier`]. The
//! document scan for `href` animations is done once per [`SmilHrefIndex`]: a pass over many
//! elements (the cascade, an SVG snapshot) builds one index and looks every element up in it, so
//! its cost does not grow with the number of elements times the size of the document.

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
/// Most path commands in one interpolated `d` value.
pub const MAX_PATH_COMMANDS: usize = 1024;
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
        let mut result: Option<String> = None;
        for animation in &group {
            let Some(effect) = sample(animation, base, time) else {
                continue;
            };
            match effect.additive {
                Additive::Replace => result = Some(effect.value),
                Additive::Sum => {
                    // Add to the result of the lower-priority animations (the base value if
                    // there are none). Attributes that do not support addition replace.
                    let sum = result
                        .as_deref()
                        .or(base)
                        .and_then(|underlying| add_values(underlying, &effect.value));
                    result = Some(sum.unwrap_or(effect.value));
                }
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
    Spline,
    Paced,
}

/// How an animation combines its value with the underlying value (SMIL Animation 1 §3.3.5).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Additive {
    Replace,
    Sum,
}

/// The values an animation interpolates.
enum Source {
    List(Vec<String>),
    /// A `by` animation: the effective value is `[0, by]`, added to the underlying value.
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
    key_times: Option<Vec<f64>>,
    key_splines: Option<Vec<[f64; 4]>>,
    additive: Additive,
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

/// The value an active animation produces, and how it combines with lower layers.
struct Effect {
    value: String,
    additive: Additive,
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
            Some("spline") => CalcMode::Spline,
            Some("paced") => CalcMode::Paced,
            _ => CalcMode::Linear,
        }
    };
    let additive = match e.attr("additive").map(str::trim) {
        Some("sum") => Additive::Sum,
        _ => Additive::Replace,
    };
    let (source, count) = if is_set {
        let to = e.attr("to")?.trim();
        if to.is_empty() || to.len() > MAX_VALUE_BYTES {
            return None;
        }
        (Source::Set(to.to_owned()), 1)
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
        let n = list.len();
        (Source::List(list), n)
    } else {
        let from = e.attr("from").map(str::trim).filter(|s| !s.is_empty());
        let to = e.attr("to").map(str::trim).filter(|s| !s.is_empty());
        let by = e.attr("by").map(str::trim).filter(|s| !s.is_empty());
        for v in [from, to, by].into_iter().flatten() {
            if v.len() > MAX_VALUE_BYTES {
                return None;
            }
        }
        let source = match (from, to, by) {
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
        };
        (source, 2)
    };
    // SMIL Animation 1 §3.2.3: keyTimes is ignored for paced animations and <set>.
    let key_times = if is_set || mode == CalcMode::Paced {
        None
    } else {
        match e.attr("keyTimes") {
            Some(text) => Some(parse_key_times(text, count, mode)?),
            None => None,
        }
    };
    // SMIL Animation 1 §3.2.4: keySplines is required for spline and ignored otherwise.
    let key_splines = if !is_set && mode == CalcMode::Spline && count > 1 {
        Some(parse_key_splines(e.attr("keySplines")?, count - 1)?)
    } else {
        None
    };
    Some(Animation {
        begin,
        dur,
        repeat,
        repeat_dur,
        freeze,
        mode,
        key_times,
        key_splines,
        additive,
        source,
    })
}

/// Parses and validates a `keyTimes` list for `count` values.
fn parse_key_times(text: &str, count: usize, mode: CalcMode) -> Option<Vec<f64>> {
    if text.len() > MAX_VALUES * 64 {
        return None;
    }
    let trimmed = text.trim();
    let body = trimmed.strip_suffix(';').unwrap_or(trimmed);
    if body.is_empty() {
        return None;
    }
    let mut times = Vec::new();
    for item in body.split(';') {
        if times.len() >= MAX_VALUES {
            return None;
        }
        let time = parse_number(item.trim())?;
        if !(0.0..=1.0).contains(&time) {
            return None;
        }
        if let Some(&previous) = times.last()
            && time < previous
        {
            return None;
        }
        times.push(time);
    }
    if times.len() != count {
        return None;
    }
    let first = *times.first()?;
    let last = *times.last()?;
    match mode {
        CalcMode::Discrete => {
            if first != 0.0 {
                return None;
            }
        }
        CalcMode::Linear | CalcMode::Spline => {
            if first != 0.0 || last != 1.0 {
                return None;
            }
        }
        CalcMode::Paced => return None,
    }
    Some(times)
}

/// Parses and validates a `keySplines` list with `intervals` control point sets, each four
/// numbers in 0..=1 separated by whitespace and/or commas.
fn parse_key_splines(text: &str, intervals: usize) -> Option<Vec<[f64; 4]>> {
    if text.len() > MAX_VALUES * 64 {
        return None;
    }
    let trimmed = text.trim();
    let body = trimmed.strip_suffix(';').unwrap_or(trimmed);
    if body.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for item in body.split(';') {
        if out.len() >= MAX_VALUES {
            return None;
        }
        out.push(parse_spline(item)?);
    }
    (out.len() == intervals).then_some(out)
}

fn parse_spline(item: &str) -> Option<[f64; 4]> {
    let bytes = item.as_bytes();
    let mut i = 0usize;
    let mut out = [0.0f64; 4];
    for slot in &mut out {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let value = scan_number(bytes, &mut i)?;
        if !(0.0..=1.0).contains(&value) {
            return None;
        }
        *slot = value;
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    (i == bytes.len()).then_some(out)
}

/// Evaluates `animation` at `time`: the effect value for an active or frozen animation.
fn sample(animation: &Animation, base: Option<&str>, time: f64) -> Option<Effect> {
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
    let value = sample_progress(&values, animation, progress);
    let additive = if matches!(animation.source, Source::By(_)) {
        // SMIL Animation 1 §3.5.2: `by` is relative to the underlying value.
        Additive::Sum
    } else {
        animation.additive
    };
    Some(Effect { value, additive })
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
        Source::By(by) => Some(vec![zero_like(by)?, by.clone()]),
    }
}

/// The zero of the value type of `v`, for a `by` animation starting from zero.
fn zero_like(v: &str) -> Option<String> {
    if parse_number(v).is_some() {
        Some("0".to_owned())
    } else if let Some(points) = parse_points(v) {
        Some(points_text(&vec![0.0; points.len()]))
    } else if let Some((_, _, suffix)) = parse_length(v) {
        Some(format!("0{suffix}"))
    } else if parse_color(v).is_some() {
        Some("#000000".to_owned())
    } else {
        None
    }
}

/// Picks or interpolates the value at `progress` (`0..=1`) for the animation's controls.
fn sample_progress(values: &[String], animation: &Animation, progress: f64) -> String {
    let n = values.len();
    if n == 0 {
        return String::new();
    }
    if n == 1 {
        return values[0].clone();
    }
    let progress = progress.clamp(0.0, 1.0);
    match animation.mode {
        CalcMode::Discrete => {
            let index = if let Some(keys) = animation.key_times.as_deref() {
                let mut index = 0usize;
                for (i, &key) in keys.iter().enumerate() {
                    if key <= progress {
                        index = i;
                    } else {
                        break;
                    }
                }
                index
            } else {
                (progress * n as f64).floor() as usize
            };
            values[index.min(n - 1)].clone()
        }
        CalcMode::Linear => sample_keys(values, animation.key_times.as_deref(), None, progress),
        CalcMode::Spline => sample_keys(
            values,
            animation.key_times.as_deref(),
            Some(animation.key_splines.as_deref().unwrap_or(&[])),
            progress,
        ),
        CalcMode::Paced => match paced_key_times(values) {
            Some(keys) if keys.last().is_some_and(|&last| last > 0.0) => {
                sample_keys(values, Some(&keys), None, progress)
            }
            Some(_) => values[0].clone(),
            // No distance for these values: paced falls back to linear (SMIL Animation 1 §3.2.2).
            None => sample_keys(values, None, None, progress),
        },
    }
}

/// The key time of value `i`: the explicit list, or evenly spaced over `0..=1`.
fn key_time(keys: Option<&[f64]>, i: usize, n: usize) -> f64 {
    match keys {
        Some(keys) if i < keys.len() => keys[i],
        _ if n > 1 => i as f64 / (n - 1) as f64,
        _ => 0.0,
    }
}

/// Samples a linear or spline animation between key frames.
fn sample_keys(
    values: &[String],
    keys: Option<&[f64]>,
    splines: Option<&[[f64; 4]]>,
    progress: f64,
) -> String {
    let n = values.len();
    if n == 0 {
        return String::new();
    }
    if n == 1 {
        return values[0].clone();
    }
    let progress = progress.clamp(0.0, 1.0);
    let mut segment = n - 1;
    for i in 0..n - 1 {
        if progress < key_time(keys, i + 1, n) {
            segment = i;
            break;
        }
    }
    if segment >= n - 1 {
        return values[n - 1].clone();
    }
    let start = key_time(keys, segment, n);
    let end = key_time(keys, segment + 1, n);
    let mut fraction = if end > start {
        ((progress - start) / (end - start)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if let Some(control) = splines.and_then(|splines| splines.get(segment)) {
        let [x1, y1, x2, y2] = *control;
        fraction = f64::from(crate::transition::cubic_bezier(
            x1 as f32,
            y1 as f32,
            x2 as f32,
            y2 as f32,
            fraction as f32,
        ))
        .clamp(0.0, 1.0);
    }
    if fraction <= 0.0 {
        return values[segment].clone();
    }
    if fraction >= 1.0 {
        return values[segment + 1].clone();
    }
    match interpolate(&values[segment], &values[segment + 1], fraction) {
        Some(value) => value,
        // Values that do not interpolate switch at the half-way point.
        None => {
            if fraction < 0.5 {
                values[segment].clone()
            } else {
                values[segment + 1].clone()
            }
        }
    }
}

/// Key times for a paced animation: cumulative Euclidean distance between consecutive values,
/// normalised to `0..=1`. `None` when any pair has no distance (the caller falls back to linear).
fn paced_key_times(values: &[String]) -> Option<Vec<f64>> {
    let n = values.len();
    let mut keys = Vec::with_capacity(n);
    keys.push(0.0);
    let mut total = 0.0f64;
    for pair in values.windows(2) {
        let distance = value_distance(&pair[0], &pair[1])?;
        if !distance.is_finite() || distance < 0.0 {
            return None;
        }
        total += distance;
        if !total.is_finite() {
            return None;
        }
        keys.push(total);
    }
    if total > 0.0 {
        for key in &mut keys {
            *key /= total;
        }
    }
    Some(keys)
}

/// The distance between two attribute values for paced animation: the absolute difference of
/// numbers or same-unit lengths, the Euclidean distance over colour channels or the numeric
/// components of point lists and path data. `None` when the values have no common distance.
fn value_distance(a: &str, b: &str) -> Option<f64> {
    let a = a.trim();
    let b = b.trim();
    if let (Some(x), Some(y)) = (parse_number(a), parse_number(b)) {
        return Some((x - y).abs());
    }
    if let (Some(x), Some(y)) = (parse_points(a), parse_points(b)) {
        if x.len() != y.len() {
            return None;
        }
        return distance_of(&x, &y);
    }
    if let (Some(x), Some(y)) = (parse_path(a), parse_path(b)) {
        return path_distance(&x, &y);
    }
    if let (Some((x, ua, sa)), Some((y, ub, sb))) = (parse_length(a), parse_length(b)) {
        if ua == ub && sa.eq_ignore_ascii_case(sb) {
            return Some((x - y).abs());
        }
        if let (Some(fa), Some(fb)) = (ua.px(), ub.px()) {
            return Some((x * fa - y * fb).abs());
        }
        return None;
    }
    if let (Some(x), Some(y)) = (parse_color(a), parse_color(b)) {
        let channels = [
            f64::from(x.r) - f64::from(y.r),
            f64::from(x.g) - f64::from(y.g),
            f64::from(x.b) - f64::from(y.b),
            f64::from(x.a) - f64::from(y.a),
        ];
        return Some(channels.iter().map(|d| d * d).sum::<f64>().sqrt());
    }
    None
}

fn distance_of(a: &[f64], b: &[f64]) -> Option<f64> {
    (a.len() == b.len()).then(|| {
        let mut sum = 0.0;
        for (&x, &y) in a.iter().zip(b) {
            let d = x - y;
            sum += d * d;
        }
        sum.sqrt()
    })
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

/// Scans one number starting at `*i` and advances past it.
fn scan_number(bytes: &[u8], i: &mut usize) -> Option<f64> {
    let start = *i;
    let len = bytes.len();
    if *i < len && (bytes[*i] == b'+' || bytes[*i] == b'-') {
        *i += 1;
    }
    let mut digits = 0usize;
    while *i < len && bytes[*i].is_ascii_digit() {
        *i += 1;
        digits += 1;
    }
    if *i < len && bytes[*i] == b'.' {
        *i += 1;
        let first = *i;
        while *i < len && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        digits += *i - first;
    }
    if digits == 0 {
        return None;
    }
    if *i < len && (bytes[*i] == b'e' || bytes[*i] == b'E') {
        let save = *i;
        *i += 1;
        if *i < len && (bytes[*i] == b'+' || bytes[*i] == b'-') {
            *i += 1;
        }
        let first = *i;
        while *i < len && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i == first {
            *i = save;
        }
    }
    let text = std::str::from_utf8(&bytes[start..*i]).ok()?;
    parse_number(text)
}

/// A whitespace- or comma-separated list of numbers, such as an SVG `points` value.
fn parse_number_list(text: &str) -> Option<Vec<f64>> {
    if text.len() > MAX_VALUE_BYTES {
        return None;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        out.push(scan_number(bytes, &mut i)?);
    }
    Some(out)
}

/// An SVG `points` list: an even number of coordinates (at least one pair).
fn parse_points(text: &str) -> Option<Vec<f64>> {
    let numbers = parse_number_list(text.trim())?;
    (numbers.len() >= 2 && numbers.len() % 2 == 0).then_some(numbers)
}

fn points_text(points: &[f64]) -> String {
    let mut out = String::new();
    for pair in points.chunks_exact(2) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&number_text(pair[0]));
        out.push(',');
        out.push_str(&number_text(pair[1]));
    }
    out
}

/// One SVG path command with its arguments, in the form written (implicit repeats expanded).
#[derive(Clone, PartialEq)]
struct PathCommand {
    cmd: u8,
    args: Vec<f64>,
}

fn path_arg_count(cmd: u8) -> Option<usize> {
    Some(match cmd {
        b'M' | b'm' | b'L' | b'l' | b'T' | b't' => 2,
        b'H' | b'h' | b'V' | b'v' => 1,
        b'C' | b'c' => 6,
        b'S' | b's' | b'Q' | b'q' => 4,
        b'A' | b'a' => 7,
        b'Z' | b'z' => 0,
        _ => return None,
    })
}

/// Parses simple SVG path data for interpolation: the command letters and their numeric
/// arguments, with implicit repeated commands expanded (SVG 1.1 §8.3.9). Only the geometry that
/// `interpolate` and `add_values` compare is kept; validation of the curve semantics is left to
/// the SVG renderer. Bounded by [`MAX_VALUE_BYTES`] and [`MAX_PATH_COMMANDS`].
fn parse_path(text: &str) -> Option<Vec<PathCommand>> {
    if text.len() > MAX_VALUE_BYTES {
        return None;
    }
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut out: Vec<PathCommand> = Vec::new();
    let mut current: Option<u8> = None;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i].is_ascii_alphabetic() {
            let cmd = bytes[i];
            path_arg_count(cmd)?;
            i += 1;
            if matches!(cmd, b'Z' | b'z') {
                if out.len() >= MAX_PATH_COMMANDS {
                    return None;
                }
                out.push(PathCommand {
                    cmd,
                    args: Vec::new(),
                });
                current = None;
                continue;
            }
            current = Some(cmd);
        } else {
            // No command letter: repeat the previous command, or line-to after the first
            // coordinate pair of a moveto.
            current = Some(match current? {
                b'M' => b'L',
                b'm' => b'l',
                cmd if !matches!(cmd, b'Z' | b'z') => cmd,
                _ => return None,
            });
        }
        let cmd = current?;
        let count = path_arg_count(cmd)?;
        if count == 0 {
            continue;
        }
        let mut args = Vec::with_capacity(count);
        for k in 0..count {
            while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
                i += 1;
            }
            if matches!(cmd, b'A' | b'a') && (k == 3 || k == 4) {
                // Arc flags are single digits and may be written without a separator.
                let flag = *bytes.get(i)?;
                if flag != b'0' && flag != b'1' {
                    return None;
                }
                i += 1;
                args.push(f64::from(flag - b'0'));
                continue;
            }
            args.push(scan_number(bytes, &mut i)?);
        }
        if out.len() >= MAX_PATH_COMMANDS {
            return None;
        }
        out.push(PathCommand { cmd, args });
        if matches!(cmd, b'M' | b'm') {
            current = Some(if cmd == b'M' { b'L' } else { b'l' });
        }
    }
    (!out.is_empty()).then_some(out)
}

fn path_text(commands: &[PathCommand]) -> String {
    let mut out = String::new();
    for (i, command) in commands.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push(char::from(command.cmd));
        for (k, &arg) in command.args.iter().enumerate() {
            if k > 0 {
                out.push(' ');
            }
            out.push_str(&number_text(arg));
        }
    }
    out
}

fn same_path(a: &[PathCommand], b: &[PathCommand]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.cmd == y.cmd && x.args.len() == y.args.len())
}

fn path_distance(a: &[PathCommand], b: &[PathCommand]) -> Option<f64> {
    if !same_path(a, b) {
        return None;
    }
    let mut sum = 0.0;
    for (ca, cb) in a.iter().zip(b) {
        for (k, (&x, &y)) in ca.args.iter().zip(&cb.args).enumerate() {
            if matches!(ca.cmd, b'A' | b'a') && (k == 3 || k == 4) {
                if x != y {
                    return None;
                }
                continue;
            }
            let d = x - y;
            sum += d * d;
        }
    }
    Some(sum.sqrt())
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
    // Scan the numeric prefix: an `e` is part of an exponent only when digits follow it, so
    // `1em` and `1ex` scan as the number `1` and the unit `em`/`ex`.
    let mut end = 0usize;
    let value = scan_number(s.as_bytes(), &mut end)?;
    let unit = &s[end..];
    if unit.is_empty() {
        return Some((value, Unit::Number, ""));
    }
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
    if let (Some(x), Some(y)) = (parse_points(a), parse_points(b)) {
        if x.len() != y.len() {
            return None;
        }
        let mixed: Vec<f64> = x.iter().zip(&y).map(|(&x, &y)| mix(x, y, p)).collect();
        return Some(points_text(&mixed));
    }
    if let (Some(x), Some(y)) = (parse_path(a), parse_path(b)) {
        if !same_path(&x, &y) {
            return None;
        }
        let mut out = Vec::with_capacity(x.len());
        for (ca, cb) in x.iter().zip(&y) {
            let mut args = Vec::with_capacity(ca.args.len());
            for (k, (&vx, &vy)) in ca.args.iter().zip(&cb.args).enumerate() {
                if matches!(ca.cmd, b'A' | b'a') && (k == 3 || k == 4) {
                    if vx != vy {
                        return None;
                    }
                    args.push(vx);
                } else {
                    args.push(mix(vx, vy, p));
                }
            }
            out.push(PathCommand { cmd: ca.cmd, args });
        }
        return Some(path_text(&out));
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

/// Adds `by` to `base`: the `additive="sum"` composition of SMIL Animation 1 §3.3.5, also used
/// for the value of a `by` animation.
fn add_values(base: &str, by: &str) -> Option<String> {
    let base = base.trim();
    let by = by.trim();
    if let (Some(x), Some(y)) = (parse_number(base), parse_number(by)) {
        return Some(number_text(x + y));
    }
    if let (Some(x), Some(y)) = (parse_points(base), parse_points(by)) {
        if x.len() != y.len() {
            return None;
        }
        let summed: Vec<f64> = x.iter().zip(&y).map(|(&x, &y)| x + y).collect();
        return Some(points_text(&summed));
    }
    if let (Some(x), Some(y)) = (parse_path(base), parse_path(by)) {
        if !same_path(&x, &y) {
            return None;
        }
        let mut out = Vec::with_capacity(x.len());
        for (ca, cb) in x.iter().zip(&y) {
            let mut args = Vec::with_capacity(ca.args.len());
            for (k, (&vx, &vy)) in ca.args.iter().zip(&cb.args).enumerate() {
                if matches!(ca.cmd, b'A' | b'a') && (k == 3 || k == 4) {
                    if vx != vy {
                        return None;
                    }
                    args.push(vx);
                } else {
                    args.push(vx + vy);
                }
            }
            out.push(PathCommand { cmd: ca.cmd, args });
        }
        return Some(path_text(&out));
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
        assert_eq!(interpolate("1em", "3em", 0.5).as_deref(), Some("2em"));
        assert_eq!(interpolate("1ex", "3ex", 0.5).as_deref(), Some("2ex"));
        assert_eq!(interpolate("1e2px", "3e2px", 0.5).as_deref(), Some("200px"));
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

    fn anim_num(doc: &mut Document, r: NodeId, name: &str, time: f64) -> f64 {
        doc.set_smil_time(time);
        let value = animated_attribute(doc, r, name).expect("animated value");
        parse_number(&value).expect("number")
    }

    #[test]
    fn key_times_place_each_interval() {
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               values="0;10;20" keyTimes="0;0.25;1" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        for (time, want) in [(0.125, 5.0), (0.25, 10.0), (0.625, 15.0), (1.0, 20.0)] {
            let got = anim_num(&mut doc, r, "width", time);
            assert!((got - want).abs() < 1e-3, "at {time}: {got} != {want}");
        }

        // Discrete key times choose the last value whose time has been reached.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="discrete" values="1;2;3" keyTimes="0;0.5;0.75"
               fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        for (time, want) in [
            (0.0, "1"),
            (0.49, "1"),
            (0.5, "2"),
            (0.74, "2"),
            (0.75, "3"),
            (1.0, "3"),
        ] {
            doc.set_smil_time(time);
            assert_eq!(
                animated_attribute(&doc, r, "width").as_deref(),
                Some(want),
                "at {time}"
            );
        }

        // A trailing semicolon is accepted.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               values="0;10" keyTimes="0;1;" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!((anim_num(&mut doc, r, "width", 0.5) - 5.0).abs() < 1e-3);
    }

    #[test]
    fn spline_easing_follows_key_splines() {
        // Identity control points match linear interpolation and accept a trailing semicolon.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="spline" values="0;100" keySplines="0 0 1 1;" fill="freeze"/>
               </rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!((anim_num(&mut doc, r, "width", 0.5) - 50.0).abs() < 1e-2);

        // Ease-in slows the start: the half-way time is about 31.535%.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="spline" values="0;100" keySplines="0.42 0 1 1" fill="freeze"/>
               </rect></svg>"#,
        );
        let r = find(&doc, "rect");
        let half = anim_num(&mut doc, r, "width", 0.5);
        assert!((31.0..32.0).contains(&half), "ease-in half {half}");
        assert!((anim_num(&mut doc, r, "width", 0.0) - 0.0).abs() < 1e-6);
        assert!((anim_num(&mut doc, r, "width", 1.0) - 100.0).abs() < 1e-6);

        // Symmetric control points keep the midpoint and slow the end.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="spline" values="0;100" keySplines="0 0 0 1" fill="freeze"/>
               </rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!(anim_num(&mut doc, r, "width", 0.5) > 85.0);

        // Each interval has its own spline, and keyTimes chooses the interval.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="spline" values="0;10;20" keyTimes="0;0.5;1"
               keySplines="0 0 1 1;0.5 0 0.5 1" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        // The symmetric second spline maps the mid-point of its interval to itself.
        assert!((anim_num(&mut doc, r, "width", 0.75) - 15.0).abs() < 1e-2);
        assert!((anim_num(&mut doc, r, "width", 0.25) - 5.0).abs() < 1e-2);
    }

    #[test]
    fn paced_places_values_by_distance() {
        // The second interval is one tenth of the first, so it takes one tenth of the time.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="paced" values="0;10;11" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        for (time, want) in [(0.5, 5.5), (0.9, 9.9), (0.95, 10.45), (1.0, 11.0)] {
            let got = anim_num(&mut doc, r, "width", time);
            assert!((got - want).abs() < 1e-3, "at {time}: {got} != {want}");
        }

        // Lengths use their own units.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="paced" values="0px;10px;40px" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.25);
        assert_eq!(
            animated_attribute(&doc, r, "width").as_deref(),
            Some("10px")
        );
        doc.set_smil_time(0.5);
        assert_eq!(
            animated_attribute(&doc, r, "width").as_deref(),
            Some("20px")
        );

        // Point lists interpolate and are paced by their coordinate distance.
        let mut doc = doc_with(
            r#"<svg><polygon id="r"><animate attributeName="points" dur="1s"
               calcMode="paced" values="0,0 0,0;10,0 0,0;10,0 20,0"
               fill="freeze"/></polygon></svg>"#,
        );
        let r = find(&doc, "polygon");
        doc.set_smil_time(0.5);
        assert_eq!(
            animated_attribute(&doc, r, "points").as_deref(),
            Some("10,0 5,0")
        );
        // Linear interpolation of a point list works too.
        let mut doc = doc_with(
            r#"<svg><polygon id="r"><animate attributeName="points" dur="1s"
               values="0,0 0,0;10,20 30,40" fill="freeze"/></polygon></svg>"#,
        );
        let r = find(&doc, "polygon");
        doc.set_smil_time(0.25);
        assert_eq!(
            animated_attribute(&doc, r, "points").as_deref(),
            Some("2.5,5 7.5,10")
        );

        // Path data interpolates when the commands match and is paced by parameter distance.
        let mut doc = doc_with(
            r#"<svg><path id="r"><animate attributeName="d" dur="1s"
               calcMode="paced" values="M0 0 L1 0;M0 0 L2 0;M0 0 L10 0"
               fill="freeze"/></path></svg>"#,
        );
        let r = find(&doc, "path");
        doc.set_smil_time(0.5);
        assert_eq!(
            animated_attribute(&doc, r, "d").as_deref(),
            Some("M0 0 L5.5 0")
        );
        let mut doc = doc_with(
            r#"<svg><path id="r"><animate attributeName="d" dur="1s"
               values="M0 0 L0 0;M0 0 L10 20" fill="freeze"/></path></svg>"#,
        );
        let r = find(&doc, "path");
        doc.set_smil_time(0.25);
        assert_eq!(
            animated_attribute(&doc, r, "d").as_deref(),
            Some("M0 0 L2.5 5")
        );

        // Values without a distance fall back to linear; identical values hold.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="paced" values="foo;bar;baz" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.1);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("foo"));
        doc.set_smil_time(0.4);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("bar"));
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               calcMode="paced" values="5;5;5" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.5);
        assert_eq!(animated_attribute(&doc, r, "width").as_deref(), Some("5"));
    }

    #[test]
    fn additive_sum_adds_to_the_underlying_value() {
        // A single sum animation adds its value to the base attribute.
        let mut doc = doc_with(
            r#"<svg><rect id="r" x="5"><animate attributeName="x" dur="1s"
               from="0" to="10" additive="sum" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!((anim_num(&mut doc, r, "x", 0.5) - 10.0).abs() < 1e-3);
        assert!((anim_num(&mut doc, r, "x", 2.0) - 15.0).abs() < 1e-3);

        // Lengths and colours add.
        let mut doc = doc_with(
            r##"<svg><rect id="r" width="10px" fill="#102030"><animate attributeName="width"
               dur="1s" from="0px" to="10px" additive="sum" fill="freeze"/>
               <animate attributeName="fill" dur="1s" from="#010101" to="#050505"
               additive="sum" fill="freeze"/></rect></svg>"##,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.5);
        assert_eq!(
            animated_attribute(&doc, r, "width").as_deref(),
            Some("15px")
        );
        assert_eq!(
            animated_attribute(&doc, r, "fill").as_deref(),
            Some("#132333")
        );

        // A sum animation adds to the result of a lower-priority replace animation.
        let mut doc = doc_with(
            r#"<svg><rect id="r"><animate attributeName="width" dur="1s"
               values="20;20" fill="freeze"/><animate attributeName="width" dur="1s"
               from="0" to="4" additive="sum" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!((anim_num(&mut doc, r, "width", 0.5) - 22.0).abs() < 1e-3);

        // Two sum animations accumulate in activation order; `by` is always additive.
        let mut doc = doc_with(
            r#"<svg><rect id="r" x="10"><animate attributeName="x" dur="1s"
               from="0" to="2" additive="sum" fill="freeze"/><animate attributeName="x"
               dur="1s" from="0" to="4" additive="sum" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!((anim_num(&mut doc, r, "x", 0.5) - 13.0).abs() < 1e-3);

        let mut doc = doc_with(
            r#"<svg><rect id="r" x="5"><animate attributeName="x" dur="1s" by="10"
               fill="freeze"/><animate attributeName="x" dur="1s" by="20" fill="freeze"/>
               </rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!((anim_num(&mut doc, r, "x", 0.5) - 20.0).abs() < 1e-3);

        // A point list adds componentwise; a <set> can add too; no base adds to zero.
        let mut doc = doc_with(
            r#"<svg><polygon id="r" points="1,2 3,4"><animate attributeName="points"
               dur="1s" from="0,0 0,0" to="2,2 2,2" additive="sum" fill="freeze"/>
               </polygon><rect id="s" x="5"><set attributeName="x" to="10"
               additive="sum"/></rect><rect id="t"><set attributeName="x" to="10"
               additive="sum"/></rect></svg>"#,
        );
        let r = find(&doc, "polygon");
        let s = doc
            .descendants(doc.root())
            .find(|&n| doc.element(n).is_some_and(|e| e.name == "rect"))
            .expect("second rect");
        let t = doc
            .descendants(doc.root())
            .filter(|&n| doc.element(n).is_some_and(|e| e.name == "rect"))
            .nth(1)
            .expect("third rect");
        doc.set_smil_time(0.5);
        assert_eq!(
            animated_attribute(&doc, r, "points").as_deref(),
            Some("2,3 4,5")
        );
        assert_eq!(animated_attribute(&doc, s, "x").as_deref(), Some("15"));
        assert_eq!(animated_attribute(&doc, t, "x").as_deref(), Some("10"));

        // An attribute that cannot be added replaces.
        let mut doc = doc_with(
            r#"<svg><rect id="r" fill="red"><animate attributeName="fill" dur="1s"
               values="blue;blue" additive="sum" fill="freeze"/></rect></svg>"#,
        );
        let r = find(&doc, "rect");
        doc.set_smil_time(0.5);
        // Colours do support addition (saturating), red + blue is magenta.
        assert_eq!(
            animated_attribute(&doc, r, "fill").as_deref(),
            Some("#ff00ff")
        );
    }

    #[test]
    fn malformed_key_controls_are_ignored() {
        let bodies = [
            // keyTimes count mismatch, endpoints, ordering, range and syntax.
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;10;20" keyTimes="0;1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;10;20" keyTimes="0.1;0.5;1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;10;20" keyTimes="0;0.5;0.9"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;1;2;3" keyTimes="0;0.8;0.5;1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;10" keyTimes="0;-0.5;1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;10" keyTimes="0;1.5"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;10" keyTimes="0;nan"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" values="0;10" keyTimes=""/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="discrete" values="0;10" keyTimes="0.1;1"/></rect>"#,
            // keySplines required for spline, count, range and syntax.
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10;20" keySplines="0 0 1 1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10" keySplines="0 0 1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10" keySplines="0 0 1 1 2"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10" keySplines="0 0 1 2"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10" keySplines="-0.1 0 1 1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10;20" keySplines="0 0 1 1;0 0 1 1;0 0 1 1"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10" keySplines=""/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="spline" values="0;10" keySplines="0 0 1 1;bad"/></rect>"#,
        ];
        for body in bodies {
            let mut doc = doc_with(&format!("<svg>{body}</svg>"));
            let r = find(&doc, "rect");
            doc.set_smil_time(0.5);
            assert_eq!(animated_attribute(&doc, r, "width"), None, "{body}");
        }

        // keySplines is ignored for other modes and keyTimes for paced.
        for body in [
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="linear" values="0;10" keySplines="bogus" fill="freeze"/></rect>"#,
            r#"<rect id="r"><animate attributeName="width" dur="1s" calcMode="paced" values="0;10" keyTimes="bogus" fill="freeze"/></rect>"#,
        ] {
            let mut doc = doc_with(&format!("<svg>{body}</svg>"));
            let r = find(&doc, "rect");
            assert!(
                (anim_num(&mut doc, r, "width", 0.5) - 5.0).abs() < 1e-3,
                "{body}"
            );
        }

        // Invalid additive and calcMode values fall back to replace and linear.
        let mut doc = doc_with(
            r#"<svg><rect id="r" x="1"><animate attributeName="x" dur="1s"
               values="10;20" calcMode="bogus" additive="bogus" fill="freeze"/>
               </rect></svg>"#,
        );
        let r = find(&doc, "rect");
        assert!((anim_num(&mut doc, r, "x", 0.5) - 15.0).abs() < 1e-3);
    }

    #[test]
    fn path_and_point_parsing_is_bounded() {
        for bad in [
            "",
            "   ",
            "M",
            "M0",
            "M0 0 L",
            "M0 0 X1 1",
            "M0 0 Z 1",
            "A 0 0 0 2 0 1 1",
            "M0 0 L1e999 1",
            "M0 0 C1 2 3",
        ] {
            assert!(parse_path(bad).is_none(), "{bad:?}");
        }
        assert!(parse_path("M0 0 L1 2").is_some());
        assert!(parse_path("M0 0 1 2 3 4").is_some());
        assert!(parse_path("m0 0z").is_some());
        assert!(parse_path("M0 0 A1 1 0 011 1").is_some());

        let exact = "M0 0 ".to_owned() + &"0-0".repeat(MAX_PATH_COMMANDS - 1);
        assert!(exact.len() <= MAX_VALUE_BYTES);
        assert!(parse_path(&exact).is_some());
        let too_many = "M0 0 ".to_owned() + &"0-0".repeat(MAX_PATH_COMMANDS);
        assert!(too_many.len() <= MAX_VALUE_BYTES);
        assert!(parse_path(&too_many).is_none());
        let too_long = "M0 0 ".to_owned() + &"L1 1 ".repeat(MAX_VALUE_BYTES);
        assert!(parse_path(&too_long).is_none());

        for bad in ["", "0", "0 0 1", "x y", "1e999 0", "1 0x"] {
            assert!(parse_points(bad).is_none(), "{bad:?}");
        }
        assert_eq!(parse_points("0 0 1 1"), Some(vec![0.0, 0.0, 1.0, 1.0]));
        assert_eq!(parse_points("0,0,1,1"), Some(vec![0.0, 0.0, 1.0, 1.0]));
        let huge_points = "1 ".repeat(MAX_VALUE_BYTES);
        assert!(parse_points(&huge_points).is_none());

        // Malformed path and point pairs do not interpolate or add.
        assert_eq!(interpolate("M0 0 L1 1", "M0 0 C1 1 2 2 3 3", 0.5), None);
        assert_eq!(interpolate("0,0 1,1", "0,0 1,1 2,2", 0.5), None);
        assert_eq!(
            add_values("M0 0 L1 1", "M0 0 L2 2"),
            Some("M0 0 L3 3".into())
        );
        assert_eq!(add_values("0,0 1,1", "0,0 2,2"), Some("0,0 3,3".into()));
    }
}
