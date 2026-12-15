//! Translate trusted input and rendered text positions to script boundary points.
use crate::{
    Key, Modifiers, View,
    script::Lease,
    selection::{self, Selection, TextPos},
};
use lode_dom::{Document, NodeData, NodeId};
use lode_js::{Value, dom::interaction::Action};
use lode_paint::DisplayItem;

fn text(doc: &Document, n: NodeId) -> Option<&str> {
    if let NodeData::Text(s) = doc.get(n)?.data() {
        Some(s)
    } else {
        None
    }
}
pub(crate) fn edit_selection(doc: &Document) -> Option<Selection> {
    let [a, b] = doc.edit_range()?;
    let pos = |(node, offset)| {
        let mut total = 0;
        let offset = text(doc, node)?
            .chars()
            .take_while(|c| {
                total += c.len_utf16();
                total <= offset
            })
            .count();
        Some(TextPos { node, offset })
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
    let color = styles.get(host)?.color;
    if let Some(sel) = edit_selection(doc) {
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
                    height: styles.get(host)?.font_size,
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
            .pick_selection(self.scroll_y, x, y, false, 1)
            .filter(|s| p.document.edit_host(s.focus.node) == Some(host));
        let (node, at) = hit
            .and_then(|s| {
                Some((
                    s.focus.node,
                    text(&p.document, s.focus.node)?
                        .chars()
                        .take(s.focus.offset)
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
            target = d.node(node).parent();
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
        if self.dom_text_suppressed() {
            return;
        }
        if paste && (text.len() > 524288 || self.clipboard("clipboardPaste", text)) {
            return;
        }
        if !self.edit_command(if paste { "paste" } else { "insertText" }, text, false) {
            self.text_input(text)
        }
    }
}
