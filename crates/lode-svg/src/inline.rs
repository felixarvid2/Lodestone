//! Snapshot foreign content using the image renderer's grammar. No URLs are resolved.
use super::{MAX_DEPTH, MAX_ELEMENTS, MAX_INPUT};
use lode_css::{
    ComputedStyle, Display, GenericFamily, StyledDocument, SvgColor, SvgPaint, SvgStyle, Visibility,
};
use lode_dom::{Document, ElementData, Namespace, NodeData, NodeId};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

use crate::sprite::Part;

/// The attribute with the computed values of an element (see [`painted_source`]). It is not
/// written for an attribute of this name in the document.
pub(crate) const COMPUTED: &str = "lode-computed";
/// The attribute with the number of an element in a [`marked_source`].
pub(crate) const MARK: &str = "lode-mark";
/// Most elements outside of the `<svg>` that one refers to and that go with it.
const MAX_REFERENCES: usize = 64;

/// What the computed styles add to a snapshot.
struct Styled<'a> {
    styles: &'a StyledDocument,
    /// The ids that are in the snapshot, and those that something in it refers to.
    ids: HashSet<String>,
    wanted: Vec<String>,
    outside: &'a dyn Fn(Link<'_>) -> Option<Outside>,
    /// What comes from other files.
    parts: Vec<Arc<Part>>,
    /// In what a `<use>` shows elsewhere, where custom properties are those of the `<use>`.
    shared: bool,
    /// The custom properties that is asked for there.
    variables: Vec<String>,
    /// The `<use>` elements, and where in the text their computed values end.
    uses: Vec<(usize, NodeId)>,
}

/// Most custom properties that go with a snapshot.
const MAX_VARIABLES: usize = 64;

/// Adds the names of the custom properties in the `var()` of `text` to `names`.
fn variables(text: &str, names: &mut Vec<String>) {
    for (at, _) in text.match_indices("var(") {
        let rest = text[at + 4..].trim_start();
        let end = |c: char| !(c.is_alphanumeric() || c == '-' || c == '_');
        let name = &rest[..rest.find(end).unwrap_or(rest.len())];
        if name.starts_with("--")
            && names.len() < MAX_VARIABLES
            && !names.iter().any(|known| known == name)
        {
            names.push(name.to_owned());
        }
    }
}

/// Adds the declarations of `e` that are a `var()` to `css`, over the computed values: those hold
/// where the element is, not where a `<use>` shows it.
fn open_values(e: &ElementData, style: Option<&str>, css: &mut String) {
    let mut add = |key: &str, value: &str| {
        if crate::style::is_computed(key)
            && !key.starts_with("stop-")
            && !value.contains(';')
            && crate::style::variable(value).is_some()
        {
            let _ = write!(css, "{key}:{};", value.trim());
        }
    };
    let own = style.unwrap_or("").split(';').filter_map(|d| {
        let (key, value) = d.split_once(':')?;
        Some((key.trim(), value))
    });
    for a in e.attrs.iter().filter(|a| a.namespace.is_none()) {
        if a.value.contains("var(") && !own.clone().any(|(key, _)| key == a.name) {
            add(&a.name, &a.value);
        }
    }
    own.for_each(|(key, value)| add(key, value));
}

#[derive(Debug)]
/// What a [`Link`] refers to.
pub enum Outside {
    /// The element of the document itself with this id: the URL is the document's own.
    Document(String),
    /// An element of another file.
    Part(Arc<Part>),
    /// The picture of an `<image>`, by its key for [`crate::Pictures`].
    Picture(String),
}

/// The `href` of an element that shows something from outside of its document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Link<'a> {
    /// Of a `<use>`: more than an id.
    Use(&'a str),
    /// Of an `<image>`.
    Image(&'a str),
}

/// What `e` shows from outside of its document.
pub fn outside_link(e: &ElementData) -> Option<Link<'_>> {
    if e.namespace != Namespace::Svg || !matches!(e.name.as_str(), "use" | "image") {
        return None;
    }
    let link = e.attr("href").or_else(|| {
        let xlink = |a: &&lode_dom::Attribute| {
            a.name == "href" && a.prefix.as_deref() == Some("xlink") && a.namespace.is_none()
        };
        e.attrs.iter().find(xlink).map(|a| a.value.as_str())
    })?;
    let link = link.trim();
    if link.is_empty() || link.starts_with('#') {
        return None;
    }
    Some(match e.name.as_str() {
        "use" => Link::Use(link),
        _ => Link::Image(link),
    })
}

struct Writer<'a> {
    css: &'a str,
    styled: Option<Styled<'a>>,
    /// The elements written so far, when each gets its number.
    marks: Option<Vec<NodeId>>,
    /// The styles that give a single shape its geometry.
    measured: Option<&'a StyledDocument>,
    /// The SMIL `href` animations of the document, scanned once per snapshot when an element
    /// needs them (see [`lode_css::SmilHrefIndex`]).
    smil: std::cell::OnceCell<lode_css::SmilHrefIndex>,
    xml: String,
    nodes: usize,
    bytes: usize,
}

/// Adds `s` as text or the value of an attribute to `xml`, which can get `left` more bytes.
pub(crate) fn escape(xml: &mut String, left: &mut usize, s: &str) -> Option<()> {
    let mut push = |s: &str| {
        *left = left.checked_sub(s.len())?;
        xml.push_str(s);
        Some(())
    };
    let mut start = 0;
    for (i, c) in s.char_indices() {
        let entity = match c {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            _ => continue,
        };
        push(&s[start..i])?;
        push(entity)?;
        start = i + 1;
    }
    push(&s[start..])
}

impl Writer<'_> {
    fn push(&mut self, s: &str) -> Option<()> {
        self.bytes = self.bytes.checked_sub(s.len())?;
        self.xml.push_str(s);
        Some(())
    }
    fn escape(&mut self, s: &str) -> Option<()> {
        escape(&mut self.xml, &mut self.bytes, s)
    }
    fn visit(&mut self, d: &Document, id: NodeId, depth: usize, shape: bool) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.nodes = self.nodes.checked_sub(1)?;
        match d.data(id) {
            NodeData::Text(t) => self.escape(t),
            NodeData::Element(e) if e.namespace == Namespace::Svg => {
                if matches!(e.name.as_str(), "script" | "foreignObject" | "style") {
                    return Some(());
                }
                if !name(&e.name) || e.attrs.len() > 128 {
                    return None;
                }
                self.push("<")?;
                self.push(&e.name)?;
                if let Some(marks) = &mut self.marks {
                    let mark = format!(" {MARK}=\"{}\"", marks.len());
                    marks.push(id);
                    self.push(&mark)?;
                }
                let mut link = None;
                let mut outer = false;
                // SMIL animations give attributes other values at the document's clock time.
                let animated = if d.may_have_smil_animations() {
                    let index = self.smil.get_or_init(|| lode_css::SmilHrefIndex::new(d));
                    lode_css::animated_attributes_in(d, id, index)
                } else {
                    Vec::new()
                };
                let measured = self.measured.and_then(|styles| styles.get(id));
                let mut shape_of = measured.map_or_else(Vec::new, |s| geometry(&e.name, s));
                if let Some(styled) = &mut self.styled {
                    outer = styled.shared;
                    match e.name.as_str() {
                        "symbol" => styled.shared = true,
                        // These have the custom properties of the place where they are.
                        "mask" | "clipPath" | "pattern" | "linearGradient" | "radialGradient"
                        | "marker" | "filter" => styled.shared = false,
                        _ => {}
                    }
                    if let Some(outside) = outside_link(e) {
                        link = Some(match (styled.outside)(outside) {
                            Some(Outside::Document(id)) => {
                                styled.want(Some(&id));
                                format!("#{id}")
                            }
                            Some(Outside::Picture(key)) => key,
                            Some(Outside::Part(part)) => {
                                if styled.ids.insert(part.id.clone()) {
                                    styled.parts.push(part.clone());
                                }
                                format!("#{}", part.id)
                            }
                            None => String::new(),
                        });
                    }
                    if let Some(id) = e.attr("id") {
                        styled.ids.insert(id.to_owned());
                    }
                    for a in &e.attrs {
                        let id = match a.name.as_str() {
                            "href" => a.value.trim().strip_prefix('#'),
                            _ => fragment(&a.value),
                        };
                        styled.want(id);
                    }
                    if let Some(s) = styled.styles.get(id) {
                        shape_of = geometry(&e.name, s);
                        let above = (depth > 0)
                            .then(|| d.node(id).parent().and_then(|p| styled.styles.get(p)))
                            .flatten();
                        let mut css = computed(e, s, above, depth == 0);
                        if styled.shared {
                            let from = css.len();
                            open_values(e, d.style_attribute(e), &mut css);
                            variables(&css[from..], &mut styled.variables);
                        }
                        let used = e.name == "use" && !styled.shared;
                        for paint in s.svg.iter().flat_map(|s| [&s.fill, &s.stroke]) {
                            if let SvgPaint::Url(u, _) = paint {
                                styled.want(u.strip_prefix('#'));
                            }
                        }
                        self.push(" ")?;
                        self.push(COMPUTED)?;
                        self.push("=\"")?;
                        self.escape(&css)?;
                        if used && let Some(styled) = &mut self.styled {
                            styled.uses.push((self.xml.len(), id));
                        }
                        self.push("\"")?;
                    }
                }
                if let Some(id) = &link {
                    self.push(" href=\"")?;
                    self.escape(id)?;
                    self.push("\"")?;
                }
                for (name, value) in &shape_of {
                    self.push(" ")?;
                    self.push(name)?;
                    self.push("=\"")?;
                    self.escape(value)?;
                    self.push("\"")?;
                }
                for a in &e.attrs {
                    if (link.is_some() && a.name == "href")
                        || shape_of.iter().any(|(name, _)| *name == a.name)
                        || a.name == "xmlns"
                        || a.name == COMPUTED
                        || a.name == MARK
                        || a.namespace.is_some()
                        || !name(&a.name)
                        || (a.name == "style" && d.style_attribute(e).is_none())
                    {
                        continue;
                    }
                    if let Some(prefix) = a.prefix.as_deref()
                        && (prefix != "xlink" || a.name != "href" || e.attr("href").is_some())
                    {
                        continue;
                    }
                    let value = animated
                        .iter()
                        .find(|(name, _)| *name == a.name)
                        .map_or(a.value.as_str(), |(_, value)| value.as_str());
                    self.push(" ")?;
                    self.push(&a.name)?;
                    self.push("=\"")?;
                    self.escape(value)?;
                    self.push("\"")?;
                }
                // Animated attributes the element does not have.
                for (aname, value) in &animated {
                    if aname == COMPUTED
                        || aname == MARK
                        || !crate::inline::name(aname)
                        || (link.is_some() && aname == "href")
                        || shape_of.iter().any(|(name, _)| *name == aname.as_str())
                        || e.attrs.iter().any(|a| a.name == *aname)
                    {
                        continue;
                    }
                    self.push(" ")?;
                    self.push(aname)?;
                    self.push("=\"")?;
                    self.escape(value)?;
                    self.push("\"")?;
                }
                self.push(">")?;
                if depth == 0 && !self.css.is_empty() {
                    self.push("<style>")?;
                    self.escape(self.css)?;
                    self.push("</style>")?;
                }
                if !shape {
                    for c in d.children(id) {
                        self.visit(d, c, depth + 1, false)?;
                    }
                }
                if let Some(styled) = &mut self.styled {
                    styled.shared = outer;
                }
                self.push("</")?;
                self.push(&e.name)?;
                self.push(">")
            }
            _ => Some(()),
        }
    }
}

pub(crate) fn name(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
}

/// The page budget includes failed serialization attempts.
pub fn source(d: &Document, id: NodeId, shape: bool, budget: &mut usize) -> Option<String> {
    styled_source(d, id, shape, budget, "")
}

/// The shape `id` with the geometry of its style, to be measured.
pub fn measured_source(d: &Document, styles: &StyledDocument, id: NodeId) -> Option<String> {
    let mut w = Writer {
        css: "",
        styled: None,
        marks: None,
        measured: Some(styles),
        smil: std::cell::OnceCell::new(),
        xml: String::new(),
        nodes: MAX_ELEMENTS,
        bytes: 65536,
    };
    w.visit(d, id, 0, true).map(|()| w.xml)
}

/// Author rules have already gone through the embedding document's sheet loader.
pub fn styled_source(
    d: &Document,
    id: NodeId,
    shape: bool,
    budget: &mut usize,
    css: &str,
) -> Option<String> {
    let bytes = (*budget).min(MAX_INPUT as usize);
    let mut w = Writer {
        css,
        styled: None,
        marks: None,
        measured: None,
        smil: std::cell::OnceCell::new(),
        xml: String::new(),
        nodes: MAX_ELEMENTS,
        bytes,
    };
    let ok = w.visit(d, id, 0, shape);
    *budget -= bytes - w.bytes;
    ok.map(|()| w.xml)
}

/// The `<svg>` element `id` as it is painted: every element has its computed values with it, and
/// what it refers to elsewhere in the document (a `<symbol>` of a sprite, a gradient) comes
/// along. `by_id` finds an element of the document, `outside` what a `<use>` refers to with a URL
/// or an `<image>` (see [`outside_link`]). `css` has the rules for what is no computed
/// value here (see [`uncovered_rules`]).
pub fn painted_source<'a>(
    d: &'a Document,
    styles: &'a StyledDocument,
    id: NodeId,
    budget: &mut usize,
    css: &'a str,
    by_id: impl Fn(&str) -> Option<NodeId>,
    outside: &'a dyn Fn(Link<'_>) -> Option<Outside>,
) -> Option<String> {
    Some(snapshot(d, styles, id, budget, css, by_id, outside, None)?.0)
}

/// [`painted_source`] with a number on every element, and which elements those are (see
/// [`crate::bounds::places`]).
pub fn marked_source<'a>(
    d: &'a Document,
    styles: &'a StyledDocument,
    id: NodeId,
    css: &'a str,
    by_id: impl Fn(&str) -> Option<NodeId>,
    outside: &'a dyn Fn(Link<'_>) -> Option<Outside>,
) -> Option<(String, Vec<NodeId>)> {
    let mut budget = MAX_INPUT as usize;
    let marks = Some(Vec::new());
    let (xml, marks) = snapshot(d, styles, id, &mut budget, css, by_id, outside, marks)?;
    Some((xml, marks?))
}

#[allow(clippy::too_many_arguments)]
fn snapshot<'a>(
    d: &'a Document,
    styles: &'a StyledDocument,
    id: NodeId,
    budget: &mut usize,
    css: &'a str,
    by_id: impl Fn(&str) -> Option<NodeId>,
    outside: &'a dyn Fn(Link<'_>) -> Option<Outside>,
    marks: Option<Vec<NodeId>>,
) -> Option<(String, Option<Vec<NodeId>>)> {
    let bytes = (*budget).min(MAX_INPUT as usize);
    let mut w = Writer {
        css,
        styled: Some(Styled {
            styles,
            ids: HashSet::new(),
            wanted: Vec::new(),
            outside,
            parts: Vec::new(),
            shared: false,
            variables: Vec::new(),
            uses: Vec::new(),
        }),
        marks,
        measured: None,
        smil: std::cell::OnceCell::new(),
        xml: String::new(),
        nodes: MAX_ELEMENTS,
        bytes,
    };
    let ok = w
        .visit(d, id, 0, false)
        .and_then(|()| w.references(d, id, by_id))
        .and_then(|()| w.custom_properties());
    *budget -= bytes - w.bytes;
    ok.map(|()| (w.xml, w.marks))
}

impl Writer<'_> {
    /// Adds what the snapshot refers to and does not have, before the end of the root.
    fn references(
        &mut self,
        d: &Document,
        root: NodeId,
        by_id: impl Fn(&str) -> Option<NodeId>,
    ) -> Option<()> {
        let end = format!("</{}>", d.element(root)?.name);
        let mut left = MAX_REFERENCES;
        let mut open = false;
        while let Some(id) = self.styled.as_mut().and_then(|s| s.wanted.pop()) {
            if self.styled.as_ref().is_some_and(|s| s.ids.contains(&id)) {
                continue;
            }
            // Also when it is not found: it is looked for once.
            if let Some(s) = &mut self.styled {
                s.ids.insert(id.clone());
            }
            let Some(target) = by_id(&id) else { continue };
            let Some(rest) = left.checked_sub(1) else {
                break;
            };
            left = rest;
            if !open {
                self.xml.truncate(self.xml.len() - end.len());
                self.push("<defs>")?;
                open = true;
            }
            if let Some(s) = &mut self.styled {
                s.shared = true;
            }
            self.visit(d, target, 1, false)?;
        }
        let parts = self.styled.as_mut().map(|s| std::mem::take(&mut s.parts));
        for part in parts.unwrap_or_default() {
            if !open {
                self.xml.truncate(self.xml.len() - end.len());
                self.push("<defs>")?;
                open = true;
            }
            self.push(&part.xml)?;
            if let Some(s) = &mut self.styled {
                variables(&part.xml, &mut s.variables);
            }
        }
        if open {
            self.push("</defs>")?;
            self.xml.push_str(&end);
        }
        Some(())
    }
}

impl Writer<'_> {
    /// Gives every `<use>` the custom properties that what is shown asks for.
    fn custom_properties(&mut self) -> Option<()> {
        let Some(styled) = self.styled.take().filter(|s| !s.variables.is_empty()) else {
            return Some(());
        };
        for &(at, id) in styled.uses.iter().rev() {
            let mut css = String::new();
            for name in &styled.variables {
                let value = styled.styles.custom_property(id, name);
                if let Some(value) = value.filter(|v| !v.contains(';')) {
                    let _ = write!(css, "{name}:{value};");
                }
            }
            let mut text = String::new();
            escape(&mut text, &mut self.bytes, &css)?;
            self.xml.insert_str(at, &text);
        }
        Some(())
    }
}

impl Styled<'_> {
    fn want(&mut self, id: Option<&str>) {
        if let Some(id) = id
            && !id.is_empty()
            && id.len() <= 1024
            && self.wanted.len() < 4 * MAX_REFERENCES
            && !self.ids.contains(id)
        {
            self.wanted.push(id.to_owned());
        }
    }
}

/// The rules of `css` (flat, see `lode_css::Stylesheet::svg_presentation`) with a declaration
/// that [`painted_source`] does not take from the computed styles.
pub fn uncovered_rules(css: &str) -> String {
    let mut out = String::new();
    for rule in css.split_inclusive('}') {
        if ["transform-box", "clip-path", "mask", "filter", "flood-"]
            .iter()
            .any(|p| rule.contains(p))
        {
            out.push_str(rule);
        }
    }
    out
}

/// `transform` and `transform-origin`, in the forms the drawing reads.
fn transform(s: &ComputedStyle, css: &mut String) {
    use lode_css::{LengthPercentage as Lp, TransformFunction as F};
    let length = |v: &Lp| match v {
        Lp::Px(v) => format!("{v}px"),
        Lp::Percent(v) => format!("{v}%"),
        Lp::Calc(c) => format!("{}px", c.resolve(0.0)),
    };
    if s.has_transform() {
        css.push_str("transform:");
        for f in s.transform_list().iter() {
            let _ = match f {
                F::Matrix([a, b, c, d, e, f]) => write!(css, "matrix({a} {b} {c} {d} {e} {f})"),
                F::Translate(x, y) => {
                    write!(css, "translateX({})translateY({})", length(x), length(y))
                }
                F::Scale(x, y) => write!(css, "scale({x} {y})"),
                F::Rotate(a) => write!(css, "rotate({a})"),
                F::Skew(x, y) => write!(
                    css,
                    "matrix(1 {} {} 1 0 0)",
                    y.to_radians().tan(),
                    x.to_radians().tan()
                ),
                F::Matrix3d(m) => write!(
                    css,
                    "matrix({} {} {} {} {} {})",
                    m[0], m[1], m[4], m[5], m[12], m[13]
                ),
            };
        }
        css.push(';');
    }
    let o = &s.transform_origin;
    if *o != lode_css::TransformOrigin::CENTER || s.has_transform() {
        let _ = write!(css, "transform-origin:{} {};", length(&o.x), length(&o.y));
    }
}

/// The id in `url(#id)`.
fn fragment(v: &str) -> Option<&str> {
    v.trim()
        .strip_prefix("url(")?
        .split(')')
        .next()?
        .trim()
        .trim_matches(['\'', '"'])
        .strip_prefix('#')
}

/// The attributes of the shape `name` that its style gives. The attributes of the element are
/// part of the style, except `d`: that stays when no rule has another.
fn geometry(name: &str, s: &ComputedStyle) -> Vec<(&'static str, String)> {
    use lode_css::{LengthPercentage as Lp, LengthPercentageAuto as Lpa};
    let text = |v: &Lp| match v {
        Lp::Px(v) => format!("{v}"),
        Lp::Percent(v) => format!("{v}%"),
        Lp::Calc(c) => format!("{}", c.resolve(0.0)),
    };
    let mut out = Vec::new();
    if let Some(o) = &s.svg_own {
        let g = &o.geometry;
        let lengths: &[(&'static str, &Option<Lp>)] = match name {
            "circle" => &[("cx", &g.cx), ("cy", &g.cy), ("r", &g.r)],
            "ellipse" => &[("cx", &g.cx), ("cy", &g.cy), ("rx", &g.rx), ("ry", &g.ry)],
            "rect" => &[("x", &g.x), ("y", &g.y), ("rx", &g.rx), ("ry", &g.ry)],
            "image" | "use" | "svg" => &[("x", &g.x), ("y", &g.y)],
            _ => &[],
        };
        for (name, v) in lengths {
            out.extend(v.as_ref().map(|v| (*name, text(v))));
        }
        if let ("path", Some(d)) = (name, &g.d) {
            out.push(("d", d.to_string()));
        }
    }
    if matches!(name, "rect" | "image") {
        for (name, v) in [("width", &s.width), ("height", &s.height)] {
            out.extend(match v {
                Lpa::Px(v) => Some((name, format!("{v}"))),
                Lpa::Percent(v) => Some((name, format!("{v}%"))),
                Lpa::Calc(c) => Some((name, format!("{}", c.resolve(0.0)))),
                _ => None,
            });
        }
    }
    out
}

/// The computed values of an element as declarations. Values that are inherited are left out
/// when `above`, the style of the parent, has the same: in a `<use>` they come from there. The
/// opacity and visibility of the `root` are those of its box.
fn computed(
    e: &ElementData,
    s: &ComputedStyle,
    above: Option<&ComputedStyle>,
    root: bool,
) -> String {
    let mut css = String::new();
    let own = |name: &str| e.attr(name).is_some();
    let color = |c: lode_css::Color| {
        let mut out = format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b);
        if c.a != 255 {
            let _ = write!(out, "{:02x}", c.a);
        }
        out
    };
    let svg_color = |c: SvgColor| match c {
        SvgColor::Current => "currentColor".to_owned(),
        SvgColor::Color(c) => color(c),
    };
    let paint = |p: &SvgPaint| match p {
        SvgPaint::None => "none".to_owned(),
        SvgPaint::Color(c) => svg_color(*c),
        // Only what is in the document, and only an id that does not end the declaration.
        SvgPaint::Url(u, fallback) => match u.strip_prefix('#') {
            Some(id) if !id.contains([';', ')', '\'', '"']) => format!("url(#{id})"),
            _ => fallback.map_or_else(|| "none".to_owned(), svg_color),
        },
    };
    let length = |v: &lode_css::LengthPercentage| match v {
        lode_css::LengthPercentage::Px(v) => format!("{v}"),
        lode_css::LengthPercentage::Percent(v) => format!("{v}%"),
        lode_css::LengthPercentage::Calc(c) => format!("{}", c.resolve(0.0)),
    };
    if own("color") || above.is_none_or(|p| p.color != s.color) {
        let _ = write!(css, "color:{};", color(s.color));
    }
    if own("font-size") || above.is_none_or(|p| p.font_size != s.font_size) {
        let _ = write!(css, "font-size:{}px;", s.font_size);
    }
    let family = |s: &ComputedStyle| (s.font_family, s.font_family_names.first().cloned());
    if above.is_none_or(|p| family(p) != family(s)) {
        // One name: the drawing has the bundled fonts, which answer to generic names.
        let generic = match s.font_family {
            GenericFamily::SansSerif => "sans-serif",
            GenericFamily::Serif => "serif",
            GenericFamily::Monospace => "monospace",
        };
        let name = s.font_family_names.first().map(String::as_str);
        let name = name
            .filter(|n| n.chars().all(|c| c.is_alphanumeric() || " -_".contains(c)))
            .filter(|_| s.font_family == GenericFamily::SansSerif)
            .unwrap_or(generic);
        let _ = write!(css, "font-family:{name},{generic};");
    }
    if above.is_none_or(|p| p.font_weight != s.font_weight) {
        let bold = if s.font_weight >= 600 {
            "bold"
        } else {
            "normal"
        };
        let _ = write!(css, "font-weight:{bold};");
    }
    if above.is_none_or(|p| p.font_style != s.font_style) {
        let italic = s.font_style != lode_css::FontStyle::Normal;
        let _ = write!(
            css,
            "font-style:{};",
            if italic { "italic" } else { "normal" }
        );
    }
    if above.is_none_or(|p| p.letter_spacing != s.letter_spacing) {
        let _ = write!(css, "letter-spacing:{}px;", s.letter_spacing);
    }
    if above.is_none_or(|p| p.dominant_baseline != s.dominant_baseline) {
        let _ = write!(css, "dominant-baseline:{};", s.dominant_baseline.to_css());
    }
    // The attribute is a rule of the user agent's sheet in browsers.
    let kept = |s: &ComputedStyle| s.white_space_collapse != lode_css::WhiteSpaceCollapse::Collapse;
    let preserved = e.attrs.iter().any(|a| {
        a.value == "preserve"
            && (a.name == "xml:space" || (a.prefix.as_deref() == Some("xml") && a.name == "space"))
    });
    if preserved || kept(s) {
        css.push_str("white-space:pre;");
    } else if above.is_none_or(kept) {
        css.push_str("white-space:normal;");
    }
    if above.is_none_or(|p| p.paint_order != s.paint_order) {
        let _ = write!(css, "paint-order:{};", s.paint_order.to_css());
    }
    if !root {
        transform(s, &mut css);
        if s.opacity != 1.0 {
            let _ = write!(css, "opacity:{};", s.opacity);
        }
        if above.is_none_or(|p| p.visibility != s.visibility) {
            let shown = s.visibility == Visibility::Visible;
            let _ = write!(
                css,
                "visibility:{};",
                if shown { "visible" } else { "hidden" }
            );
        }
        match s.display {
            Display::None => css.push_str("display:none;"),
            Display::Contents => css.push_str("display:contents;"),
            _ => {}
        }
    }
    if let Some(o) = &s.svg_own {
        let _ = write!(
            css,
            "stop-color:{};stop-opacity:{};vector-effect:{};",
            svg_color(o.stop_color),
            o.stop_opacity,
            o.vector_effect
        );
    }
    let initial = SvgStyle::initial();
    let v = s.svg.as_deref().unwrap_or(initial);
    let p = above.map_or(initial, |p| p.svg.as_deref().unwrap_or(initial));
    let mut set = |name: &str, same: bool, value: &dyn Fn() -> String| {
        if !same || own(name) {
            let _ = write!(css, "{name}:{};", value());
        }
    };
    set("fill", v.fill == p.fill, &|| paint(&v.fill));
    set("stroke", v.stroke == p.stroke, &|| paint(&v.stroke));
    set("fill-opacity", v.fill_opacity == p.fill_opacity, &|| {
        v.fill_opacity.to_string()
    });
    set(
        "stroke-opacity",
        v.stroke_opacity == p.stroke_opacity,
        &|| v.stroke_opacity.to_string(),
    );
    set("fill-rule", v.fill_rule == p.fill_rule, &|| {
        v.fill_rule.to_owned()
    });
    set("clip-rule", v.clip_rule == p.clip_rule, &|| {
        v.clip_rule.to_owned()
    });
    set("stroke-width", v.stroke_width == p.stroke_width, &|| {
        length(&v.stroke_width)
    });
    set(
        "stroke-linecap",
        v.stroke_linecap == p.stroke_linecap,
        &|| v.stroke_linecap.to_owned(),
    );
    set(
        "stroke-linejoin",
        v.stroke_linejoin == p.stroke_linejoin,
        &|| v.stroke_linejoin.to_owned(),
    );
    set(
        "stroke-miterlimit",
        v.stroke_miterlimit == p.stroke_miterlimit,
        &|| v.stroke_miterlimit.to_string(),
    );
    set(
        "stroke-dasharray",
        v.stroke_dasharray == p.stroke_dasharray,
        &|| {
            let dashes: Vec<String> = v.stroke_dasharray.iter().map(length).collect();
            if dashes.is_empty() {
                "none".to_owned()
            } else {
                dashes.join(" ")
            }
        },
    );
    set(
        "stroke-dashoffset",
        v.stroke_dashoffset == p.stroke_dashoffset,
        &|| length(&v.stroke_dashoffset),
    );
    set("text-anchor", v.text_anchor == p.text_anchor, &|| {
        v.text_anchor.to_owned()
    });
    css
}
