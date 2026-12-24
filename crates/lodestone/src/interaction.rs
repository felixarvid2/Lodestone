//! Translate trusted input and rendered text positions to script boundary points.
use crate::{
    Key, Modifiers, View,
    script::Lease,
    selection::{self, Selection, TextPos},
};
use lode_dom::{Document, FocusBy, NodeData, NodeId};
use lode_js::{Value, dom::interaction::Action};
use lode_net::Url;
use lode_paint::DisplayItem;

use crate::PointerButton;

fn text(doc: &Document, n: NodeId) -> Option<&str> {
    if let NodeData::Text(s) = doc.get(n)?.data() {
        Some(s)
    } else {
        None
    }
}
pub(crate) fn edit_selection(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &lode_layout::LayoutTree,
) -> Option<Selection> {
    let [a, b] = doc.edit_range()?;
    text(doc, a.0).and(text(doc, b.0))?;
    let runs = selection::collect_runs(doc, styles, tree);
    let pos = |(node, offset)| {
        let maps = selection::maps(doc, styles, &runs, Some(node));
        let mut total = 0;
        let offset = text(doc, node)?
            .chars()
            .take_while(|c| {
                total += c.len_utf16();
                total <= offset
            })
            .count();
        selection::to_rendered(&runs, &maps, node, offset).or(Some(TextPos { node, offset }))
    };
    Some(Selection {
        anchor: pos(a)?,
        focus: pos(b)?,
    })
}
pub(crate) fn edit_caret(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &lode_layout::LayoutTree,
) -> Option<DisplayItem> {
    let [a, b] = doc.edit_range()?;
    let host = doc.edit_host(a.0)?;
    if a != b || doc.focus() != Some(host) || doc.inert(host) {
        return None;
    }
    let style = styles.get(host)?;
    let color = style.caret_color.unwrap_or(style.color);
    if let Some(sel) = edit_selection(doc, styles, tree) {
        let p = sel.focus;
        for r in selection::collect_runs(doc, styles, tree) {
            if r.node == p.node && (r.start..=r.start + r.len).contains(&p.offset) && r.selectable {
                let x = r.origin_x + selection::boundaries(r.frag).get(p.offset - r.start)?;
                return Some(DisplayItem::SolidRect {
                    rect: lode_layout::Rect {
                        x: x.round(),
                        width: 1.,
                        ..r.line
                    },
                    color,
                });
            }
        }
    }
    let mut stack = vec![(tree.root.as_ref()?, lode_layout::Point::default())];
    while let Some((b, origin)) = stack.pop() {
        let point = lode_layout::content_origin(b, origin);
        if b.node == Some(a.0) || b.node == Some(host) && a.0 == host {
            return Some(DisplayItem::SolidRect {
                rect: lode_layout::Rect {
                    x: point.x,
                    y: point.y,
                    width: 1.,
                    height: style.font_size,
                },
                color,
            });
        }
        for c in &b.children {
            stack.push((c, point))
        }
    }
    None
}

impl View {
    pub(crate) fn script_action(&mut self, action: Action) -> Option<Value> {
        self.run_in_page(|host, doc| {
            if host.disabled {
                return None;
            }
            let cell = host.cell.clone();
            let el = host.event_loop()?;
            if el.is_poisoned() {
                return None;
            }
            let (result, reports) = {
                let _lease = Lease::new(&cell, doc);
                let r = el.js_mut().input_action(action);
                (r, el.js_mut().take_event_reports())
            };
            let poisoned = el.is_poisoned();
            host.report_events(reports);
            match result {
                Ok(v) => Some(v),
                Err(e) => {
                    host.report_failure(e, poisoned, true);
                    None
                }
            }
        })
        .flatten()
    }
    fn editor(&self) -> Option<NodeId> {
        let p = self.page.as_ref().filter(|p| p.script.is_some())?;
        let d = &p.document;
        let target = d
            .focus()
            .or_else(|| d.design_mode().then(|| d.body()).flatten())?;
        if crate::forms::is_text_control(d, target) || d.inert(target) {
            return None;
        }
        d.edit_host(target)
    }
    pub(crate) fn edit_place(&mut self, x: f32, y: f32, extend: bool) {
        let Some(host) = self.editor() else { return };
        let p = self.page.as_ref().expect("editor");
        let hit = p
            .pick_selection(self.scroll_y, x, y, crate::selection::Aim::Nearest, 1)
            .filter(|s| p.document.edit_host(s.focus.node) == Some(host));
        let (node, at) = hit
            .and_then(|s| {
                let runs = selection::collect_runs(&p.document, &p.styles, &p.layout);
                let maps = selection::maps(&p.document, &p.styles, &runs, Some(s.focus.node));
                Some((
                    s.focus.node,
                    text(&p.document, s.focus.node)?
                        .chars()
                        .take(selection::to_dom(&runs, &maps, s.focus)?)
                        .map(char::len_utf16)
                        .sum::<usize>(),
                ))
            })
            .unwrap_or((host, 0));
        self.script_action(Action {
            kind: "place",
            target: Some(host),
            other: Some(node),
            point: (at as f64, 0.),
            extend,
            ..Default::default()
        });
        self.state_changed();
    }
    pub(crate) fn edit_command(&mut self, kind: &'static str, text: &str, extend: bool) -> bool {
        let Some(id) = self.editor() else {
            return false;
        };
        if text.len() <= 65536 {
            self.script_action(Action {
                kind,
                text: text.into(),
                target: Some(id),
                extend,
                ..Default::default()
            });
            self.state_changed();
        }
        true
    }
    pub(crate) fn edit_key(&mut self, key: Key, m: Modifiers) -> bool {
        let cmd = match key {
            Key::Char('a' | 'A') if m.ctrl || m.meta => "selectAll",
            Key::ArrowLeft => "left",
            Key::ArrowRight => "right",
            Key::ArrowUp => "up",
            Key::ArrowDown => "down",
            Key::Home => "home",
            Key::End => "end",
            Key::Enter => "insertParagraph",
            Key::Delete => "forwardDelete",
            Key::Backspace => "delete",
            _ => return false,
        };
        self.edit_command(cmd, "", m.shift)
    }
}

/// A drag never outlives the pointer state of the initiating document.
#[derive(Clone, Copy)]
pub(crate) struct Drag {
    source: NodeId,
    start: (f32, f32),
    active: bool,
}
impl View {
    pub(crate) fn drag_candidate(&mut self, mut target: Option<NodeId>, start: (f32, f32)) {
        self.pointer.drag = None;
        let Some(p) = self.page.as_ref().filter(|p| p.script.is_some()) else {
            return;
        };
        let d = &p.document;
        while let Some(node) = target {
            if let Some(e) = d.element(node) {
                let a = e.attr("draggable").unwrap_or("");
                if a.eq_ignore_ascii_case("true")
                    || (!a.eq_ignore_ascii_case("false")
                        && (e.name == "img" || e.name == "a" && e.attr("href").is_some()))
                {
                    self.pointer.drag = Some(Drag {
                        source: node,
                        start,
                        active: false,
                    });
                    break;
                }
            }
            target = d.flat_parent(node);
        }
    }
    fn fire_drag(
        &mut self,
        kind: &'static str,
        drag: Drag,
        other: Option<NodeId>,
        (x, y): (f32, f32),
    ) -> bool {
        matches!(
            self.script_action(Action {
                kind,
                target: Some(drag.source),
                other,
                point: (x.into(), y.into()),
                ..Default::default()
            }),
            Some(Value::Bool(true))
        )
    }
    pub(crate) fn move_drag(&mut self, target: Option<NodeId>, point: (f32, f32)) -> bool {
        let Some(mut drag) = self.pointer.drag else {
            return false;
        };
        if !drag.active {
            if (point.0 - drag.start.0).hypot(point.1 - drag.start.1) < 4.0 || !point.0.is_finite()
            {
                return false;
            }
            if !self.fire_drag("dragstart", drag, None, drag.start) {
                self.pointer.drag = None;
                return false;
            }
            drag.active = true;
            self.pointer.drag = Some(drag);
        }
        if !self.fire_drag("drag", drag, target, point) {
            self.pointer.drag = None;
            self.pointer.press = None;
            self.pointer.drag_canceled = true;
        }
        true
    }
    pub(crate) fn end_drag(
        &mut self,
        cancel: bool,
        target: Option<NodeId>,
        point: (f32, f32),
    ) -> bool {
        let Some(drag) = self.pointer.drag.take().filter(|d| d.active) else {
            return std::mem::take(&mut self.pointer.drag_canceled);
        };
        self.fire_drag(if cancel { "dragend" } else { "drop" }, drag, target, point);
        self.pointer.drag_canceled = cancel;
        true
    }
    /// Deliver only data chosen by the host. A drop requires a canceled dragover.
    /// No path, URL dereference, implicit navigation or child-frame delivery.
    pub fn drop_external(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        files: Vec<crate::PickedFile>,
    ) -> bool {
        if text.len() > 524288
            || files.len() > 32
            || (text.is_empty() && files.is_empty())
            || self.pointer.drag.is_some()
            || !x.is_finite()
            || !y.is_finite()
            || self.over_scrollbar(x, y)
        {
            return false;
        }
        let Some((path, node, _)) = self.pointer_target(x, y).and_then(|t| t.dom_target(x, y))
        else {
            return false;
        };
        if !path.is_empty() {
            return false;
        }
        matches!(
            self.script_action(Action {
                kind: "externalDrop",
                target: Some(node),
                point: (x.into(), y.into()),
                text: text.into(),
                files,
                ..Default::default()
            }),
            Some(Value::Bool(true))
        )
    }
    fn clipboard(&mut self, kind: &'static str, data: &str) -> bool {
        let Some(p) = self.page.as_ref().filter(|p| p.script.is_some()) else {
            return false;
        };
        let d = &p.document;
        if d.focus().is_none() && p.subframes.has_focus() {
            return false;
        }
        let target = d.focus().or_else(|| d.body());
        let Some(Value::String(text)) = self.script_action(Action {
            kind,
            target,
            text: data.into(),
            ..Default::default()
        }) else {
            return false;
        };
        if kind != "clipboardPaste" && !text.is_empty() && text.len() <= 1024 * 1024 {
            self.events
                .push_back(crate::ViewEvent::CopyRequested { text });
        }
        true
    }
    pub(crate) fn clipboard_key(&mut self, key: Key, m: Modifiers) -> bool {
        self.pointer.pending_paste = false;
        if !(m.ctrl || m.meta) || m.alt {
            return false;
        }
        match key {
            Key::Char('v' | 'V') => {
                self.pointer.pending_paste = true;
                false
            }
            Key::Char('c' | 'C') => self.clipboard("copy", ""),
            Key::Char('x' | 'X') => self.clipboard("cut", ""),
            _ => false,
        }
    }
    pub(crate) fn insert_input(&mut self, text: &str, paste: bool) {
        if self.page.as_ref().is_some_and(|p| p.text_suppressed) {
            return;
        }
        if paste && text.len() > 524288 {
            return;
        }
        if let Some((path, node)) = self.frame_key_target() {
            self.frame_text_input(&path, node, text, paste);
            return;
        }
        if paste && self.clipboard("clipboardPaste", text) {
            return;
        }
        if !self.edit_command(if paste { "paste" } else { "insertText" }, text, false) {
            self.text_input(
                text,
                if paste {
                    "insertFromPaste"
                } else {
                    "insertText"
                },
            )
        }
    }
}

/// Whether the `accesskey` attribute value `value` has `key` as a single-character token
/// (ASCII whitespace separated, case-insensitive).
fn accesskey_match(value: &str, key: char) -> bool {
    value.split_ascii_whitespace().any(|token| {
        let mut chars = token.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return false;
        };
        c == key || c.to_lowercase().eq(key.to_lowercase())
    })
}

/// What an access key activates on its element (the element's click activation behavior).
enum AccessAction {
    Label(NodeId),
    Button(NodeId),
    Toggle(NodeId),
    Details(NodeId),
    Link(NodeId, Url),
}

impl View {
    /// The first element in document order whose `accesskey` attribute contains `c` (not inert)
    /// takes focus if it is focusable, then a synthetic primary `click` runs its activation
    /// behavior (a link follows, a label or control activates, a summary toggles its details).
    pub(crate) fn access_key(&mut self, c: char, modifiers: Modifiers) -> bool {
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let d = &page.document;
        let Some(n) = d.descendants(d.root()).find(|&n| {
            !d.inert(n)
                && !d.in_template_contents(n)
                && d.element(n)
                    .and_then(|e| e.attr("accesskey"))
                    .is_some_and(|s| accesskey_match(s, c))
        }) else {
            return false;
        };
        if crate::keyboard::focusable(d, n) {
            self.set_focus(Some(n), FocusBy::Keyboard);
        }
        self.activate_access_key(n, modifiers);
        true
    }

    /// A synthetic primary click on `node` for an access key: listeners see `click` first (a
    /// canceled click stops the activation), then the element's default activation runs.
    fn activate_access_key(&mut self, node: NodeId, modifiers: Modifiers) {
        if !self.dom_mouse("click", node, (0.0, 0.0), PointerButton::Primary, modifiers) {
            return;
        }
        let action = {
            let Some(page) = self.page.as_ref() else {
                return;
            };
            let doc = &page.document;
            if let Some(t) = crate::forms::click_target(doc, node) {
                if doc.is_element(t, "label") {
                    AccessAction::Label(t)
                } else if crate::submit::button_kind(doc, t).is_some() {
                    AccessAction::Button(t)
                } else {
                    AccessAction::Toggle(t)
                }
            } else if let Some((link, url)) = page.link_of(node) {
                AccessAction::Link(link, url)
            } else if let Some(details) = crate::details::summary_details(doc, node) {
                AccessAction::Details(details)
            } else {
                self.click_link_script(&[], node, Modifiers::default());
                return;
            }
        };
        match action {
            AccessAction::Label(label) => self.activate_label(label),
            AccessAction::Button(button) => self.activate_button(button),
            AccessAction::Toggle(control) => self.activate_toggle(control),
            AccessAction::Details(details) => self.toggle_details(details),
            // The access key modifier (Ctrl+Option on macOS) is not a Ctrl-click on the link.
            AccessAction::Link(link, url) => {
                self.activate_link(link, url, PointerButton::Primary, Modifiers::default())
            }
        }
    }
    fn ime_target(&self) -> Option<NodeId> {
        let d = &self.page.as_ref()?.document;
        self.editor().or_else(|| {
            d.focus().filter(|&n| {
                crate::forms::is_text_control(d, n)
                    && !d.inert(n)
                    && d.element(n).is_some_and(|e| {
                        e.attr("readonly").is_none() && e.attr("disabled").is_none()
                    })
            })
        })
    }
    fn composition_event(&mut self, kind: &'static str, target: NodeId, data: &str) {
        self.script_action(Action {
            kind,
            target: Some(target),
            text: data.into(),
            ..Default::default()
        });
    }
    fn start_composition(&mut self) -> Option<NodeId> {
        let id = self.ime_target()?;
        if self.page.as_mut()?.composition.replace(id) != Some(id) {
            self.composition_event("compositionstart", id, "")
        }
        (self.ime_target() == Some(id)).then_some(id)
    }
    /// Inform the active editor about uncommitted IME text. The host owns
    /// the preedit display. DOM text changes once, on commit.
    pub fn ime_preedit(&mut self, text: &str) {
        if text.len() <= 65536
            && let Some(n) = self.start_composition()
        {
            self.composition_event("compositionupdate", n, text);
        }
    }
    pub fn ime_commit(&mut self, text: &str) {
        if text.len() > 65536 {
            return;
        }
        let Some(n) = self.start_composition() else {
            return;
        };
        if !self.edit_command("insertFromComposition", text, false) {
            self.text_input(text, "insertFromComposition");
        }
        if let Some(p) = self.page.as_mut()
            && p.composition.take() == Some(n)
        {
            self.composition_event("compositionend", n, text);
        }
    }
    pub fn ime_cancel(&mut self) {
        if let Some(n) = self.page.as_mut().and_then(|p| p.composition.take()) {
            self.composition_event("cancelComposition", n, "");
            self.composition_event("compositionend", n, "");
        }
    }
}

impl View {
    /// Relay an action on a notification shown by this document's host.
    pub fn notification_clicked(&mut self, id: u32) {
        self.notification_action(id, "click")
    }
    pub fn notification_closed(&mut self, id: u32) {
        self.notification_action(id, "close")
    }
    fn notification_action(&mut self, id: u32, event: &str) {
        self.script_action(Action {
            kind: "notice",
            text: event.into(),
            point: (f64::from(id), 0.),
            ..Default::default()
        });
    }
}
