//! Form control interaction (form controls part 2): toggling, text editing and `select` keys.
//!
//! The state lives in the document ([`lode_dom::forms::FormState`], written with
//! `Document::set_control_*`): it shadows the content attributes, a write is logged in the
//! mutation log as a change of the attribute it shadows (so the normal dirty tracking restyles
//! and lays out again), the attributes themselves stay as parsed (`:default`, `defaultValue`)
//! and a navigation starts with a clean state because it builds a new document.
//!
//! - **Focus**: enabled `input` (not `hidden`), `textarea`, `select` and `button` elements take
//!   focus from a pointer press and Tab, like links. A disabled control (itself or through a
//!   disabled `fieldset`) ignores every input.
//! - **Toggling**: a primary press and release on the same checkbox toggles it; on a radio it
//!   checks it and unchecks the others of its group (same non-empty `name`, same form owner or
//!   none). Space on the focused control does the same. A click on a `<label>` activates its
//!   control, and buttons submit or reset forms (see the `submit` module).
//! - **Text** ([`crate::InputEvent::Text`], [`Key`]): in a focused, editable (not `readonly`,
//!   not disabled) text field or `textarea` the text is inserted at the caret; Backspace and
//!   Delete remove one extended grapheme cluster; ArrowLeft and ArrowRight move the caret by a
//!   grapheme cluster; Home and End go to the start and end of the line (the value of a field,
//!   a newline-separated line of a `textarea`); ArrowUp and ArrowDown move a `textarea` caret
//!   between newline-separated lines and a field's caret to its start and end. Enter inserts a
//!   newline in a `textarea` only. Space is sent as [`Key::Space`] (not as text) and inserts a
//!   space. `maxlength` counts characters (not UTF-16 units) and cuts what is typed, not a value
//!   set with [`View::set_form_value`]. A `number` field accepts only `0-9 + - . e E`. A press
//!   in a field puts the caret at its end.
//! - **Select**: ArrowUp and ArrowDown on a focused drop-down or single-selection list box select
//!   the previous or next option that is not disabled. There is no pop-up.
//! - The keys above are consumed: they do not scroll the page. Keys that do nothing in the
//!   focused control (PageUp, PageDown, ...) still scroll.
//! - **Caret**: a 1 CSS px wide line in the text colour, as high as the line, painted over the
//!   focused editable control at the caret (it does not blink). Not done: horizontal scrolling
//!   of a field (a caret past the content box is not painted), caret placement from the click
//!   position, wrapped-line (visual) caret movement in a `textarea`, selection, IME, undo,
//!   clipboard, `input` / `change` events for scripts.

use lode_dom::{Document, NodeId, forms as f};
use lode_layout::{LayoutBox, LayoutTree, Rect};
use lode_paint::DisplayItem;

use crate::keyboard::Key;
use crate::pointer::Modifiers;
use crate::{NodeHandle, View, ViewEvent};

/// What a focused control does with input.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Control {
    /// A text field (`number`: only number characters) or a `textarea`.
    Text {
        multiline: bool,
        number: bool,
    },
    Checkbox,
    Radio,
    Select,
    /// A `button` or an `input` push button (`submit`, `reset`, `button`).
    Button,
}

/// A step of text editing.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Edit {
    Insert(String),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Up,
    Down,
}

/// Whether `node` is an enabled element that takes focus (see the module documentation).
pub(crate) fn focusable_control(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if d.namespace != lode_dom::Namespace::Html {
        return false;
    }
    let ok = match d.name.as_str() {
        "input" => f::input_type(d) != Some(f::InputType::Hidden),
        "textarea" | "select" | "button" => true,
        _ => false,
    };
    ok && !f::is_disabled(doc, node)
}

/// How `node` reacts to input, `None` for a disabled control or one that takes none.
fn classify(doc: &Document, node: NodeId) -> Option<Control> {
    let d = doc.element(node)?;
    if !focusable_control(doc, node) {
        return None;
    }
    match d.name.as_str() {
        "textarea" => Some(Control::Text {
            multiline: true,
            number: false,
        }),
        "select" => Some(Control::Select),
        "button" => Some(Control::Button),
        "input" => match f::input_type(d)? {
            f::InputType::Checkbox => Some(Control::Checkbox),
            f::InputType::Radio => Some(Control::Radio),
            t if t.is_push_button() => Some(Control::Button),
            t if t.is_text_field() => Some(Control::Text {
                multiline: false,
                number: t == f::InputType::Number,
            }),
            _ => None,
        },
        _ => None,
    }
}

/// `maxlength` of a text control (`None`: no limit, or not a non-negative integer).
fn max_length(doc: &Document, node: NodeId) -> Option<usize> {
    doc.element(node)?.attr("maxlength")?.trim().parse().ok()
}

fn byte_of(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(b, _)| b)
}

/// Previous and next extended grapheme cluster boundaries around byte offset `b`.
fn cluster_around(s: &str, b: usize) -> (usize, usize) {
    let inner = lode_text::grapheme_boundaries(s);
    let prev = inner.iter().copied().rfind(|&x| x < b).unwrap_or(0);
    let next = inner.iter().copied().find(|&x| x > b).unwrap_or(s.len());
    (prev, next)
}

/// Start and end byte offsets of the newline-separated line around byte offset `b`.
fn line_around(s: &str, b: usize) -> (usize, usize) {
    let start = s[..b].rfind('\n').map_or(0, |i| i + 1);
    let end = s[b..].find('\n').map_or(s.len(), |i| b + i);
    (start, end)
}

/// Applies `edit` to `value` with the caret at char index `caret`: the new value and caret.
/// `limit` is the most characters the value may hold.
fn apply_edit(value: &str, caret: usize, edit: &Edit, limit: usize) -> (String, usize) {
    let total = value.chars().count();
    let caret = caret.min(total);
    let b = byte_of(value, caret);
    let chars = |s: &str| s.chars().count();
    match edit {
        Edit::Insert(text) => {
            let room = limit.saturating_sub(total);
            let ins: String = text.chars().take(room).collect();
            let mut out = String::with_capacity(value.len() + ins.len());
            out.push_str(&value[..b]);
            out.push_str(&ins);
            out.push_str(&value[b..]);
            (out, caret + chars(&ins))
        }
        Edit::Backspace => {
            let (prev, _) = cluster_around(value, b);
            let out = format!("{}{}", &value[..prev], &value[b..]);
            (out, chars(&value[..prev]))
        }
        Edit::Delete => {
            let (_, next) = cluster_around(value, b);
            let out = format!("{}{}", &value[..b], &value[next..]);
            (out, caret)
        }
        Edit::Left => (
            value.to_owned(),
            chars(&value[..cluster_around(value, b).0]),
        ),
        Edit::Right => (
            value.to_owned(),
            chars(&value[..cluster_around(value, b).1]),
        ),
        Edit::Home => (value.to_owned(), chars(&value[..line_around(value, b).0])),
        Edit::End => (value.to_owned(), chars(&value[..line_around(value, b).1])),
        Edit::Up | Edit::Down => {
            let (start, end) = line_around(value, b);
            let col = chars(&value[start..b]);
            let target = if *edit == Edit::Up {
                start.checked_sub(1).map(|e| line_around(value, e))
            } else {
                (end < value.len()).then(|| line_around(value, end + 1))
            };
            let to = match target {
                Some((s, e)) => {
                    let line = &value[s..e];
                    s + byte_of(line, col)
                }
                // First line up: the start; last line down: the end.
                None if *edit == Edit::Up => 0,
                None => value.len(),
            };
            (value.to_owned(), chars(&value[..to]))
        }
    }
}

/// The text of an insertion cleaned for a control: line breaks normalised to `\n` (dropped in a
/// field), other control characters dropped, number fields cut to number characters.
fn clean_insert(text: &str, multiline: bool, number: bool) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .take(f::MAX_CONTROL_CHARS)
        .filter(|&c| match c {
            '\n' => multiline,
            c if c.is_control() => false,
            c => !number || c.is_ascii_digit() || "+-.eE".contains(c),
        })
        .collect()
}

impl View {
    fn handle_id(&self, node: NodeHandle) -> Option<NodeId> {
        self.page.as_ref()?.document.id_at(node.index())
    }

    /// The current value of a form control, `None` for a node that is not one: the text of a
    /// text field or `textarea` (a password's real text), the `value` of the selected option of a
    /// `select` (else its label), the `value` attribute of a checkbox or radio (default `on`).
    /// Reflects what the user typed; the content attributes are not changed.
    pub fn form_value(&self, node: NodeHandle) -> Option<String> {
        let id = self.handle_id(node)?;
        let doc = &self.page.as_ref()?.document;
        let d = doc.element(id)?;
        if f::text_control(doc, id).is_some() {
            return Some(f::current_text(doc, id));
        }
        match d.name.as_str() {
            "select" => f::selected_options(doc, id)
                .first()
                .map(|&o| option_value(doc, o))
                .or_else(|| Some(String::new())),
            "input"
                if matches!(
                    f::input_type(d),
                    Some(f::InputType::Checkbox | f::InputType::Radio)
                ) =>
            {
                Some(d.attr("value").unwrap_or("on").to_owned())
            }
            _ => None,
        }
    }

    /// Sets the value of a text field or `textarea` (the caret goes to the end; `maxlength` is
    /// not applied, like a script setting `value`; at most [`lode_dom::forms::MAX_CONTROL_CHARS`]
    /// characters are kept), or selects the first option of a `select` whose value is `value`.
    /// Returns false, changing nothing, for another node or a `select` without such an option.
    /// Emits no [`ViewEvent::FormControlChanged`].
    pub fn set_form_value(&mut self, node: NodeHandle, value: &str) -> bool {
        let Some(id) = self.handle_id(node) else {
            return false;
        };
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        let doc = &mut page.document;
        let ok = if f::text_control(doc, id).is_some() {
            doc.set_control_value(id, value)
        } else if doc.is_element(id, "select") {
            let hit = f::options(doc, id)
                .into_iter()
                .find(|&o| option_value(doc, o) == value);
            hit.is_some_and(|o| doc.set_control_selected(id, o))
        } else {
            false
        };
        if ok {
            self.state_changed();
        }
        ok
    }

    /// Whether a checkbox or radio is checked, or an `option` is selected; `None` for any other
    /// node. Reflects user changes.
    pub fn is_checked(&self, node: NodeHandle) -> Option<bool> {
        let id = self.handle_id(node)?;
        let doc = &self.page.as_ref()?.document;
        let d = doc.element(id)?;
        let is_toggle = matches!(
            f::input_type(d),
            Some(f::InputType::Checkbox | f::InputType::Radio)
        );
        (is_toggle || d.name == "option").then(|| f::is_checked(doc, id))
    }

    /// Checks or unchecks a checkbox or radio (checking a radio unchecks its group); false for
    /// any other node. Emits no [`ViewEvent::FormControlChanged`].
    pub fn set_checked(&mut self, node: NodeHandle, checked: bool) -> bool {
        let Some(id) = self.handle_id(node) else {
            return false;
        };
        let ok = self
            .page
            .as_mut()
            .is_some_and(|p| p.document.set_control_checked(id, checked));
        if ok {
            self.state_changed();
        }
        ok
    }

    /// The control state changed: a rendering update is due.
    pub(crate) fn state_changed(&mut self) {
        self.invalidate_frame();
        self.wake();
    }

    /// The user changed the control `id`.
    fn control_changed(&mut self, id: NodeId) {
        self.events.push_back(ViewEvent::FormControlChanged {
            node: NodeHandle::of(id),
        });
        self.state_changed();
    }

    /// The caret moved without the value changing: repaint (the display list holds the caret).
    fn caret_moved(&mut self) {
        self.flush_rendering(false);
        let scroll_y = self.scroll_y;
        if let Some(page) = self.page.as_mut() {
            page.rebuild_paint(scroll_y);
            self.counters.display_list_builds += 1;
        }
        self.invalidate_frame();
    }

    /// The focused control and how it reacts, if it reacts.
    fn focused_control(&self) -> Option<(NodeId, Control)> {
        let doc = &self.page.as_ref()?.document;
        let n = doc.focus()?;
        Some((n, classify(doc, n)?))
    }

    /// Whether the focused text control accepts edits (not `readonly`).
    fn editable(&self, node: NodeId) -> bool {
        self.page
            .as_ref()
            .is_some_and(|p| f::is_read_write(&p.document, node))
    }

    /// A key press for the focused form control. Returns whether it was consumed (the page then
    /// does not scroll for it).
    pub(crate) fn forms_key(&mut self, key: Key, modifiers: Modifiers) -> bool {
        if modifiers.ctrl || modifiers.alt || modifiers.meta {
            return false;
        }
        let Some((node, control)) = self.focused_control() else {
            return false;
        };
        match control {
            Control::Checkbox | Control::Radio => match key {
                Key::Space => {
                    self.toggle(node, control);
                    true
                }
                Key::Enter => {
                    self.implicit_submit(node);
                    true
                }
                _ => false,
            },
            Control::Button => {
                if matches!(key, Key::Enter | Key::Space) {
                    self.activate_button(node);
                    return true;
                }
                false
            }
            Control::Select => {
                let step = match key {
                    Key::ArrowUp => -1,
                    Key::ArrowDown => 1,
                    _ => return false,
                };
                self.step_select(node, step);
                true
            }
            Control::Text { multiline, .. } => {
                // Implicit submission needs no editable field (a read-only one submits too).
                if key == Key::Enter && !multiline {
                    self.implicit_submit(node);
                    return true;
                }
                if !self.editable(node) {
                    return false;
                }
                let edit = match key {
                    Key::Backspace => Edit::Backspace,
                    Key::Delete => Edit::Delete,
                    Key::ArrowLeft => Edit::Left,
                    Key::ArrowRight => Edit::Right,
                    Key::Home => Edit::Home,
                    Key::End => Edit::End,
                    Key::ArrowUp => Edit::Up,
                    Key::ArrowDown => Edit::Down,
                    Key::Space => Edit::Insert(" ".to_owned()),
                    Key::Enter if multiline => Edit::Insert("\n".to_owned()),
                    _ => return false,
                };
                self.edit_text(node, &edit);
                true
            }
        }
    }

    /// [`crate::InputEvent::Text`]: typed text for the focused editable text control.
    pub(crate) fn text_input(&mut self, text: &str) {
        let Some((node, Control::Text { multiline, number })) = self.focused_control() else {
            return;
        };
        if !self.editable(node) {
            return;
        }
        let ins = clean_insert(text, multiline, number);
        if !ins.is_empty() {
            self.edit_text(node, &Edit::Insert(ins));
        }
    }

    fn edit_text(&mut self, node: NodeId, edit: &Edit) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.document;
        let value = f::current_text(doc, node);
        let caret = doc.control_caret(node);
        let limit = max_length(doc, node)
            .unwrap_or(f::MAX_CONTROL_CHARS)
            .min(f::MAX_CONTROL_CHARS);
        let (new, new_caret) = apply_edit(&value, caret, edit, limit);
        if new != value {
            doc.set_control_value(node, &new);
            doc.set_control_caret(node, new_caret);
            self.control_changed(node);
        } else if new_caret != caret {
            doc.set_control_caret(node, new_caret);
            self.caret_moved();
        }
    }

    /// Toggles a checkbox, or checks a radio.
    fn toggle(&mut self, node: NodeId, control: Control) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.document;
        let now = f::checkedness(doc, node);
        let want = control == Control::Radio || !now;
        if want != now && doc.set_control_checked(node, want) {
            self.control_changed(node);
        }
    }

    fn step_select(&mut self, select: NodeId, step: isize) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.document;
        let opts = f::options(doc, select);
        let cur = f::selected_options(doc, select).first().copied();
        let at = cur.and_then(|c| opts.iter().position(|&o| o == c));
        let enabled = |o: &&NodeId| !f::is_disabled(doc, **o);
        let target = match (at, step) {
            (Some(i), s) if s < 0 => opts[..i].iter().rev().find(enabled).copied(),
            (Some(i), _) => opts[i + 1..].iter().find(enabled).copied(),
            (None, s) if s < 0 => opts.iter().rev().find(enabled).copied(),
            (None, _) => opts.iter().find(enabled).copied(),
        };
        if let Some(o) = target
            && doc.set_control_selected(select, o)
        {
            self.control_changed(select);
        }
    }

    /// A primary press at the element `target` (after focus moved): remembers the control, button
    /// or label the click will activate and puts the caret of a pressed text control at its end.
    pub(crate) fn forms_press(&mut self, target: Option<NodeId>) {
        self.pointer.control_press = None;
        let (Some(page), Some(t)) = (self.page.as_mut(), target) else {
            return;
        };
        self.pointer.control_press = click_target(&page.document, t);
        if let Some(Control::Text { .. }) = classify(&page.document, t)
            && page.document.focus() == Some(t)
        {
            let end = f::current_text(&page.document, t).chars().count();
            if page.document.control_caret(t) != end {
                page.document.set_control_caret(t, end);
                self.caret_moved();
            }
        }
    }

    /// A primary release at the element `target`: a click if the press began on the same
    /// control, button or label.
    pub(crate) fn forms_release(&mut self, target: Option<NodeId>) {
        let Some(pressed) = self.pointer.control_press.take() else {
            return;
        };
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if target.and_then(|t| click_target(&page.document, t)) != Some(pressed) {
            return;
        }
        let doc = &page.document;
        if doc.is_element(pressed, "label") {
            self.activate_label(pressed);
        } else if crate::submit::button_kind(doc, pressed).is_some() {
            self.activate_button(pressed);
        } else {
            self.activate_toggle(pressed);
        }
    }

    /// Toggles `node` if it is an enabled checkbox or radio.
    pub(crate) fn activate_toggle(&mut self, node: NodeId) {
        let control = self.page.as_ref().and_then(|p| classify(&p.document, node));
        if let Some(c @ (Control::Checkbox | Control::Radio)) = control {
            self.toggle(node, c);
        }
    }
}

/// Ancestors searched by [`click_target`].
const MAX_CLICK_ANCESTORS: usize = 64;

/// What a primary click at the element `t` activates: the nearest ancestor-or-self that is a
/// checkbox, radio, button or `<label>`. `None` when the click lands on a link or on a control
/// that handles clicks by focus alone (text fields, `select`), so those do not trigger a label
/// around them.
fn click_target(doc: &Document, t: NodeId) -> Option<NodeId> {
    for n in std::iter::once(t).chain(doc.ancestors(t).take(MAX_CLICK_ANCESTORS)) {
        let Some(d) = doc.element(n) else { continue };
        if d.namespace != lode_dom::Namespace::Html {
            continue;
        }
        match d.name.as_str() {
            "label" | "button" => return Some(n),
            "a" if d.attr("href").is_some() => return None,
            "textarea" | "select" => return None,
            "input" => {
                let hit = matches!(
                    f::input_type(d),
                    Some(f::InputType::Checkbox | f::InputType::Radio)
                ) || crate::submit::button_kind(doc, n).is_some();
                return hit.then_some(n);
            }
            _ => {}
        }
    }
    None
}

/// The value of an `option`: its `value` attribute, else its text.
fn option_value(doc: &Document, option: NodeId) -> String {
    f::option_value(doc, option)
}

// ---- the caret ----

fn find_box(b: &LayoutBox, node: NodeId) -> Option<&LayoutBox> {
    if b.node == Some(node) && !b.lines.is_empty() {
        return Some(b);
    }
    for line in &b.lines {
        for a in &line.atomics {
            if let Some(r) = find_box(&a.layout, node) {
                return Some(r);
            }
        }
    }
    b.children.iter().find_map(|c| find_box(c, node))
}

/// The caret of the focused editable text control as a display item (a 1 px wide
/// [`DisplayItem::SolidRect`] in the text colour), `None` when nothing is focused, the control
/// is not editable, has no box, or the caret lies outside its content box.
pub(crate) fn caret_item(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
) -> Option<DisplayItem> {
    let node = doc.focus()?;
    let Some(Control::Text { .. }) = classify(doc, node) else {
        return None;
    };
    if !f::is_read_write(doc, node) {
        return None;
    }
    let value = f::current_text(doc, node);
    let password = doc
        .element(node)
        .is_some_and(|d| f::input_type(d) == Some(f::InputType::Password));
    let shown: String = if password {
        value.chars().map(|_| '\u{2022}').collect()
    } else {
        value
    };
    let caret = doc.control_caret(node);
    let b = byte_of(&shown, caret);
    let bx = find_box(tree.root.as_ref()?, node)?;
    let content = bx.dimensions.content;

    let frags: Vec<_> = bx
        .lines
        .iter()
        .flat_map(|l| l.fragments.iter().map(move |fr| (l, fr)))
        .filter(|(_, fr)| fr.node == node)
        .collect();
    let (first_line, first_frag) = *frags.first()?;
    let (x, line_y, line_h);
    if shown.is_empty() {
        (x, line_y, line_h) = (
            first_frag.origin.x,
            first_line.rect.y,
            first_line.rect.height,
        );
    } else {
        let mut pos = 0;
        let mut at: Option<(f32, f32, f32)> = None;
        let mut last_line = (first_line.rect.y, first_line.rect.height);
        for (line, fr) in &frags {
            let Some(rel) = shown[pos..].find(&fr.text) else {
                continue;
            };
            let (start, end) = (pos + rel, pos + rel + fr.text.len());
            pos = end;
            last_line = (line.rect.y, line.rect.height);
            if b >= start && b <= end {
                let off = b - start;
                let base = fr.glyphs.iter().map(|g| g.cluster).min().unwrap_or(0) as usize;
                let adv: f32 = fr
                    .glyphs
                    .iter()
                    .filter(|g| (g.cluster as usize).saturating_sub(base) < off)
                    .map(|g| g.x_advance)
                    .sum();
                at = Some((fr.origin.x + adv, line.rect.y, line.rect.height));
                if b < end {
                    break;
                }
            }
        }
        (x, line_y, line_h) = match at {
            Some(a) => a,
            None => {
                // Past the last fragment: after trailing line breaks, on a line without text.
                let breaks = shown[pos.min(b)..b].matches('\n').count() as f32;
                (
                    content.x,
                    last_line.0 + last_line.1 * breaks.max(1.0),
                    last_line.1,
                )
            }
        };
    }
    let x = x.round();
    if x < content.x || x > content.x + content.width {
        return None;
    }
    let color = styles.get(node)?.color;
    Some(DisplayItem::SolidRect {
        rect: Rect {
            x,
            y: line_y,
            width: 1.0,
            height: line_h,
        },
        color,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(v: &str, c: usize, e: Edit) -> (String, usize) {
        apply_edit(v, c, &e, 100)
    }

    #[test]
    fn insert_and_limit() {
        assert_eq!(ed("ac", 1, Edit::Insert("b".into())), ("abc".into(), 2));
        assert_eq!(
            apply_edit("ab", 2, &Edit::Insert("cdef".into()), 4),
            ("abcd".into(), 4)
        );
        assert_eq!(
            apply_edit("abcd", 2, &Edit::Insert("x".into()), 4),
            ("abcd".into(), 2)
        );
        // A caret past the end is clamped.
        assert_eq!(ed("ab", 9, Edit::Insert("c".into())), ("abc".into(), 3));
    }

    #[test]
    fn backspace_and_delete_remove_a_grapheme() {
        assert_eq!(ed("abc", 3, Edit::Backspace), ("ab".into(), 2));
        assert_eq!(ed("abc", 0, Edit::Backspace), ("abc".into(), 0));
        assert_eq!(ed("abc", 0, Edit::Delete), ("bc".into(), 0));
        assert_eq!(ed("abc", 3, Edit::Delete), ("abc".into(), 3));
        // `e` + combining acute is one cluster, two chars.
        assert_eq!(ed("xe\u{301}", 3, Edit::Backspace), ("x".into(), 1));
        assert_eq!(ed("e\u{301}x", 0, Edit::Delete), ("x".into(), 0));
        assert_eq!(ed("e\u{301}x", 0, Edit::Right), ("e\u{301}x".into(), 2));
        assert_eq!(ed("e\u{301}x", 2, Edit::Left), ("e\u{301}x".into(), 0));
    }

    #[test]
    fn home_end_and_lines() {
        let v = "ab\ncde\nf";
        assert_eq!(ed(v, 4, Edit::Home).1, 3);
        assert_eq!(ed(v, 4, Edit::End).1, 6);
        assert_eq!(ed(v, 4, Edit::Up).1, 1);
        assert_eq!(ed(v, 4, Edit::Down).1, 8);
        assert_eq!(ed(v, 1, Edit::Up).1, 0);
        assert_eq!(ed(v, 8, Edit::Down).1, 8);
        // A shorter target line clamps the column.
        assert_eq!(ed(v, 6, Edit::Up).1, 2);
    }

    #[test]
    fn cleaning() {
        assert_eq!(clean_insert("a\r\nb\tc\u{7}", true, false), "a\nbc");
        assert_eq!(clean_insert("a\nb", false, false), "ab");
        assert_eq!(clean_insert("1a.5e-x", false, true), "1.5e-");
    }
}
