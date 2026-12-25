//! An image-local presentation cascade. There is deliberately no resolver
//! for imports, URLs outside this tree, fonts or CSS script callbacks.
use crate::{N, length, path};
use std::collections::HashMap;
use tiny_skia::{self as sk, Point, Transform};

/// The declared values of an element, its custom properties too, and whether one of them may have a
/// `var()` still.
#[derive(Default, Clone)]
pub struct Style<'a>(HashMap<&'a str, &'a str>, bool);
/// The properties that an element does not take from its parent.
const OWN: [&str; 16] = [
    "opacity",
    "clip-path",
    "mask",
    "filter",
    "flood-color",
    "flood-opacity",
    "mask-type",
    "display",
    "transform",
    "transform-box",
    "transform-origin",
    "vector-effect",
    "stop-color",
    "stop-opacity",
    "width",
    "height",
];
/// How many `var()` one leads to, by its value and by its fallback.
const MAX_VARIABLES: usize = 8;

/// The name and the fallback of a value that is one `var()`.
pub(crate) fn variable(value: &str) -> Option<(&str, Option<&str>)> {
    let inner = value.trim().strip_prefix("var(")?.strip_suffix(')')?;
    let mut open = 0usize;
    for b in inner.bytes() {
        match b {
            b'(' => open += 1,
            // A `)` that ends the `var()` before the end of the value.
            b')' => open = open.checked_sub(1)?,
            _ => {}
        }
    }
    let (name, fallback) = match inner.split_once(',') {
        Some((name, fallback)) => (name, Some(fallback.trim())),
        None => (inner, None),
    };
    let name = name.trim();
    (open == 0 && name.starts_with("--")).then_some((name, fallback))
}
pub struct Rule<'a> {
    selector: &'a str,
    body: &'a str,
    /// For an image file the fragment of its URL, which `:target` is about; `None` for a
    /// snapshot of an inline element, whose document has the root and the target.
    file: Option<&'a str>,
}
/// Most rules of the sheets of an image that are used.
const MAX_RULES: usize = 512;

/// The rules of the `<style>` elements in `root`, the later and more specific ones last. `file` is
/// [`Rule::file`].
pub fn rules<'a>(root: N<'a>, file: Option<&'a str>) -> Option<Vec<Rule<'a>>> {
    let mut rules = vec![];
    let mut total = 0;
    for n in root.descendants().filter(|n| n.has_tag_name("style")) {
        let s = n.text().unwrap_or_default();
        total += s.len();
        if total > 65536 {
            return None;
        }
        for rule in s.split('}') {
            let Some((head, body)) = rule.split_once('{') else {
                continue;
            };
            let head = head.rsplit(';').next().unwrap_or_default();
            let head = head.rsplit("*/").next().unwrap_or_default();
            if body.len() > 4096 {
                continue;
            }
            for selector in head.split(',').map(str::trim) {
                if selector.len() > 128 || selector.is_empty() || selector.starts_with('@') {
                    continue;
                }
                if rules.len() == MAX_RULES {
                    break;
                }
                rules.push(Rule {
                    selector,
                    body,
                    file,
                });
            }
        }
    }
    rules.sort_by_key(|r| specificity(r.selector));
    Some(rules)
}
/// Whether `n` matches `selector`: compounds of a type, ids and classes or `type:nth-of-type(n)`,
/// and in a file (see [`Rule::file`]) `:root`, `:target` and `:not()`, with descendant and child
/// combinators. `budget` pays for the elements looked at.
fn matches(n: N<'_>, selector: &str, file: Option<&str>, budget: &mut usize) -> Option<bool> {
    let (before, last) = match selector.rfind([' ', '\t', '\n', '\r', '\x0c', '>']) {
        Some(at) => (selector[..=at].trim_end(), &selector[at + 1..]),
        None => ("", selector),
    };
    if !is(n, last, file) {
        return Some(false);
    }
    if before.is_empty() {
        return Some(true);
    }
    if let Some(before) = before.strip_suffix('>') {
        return match n.parent_element() {
            Some(parent) => {
                *budget = budget.checked_sub(selector.len())?;
                matches(parent, before.trim_end(), file, budget)
            }
            None => Some(false),
        };
    }
    let mut above = n.parent_element();
    while let Some(parent) = above {
        *budget = budget.checked_sub(selector.len())?;
        if matches(parent, before, file, budget)? {
            return Some(true);
        }
        above = parent.parent_element();
    }
    Some(false)
}

/// Whether `n` is what the compound selector `s` names.
fn is(n: N<'_>, s: &str, file: Option<&str>) -> bool {
    if let Some((tag, idx)) = s.split_once(":nth-of-type(") {
        let Some(i) = idx
            .strip_suffix(')')
            .and_then(|x| x.parse::<usize>().ok())
            .filter(|v| *v > 0 && *v <= 128)
        else {
            return false;
        };
        return n.has_tag_name(tag)
            && n.prev_siblings()
                .take(256)
                .filter(|p| p.has_tag_name(tag))
                .take(i + 1)
                .count()
                == i;
    }
    let end = s.find(['.', '#', ':']).unwrap_or(s.len());
    let (tag, mut rest) = s.split_at(end);
    if s.is_empty() || (tag != "*" && !tag.is_empty() && tag != n.tag_name().name()) {
        return false;
    }
    while let Some(kind) = rest.chars().next() {
        if let Some((inner, after)) = rest
            .strip_prefix(":not(")
            .filter(|_| file.is_some())
            .and_then(|r| r.split_once(')'))
        {
            // An argument that is not known here leaves the rule out, as if it were alone.
            let known = !inner.contains(':') || matches!(inner.trim(), ":root" | ":target");
            if !known || is(n, inner.trim(), file) {
                return false;
            }
            rest = after;
            continue;
        }
        let end = rest[1..]
            .find(['.', '#', ':'])
            .map_or(rest.len(), |i| i + 1);
        let name = &rest[1..end];
        let has = if kind == ':' {
            match (name, file) {
                ("root", Some(_)) => n == n.document().root_element(),
                ("target", Some(id)) => !id.is_empty() && n.attribute("id") == Some(id),
                _ => false,
            }
        } else if kind == '#' {
            n.attribute("id") == Some(name)
        } else {
            n.attribute("class")
                .is_some_and(|v| v.split_ascii_whitespace().any(|c| c == name))
        };
        if !has {
            return false;
        }
        rest = &rest[end..];
    }
    true
}

/// How many ids, classes and types a selector names, which orders the rules.
fn specificity(selector: &str) -> (usize, usize, usize) {
    let types = selector
        .split([' ', '\t', '\n', '\r', '\x0c', '>'])
        .filter(|s| !s.is_empty() && !s.starts_with(['.', '#', '*', ':']));
    (
        selector.matches('#').count(),
        selector.matches(['.', ':']).count(),
        types.count(),
    )
}

/// Missing components follow the specified ones in normal order. Markers
/// do not paint here, but still participate in grammar and duplicate checks.
fn stroke_first(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("normal") {
        return Some(false);
    }
    let mut seen = 0u8;
    let mut first = None;
    for key in value.split_ascii_whitespace() {
        let bit = if key.eq_ignore_ascii_case("fill") {
            1
        } else if key.eq_ignore_ascii_case("stroke") {
            2
        } else if key.eq_ignore_ascii_case("markers") {
            4
        } else {
            return None;
        };
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
        if bit != 4 {
            first.get_or_insert(bit);
        }
    }
    (seen != 0).then_some(first == Some(2))
}

/// What an element with its computed values takes only from those (see [`crate::inline`]).
pub(crate) fn is_computed(key: &str) -> bool {
    matches!(
        key,
        "fill"
            | "stroke"
            | "fill-opacity"
            | "stroke-opacity"
            | "opacity"
            | "color"
            | "fill-rule"
            | "clip-rule"
            | "stroke-width"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "stroke-miterlimit"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "stop-color"
            | "stop-opacity"
            | "font-family"
            | "font-size"
            | "font-style"
            | "font-weight"
            | "text-anchor"
            | "dominant-baseline"
            | "letter-spacing"
            | "white-space"
            | "display"
            | "visibility"
            | "vector-effect"
            | "paint-order"
    )
}

/// The value of a declaration without its `!important`, and whether it had that.
fn without_important(value: &str) -> (&str, bool) {
    match value.rsplit_once('!') {
        Some((v, mark)) if mark.trim().eq_ignore_ascii_case("important") => (v, true),
        _ => (value, false),
    }
}

impl<'a> Style<'a> {
    pub fn paint_order(&self) -> [&'static str; 2] {
        if stroke_first(self.get("paint-order")) == Some(true) {
            ["stroke", "fill"]
        } else {
            ["fill", "stroke"]
        }
    }

    pub fn get(&self, key: &str) -> &'a str {
        self.0.get(key).copied().unwrap_or("")
    }
    fn insert(&mut self, k: &'a str, v: &'a str) {
        if v.len() > 4096 || v == "inherit" {
            return;
        }
        if (k == "paint-order" && (stroke_first(v).is_some() || variable(v).is_some()))
            || k.starts_with("--")
            || matches!(
                k,
                "fill"
                    | "stroke"
                    | "fill-opacity"
                    | "stroke-opacity"
                    | "opacity"
                    | "color"
                    | "fill-rule"
                    | "clip-path"
                    | "mask"
                    | "mask-type"
                    | "filter"
                    | "flood-color"
                    | "flood-opacity"
                    | "clip-rule"
                    | "stroke-width"
                    | "stroke-linecap"
                    | "stroke-linejoin"
                    | "stroke-miterlimit"
                    | "stroke-dasharray"
                    | "stroke-dashoffset"
                    | "stop-color"
                    | "stop-opacity"
                    | "font-size"
                    | "font-family"
                    | "font-style"
                    | "font-weight"
                    | "text-anchor"
                    | "dominant-baseline"
                    | "letter-spacing"
                    | "white-space"
                    | "display"
                    | "visibility"
                    | "transform"
                    | "transform-box"
                    | "transform-origin"
                    | "vector-effect"
                    | "width"
                    | "height"
            )
        {
            self.0.insert(k, v);
            self.1 |= v.contains("var(");
        }
    }
    /// Takes the declarations of `s` that are `!important`, or those that are not.
    fn declarations(&mut self, s: &'a str, computed: bool, important: bool) {
        for d in s.split(';') {
            if let Some((key, value)) = d.split_once(':')
                && let (value, marked) = without_important(value)
                && marked == important
                && !(computed
                    && (is_computed(key.trim())
                        // The attribute of that name is no declaration here.
                        || matches!(key.trim(), "transform" | "transform-origin")))
            {
                self.insert(key.trim(), value.trim())
            }
        }
    }
    pub fn cascade(&self, n: N<'a>, rules: &[Rule<'a>], budget: &mut usize) -> Option<Self> {
        let mut st = self.clone();
        for k in OWN {
            st.0.remove(k);
        }
        let values = n.attribute(crate::inline::COMPUTED);
        let computed = values.is_some();
        for a in n.attributes() {
            if !(computed && is_computed(a.name())) {
                st.insert(a.name(), a.value())
            }
        }
        if n.attribute(("http://www.w3.org/XML/1998/namespace", "space")) == Some("preserve") {
            st.insert("white-space", "pre");
        }
        let class_cost = n.attribute("class").map_or(0, str::len);
        let mut important = Vec::new();
        for rule in rules {
            *budget = budget.checked_sub(class_cost + rule.selector.len())?;
            if matches(n, rule.selector, rule.file, budget)? {
                *budget = budget.checked_sub(rule.body.len())?;
                st.declarations(rule.body, computed, false);
                if rule.body.contains('!') {
                    important.push(rule.body);
                }
            }
        }
        if let Some(s) = n.attribute("style") {
            st.declarations(s, computed, false);
            important.push(s);
        }
        for s in important {
            st.declarations(s, computed, true)
        }
        if let Some(s) = values {
            st.declarations(s, false, false)
        }
        if std::mem::take(&mut st.1) {
            st.substitute(self, budget)?;
        }
        Some(st)
    }

    /// Gives every value that is a `var()` what it stands for. One that stands for nothing leaves
    /// the property as if it was not declared, below `parent`.
    #[inline(never)]
    fn substitute(&mut self, parent: &Self, budget: &mut usize) -> Option<()> {
        let mut open: Vec<_> = self.0.iter().map(|(&k, &v)| (k, v)).collect();
        open.retain(|(_, v)| v.contains("var("));
        let mut found = Vec::with_capacity(open.len());
        for (key, value) in open {
            let value = self.value(value, MAX_VARIABLES, budget)?;
            let kept = || (!OWN.contains(&key)).then(|| parent.0.get(key).copied());
            found.push((key, value.or_else(|| kept().flatten())));
        }
        for (key, value) in found {
            match value {
                Some(value) if key == "paint-order" && stroke_first(value).is_none() => {
                    self.0.remove(key)
                }
                Some(value) => self.0.insert(key, value),
                None => self.0.remove(key),
            };
        }
        Some(())
    }

    /// What `value` stands for: `Some(None)` for nothing. A `var()` in the middle of a value is
    /// not looked at. `None` when the budget is spent.
    fn value(&self, value: &'a str, left: usize, budget: &mut usize) -> Option<Option<&'a str>> {
        *budget = budget.checked_sub(value.len())?;
        if !value.contains("var(") {
            return Some(Some(value));
        }
        let (Some((name, fallback)), Some(left)) = (variable(value), left.checked_sub(1)) else {
            return Some(None);
        };
        if let Some(value) = self.0.get(name)
            && let Some(value) = self.value(value, left, budget)?
        {
            return Some(Some(value));
        }
        match fallback {
            Some(fallback) => self.value(fallback, left, budget),
            None => Some(None),
        }
    }
    /// The declarations of `rules` for `n`, then those of its `style`.
    pub fn declared(n: N<'a>, rules: &[Rule<'a>], budget: &mut usize) -> Option<String> {
        let mut out = String::new();
        let own = n.attribute("style").unwrap_or("");
        let class_cost = n.attribute("class").map_or(0, str::len);
        for rule in rules {
            *budget = budget.checked_sub(class_cost + rule.selector.len())?;
            if matches(n, rule.selector, rule.file, budget)? {
                out.push_str(rule.body);
                out.push(';');
            }
        }
        out.push_str(own);
        *budget = budget.checked_sub(out.len())?;
        Some(out)
    }
    pub fn opacity(&self, k: &str) -> f32 {
        length(self.get(k), 1.).unwrap_or(1.).clamp(0., 1.)
    }
    /// `flood-color` with `flood-opacity`.
    pub fn flood(&self) -> Option<sk::Color> {
        self.color(self.get("flood-color"), self.opacity("flood-opacity"))
    }
    fn color(&self, text: &str, opacity: f32) -> Option<sk::Color> {
        let text = if text.eq_ignore_ascii_case("currentColor") {
            self.get("color")
        } else {
            text
        };
        let c = lode_css::canvas_color(if text.is_empty() { "black" } else { text })?;
        Some(sk::Color::from_rgba8(
            c.r,
            c.g,
            c.b,
            (f32::from(c.a) * opacity).round() as u8,
        ))
    }
    /// How much larger the box of a shape is with its stroke, in its own coordinates.
    pub fn stroke_extent(&self) -> f32 {
        if matches!(self.get("stroke"), "" | "none")
            || self.get("vector-effect") == "non-scaling-stroke"
        {
            return 0.;
        }
        let width = length(self.get("stroke-width"), 1.).unwrap_or(1.);
        width.clamp(0., 1024.)
    }
    pub fn stroke(&self, p: &sk::Path) -> Option<sk::Stroke> {
        let width = length(self.get("stroke-width"), 1.)
            .unwrap_or(1.)
            .min(1024.);
        if width <= 0. {
            return None;
        }
        let mut stroke = sk::Stroke {
            width,
            line_cap: match self.get("stroke-linecap") {
                "round" => sk::LineCap::Round,
                "square" => sk::LineCap::Square,
                _ => sk::LineCap::Butt,
            },
            line_join: match self.get("stroke-linejoin") {
                "bevel" => sk::LineJoin::Bevel,
                "round" => sk::LineJoin::Round,
                _ => sk::LineJoin::Miter,
            },
            miter_limit: length(self.get("stroke-miterlimit"), 1.)
                .unwrap_or(4.)
                .clamp(1., 64.),
            ..Default::default()
        };
        if let Some(mut a) = path::numbers(self.get("stroke-dasharray"), 64)
            && !a.is_empty()
        {
            if a.len() % 2 == 1 {
                a.extend_from_within(..)
            }
            let step = a.iter().sum::<f32>();
            let distance = p
                .points()
                .windows(2)
                .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
                .sum::<f32>();
            if step > 0. && distance / step * a.len() as f32 > 32768. {
                return None;
            }
            let shift = length(self.get("stroke-dashoffset"), 1.).unwrap_or(0.);
            stroke.dash = sk::StrokeDash::new(a, shift);
        }
        Some(stroke)
    }
    /// What `key` (`fill` or `stroke`) paints with, `fade` times as opaque.
    pub fn shader(
        &self,
        key: &str,
        fade: f32,
        p: &sk::Path,
        scene: &mut crate::Scene<'a>,
        size: (f32, f32),
    ) -> Option<sk::Shader<'static>> {
        let text = self.get(key);
        if text == "none" || key == "stroke" && text.is_empty() {
            return None;
        }
        let alpha = self.opacity(if key == "stroke" {
            "stroke-opacity"
        } else {
            "fill-opacity"
        }) * fade;
        let Some(id) = crate::fragment(text) else {
            return self.color(text, alpha).map(sk::Shader::SolidColor);
        };
        let g = *scene.ids.get(id)?;
        let mut stops = Vec::new();
        let mut offset: f32 = 0.;
        let mut source = g;
        for _ in 0..8 {
            scene.visit(source)?;
            for stop in source.children().filter(|n| n.has_tag_name("stop")) {
                scene.visit(stop)?;
                if stops.len() >= 128 {
                    return None;
                }
                let style = self.cascade(stop, &scene.rules, &mut scene.bytes_left)?;
                let color = style.color(
                    style.get("stop-color"),
                    alpha * style.opacity("stop-opacity"),
                )?;
                offset = length(stop.attribute("offset").unwrap_or("0"), 1.)?.clamp(offset, 1.);
                stops.push(sk::GradientStop::new(offset, color));
            }
            if !stops.is_empty() {
                break;
            }
            source = *scene.ids.get(crate::href(source)?)?;
        }
        let spread = match g.attribute("spreadMethod") {
            Some("reflect") => sk::SpreadMode::Reflect,
            Some("repeat") => sk::SpreadMode::Repeat,
            _ => sk::SpreadMode::Pad,
        };
        let user = g.attribute("gradientUnits") == Some("userSpaceOnUse");
        let (w, h) = if user { size } else { (1., 1.) };
        let mut t = path::transform(g.attribute("gradientTransform").unwrap_or(""))?;
        if !user {
            t = Transform::from_bbox(p.bounds().to_non_zero_rect()?).pre_concat(t)
        }
        if !t.is_valid() {
            return None;
        }
        let at = |key: &str, basis: f32, default: f32| {
            g.attribute(key)
                .and_then(|s| length(s, basis))
                .unwrap_or(default)
        };
        match g.tag_name().name() {
            "linearGradient" => sk::LinearGradient::new(
                Point::from_xy(at("x1", w, 0.), at("y1", h, 0.)),
                Point::from_xy(at("x2", w, w), at("y2", h, 0.)),
                stops,
                spread,
                t,
            ),
            "radialGradient" => {
                let x = at("cx", w, w * 0.5);
                let y = at("cy", h, h * 0.5);
                sk::RadialGradient::new(
                    Point::from_xy(at("fx", w, x), at("fy", h, y)),
                    0.,
                    Point::from_xy(x, y),
                    at("r", w, w * 0.5),
                    stops,
                    spread,
                    t,
                )
            }
            _ => None,
        }
    }
}
