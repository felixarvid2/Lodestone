//! DOM events for pages with scripting (decision D16): the view's input becomes trusted events
//! that listeners (and `on*` handler attributes) see before the engine's own default action.
//!
//! | Input | Events, in order | `preventDefault` stops |
//! |---|---|---|
//! | pointer move over an element | `pointermove`, `mousemove` after boundary events | nothing |
//! | target changes on input or after layout | pointer and mouse out, leave, over and enter with relatedTarget in the same document. Enter/leave do not bubble | nothing |
//! | middle release | `pointerup`, `mouseup`, `auxclick` | opening a link |
//! | primary/middle press | `pointerdown`, `mousedown` | the focus change and the selection the press would start |
//! | secondary press | `pointerdown`, `mousedown`, `contextmenu` | `contextmenu` cancellation prevents the host menu |
//! | release | `pointerup`, `mouseup`, then (primary, pressed and released on the same element, or their closest common ancestor) `click`, then `dblclick` on a second click | link activation, a checkbox/radio toggle, a button's submit or reset, a `<details>` toggle, the click of an image document |
//! | key down / up | `keydown` / `keyup` at the focused element (else `<body>`) | what the key would do, and the text of a character key until its `keyup` |
//! | Enter on a focused link | `click` at the link | following it |
//! | focus moved | `blur`, `focusout` at the old, `focusin`, `focus` at the new element | nothing |
//! | wheel | `wheel` | scrolling and scroll chaining |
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
//! ASCII letters and digits, empty otherwise); modifiers come from the event's [`Modifiers`].
//!
//! # Input inside an `<iframe>`
//!
//! A point inside the content box of an `<iframe>` (border and padding excluded) belongs to the
//! innermost frame document under it (Pointer Events sets the target to "the object returned by
//! hit test" and leaves hit testing undefined; browsers hit test into the frame's document, and
//! that is what is done here): `mousemove`, `mousedown`,
//! `mouseup` and `click` go to the element under the point in that document, dispatched in
//! that document's own script context (see the `frame_script` module), and the page (and every
//! enclosing frame) sees nothing of them; the `<iframe>` element gets no event either. A point
//! in a frame that is over no box goes to the frame's root element. `clientX` / `clientY` are
//! in the frame's viewport: from the top-left of its content box, the frame's own scroll not
//! added, through every level of nesting (CSSOM View, "Extensions to the `MouseEvent`
//! Interface": relative to the origin of the viewport, the frame's own for an event in its
//! document). `screenX` / `screenY` are the same values, a deliberate deviation: the embedder
//! gives no screen position, and a frame learns nothing of where it sits in the page. `click`
//! needs the press and the release in the same document; it then goes to their nearest common
//! inclusive ancestor there (Pointer Events, "`click`, `auxclick`, and `contextmenu`").
//! While a button is down, only the document its `mousedown` went to gets `mousemove`s and
//! the `mouseup` (and only for points over it): a press in a frame released over the page, or
//! the reverse, tells the other document nothing (browsers instead keep sending the drag to
//! the pressing document; that capture is not done).
//!
//! The pointer press focuses inside the frame (see the `keyboard` module) and `blur` / `focus`
//! go to the context of the document that lost or got the focus; `relatedTarget` is set only
//! when both are in the same document. Key events go to the focused element of the focused
//! frame document, else to the `<body>` (or root element) of the frame document a press inside
//! it focused. Scroll keys use the same frame path. A canceled
//! `mousedown` in a frame keeps the press from moving focus or selecting, a canceled `click`
//! keeps a frame link from being followed (Enter on a focused frame link dispatches the `click`
//! too), and a canceled `keydown` keeps the key's scrolling or link activation from happening.
//!
//! A frame document that runs no scripts (scripting off, `sandbox` without `allow-scripts`,
//! past `frame_script::MAX_SCRIPTED_FRAMES`, its scripts ended for a
//! runaway) gets nothing dispatched and cancels nothing. Pending listeners block edits. Dispatching
//! needs the page out of the page lease, so input can never run a frame's listener inside
//! another context's script; it is bounded like the page's (a fixed sequence of events per input, the frame
//! context's own per-document script time limit). Native form edits and changes stay in that
//! document. A remaining gap is Tab into a frame document that has no focusable element.
//!
//! Everything here is a no-op, one `Option` check, for a page without a script host (scripting
//! off, XHTML, or no script and no `on*` attribute). After a dispatch the page's document may have
//! pending mutations: the view is woken so that the next rendering update shows them.

use lode_dom::{FocusBy, NodeId};
use lode_js::dom::{HostEvent, HostEventKind, HostTarget};

use crate::View;
use crate::keyboard::Key;
use crate::pointer::{Modifiers, PointerButton};

fn button_number(button: PointerButton) -> i16 {
    match button {
        PointerButton::Primary => 0,
        PointerButton::Middle => 1,
        PointerButton::Secondary => 2,
    }
}

/// `MouseEvent.buttons` bit of `button`.
pub(crate) fn button_bit(button: PointerButton) -> u16 {
    match button {
        PointerButton::Primary => 1,
        PointerButton::Secondary => 2,
        PointerButton::Middle => 4,
    }
}

/// Where the viewport point `(x, y)` is from the padding edge of the first box of `target`, or
/// from its first text when it has no box of its own: `offsetX` and `offsetY`.
pub(crate) fn offset_in(
    (doc, styles, hits): (
        &lode_dom::Document,
        &lode_css::StyledDocument,
        &lode_paint::HitMap,
    ),
    target: NodeId,
    (x, y): (f32, f32),
    (scroll_x, scroll_y): (f32, f32),
) -> Option<(f64, f64)> {
    let point = (x + scroll_x, y + scroll_y);
    let scroll = lode_layout::Point {
        x: scroll_x,
        y: scroll_y,
    };
    let (at, border) = match hits.point_from(point, scroll, |n| n == target) {
        Some(at) => (at, styles.get(target).map(|s| s.border_width)),
        None => {
            let text = |n| doc.element(n).is_none() && doc.flat_parent(n) == Some(target);
            (hits.point_from(point, scroll, text)?, None)
        }
    };
    let (left, top) = border.map_or((0.0, 0.0), |b| (b.left, b.top));
    Some((f64::from(at.x - left), f64::from(at.y - top)))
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

/// A keyboard event of type `keydown` or `keyup` for `key`.
fn key_event(
    key: Key,
    modifiers: Modifiers,
    pressed: bool,
    repeat: bool,
    location: u32,
) -> HostEvent {
    let (name, mut code) = key_names(key);
    if location == 3 {
        match key {
            Key::Char(c) if c.is_ascii_digit() => code = format!("Numpad{c}"),
            Key::Enter => code = "NumpadEnter".into(),
            _ => {}
        }
    }
    HostEvent {
        kind: HostEventKind::Keyboard,
        location,
        repeat,
        key: name,
        code,
        ctrl: modifiers.ctrl,
        shift: modifiers.shift,
        alt: modifiers.alt,
        meta: modifiers.meta,
        ..HostEvent::new(if pressed { "keydown" } else { "keyup" }, true, pressed)
    }
}

/// A focused element: the iframes from the page down to its document (empty for the page)
/// and the element.
pub(crate) type FocusPosition = (Vec<NodeId>, NodeId);

impl View {
    /// Dispatches `event` at `target` in the frame document at `path` (the iframes from the
    /// page down) and returns whether it was **not** canceled. A frame that runs no scripts
    /// runs nothing and cancels nothing. Queues what the listeners reported and schedules the
    /// rendering update of what they changed.
    pub(crate) fn frame_dispatch(
        &mut self,
        path: &[NodeId],
        target: HostTarget,
        event: &HostEvent,
    ) -> bool {
        self.frame_dispatch_ready(path, target, event)
            .unwrap_or(true)
    }

    /// As [`View::frame_dispatch`], but `None` when the frame's parsed scripts have not run
    /// yet (their listeners are not registered), so a default action that a listener could
    /// cancel can wait or be dropped instead of slipping past it.
    pub(crate) fn frame_dispatch_ready(
        &mut self,
        path: &[NodeId],
        target: HostTarget,
        event: &HostEvent,
    ) -> Option<bool> {
        use crate::frame_script::Delivery;
        let Some(page) = self.page.as_mut() else {
            return Some(true);
        };
        let window = page.subframes.window_at(path);
        let shared = window.filter(|w| page.shared_frames().contains(w));
        let dispatched = if let Some(window) = shared {
            let mut site = crate::frames::shared::Among(self, window);
            crate::frames::FrameDoc::deliver(&mut site, target, event)
        } else {
            let env = page.layout_env();
            page.subframes.dispatch(path, target, event, &env)
        };
        let (allowed, mutated, events, url) = match dispatched {
            Some((
                Delivery::Done {
                    allowed,
                    mutated,
                    events,
                },
                url,
            )) => (allowed, mutated, events, url),
            Some((Delivery::NotReady, _)) => return None,
            _ => return Some(true),
        };
        if let Some(page) = self.page.as_mut() {
            page.paint_stale |= mutated;
        }
        self.frame_events(events.into_iter().map(|e| (url.clone(), e)).collect());
        // A listener may have set a timer or posted a message: the next pump handles them.
        self.wake();
        if mutated {
            self.invalidate_frame();
        }
        Some(allowed)
    }

    /// Dispatches `event` at `target` of the page and returns whether it was **not** canceled.
    /// Queues what listeners reported and wakes the view when they left DOM changes.
    pub(crate) fn dom_dispatch(&mut self, target: HostTarget, event: &HostEvent) -> bool {
        if ((matches!(event.type_.as_str(), "pointerdown" | "mousedown") && event.button == 0)
            || (event.type_ == "keydown"
                && event.key != "Escape"
                && !event.ctrl
                && !event.meta
                && !event.alt))
            && let Some(page) = self.page.as_mut()
        {
            // The `beforeunload` confirmation needs a gesture in the page itself; a gesture in a
            // frame activates the page's window (see `windows`) but not this.
            page.activated = true
        }
        // Through the page lease (see `cssom`), so that listeners can read geometry and computed
        // style; the lease delivers the listeners' reports when it ends.
        let Some(allowed) = self.run_in_page(|host, doc| host.dispatch(doc, target, event)) else {
            return true;
        };
        let changed = self
            .page
            .as_ref()
            .is_some_and(|p| p.document.has_pending_mutations());
        if changed {
            self.wake();
            self.invalidate_frame();
        }
        allowed
    }

    /// Whether the page has a script context at all: input events are only built when it has.
    pub(crate) fn dom_listening(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.script.is_some())
    }

    /// A mouse event of type `ty` at the element `node` of the page.
    pub(crate) fn dom_mouse(
        &mut self,
        ty: &str,
        node: NodeId,
        point: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> bool {
        self.dom_mouse_at(&[], ty, node, point, button, modifiers)
    }

    /// A mouse event of type `ty` at the element `node` of the document at `path` (empty for
    /// the page), with `point` in that document's viewport.
    pub(crate) fn dom_mouse_at(
        &mut self,
        path: &[NodeId],
        ty: &str,
        node: NodeId,
        point: (f32, f32),
        button: PointerButton,
        modifiers: Modifiers,
    ) -> bool {
        if path.is_empty() && !self.dom_listening() {
            return true;
        }
        let held = match ty {
            "mouseup" | "click" | "dblclick" | "auxclick" => 0,
            "mousemove" => self.pointer.press.map_or(0, |(b, _)| button_bit(b)),
            _ => button_bit(button),
        };
        let detail = match ty {
            "mousemove" | "contextmenu" => 0,
            _ if button == PointerButton::Primary => i32::try_from(self.click_count()).unwrap_or(1),
            _ => 1,
        };
        let mut event = mouse_event(ty, point, button, held, modifiers, detail);
        self.event_position(path, node, point, &mut event);
        let pointer_type = match ty {
            "mousedown" => Some("pointerdown"),
            "mouseup" => Some("pointerup"),
            "mousemove" => Some("pointermove"),
            _ => None,
        };
        if let Some(name) = pointer_type.filter(|_| !self.touch_mouse) {
            let pointer = HostEvent {
                kind: HostEventKind::Pointer,
                type_: name.into(),
                button: if ty == "mousemove" { -1 } else { event.button },
                detail: 0,
                ..event.clone()
            };
            let allowed = self.dom_event_at(path, node, &pointer);
            if ty == "mousedown" {
                self.pointer.suppress_mouse = !allowed;
            }
            if self.pointer.suppress_mouse {
                return false;
            }
        }
        if matches!(ty, "contextmenu" | "auxclick") {
            event.kind = HostEventKind::Pointer;
        }
        self.dom_event_at(path, node, &event)
    }

    pub(crate) fn event_position(
        &self,
        path: &[NodeId],
        target: NodeId,
        point: (f32, f32),
        event: &mut HostEvent,
    ) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if path.is_empty() {
            event.scroll = (page.scroll_x.into(), self.scroll_y.into());
            let look = (&page.document, &page.styles, &page.hit_map);
            event.offset = offset_in(look, target, point, (page.scroll_x, self.scroll_y));
        } else if let Some(frame) = page.subframes.frame_at(path) {
            frame.event_position(event, target, point);
        }
    }

    /// Wheel input goes to the innermost document under the point before scroll chaining.
    pub(crate) fn dom_wheel(&mut self, point: Option<(f32, f32)>, dx: f32, dy: f32) -> bool {
        let (path, node, client) = if let Some((x, y)) = point {
            let Some(target) = self.pointer_target(x, y).and_then(|t| t.dom_target(x, y)) else {
                return true;
            };
            target
        } else {
            let Some(doc) = self.page.as_ref().map(|p| &p.document) else {
                return true;
            };
            let Some(node) = doc.body().or_else(|| doc.document_element()) else {
                return true;
            };
            (vec![], node, (0.0, 0.0))
        };
        if path.is_empty() && !self.dom_listening() {
            return true;
        }
        let mut event = mouse_event(
            "wheel",
            client,
            PointerButton::Primary,
            0,
            Modifiers::default(),
            0,
        );
        event.kind = HostEventKind::Wheel;
        event.delta = (dx.into(), dy.into());
        self.event_position(&path, node, client, &mut event);
        self.dom_event_at(&path, node, &event)
    }

    /// The default action of a `click` at `node` that was not canceled, when it activates a
    /// `javascript:` link: see `ScriptNavigation::click_link_script`. Ctrl and Meta ask for a new
    /// view, which such a link does not open.
    pub(crate) fn click_link_script(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        modifiers: Modifiers,
    ) {
        if modifiers.ctrl || modifiers.meta {
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let queued = if path.is_empty() {
            (page.script.as_ref())
                .and_then(|s| s.navigation.as_ref())
                .is_some_and(|n| n.click_link_script(&page.document, node))
        } else {
            (page.subframes.frame_at(path)).is_some_and(|f| f.click_link_script(node))
        };
        if queued {
            self.wake();
        }
    }

    fn primary_click(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        point: (f32, f32),
        modifiers: Modifiers,
    ) -> bool {
        let double = self.click_count() == 2
            && self
                .pointer
                .last_click
                .as_ref()
                .is_some_and(|(p, n)| p == path && *n == node);
        self.pointer.last_click = Some((path.to_vec(), node));
        let allowed = self.dom_mouse_at(
            path,
            "click",
            node,
            point,
            PointerButton::Primary,
            modifiers,
        );
        if allowed {
            self.click_link_script(path, node, modifiers);
        }
        if double {
            self.dom_mouse_at(
                path,
                "dblclick",
                node,
                point,
                PointerButton::Primary,
                modifiers,
            );
        }
        allowed
    }

    /// The `click` of a primary release at `up` of the document at `path` (empty for the page)
    /// after a press at `down`: at the element both share (the closest common ancestor when
    /// they differ). `true` when not canceled; a release without a recorded press, or with the
    /// press in another document, is a click nobody sees (and not canceled).
    pub(crate) fn dom_click(
        &mut self,
        down: Option<FocusPosition>,
        path: &[NodeId],
        up: NodeId,
        point: (f32, f32),
        modifiers: Modifiers,
        button: PointerButton,
    ) -> bool {
        let fire = |view: &mut Self, node| {
            if button == PointerButton::Middle {
                view.dom_mouse_at(path, "auxclick", node, point, button, modifiers)
            } else {
                view.primary_click(path, node, point, modifiers)
            }
        };
        let Some((down_path, down)) = down else {
            return true;
        };
        if down_path != path {
            return true;
        }
        if !path.is_empty() {
            let target = self
                .page
                .as_ref()
                .and_then(|p| p.subframes.common_ancestor(path, down, up));
            return match target {
                Some(t) => fire(self, t),
                None => true,
            };
        }
        if !self.dom_listening() {
            return true;
        }
        let target = {
            let Some(page) = self.page.as_ref() else {
                return true;
            };
            let doc = &page.document;
            let chain: Vec<NodeId> = std::iter::once(down)
                .chain(doc.flat_ancestors(down))
                .collect();
            std::iter::once(up)
                .chain(doc.flat_ancestors(up))
                .find(|n| chain.contains(n))
        };
        match target {
            Some(t) => fire(self, t),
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

    /// A frame with element focus, or the document whose background was pressed.
    pub(crate) fn frame_key_target(&self) -> Option<FocusPosition> {
        self.page
            .as_ref()
            .filter(|p| p.document.focus().is_none())
            .and_then(|p| {
                p.subframes.focused_position().or_else(|| {
                    let path = p.focused_frame.as_ref()?;
                    Some((path.clone(), p.subframes.key_root(path)?))
                })
            })
    }

    /// `keydown` or `keyup` for `key`. Returns false when a `keydown` was canceled (the caller
    /// skips the key's own action). A canceled `keydown` also swallows the key's text until the
    /// `keyup`.
    pub(crate) fn dom_key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        pressed: bool,
        location: u32,
    ) -> bool {
        // A frame's document has the focus: its context gets the key, the page nothing. That is
        // the frame's focused element, else the `<body>` of the frame a press focused.
        let in_frame = self.frame_key_target();
        // Track keys for one page and bound the set even if a host misses releases.
        let repeat = self.page.as_mut().is_some_and(|page| {
            if !pressed {
                page.held_keys.retain(|k| *k != key);
                return false;
            }
            if page.held_keys.contains(&key) {
                return true;
            }
            if page.held_keys.len() < 64 {
                page.held_keys.push(key);
            }
            false
        });
        if let Some((path, node)) = in_frame {
            let event = key_event(key, modifiers, pressed, repeat, location);
            return self.frame_dispatch_ready(&path, HostTarget::Node(node), &event) == Some(true);
        }
        if !self.dom_listening() {
            return true;
        }
        let Some(target) = self.key_target() else {
            return true;
        };
        let mut event = key_event(key, modifiers, pressed, repeat, location);
        event.composing = self.page.as_ref().is_some_and(|p| p.composition.is_some());
        let mut allowed = self.dom_dispatch(HostTarget::Node(target), &event);
        if allowed
            && pressed
            && !event.composing
            && !modifiers.alt
            && !modifiers.meta
            && !modifiers.ctrl
            && matches!(key, Key::Char(_) | Key::Space | Key::Enter)
        {
            event.type_ = "keypress".into();
            allowed = self.dom_dispatch(HostTarget::Node(target), &event);
        }
        allowed
    }

    /// Focus moved from `old` to `new`, each in the page or in a frame's document: `blur` at
    /// the old element in its document's context, then `focus` at the new one in its own.
    /// `relatedTarget` is the other element only when both are in the same document (a node
    /// of another document means nothing in this one).
    pub(crate) fn dom_focus_changed(
        &mut self,
        old: Option<FocusPosition>,
        new: Option<FocusPosition>,
    ) {
        if old == new {
            return;
        }
        let same_doc = matches!((&old, &new), (Some((a, _)), Some((b, _))) if a == b);
        if !same_doc && let Some(page) = self.page.as_mut() {
            page.held_keys.clear();
            page.composition = None;
        }
        let event = |ty: &str, related: Option<NodeId>| HostEvent {
            kind: HostEventKind::Focus,
            related: related.filter(|_| same_doc),
            ..HostEvent::new(ty, matches!(ty, "focusin" | "focusout"), false)
        };
        if let Some((path, o)) = &old {
            if path.is_empty() {
                self.commit_edit(*o);
            } else {
                self.commit_frame_edit(path, *o);
            }
            for ty in ["blur", "focusout"] {
                self.dom_event_at(path, *o, &event(ty, new.as_ref().map(|n| n.1)));
            }
        }
        if let Some((path, n)) = &new {
            for ty in ["focus", "focusin"] {
                if self.focused_position().as_ref() != Some(&(path.clone(), *n)) {
                    break;
                }
                self.dom_event_at(path, *n, &event(ty, old.as_ref().map(|o| o.1)));
            }
        }
    }

    /// Dispatches `event` at the element `node` of the document at `path` (empty for the page).
    pub(crate) fn dom_event_at(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        event: &HostEvent,
    ) -> bool {
        if path.is_empty() {
            if !self.dom_listening() {
                return true;
            }
            self.dom_dispatch(HostTarget::Node(node), event)
        } else {
            self.frame_dispatch(path, HostTarget::Node(node), event)
        }
    }

    /// `submit` (or `reset`) at `form`; `true` when not canceled.
    pub(crate) fn dom_form_event(
        &mut self,
        ty: &str,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> bool {
        if !self.dom_listening() {
            return true;
        }
        self.dom_dispatch(
            HostTarget::Node(form),
            &HostEvent {
                submitter,
                ..HostEvent::new(ty, true, true)
            },
        )
    }

    pub(crate) fn fire_image_events(&mut self) -> bool {
        let Some(p) = self.page.as_mut().filter(|p| p.script.is_some()) else {
            return false;
        };
        let events = p.images.take_events(&p.document);
        if events.is_empty() {
            return false;
        }
        self.run_in_page(|host, doc| {
            for (id, ok) in events {
                if doc.is_element(id, "img") {
                    host.script_event(doc, id, if ok { "load" } else { "error" });
                }
            }
        });
        true
    }

    /// The `load` and `error` events of `<link>` and `<style>` elements that are due (see
    /// `sheet_events`). Returns whether there were any.
    pub(crate) fn fire_sheet_events(&mut self) -> bool {
        let Some(p) = self.page.as_mut().filter(|p| p.script.is_some()) else {
            return false;
        };
        let events = p.sheet_cache.events.take();
        if events.is_empty() {
            return false;
        }
        self.run_in_page(|host, doc| host.dispatch_sheet_events(doc, events));
        true
    }

    /// `load` at `window`, once per page, right before `LoadFinished`.
    pub(crate) fn dom_fire_load(&mut self) {
        if let Some(page) = self.page.as_mut()
            && !std::mem::replace(&mut page.autofocused, true)
            && page.document.focus().is_none()
            && page.focused_frame.is_none()
            && !page.subframes.has_focus()
        {
            let d = &page.document;
            let candidates: Vec<_> = d
                .descendants(d.root())
                .filter(|&n| {
                    d.element(n).is_some_and(|e| e.attr("autofocus").is_some())
                        && crate::keyboard::focusable(d, n)
                        && crate::keyboard::shown(d, &page.styles, n)
                })
                .take(crate::keyboard::MAX_FOCUSABLE)
                .collect();
            if !candidates.is_empty() {
                let rects = page.element_rects(&candidates.iter().copied().collect());
                if let Some(id) = candidates.into_iter().find(|n| rects.contains_key(n)) {
                    self.set_focus(Some(id), FocusBy::Script(None));
                }
            }
        }
        let Some(host) = self.page.as_mut().and_then(|p| p.script.as_mut()) else {
            return;
        };
        if std::mem::replace(&mut host.load_fired, true) {
            return;
        }
        self.fire_image_events();
        self.fire_sheet_events();
        self.run_in_page(|host, doc| host.set_ready(doc, lode_js::dom::ReadyState::Complete));
        self.dom_dispatch(HostTarget::Window, &HostEvent::new("load", false, false));
        if let Some(host) = self.page.as_ref().and_then(|p| p.script.as_ref())
            && let Some(navigation) = &host.navigation
        {
            navigation.model.borrow_mut().set_loaded();
        }
        self.dom_dispatch(
            HostTarget::Window,
            &HostEvent::new("pageshow", false, false),
        );
    }
}

impl View {
    /// This runs only after a navigation passed the normal delegate, scheme
    /// and policy checks. A listener cannot veto a navigation on its own.
    pub(crate) fn allow_unload(&mut self) -> bool {
        if !self.dom_listening()
            || self.dom_dispatch(
                HostTarget::Window,
                &HostEvent::new("beforeunload", false, true),
            )
        {
            return true;
        }
        let Some(host) = self
            .page
            .as_ref()
            .filter(|p| p.activated)
            .and_then(|p| p.script.as_ref())
        else {
            return true;
        };
        if !host.modals {
            return true;
        }
        let Some(windows) = host.windows.clone() else {
            return true;
        };
        let origin = std::cell::RefCell::new(None);
        let request = crate::WebRequest::BeforeUnload;
        let answer = windows.permission(request.clone(), &|s| {
            origin.replace(Some(s));
        });
        if let Some(origin) = origin.into_inner() {
            self.events
                .push_back(crate::ViewEvent::WebPermission { origin, request });
        }
        answer != crate::WebDecision::Cancel
    }
}
