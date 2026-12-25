//! Touch contacts stay bound to the initial target. Only a short uncancelled
//! primary tap is replayed through the existing mouse/default-action path.
use crate::{InputEvent, Modifiers, PointerButton, View};
use lode_js::dom::{HostEvent, HostEventKind, TouchPoint};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Start,
    Move,
    End,
    Cancel,
}

#[derive(Clone)]
struct Contact {
    point: TouchPoint,
    pointer: i32,
    start: (f32, f32),
    primary: bool,
    moved: bool,
    /// Whether a drag may scroll along the x and the y axis.
    pan: (bool, bool),
    tap: bool,
}

#[derive(Default)]
pub(crate) struct Contacts(Vec<Contact>);

impl View {
    /// Set before loading a page to expose touch hardware. Zero disables touch.
    pub fn set_max_touch_points(&mut self, n: u8) {
        self.max_touch = n.min(16);
        if self.touches.0.len() > usize::from(self.max_touch) {
            self.touches = Contacts::default();
        }
        if let Some(host) = self.page.as_mut().and_then(|p| p.script.as_mut()) {
            host.configure_view(self.hidden, self.max_touch);
        }
        self.wake();
    }

    /// A finite viewport point, in CSS pixels. Identifiers need only be unique
    /// among simultaneous contacts.
    pub fn send_touch(&mut self, phase: TouchPhase, id: i32, x: f32, y: f32) {
        use TouchPhase::*;
        if !x.is_finite() || !y.is_finite() || self.max_touch == 0 {
            return;
        }
        let current = self.touches.0.iter().position(|c| c.point.id == id);
        let index = if phase == Start {
            if current.is_some() || self.touches.0.len() >= usize::from(self.max_touch) {
                return;
            }
            let Some((path, node, _)) = self.pointer_target(x, y).and_then(|t| t.dom_target(x, y))
            else {
                return;
            };
            // No forwarding contacts across browsing context boundaries.
            if !path.is_empty() {
                return;
            }
            let Some(page) = self.page.as_ref() else {
                return;
            };
            let mut cursor = Some(node);
            let mut pan = (true, true);
            while let Some(n) = cursor {
                if let Some(s) = page.styles.get(n) {
                    let (x, y) = s.touch_action.pans();
                    pan = (pan.0 && x, pan.1 && y);
                }
                cursor = page.document.flat_parent(n);
            }
            let Some(pointer) = (2..=17).find(|p| self.touches.0.iter().all(|c| c.pointer != *p))
            else {
                return;
            };
            let i = self.touches.0.len();
            for c in &mut self.touches.0 {
                c.tap = false
            }
            self.touches.0.push(Contact {
                point: TouchPoint {
                    id,
                    target: node,
                    x,
                    y,
                    scroll_y: self.scroll_y,
                    force: 0.5,
                },
                pointer,
                start: (x, y),
                primary: i == 0,
                moved: false,
                pan,
                tap: i == 0,
            });
            i
        } else if let Some(i) = current {
            i
        } else {
            return;
        };
        let mut c = self.touches.0[index].clone();
        let target = c.point.target;
        let done = matches!(phase, End | Cancel);
        let delta = (c.point.x - x, c.point.y - y);
        c.point.x = x;
        c.point.y = y;
        c.point.scroll_y = self.scroll_y;
        if (x - c.start.0).hypot(y - c.start.1) > 6. {
            c.moved = true;
        }
        if done {
            c.point.force = 0.;
            self.touches.0.remove(index);
        } else {
            self.touches.0[index] = c.clone();
        }
        if !self
            .page
            .as_ref()
            .is_some_and(|p| p.document.element(target).is_some())
        {
            return;
        }
        let (ty, pt) = match phase {
            Start => ("touchstart", "pointerdown"),
            Move => ("touchmove", "pointermove"),
            End => ("touchend", "pointerup"),
            Cancel => ("touchcancel", "pointercancel"),
        };
        let mut e = HostEvent {
            kind: HostEventKind::Pointer,
            client_x: x.into(),
            client_y: y.into(),
            screen_x: x.into(),
            screen_y: y.into(),
            button: if matches!(phase, Start | End) { 0 } else { -1 },
            buttons: u16::from(!done),
            touch_pointer: Some((c.pointer, c.primary)),
            ..HostEvent::new(pt, true, phase != Cancel)
        };
        self.event_position(&[], target, (x, y), &mut e);
        if !self.dom_event_at(&[], target, &e) {
            c.tap = false
        }
        let mut event = HostEvent::new(ty, true, !done);
        event.contacts = Some((
            self.touches.0.iter().map(|p| p.point.clone()).collect(),
            c.point.clone(),
        ));
        if !self.dom_event_at(&[], target, &event) {
            c.pan = (false, false);
            c.tap = false
        }
        if !done {
            self.touches.0[index] = c.clone();
        }
        if c.primary && phase == Move && c.moved && c.pan != (false, false) {
            let dx = if c.pan.0 { delta.0 } else { 0.0 };
            let dy = if c.pan.1 { delta.1 } else { 0.0 };
            self.wheel_at(x, y, dx, dy);
        }
        if phase == End
            && c.tap
            && !c.moved
            && self.pointer.press.is_none()
            && self
                .pointer_target(x, y)
                .and_then(|t| t.dom_target(x, y))
                .is_some_and(|(path, node, _)| path.is_empty() && node == target)
        {
            self.touch_mouse = true;
            let button = PointerButton::Primary;
            let modifiers = Modifiers::default();
            self.pointer_input(InputEvent::PointerMove { x, y });
            self.pointer_input(InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            });
            self.pointer_input(InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            });
            self.touch_mouse = false;
        }
    }
}
