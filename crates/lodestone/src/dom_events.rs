//! DOM events for pages with scripting (decision D16): the view's input becomes trusted events
//! that listeners (and `on*` handler attributes) see before the engine's own default action.
//!
//! | Input | Events, in order | `preventDefault` stops |
//! |---|---|---|
//! | pointer move over an element | `mousemove` (every move, no `mouseover`/`mouseenter`) | nothing |
//! | primary/middle press | `mousedown` | the focus change and the selection the press would start |
//! | secondary press | `mousedown` | nothing (the context menu request still goes out) |
//! | release | `mouseup`, then (primary, pressed and released on the same element, or their closest common ancestor) `click` | link activation, a checkbox/radio toggle, a button's submit or reset, a `<details>` toggle, the click of an image document |
//! | key down / up | `keydown` / `keyup` at the focused element (else `<body>`) | what the key would do, and the text of a character key until its `keyup` |
//! | Enter on a focused link | `click` at the link | following it |
//! | focus moved | `blur` at the old, `focus` at the new element (neither bubbles; no `focusin`/`focusout`) | nothing |
//! | a form is submitted (button click, Enter in a field) | `submit` at the form (bubbles, cancelable) | the whole submission: no request, no `FormSubmissionBlocked` |
//! | a form is reset | `reset` at the form | the reset |
//! | the parse ended | `DOMContentLoaded` at the document (bubbles to `window`) | |
//! | right before `LoadFinished` | `load` at `window` | |
//!
//! `click` is dispatched **before** the toggle of a checkbox or radio (the standard toggles first
//! and reverts when the event is canceled; the visible result is the same). A click on a
//! `<label>` does not synthesize a second `click` at the control, and Space or Enter on a focused
//! button or checkbox activates it without a `click` event: documented gaps. `keydown` carries the
//! `key` and `code` of the [`Key`] (a character key as itself, `KeyA` / `Digit1` style codes for
//! ASCII letters and digits, empty otherwise); modifiers come from the event's [`Modifiers`]. A
//! frame's document has no scripts, so input inside an `<iframe>` dispatches nothing.
//!
//! Everything here is a no-op, one `Option` check, for a page without a script host (scripting
//! off, XHTML, or no script and no `on*` attribute). After a dispatch the page's document may have
//! pending mutations: the view is woken so that the next rendering update shows them.

use lode_dom::NodeId;
use lode_js::dom::{HostEvent, HostEventKind, HostTarget};

use crate::keyboard::Key;
use crate::pointer::{Modifiers, PointerButton};
use crate::{View, ViewEvent, script};

fn button_number(button: PointerButton) -> i16 {
    match button {
        PointerButton::Primary => 0,
        PointerButton::Middle => 1,
        PointerButton::Secondary => 2,
    }
}

/// `MouseEvent.buttons` bit of `button`.
fn button_bit(button: PointerButton) -> u16 {
    match button {
        PointerButton::Primary => 1,
        PointerButton::Secondary => 2,
        PointerButton::Middle => 4,
    }
}

/// A trusted mouse event at the viewport point `(x, y)`.
pub(crate) fn mouse_event(
    ty: &str,
    point: (f32, f32),
    button: PointerButton,
    buttons: u16,
    modifiers: Modifiers,
    detail: i32,
) -> HostEvent {
    HostEvent {
        kind: HostEventKind::Mouse,
        detail,
        client_x: f64::from(point.0),
        client_y: f64::from(point.1),
        screen_x: f64::from(point.0),
        screen_y: f64::from(point.1),
        button: button_number(button),
        buttons,
        ctrl: modifiers.ctrl,
        shift: modifiers.shift,
        alt: modifiers.alt,
        meta: modifiers.meta,
        ..HostEvent::new(ty, true, true)
    }
}

/// `KeyboardEvent.key` and `code` of `key`.
fn key_names(key: Key) -> (String, String) {
    let fixed = |k: &str| (k.to_owned(), k.to_owned());
    match key {
        Key::Tab => fixed("Tab"),
        Key::Enter => fixed("Enter"),
        Key::Space => (" ".into(), "Space".into()),
        Key::ArrowUp => fixed("ArrowUp"),
        Key::ArrowDown => fixed("ArrowDown"),
        Key::ArrowLeft => fixed("ArrowLeft"),
        Key::ArrowRight => fixed("ArrowRight"),
        Key::PageUp => fixed("PageUp"),
        Key::PageDown => fixed("PageDown"),
        Key::Home => fixed("Home"),
        Key::End => fixed("End"),
        Key::Escape => fixed("Escape"),
        Key::Backspace => fixed("Backspace"),
        Key::Delete => fixed("Delete"),
        Key::Char(c) => {
            let code = match c {
                'a'..='z' | 'A'..='Z' => format!("Key{}", c.to_ascii_uppercase()),
                '0'..='9' => format!("Digit{c}"),
                _ => String::new(),
            };
            (c.to_string(), code)
        }
    }
}

impl View {
    /// Dispatches `event` at `target` of the page and returns whether it was **not** canceled.
    /// Queues what listeners reported and wakes the view when they left DOM changes.
    pub(crate) fn dom_dispatch(&mut self, target: HostTarget, event: &HostEvent) -> bool {
        let Some(page) = self.page.as_mut() else {
            return true;
        };
        let Some(mut host) = page.script.take() else {
            return true;
        };
        let allowed = host.dispatch(&mut page.document, target, event);
        let reported = host.take_events();
        page.script = Some(host);
        let (nav, url) = (page.nav, page.url.clone());
        let changed = page.document.has_pending_mutations();
        for r in reported {
            match r {
                script::ScriptEvent::View(e) => self.events.push_back(e),
                script::ScriptEvent::InlineBlocked => {
                    if let Some(nav) = nav {
                        self.events.push_back(ViewEvent::ResourceBlocked {
                            nav,
                            url: url.clone(),
                            destination: crate::Destination::Script,
                        });
                    }
                }
            }
        }
        if changed {
            self.wake();
            self.invalidate_frame();
        }
        allowed
    }

    /// Whether the page has a script context at all: input events are only built when it has.
    fn dom_listening(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.script.is_some())
    }

    /// A mouse event of type `ty` at the element `node`.
    pub(crate) fn dom_mouse(
        &mut self,
        ty: &str,
        node: NodeId,
        point: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> bool {
        if !self.dom_listening() {
            return true;
        }
        let held = match ty {
            "mouseup" | "click" => 0,
            "mousemove" => self.pointer.press.map_or(0, |(b, _)| button_bit(b)),
            _ => button_bit(button),
        };
        let detail = if ty == "mousedown" || ty == "mousemove" {
            i32::from(ty == "mousedown")
        } else {
            i32::try_from(self.click_count()).unwrap_or(1)
        };
        let event = mouse_event(ty, point, button, held, modifiers, detail);
        self.dom_dispatch(HostTarget::Node(node), &event)
    }

    /// The `click` of a primary release at `up` after a press at `down`: at the element both
    /// share (the closest common ancestor when they differ). `true` when not canceled; a release
    /// without a recorded press is a click nobody sees (and not canceled).
    pub(crate) fn dom_click(
        &mut self,
        down: Option<NodeId>,
        up: NodeId,
        point: (f32, f32),
        modifiers: Modifiers,
    ) -> bool {
        if !self.dom_listening() {
            return true;
        }
        let Some(down) = down else { return true };
        let target = {
            let Some(page) = self.page.as_ref() else {
                return true;
            };
            let doc = &page.document;
            let chain: Vec<NodeId> = std::iter::once(down).chain(doc.ancestors(down)).collect();
            std::iter::once(up)
                .chain(doc.ancestors(up))
                .find(|n| chain.contains(n))
        };
        match target {
            Some(t) => self.dom_mouse("click", t, point, PointerButton::Primary, modifiers),
            None => true,
        }
    }

    /// The element key events go to: the focused one, else `<body>`, else the root element.
    fn key_target(&self) -> Option<NodeId> {
        let doc = &self.page.as_ref()?.document;
        doc.focus()
            .or_else(|| doc.body())
            .or_else(|| doc.document_element())
    }

    /// `keydown` or `keyup` for `key`. Returns false when a `keydown` was canceled (the caller
    /// skips the key's own action). A canceled `keydown` also swallows the key's text until the
    /// `keyup`.
    pub(crate) fn dom_key(&mut self, key: Key, modifiers: Modifiers, pressed: bool) -> bool {
        if !self.dom_listening() {
            return true;
        }
        // A frame's document has the focus: it has no scripts.
        if self
            .page
            .as_ref()
            .is_some_and(|p| p.document.focus().is_none() && p.subframes.has_focus())
        {
            return true;
        }
        let Some(target) = self.key_target() else {
            return true;
        };
        let (name, code) = key_names(key);
        let event = HostEvent {
            kind: HostEventKind::Keyboard,
            key: name,
            code,
            ctrl: modifiers.ctrl,
            shift: modifiers.shift,
            alt: modifiers.alt,
            meta: modifiers.meta,
            ..HostEvent::new(if pressed { "keydown" } else { "keyup" }, true, pressed)
        };
        let allowed = self.dom_dispatch(HostTarget::Node(target), &event);
        if let Some(host) = self.page.as_mut().and_then(|p| p.script.as_mut()) {
            host.text_suppressed = pressed && !allowed;
        }
        allowed
    }

    /// Whether typed text is dropped because its `keydown` was canceled.
    pub(crate) fn dom_text_suppressed(&self) -> bool {
        self.page
            .as_ref()
            .and_then(|p| p.script.as_ref())
            .is_some_and(|h| h.text_suppressed)
    }

    /// Focus moved from `old` to `new` in the page's document: `blur`, then `focus`.
    pub(crate) fn dom_focus_changed(&mut self, old: Option<NodeId>, new: Option<NodeId>) {
        if !self.dom_listening() || old == new {
            return;
        }
        let event = |ty: &str, related: Option<NodeId>| HostEvent {
            kind: HostEventKind::Focus,
            related,
            ..HostEvent::new(ty, false, false)
        };
        if let Some(o) = old {
            self.dom_dispatch(HostTarget::Node(o), &event("blur", new));
        }
        if let Some(n) = new {
            self.dom_dispatch(HostTarget::Node(n), &event("focus", old));
        }
    }

    /// `submit` (or `reset`) at `form`; `true` when not canceled.
    pub(crate) fn dom_form_event(&mut self, ty: &str, form: NodeId) -> bool {
        if !self.dom_listening() {
            return true;
        }
        self.dom_dispatch(HostTarget::Node(form), &HostEvent::new(ty, true, true))
    }

    /// `load` at `window`, once per page, right before `LoadFinished`.
    pub(crate) fn dom_fire_load(&mut self) {
        let Some(host) = self.page.as_mut().and_then(|p| p.script.as_mut()) else {
            return;
        };
        if std::mem::replace(&mut host.load_fired, true) {
            return;
        }
        self.dom_dispatch(HostTarget::Window, &HostEvent::new("load", false, false));
    }
}
