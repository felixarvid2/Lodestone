//! What a person sees and can use on the page: [`View::read_page`], for a host that hands the
//! page to a reader without eyes or a mouse (the shell's MCP server).
//!
//! - **Text**: the rendered text (the text layout made of each text node, as find in page
//!   searches it) of the fragments that are painted: hidden and transparent text, text cut off
//!   by a clip (more than half of its height, or all of its width) and text behind an opaque
//!   box are left out. In layout order, a line per block;
//!   blocks beside each other (table cells, columns of a bar) share a line. The values of form
//!   fields are in the controls.
//! - **Controls**: links, form controls, focusable elements, elements with a widget `role` and
//!   those with a pointing-hand cursor, in tree order, with the name a person reads (or
//!   `aria-label`, `alt`, `title`), the state, and a point where a click reaches the control. The
//!   point comes from the same hit test as pointer input, so a control behind something else has
//!   none. A `<label>` stands in for a control that is not painted itself.
//! - **Frames**: an iframe's text follows the page's under a line with its URL, its controls
//!   follow the page's. A frame under a rotation or a scale is read as if it were not.
//! - **Scope**: the part in the viewport, or the whole document as it is painted now, with nothing
//!   that a scroll or a click would load. Of a box inside it that a person can scroll (a list that
//!   drops down, a menu at the side) the whole document has every control, but only the text that
//!   shows. At most [`MAX_READ_TEXT`] bytes and [`MAX_READ_CONTROLS`] controls, a label or a value
//!   of at most 200 characters.
//!
//! Nothing here changes the page or runs scripts, and it tells nothing about markup.

use std::collections::HashSet;

use lode_css::{Cursor, StyledDocument};
use lode_dom::{Document, NodeData, NodeId, NodeMap, NodeSet, forms as f};
use lode_layout::{LayoutTree, Point, Rect};

use crate::frames::{FrameSet, TabStop};
use crate::{Url, View};

/// Most bytes of text [`View::read_page`] returns.
pub const MAX_READ_TEXT: usize = 200_000;
/// Most controls [`View::read_page`] returns.
pub const MAX_READ_CONTROLS: usize = 1000;
const MAX_LABEL_CHARS: usize = 200;
const MAX_OPTIONS: usize = 100;
/// The elements a name or an owner is searched through (bounds deep and huge documents).
const MAX_STEPS: usize = 2000;

/// The result of [`View::read_page`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageContent {
    pub text: String,
    /// The text or the controls were cut at their limit.
    pub truncated: bool,
    pub controls: Vec<PageControl>,
}

/// One control of [`PageContent::controls`]; its index there names it in
/// [`View::reveal_control`] and [`View::control_point`].
#[derive(Clone, Debug, PartialEq)]
pub struct PageControl {
    /// `link`, `button`, `textbox`, `checkbox`, `radio`, `combobox`, `listbox`, `slider`,
    /// `file`, `summary`, `clickable`, or the element's own widget `role`.
    pub role: String,
    pub name: String,
    /// The text of a field (a password as bullets), the selected option, or a slider's number.
    pub value: Option<String>,
    /// `checked`, `unchecked`, `disabled`, `focused`, `expanded`, `collapsed`, `selected`,
    /// `required`, `read-only`.
    pub states: Vec<&'static str>,
    /// The labels of a `select`'s options.
    pub options: Vec<String>,
    /// Where a link goes.
    pub link: Option<Url>,
    /// Its painted box in the viewport (CSS px); outside it for a control to scroll to.
    pub rect: Rect,
    /// A viewport point where a click reaches it now.
    pub point: Option<(f32, f32)>,
}

/// One document (the page or a frame) and how it is shown.
struct Doc<'a> {
    path: Vec<NodeId>,
    doc: &'a Document,
    styles: &'a StyledDocument,
    layout: &'a LayoutTree,
    hits: &'a lode_paint::HitMap,
    frames: &'a FrameSet,
    base: &'a Url,
    /// What the hit map is asked with (see `HitMap::hit_scrolled`).
    scroll: Point,
    /// How far each box inside it is scrolled.
    offsets: &'a NodeMap<(f32, f32)>,
    /// Viewport position of the document's origin, and the part of the viewport it shows in.
    origin: (f32, f32),
    window: Option<Rect>,
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let r = Rect {
        x,
        y,
        width: (a.x + a.width).min(b.x + b.width) - x,
        height: (a.y + a.height).min(b.y + b.height) - y,
    };
    (r.width > 0.0 && r.height > 0.0).then_some(r)
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    }
}

/// White space collapsed, at most `max` characters.
fn squeeze(text: &str, max: usize) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.len() > 4 * max {
            break;
        }
    }
    match out.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &out[..at]),
        None => out,
    }
}

impl Doc<'_> {
    /// The target's painted box in viewport coordinates.
    fn place(&self, r: Rect) -> Option<Rect> {
        let r = Rect {
            x: r.x + self.origin.0,
            y: r.y + self.origin.1,
            ..r
        };
        match self.window {
            Some(w) => intersect(r, w),
            None => Some(r),
        }
    }

    /// Whether a scroll of the box around `node` brings its painted box `r` into that box, which
    /// is at `boxes` of its element.
    fn scrolls_in(&self, node: NodeId, r: Rect, boxes: &NodeMap<Rect>) -> bool {
        use lode_css::Overflow::{Auto, Scroll};
        let around = self.doc.flat_ancestors(node).take(256).find_map(|n| {
            let style = self.styles.get(n)?;
            let (x, y) = (style.overflow_x, style.overflow_y);
            (x.clips() || y.clips()).then_some((n, x, y))
        });
        let Some((n, x, y)) = around else {
            return false;
        };
        let Some(&at) = boxes.get(&n) else {
            return false;
        };
        let (left, top) = self.offsets.get(&n).copied().unwrap_or_default();
        let axis = |scrolls, offset: f32, (r0, r1): (f32, f32), (a0, a1): (f32, f32)| {
            // Nothing scrolls to what is before the start.
            let start = if scrolls { a0 - offset } else { a0 };
            r1 > start && (scrolls || r0 < a1)
        };
        at.width >= 10.0
            && at.height >= 10.0
            && axis(
                matches!(x, Auto | Scroll),
                left,
                (r.x, r.x + r.width),
                (at.x, at.x + at.width),
            )
            && axis(
                matches!(y, Auto | Scroll),
                top,
                (r.y, r.y + r.height),
                (at.y, at.y + at.height),
            )
    }

    /// Whether the text node `text` shows at the middle of `r` (viewport coordinates).
    fn shows(&self, text: NodeId, r: Rect) -> bool {
        let x = r.x + r.width / 2.0 - self.origin.0;
        let y = r.y + r.height / 2.0 - self.origin.1;
        for n in self.hits.hit_stack_scrolled(x, y, self.scroll) {
            if n == text {
                return true;
            }
            if self.opaque(n) {
                return false;
            }
        }
        // A clip path cuts it off there.
        false
    }

    fn opaque(&self, n: NodeId) -> bool {
        let Some(el) = self.doc.element(n) else {
            return false;
        };
        matches!(
            el.name.as_str(),
            "img" | "video" | "canvas" | "iframe" | "embed" | "object"
        ) || self
            .styles
            .get(n)
            .is_some_and(|s| s.background_color.a == 255)
    }

    fn shown_style(&self, n: NodeId) -> bool {
        self.styles.get(n).is_none_or(|s| {
            s.display != lode_css::Display::None && s.visibility == lode_css::Visibility::Visible
        })
    }

    /// The text of `node` as a name: rendered text, `alt` of images, labels of nested icons.
    fn text_name(&self, node: NodeId) -> String {
        let mut out = String::new();
        let mut stack = vec![node];
        let mut steps = 0;
        while let Some(n) = stack.pop() {
            steps += 1;
            if steps > MAX_STEPS || out.len() > 4 * MAX_LABEL_CHARS {
                break;
            }
            match self.doc.data(n) {
                NodeData::Text(t) => out.push_str(t),
                NodeData::Element(e) => {
                    if !self.shown_style(n)
                        || matches!(e.name.as_str(), "script" | "style" | "noscript")
                        || e.attr("aria-hidden") == Some("true")
                    {
                        continue;
                    }
                    if n != node
                        && let Some(label) = e
                            .attr("aria-label")
                            .or_else(|| (e.name == "img").then(|| e.attr("alt")).flatten())
                    {
                        out.push(' ');
                        out.push_str(label);
                        out.push(' ');
                        continue;
                    }
                    if e.name == "title" && self.doc.namespace(n) == lode_dom::Namespace::Html {
                        continue;
                    }
                    let block = self
                        .styles
                        .get(n)
                        .is_some_and(|s| s.display != lode_css::Display::Inline);
                    if block || e.name == "br" {
                        out.push(' ');
                    }
                    let first = stack.len();
                    stack.extend(self.doc.flat_children(n));
                    stack[first..].reverse();
                }
                _ => {}
            }
        }
        squeeze(&out, MAX_LABEL_CHARS)
    }

    fn name(&self, node: NodeId, labels: &NodeMap<Vec<NodeId>>) -> String {
        let Some(el) = self.doc.element(node) else {
            return String::new();
        };
        if let Some(ids) = el.attr("aria-labelledby") {
            let text: Vec<String> = ids
                .split_whitespace()
                .take(8)
                .filter_map(|id| f::find_by_id(self.doc, node, id))
                .map(|n| self.text_name(n))
                .collect();
            let text = squeeze(&text.join(" "), MAX_LABEL_CHARS);
            if !text.is_empty() {
                return text;
            }
        }
        let attr = |name: &str| {
            el.attr(name)
                .map(|v| squeeze(v, MAX_LABEL_CHARS))
                .filter(|v| !v.is_empty())
        };
        if let Some(label) = attr("aria-label") {
            return label;
        }
        if let Some(own) = labels.get(&node) {
            let text: Vec<String> = own.iter().take(4).map(|&l| self.text_name(l)).collect();
            let text = squeeze(&text.join(" "), MAX_LABEL_CHARS);
            if !text.is_empty() {
                return text;
            }
        }
        let own = match el.name.as_str() {
            "input" if f::input_type(el).is_some_and(f::InputType::is_push_button) => {
                f::control_text(self.doc, node)
                    .map(|t| squeeze(&t.text, MAX_LABEL_CHARS))
                    .unwrap_or_default()
            }
            "input" => attr("alt").unwrap_or_default(),
            "select" | "textarea" => String::new(),
            "img" => attr("alt").unwrap_or_default(),
            _ => self.text_name(node),
        };
        if !own.is_empty() {
            return own;
        }
        attr("title")
            .or_else(|| attr("placeholder"))
            .unwrap_or_default()
    }

    /// The labels of each control, and each label's control.
    #[allow(clippy::type_complexity)]
    fn labels(&self, tree: &[NodeId]) -> (NodeMap<Vec<NodeId>>, NodeMap<NodeId>) {
        let mut by_control: NodeMap<Vec<NodeId>> = Default::default();
        let mut targets = NodeMap::default();
        for &n in tree {
            let Some(el) = self.doc.element(n).filter(|e| e.name == "label") else {
                continue;
            };
            let target = match el.attr("for") {
                Some(id) => f::find_by_id(self.doc, n, id),
                None => self
                    .doc
                    .descendants(n)
                    .take(MAX_STEPS)
                    .find(|&c| self.labelable(c)),
            };
            if let Some(t) = target.filter(|&t| self.labelable(t)) {
                by_control.entry(t).or_default().push(n);
                targets.insert(n, t);
            }
        }
        (by_control, targets)
    }

    fn labelable(&self, n: NodeId) -> bool {
        self.doc.element(n).is_some_and(|e| match e.name.as_str() {
            "input" => f::input_type(e) != Some(f::InputType::Hidden),
            "button" | "select" | "textarea" | "meter" | "output" | "progress" => true,
            _ => false,
        })
    }

    /// The role of `n` when it is a control by itself.
    fn role(&self, n: NodeId) -> Option<String> {
        const WIDGETS: [&str; 16] = [
            "button",
            "link",
            "checkbox",
            "radio",
            "switch",
            "tab",
            "menuitem",
            "menuitemcheckbox",
            "menuitemradio",
            "option",
            "combobox",
            "textbox",
            "searchbox",
            "slider",
            "spinbutton",
            "treeitem",
        ];
        let el = self.doc.element(n)?;
        if self.doc.inert(n) {
            return None;
        }
        if let Some(role) = el.attr("role").and_then(|r| r.split_whitespace().next())
            && WIDGETS.contains(&role)
        {
            return Some(role.to_owned());
        }
        let role = match el.name.as_str() {
            "a" | "area" if el.attr("href").is_some() => "link",
            "button" => "button",
            "textarea" => "textbox",
            "select" if f::select_is_list_box(el) => "listbox",
            "select" => "combobox",
            "input" => match f::input_type(el)? {
                f::InputType::Hidden => return None,
                f::InputType::Checkbox => "checkbox",
                f::InputType::Radio => "radio",
                f::InputType::Range => "slider",
                f::InputType::File => "file",
                f::InputType::Color => "color",
                f::InputType::Image => "button",
                t if t.is_push_button() => "button",
                _ => "textbox",
            },
            "summary" if crate::details::is_summary_widget(self.doc, n) => "summary",
            _ if self.doc.edit_host(n) == Some(n) => "textbox",
            _ if crate::keyboard::tabindex(self.doc, n).is_some_and(|t| t >= 0) => "clickable",
            _ => return None,
        };
        Some(role.to_owned())
    }

    fn states(&self, n: NodeId) -> Vec<&'static str> {
        let Some(el) = self.doc.element(n) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let aria = |name: &str| el.attr(name).map(str::trim);
        let checked = match f::input_type(el) {
            Some(f::InputType::Checkbox | f::InputType::Radio) => Some(f::checkedness(self.doc, n)),
            _ => match aria("aria-checked").or_else(|| aria("aria-pressed")) {
                Some("true") => Some(true),
                Some("false") => Some(false),
                _ => None,
            },
        };
        out.extend(checked.map(|c| if c { "checked" } else { "unchecked" }));
        if f::is_disabled(self.doc, n) || aria("aria-disabled") == Some("true") {
            out.push("disabled");
        }
        if self.doc.focus() == Some(n) {
            out.push("focused");
        }
        let expanded = match el.name.as_str() {
            "summary" => self
                .doc
                .node(n)
                .parent()
                .and_then(|p| self.doc.element(p))
                .map(|d| d.attr("open").is_some()),
            _ => match aria("aria-expanded") {
                Some("true") => Some(true),
                Some("false") => Some(false),
                _ => None,
            },
        };
        out.extend(expanded.map(|e| if e { "expanded" } else { "collapsed" }));
        if aria("aria-selected") == Some("true")
            || aria("aria-current").is_some_and(|v| v != "false")
        {
            out.push("selected");
        }
        let field = matches!(el.name.as_str(), "input" | "textarea" | "select");
        if field && el.attr("required").is_some() {
            out.push("required");
        }
        if field && el.attr("readonly").is_some() {
            out.push("read-only");
        }
        out
    }

    fn value(&self, n: NodeId) -> Option<String> {
        let el = self.doc.element(n)?;
        let short = |v: String| Some(squeeze(&v, MAX_LABEL_CHARS));
        match el.name.as_str() {
            "select" => f::selected_options(self.doc, n)
                .first()
                .and_then(|&o| short(f::option_label(self.doc, o))),
            "input" if f::input_type(el) == Some(f::InputType::Range) => {
                f::control_value(self.doc, n)
            }
            "input" | "textarea" if f::text_control(self.doc, n).is_some() => {
                f::control_text(self.doc, n)
                    .filter(|t| !t.placeholder)
                    .and_then(|t| short(t.text))
            }
            _ if self.doc.edit_host(n) == Some(n) => short(self.text_name(n)),
            _ => None,
        }
    }

    fn link(&self, n: NodeId) -> Option<Url> {
        let el = self.doc.element(n)?;
        if !matches!(el.name.as_str(), "a" | "area") {
            return None;
        }
        self.base.join(el.attr("href")?.trim()).ok()
    }
}

/// The page being read.
struct Reader<'a> {
    view: &'a View,
    out: PageContent,
    found: Vec<(Vec<NodeId>, NodeId)>,
    whole: bool,
}

impl Reader<'_> {
    fn text(&mut self, d: &Doc<'_>, targets: &NodeMap<Vec<lode_paint::PaintedTarget>>) {
        let runs = crate::selection::collect_runs(d.doc, d.styles, d.layout);
        let mut nth: NodeMap<usize> = Default::default();
        // The block and line of the last fragment, and where the line is.
        let mut last: Option<(usize, usize, Rect)> = None;
        for r in &runs {
            let width = r.frag.width;
            if r.len == 0 || !r.frag.visible || width <= 0.0 || r.line.height <= 0.0 {
                continue;
            }
            let k = nth.entry(r.node).or_default();
            let place = targets.get(&r.node).and_then(|t| t.get(*k)).copied();
            *k += 1;
            let Some((rect, whole)) =
                place.and_then(|t| Some((d.place(t.visible?)?, t.rect?.height)))
            else {
                continue;
            };
            // Text for screen readers only is cut to a pixel, and less than half a line of it
            // cannot be read.
            if rect.width < 2.0 || rect.height < 0.5 * whole || !d.shows(r.node, rect) {
                continue;
            }
            let text = &mut self.out.text;
            if text.len() + r.frag.text.len() > MAX_READ_TEXT {
                self.out.truncated = true;
                return;
            }
            if let Some((block, line, at)) = last {
                let beside = rect.x >= at.x + at.width - 1.0
                    && (rect.y + rect.height).min(at.y + at.height) - rect.y.max(at.y)
                        > 0.5 * rect.height.min(at.height);
                if block != r.block {
                    text.push_str(if beside { "  " } else { "\n" });
                } else if line != r.line_no && !text.ends_with(char::is_whitespace) {
                    text.push(' ');
                }
            }
            text.push_str(&r.frag.text);
            last = Some((r.block, r.line_no, rect));
        }
    }

    fn controls(&mut self, d: &Doc<'_>, targets: &[lode_paint::PaintedTarget]) {
        let screen = self.view.screen();
        let tree: Vec<NodeId> = d.doc.descendants(d.doc.root()).collect();
        let (labels, label_targets) = d.labels(&tree);
        let hand = |n: NodeId| d.styles.get(n).is_some_and(|s| s.cursor == Cursor::Pointer);
        let mut roles: NodeMap<String> = Default::default();
        for &n in &tree {
            if let Some(role) = d.role(n) {
                roles.insert(n, role);
            }
        }
        // Where each control is painted, itself or through what is inside it.
        let mut rects: NodeMap<Vec<Rect>> = Default::default();
        let mut hands: NodeSet = Default::default();
        // The controls that are scrolled out of the box around them, and the boxes that show.
        let mut away: NodeMap<Rect> = Default::default();
        let mut boxes: NodeMap<Rect> = Default::default();
        if self.whole {
            for t in targets.iter().filter(|t| t.visible.is_some()) {
                if let Some(r) = t.rect {
                    boxes.entry(t.node).or_insert(r);
                }
            }
        }
        for t in targets {
            let Some(r) = t.visible.and_then(|r| d.place(r)) else {
                if self.whole
                    && t.visible.is_none()
                    && roles.contains_key(&t.node)
                    && let Some(r) = t.rect.filter(|r| r.width >= 2.0 && r.height >= 2.0)
                    && d.scrolls_in(t.node, r, &boxes)
                    && let Some(r) = d.place(r)
                {
                    away.entry(t.node).or_insert(r);
                }
                continue;
            };
            if r.width < 2.0 || r.height < 2.0 {
                continue;
            }
            let mut owned = false;
            let mut outer_hand = None;
            for n in std::iter::once(t.node)
                .chain(d.doc.flat_ancestors(t.node))
                .take(256)
            {
                if roles.contains_key(&n) || label_targets.contains_key(&n) {
                    owned |= roles.contains_key(&n);
                    let list = rects.entry(n).or_default();
                    if list.len() < 32 {
                        list.push(r);
                    }
                } else if hand(n) {
                    outer_hand = Some(n);
                }
            }
            // The outermost element with the hand cursor (it is inherited) that is no part of
            // a control: a page's own click handler.
            if !owned && let Some(n) = outer_hand {
                hands.insert(n);
                let list = rects.entry(n).or_default();
                if list.len() < 32 {
                    list.push(r);
                }
            }
        }
        for &n in &tree {
            let hidden = away.get(&n).map(std::slice::from_ref);
            let Some(boxes) = rects.get(&n).map(Vec::as_slice).or(hidden) else {
                continue;
            };
            let (role, of) = if let Some(role) = roles.get(&n) {
                (role.clone(), n)
            } else if let Some(&t) = label_targets.get(&n) {
                // Only for a control that is not there itself.
                match roles.get(&t) {
                    Some(role) if !rects.contains_key(&t) => (role.clone(), t),
                    _ => continue,
                }
            } else if hands.contains(&n) {
                ("clickable".to_owned(), n)
            } else {
                continue;
            };
            let point = reach(boxes, screen, |at| self.view.pointer_hits(&d.path, n, at));
            if point.is_none() && !self.whole {
                continue;
            }
            if self.out.controls.len() == MAX_READ_CONTROLS {
                self.out.truncated = true;
                return;
            }
            let options = if d.doc.is_element(of, "select") {
                f::options(d.doc, of)
                    .into_iter()
                    .take(MAX_OPTIONS)
                    .map(|o| squeeze(&f::option_label(d.doc, o), MAX_LABEL_CHARS))
                    .collect()
            } else {
                Vec::new()
            };
            self.out.controls.push(PageControl {
                role,
                name: d.name(of, &labels),
                value: d.value(of),
                states: d.states(of),
                options,
                link: d.link(of),
                rect: boxes.iter().copied().reduce(union).unwrap_or_default(),
                point,
            });
            self.found.push((d.path.clone(), n));
        }
    }

    fn document(&mut self, d: &Doc<'_>) {
        let mut targets = d.hits.painted_targets(d.scroll);
        if d.path.is_empty() {
            let mut away = NodeMap::default();
            targets.retain(|t| !self.view.is_put_away(t.node, &mut away));
        }
        let mut by_text: NodeMap<Vec<lode_paint::PaintedTarget>> = Default::default();
        for t in &targets {
            if matches!(d.doc.data(t.node), NodeData::Text(_)) {
                by_text.entry(t.node).or_default().push(*t);
            }
        }
        self.text(d, &by_text);
        self.controls(d, &targets);
        let mut seen = HashSet::new();
        for t in &targets {
            let Some(rect) = t.visible.and_then(|r| d.place(r)) else {
                continue;
            };
            let Some(frame) = d.frames.frame_at(&[t.node]) else {
                continue;
            };
            if !seen.insert(t.node) || rect.width < 2.0 || rect.height < 2.0 {
                continue;
            }
            // The border box is the first target of the element.
            let Some(whole) = t.rect else { continue };
            let content = d.frames.content_rect(
                t.node,
                Rect {
                    x: whole.x + d.origin.0,
                    y: whole.y + d.origin.1,
                    ..whole
                },
            );
            let (doc, styles, layout, frames) = frame.parts();
            let (hits, (sx, sy)) = frame.hits_and_scroll();
            let mut path = d.path.clone();
            path.push(t.node);
            let inner = Doc {
                path,
                doc,
                styles,
                layout,
                hits,
                frames,
                base: frame.urls().1,
                scroll: Point { x: sx, y: sy },
                offsets: frame.offsets(),
                origin: (content.x - sx, content.y - sy),
                window: if self.whole {
                    None
                } else {
                    match intersect(rect, content) {
                        Some(w) => Some(w),
                        None => continue,
                    }
                },
            };
            let before = self.out.text.len();
            self.out.text.push_str("\n\n[frame ");
            self.out
                .text
                .extend(frame.urls().0.as_str().chars().take(MAX_LABEL_CHARS));
            self.out.text.push_str("]\n");
            let start = self.out.text.len();
            self.document(&inner);
            if self.out.text.len() == start {
                self.out.text.truncate(before);
            }
        }
    }
}

impl View {
    fn screen(&self) -> Rect {
        let size = self.viewport.css_size();
        Rect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        }
    }

    /// The border box of `node` in the viewport (CSS px), `None` when it has none.
    pub fn viewport_rect(&self, node: crate::NodeHandle) -> Option<Rect> {
        let page = self.page.as_ref()?;
        let node = node.resolve(&page.document)?;
        let scrolled = (!page.offsets.is_empty())
            .then(|| lode_layout::apply_scroll(&page.layout, &page.offsets));
        let layout = scrolled.as_ref().unwrap_or(&page.layout);
        let doc = (&page.document, &page.styles, &*page.fonts.ctx);
        let [x, y, width, height] = crate::cssom::viewport_box(
            doc,
            (layout, &page.boxes),
            (page.scroll_x, self.scroll_y),
            node,
        )?;
        Some(Rect {
            x: x as f32,
            y: y as f32,
            width: width as f32,
            height: height as f32,
        })
    }

    /// Whether `node` is in a fixed box that is outside the viewport (a closed menu at the side):
    /// no scroll brings it in. `known` has the answers for the fixed boxes seen so far.
    fn is_put_away(&self, node: NodeId, known: &mut NodeMap<bool>) -> bool {
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let fixed = std::iter::once(node)
            .chain(page.document.flat_ancestors(node))
            .find(|&n| {
                (page.styles.get(n)).is_some_and(|s| s.position == lode_css::Position::Fixed)
            });
        fixed.is_some_and(|n| {
            *known.entry(n).or_insert_with(|| {
                let doc = (&page.document, &page.styles, &*page.fonts.ctx);
                let at = (&page.layout, &page.boxes);
                let size = self.viewport.css_size();
                crate::cssom::viewport_box(doc, at, (page.scroll_x, self.scroll_y), n).is_some_and(
                    |[x, y, w, h]| {
                        // What sticks out of an empty box can be anywhere.
                        let empty = w <= 0.0 || h <= 0.0;
                        let (right, bottom) = (f64::from(size.width), f64::from(size.height));
                        !empty && (x + w <= 0.0 || y + h <= 0.0 || x >= right || y >= bottom)
                    },
                )
            })
        })
    }

    /// Whether the pointer at the viewport point `at` is over `node` (or something inside it)
    /// of the document at `path`.
    fn pointer_hits(&self, path: &[NodeId], node: NodeId, at: (f32, f32)) -> bool {
        let Some(t) = self.pointer_target(at.0, at.1) else {
            return false;
        };
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        match (&t.frame, path.is_empty()) {
            (None, true) => page.document.is_flat_inclusive_ancestor(node, t.element),
            (Some(p), false) => {
                p.path == path
                    && page
                        .subframes
                        .frame_at(path)
                        .is_some_and(|f| f.document().is_flat_inclusive_ancestor(node, p.node))
            }
            _ => false,
        }
    }

    /// The text and the controls a person sees in the viewport, or with `whole` in the whole
    /// document (see the `visible` module). The controls' indices stay valid until the next
    /// call or navigation.
    pub fn read_page(&mut self, whole: bool) -> PageContent {
        self.flush_rendering(false);
        let Some(page) = self.page.as_ref().filter(|p| !p.unpainted()) else {
            self.controls_read.clear();
            return PageContent::default();
        };
        let mut reader = Reader {
            view: self,
            out: PageContent::default(),
            found: Vec::new(),
            whole,
        };
        reader.document(&Doc {
            path: Vec::new(),
            doc: &page.document,
            styles: &page.styles,
            layout: &page.layout,
            hits: &page.hit_map,
            frames: &page.subframes,
            base: &page.base,
            scroll: Point {
                x: page.scroll_x,
                y: self.scroll_y,
            },
            offsets: &page.offsets,
            origin: (-page.scroll_x, -self.scroll_y),
            window: (!whole).then(|| self.screen()),
        });
        let (out, found) = (reader.out, reader.found);
        self.controls_read = found;
        out
    }

    /// Scrolls the least that shows the control `index` of the last [`View::read_page`], as
    /// moving the focus to it does, or to the middle of the view when something covers it there
    /// (a bar that stays at an edge, a cookie notice); nothing when it is reachable already.
    /// False when it is gone.
    pub fn reveal_control(&mut self, index: usize) -> bool {
        self.flush_rendering(false);
        let Some((path, node)) = self.controls_read.get(index).cloned() else {
            return false;
        };
        if self.control_point(index).is_some() {
            return true;
        }
        let wanted = NodeSet::from_iter([node]);
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let rects = if path.is_empty() {
            page.element_rects(&wanted)
        } else {
            match page.subframes.frame_at(&path) {
                Some(frame) => frame.element_rects(&wanted),
                None => return false,
            }
        };
        let Some(&rect) = rects.get(&node) else {
            return false;
        };
        let outer = path.first().copied().unwrap_or(node);
        self.reveal_stop(&TabStop { path, node, rect });
        self.flush_rendering(false);
        if self.control_point(index).is_none() {
            let rects =
                (self.page.as_ref()).map(|p| p.element_rects(&FromIterator::from_iter([outer])));
            if let Some(rect) = rects.and_then(|r| r.get(&outer).copied()) {
                let spare = self.viewport.css_size().height - rect.height;
                self.scroll_page_to_kind(rect.y - (spare / 2.0).max(0.0), false);
                self.flush_rendering(false);
            }
        }
        true
    }

    /// A viewport point (CSS px) where a click reaches the control `index` of the last
    /// [`View::read_page`]; `None` when it is gone, out of view or behind something else.
    pub fn control_point(&self, index: usize) -> Option<(f32, f32)> {
        let (path, node) = self.controls_read.get(index)?;
        let page = self.page.as_ref()?;
        let mut origin = (-page.scroll_x, -self.scroll_y);
        let (mut doc, mut hits, mut frames) = (&page.document, &page.hit_map, &page.subframes);
        let mut scroll = Point {
            x: page.scroll_x,
            y: self.scroll_y,
        };
        for iframe in path {
            let rect = hits
                .painted_targets(scroll)
                .into_iter()
                .find(|t| t.node == *iframe)?
                .rect?;
            let content = frames.content_rect(*iframe, rect);
            let frame = frames.frame_at(&[*iframe])?;
            let (inner_hits, (sx, sy)) = frame.hits_and_scroll();
            origin = (origin.0 + content.x - sx, origin.1 + content.y - sy);
            (doc, hits, frames) = (frame.document(), inner_hits, frame.parts().3);
            scroll = Point { x: sx, y: sy };
        }
        if !doc.contains(*node) {
            return None;
        }
        let rects: Vec<Rect> = hits
            .painted_targets(scroll)
            .into_iter()
            .filter(|t| doc.is_flat_inclusive_ancestor(*node, t.node))
            .filter_map(|t| t.visible)
            .map(|r| Rect {
                x: r.x + origin.0,
                y: r.y + origin.1,
                ..r
            })
            .take(32)
            .collect();
        reach(&rects, self.screen(), |at| {
            self.pointer_hits(path, *node, at)
        })
    }
}

/// The first of a few points of the parts of `rects` in `screen` that `hits`.
fn reach(rects: &[Rect], screen: Rect, hits: impl Fn((f32, f32)) -> bool) -> Option<(f32, f32)> {
    rects
        .iter()
        .filter_map(|&r| intersect(r, screen))
        .flat_map(|r| {
            [(0.5, 0.5), (0.1, 0.5), (0.9, 0.5), (0.5, 0.15), (0.5, 0.85)]
                .map(|(fx, fy)| (r.x + fx * r.width, r.y + fy * r.height))
        })
        .take(40)
        .find(|&at| hits(at))
}
