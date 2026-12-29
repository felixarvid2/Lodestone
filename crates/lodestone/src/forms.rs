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
//!   along its laid-out visual lines (soft wraps and newlines alike), keeping the preferred
//!   column across consecutive presses, and a field's caret to its start and end. Enter inserts a
//!   newline in a `textarea` only. Space is sent as [`Key::Space`] (not as text) and inserts a
//!   space. `maxlength` counts characters (not UTF-16 units) and cuts what is typed, not a value
//!   set with [`View::set_form_value`]. A `number` field accepts only `0-9 + - . e E`.
//! - **Caret from the pointer**: a primary press in a focused field puts the caret at the
//!   extended grapheme cluster boundary nearest the pointer, found in the control's laid-out
//!   text fragments (the line under the pointer in a `textarea`; a press below the last line
//!   goes to the last, past the end of a line to its end), as `selection` maps x to offsets.
//! - **Selection in a field**: the control has an anchor next to the caret (the caret is the
//!   focus, [`lode_dom::Document::control_selection`]). Shift + ArrowLeft, ArrowRight, Home and
//!   End extend it, and Shift + ArrowUp / ArrowDown in a `textarea` (along its visual lines,
//!   like the unshifted keys; Left or Right without Shift collapses a selection to its
//!   start or end); a drag with the primary button selects; a double click selects the word
//!   (UAX #29), a triple click the line of a `textarea` or the whole field; Ctrl or Meta + A
//!   selects the text of the focused field (not the document). Typing, Backspace and Delete
//!   replace or remove the selection. The selection is painted in the field with the
//!   highlight of document selection (`::selection` applies) and no caret, while the field has
//!   focus. A field selection and the document selection exclude each other: starting one
//!   clears the other ([`View::selected_text`] and [`View::has_selection`] report the
//!   focused field's selection). Shift + click in a field that already has focus extends the
//!   selection from its anchor to the pressed boundary (a press that moves focus places the
//!   caret only). Drag selection and its scrolling work in page and frame documents. A read-only
//!   field can select (Shift + keys, Shift + click, drag, double click, Ctrl + A) and copy.
//! - **Clipboard**: Ctrl or Meta + C in a focused field with a selection queues
//!   [`ViewEvent::CopyRequested`] with its text (nothing for a `password` field, in which
//!   nothing is copied or cut); without a field selection the key falls through to the document
//!   selection. Ctrl or Meta + X copies like C and deletes the selection (editable fields only).
//!   The engine cannot read the clipboard: Ctrl or Meta + V is taken and does nothing, and the
//!   embedder pastes by sending the clipboard's text as [`crate::InputEvent::Text`], which
//!   replaces the selection like typing (so `maxlength`, `number` filtering and line-break
//!   cleaning apply). There is no clipboard API.
//! - **Undo and redo**: Ctrl or Meta + Z takes back the last value-changing edit of the focused
//!   editable text field or textarea; Ctrl or Meta + Shift + Z and Ctrl or Meta + Y replay it.
//!   Each value-changing edit (typing, Backspace, Delete, cutting, Enter, a number field's arrow
//!   step) is one step, with no grouping of typed runs; caret and selection moves are not steps.
//!   Undo restores the value, caret and selection before the edit and redo those after it; a
//!   new edit clears the redo steps. A document keeps at most [`lode_dom::forms::MAX_UNDO_STEPS`]
//!   steps for each of at most [`lode_dom::forms::MAX_UNDO_CONTROLS`] controls (a new control
//!   drops the others) and at most [`lode_dom::forms::MAX_UNDO_BYTES`] of text. Setting a value through [`View::set_form_value`] or a script, and a
//!   form reset, clear the control's history. A `beforeinput` listener can cancel an undo or
//!   redo (`historyUndo` / `historyRedo`); an applied undo or redo fires an `input` event of the
//!   same `inputType` and a `selectionchange` event. Frame documents do the same.
//! - **Scrolling**: a field is a scroll container (`overflow: hidden`, the user-agent default,
//!   or `auto` / `scroll`) and its offset is the one of the `scroll` module (clamped to the
//!   text's extent, kept across relayouts): after an edit, a caret move or a press the offset
//!   changes by the least that puts the caret inside the content box, horizontally for a field
//!   (a caret at the end of a long value is at the right edge of the content box; Home goes
//!   back) and vertically for a `textarea` that is a scroll container, so the caret is always
//!   painted in the box. Text outside the content box is clipped by the container. While a
//!   primary drag is outside the content box, the caret stays at the nearest visible grapheme
//!   boundary and the scroll container auto-scrolls toward the pointer: at most one step per
//!   frame (`FRAME_INTERVAL`), by the distance outside the box clamped to 1..=[`MAX_FIELD_SCROLL_STEP`]
//!   CSS px, with no catch-up on late ticks. Releasing, pointer leave, hiding, focus loss or
//!   reaching the scroll end stops it; page and frame controls behave alike (a frame drag maps
//!   the pointer through the frame origin at the press).
//! - **Range** (`input type=range`): the value is the sanitized one of
//!   [`lode_dom::forms::range_value`] (`min` 0, `max` 100, `step` 1 or `any`, default the midpoint,
//!   snapped to the step). A primary press on the track or the thumb sets the value from the
//!   inline pointer position, including vertical writing and RTL. A drag can leave the box.
//!   Inline arrow keys follow the writing mode. For `step=any` a step is 1% of the range.
//!   PageUp and PageDown move by 10% rounded to whole steps (at least one).
//!   Home and End go to `min` and `max`; Enter submits the form. Every change emits
//!   [`ViewEvent::FormControlChanged`]; a disabled slider ignores all of it. Legacy `orient`
//!   and tick marks (`list`) are not supported.
//! - **Color and file inputs**: `input type=color` shows a swatch of its sanitized value
//!   (`#rrggbb`, default `#000000`) and is submitted, but clicking does nothing: there is no
//!   native widget. Scripted inputs use the embedder picker and expose file data
//!   through FormData; a `multipart/form-data` form submission sends the selected files (see the
//!   `submit` module).
//! - **Select**: ArrowUp and ArrowDown on a focused drop-down or list box select the previous
//!   or next option that is not disabled (skipping disabled options); in a `multiple` list box
//!   Shift + Arrow selects the range from the anchor to the new option. In a list box a click
//!   on a row selects it (a plain click replaces the selection with that one option, Ctrl or
//!   Meta + click toggles it in a `multiple` list box, and Shift + click selects the range
//!   from the anchor, skipping disabled options). There is no pop-up.
//! - The keys above are consumed: they do not scroll the page. Keys that do nothing in the
//!   focused control (PageUp, PageDown, ...) still scroll.
//! - **Caret**: a 1 CSS px wide line in the text colour, as high as the line, painted over the
//!   focused editable control at the caret (it does not blink), not while a selection exists.
//!   Not done: bidi-aware caret movement and selection (arrows move in logical order, a mixed-
//!   direction value highlights in logical order), IME,
//!   spellcheck, drag and drop of text, `input` / `change` events for scripts.

mod frame;
use std::time::Instant;

use lode_dom::{Document, NodeId, forms as f};
use lode_js::dom::{HostEvent, HostEventKind, HostTarget};
use lode_layout::{LayoutBox, LayoutTree, Point, Rect, TextFragment, TextSelection};
use lode_paint::DisplayItem;

use crate::keyboard::Key;
use crate::pointer::{FieldAutoScroll, FieldDrag, Modifiers};
use crate::selection::{boundaries, char_at, nearest_boundary, word_range};
use crate::{NodeHandle, Page, View, ViewEvent};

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
    /// A `range` slider.
    Range,
    Select,
    /// A `button` or an `input` push button (`submit`, `reset`, `button`).
    Button,
}

/// The preferred x of consecutive ArrowUp / ArrowDown moves in one `textarea`: the control,
/// the caret the move left behind, and the x (in document px) to aim for on the next line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VerticalGoal {
    pub(crate) node: NodeId,
    pub(crate) caret: usize,
    pub(crate) x: f32,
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
        "input" => !matches!(
            f::input_type(d),
            Some(f::InputType::Hidden | f::InputType::File)
        ),
        "textarea" | "select" | "button" => true,
        _ => false,
    };
    ok && !f::is_disabled(doc, node)
}

/// How `node` reacts to input, `None` for a disabled control or one that takes none.
/// Whether the focused element `node` is a form control that takes keys of its own.
pub(crate) fn takes_keys(doc: &Document, node: NodeId) -> bool {
    classify(doc, node).is_some()
}

/// The scroll keys the form control `node` takes when focused (as the view's `forms_key` does,
/// without Shift; a read-only text field counts as taking its editing keys): none for any
/// other element.
pub(crate) fn taken_keys(doc: &Document, node: NodeId) -> crate::ScrollKeys {
    let none = crate::ScrollKeys::default();
    match classify(doc, node) {
        None => none,
        Some(Control::Checkbox | Control::Radio | Control::Button) => crate::ScrollKeys {
            space: true,
            ..none
        },
        Some(Control::Select) => crate::ScrollKeys {
            arrows: true,
            ..none
        },
        Some(Control::Range) => crate::ScrollKeys {
            arrows: true,
            pages: true,
            ends: true,
            ..none
        },
        Some(Control::Text { .. }) => crate::ScrollKeys {
            arrows: true,
            space: true,
            ends: true,
            ..none
        },
    }
}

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
            f::InputType::Range => Some(Control::Range),
            f::InputType::Image => Some(Control::Button),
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
/// Whether `node` is an enabled text field or `textarea`.
pub(crate) fn is_text_control(doc: &Document, node: NodeId) -> bool {
    matches!(classify(doc, node), Some(Control::Text { .. }))
}

/// Whether `node` is a date or time input.
fn is_date(doc: &Document, node: NodeId) -> bool {
    doc.element(node)
        .is_some_and(|d| lode_dom::date_fields::Kind::of(d).is_some())
}

/// The text whose characters the selection of the text control `node` counts: what a date or
/// time input shows, else the value.
pub(crate) fn selectable_text(doc: &Document, node: NodeId) -> String {
    if is_date(doc, node) {
        return f::control_text(doc, node).map_or_else(String::new, |t| t.text);
    }
    f::current_text(doc, node)
}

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

/// `value` without the chars `from..to`.
fn remove_chars(value: &str, from: usize, to: usize) -> String {
    let (a, b) = (byte_of(value, from), byte_of(value, to));
    format!("{}{}", &value[..a], &value[b..])
}

/// The grapheme cluster boundary (char index) nearest to char index `at`, earlier on a tie.
fn snap_to_cluster(s: &str, at: usize) -> usize {
    let b = byte_of(s, at);
    let inner = lode_text::grapheme_boundaries(s);
    let prev = inner.iter().copied().rfind(|&x| x <= b).unwrap_or(0);
    let next = inner.iter().copied().find(|&x| x >= b).unwrap_or(s.len());
    let to = if b - prev <= next - b { prev } else { next };
    s[..to].chars().count()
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

fn text_event(kind: &str, data: Option<&str>, before: bool) -> HostEvent {
    HostEvent {
        kind: HostEventKind::Input,
        input: Some((kind.into(), data.map(str::to_owned))),
        ..HostEvent::new(if before { "beforeinput" } else { "input" }, true, before)
    }
}

fn key_edit(key: Key, multiline: bool) -> Option<Edit> {
    Some(match key {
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
        _ => return None,
    })
}

fn edit_input<'a>(edit: &'a Edit, kind: &'a str) -> Option<(&'a str, Option<&'a str>)> {
    match edit {
        Edit::Insert(s) => Some((kind, (kind != "insertLineBreak").then_some(s.as_str()))),
        Edit::Delete => Some(("deleteContentForward", None)),
        Edit::Backspace => Some((
            if kind == "deleteByCut" {
                kind
            } else {
                "deleteContentBackward"
            },
            None,
        )),
        _ => None,
    }
}

#[derive(PartialEq, Eq)]
enum Edited {
    Value,
    Selection,
    Unchanged,
}

/// [`edit_field`] for a date or time input: the keys and characters go to its active field.
fn edit_date(doc: &mut Document, node: NodeId, edit: &Edit) -> Edited {
    use lode_dom::date_fields::{FieldChange, FieldEdit as F};
    let step = |up| {
        // An empty year starts at this one.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let year = 1970.0 + now.map_or(0.0, |d| d.as_secs_f64()) / (365.2425 * 86_400.0);
        F::Step {
            up,
            year: year as u32,
        }
    };
    let edit = match edit {
        Edit::Insert(s) => F::Insert(s),
        Edit::Backspace | Edit::Delete => F::Clear,
        Edit::Left => F::Previous,
        Edit::Right => F::Next,
        Edit::Home => F::First,
        Edit::End => F::Last,
        Edit::Up => step(true),
        Edit::Down => step(false),
    };
    let value = f::current_text(doc, node);
    match doc.edit_date_field(node, edit) {
        FieldChange::None => Edited::Unchanged,
        FieldChange::Shown => Edited::Selection,
        FieldChange::Value => {
            // A step tells the page by itself; the end of typing is told on leaving.
            if !matches!(edit, F::Step { .. }) {
                doc.mark_text_edit(node, value);
            }
            Edited::Value
        }
    }
}

fn edit_field(
    doc: &mut Document,
    node: NodeId,
    edit: &Edit,
    extend: bool,
    visual: Option<usize>,
) -> Edited {
    if is_date(doc, node) {
        return edit_date(doc, node, edit);
    }
    let value = f::current_text(doc, node);
    let caret = doc.control_caret(node);
    let anchor = doc.control_anchor(node);
    let sel = doc.control_selection(node);
    let limit = max_length(doc, node)
        .unwrap_or(f::MAX_CONTROL_CHARS)
        .min(f::MAX_CONTROL_CHARS);
    let changes = matches!(edit, Edit::Insert(_) | Edit::Backspace | Edit::Delete);
    let (new, new_caret) = match sel {
        Some((s, e)) if changes => {
            let base = remove_chars(&value, s, e);
            if matches!(edit, Edit::Insert(_)) {
                apply_edit(&base, s, edit, limit)
            } else {
                (base, s)
            }
        }
        Some((s, _)) if !extend && *edit == Edit::Left => (value.clone(), s),
        Some((_, e)) if !extend && *edit == Edit::Right => (value.clone(), e),
        _ => match (visual, edit) {
            (Some(target), Edit::Up | Edit::Down) => {
                (value.clone(), target.min(value.chars().count()))
            }
            _ => apply_edit(&value, caret, edit, limit),
        },
    };
    let new_anchor = extend.then_some(anchor);
    if new != value {
        doc.push_control_undo(node);
        doc.mark_text_edit(node, value);
        doc.set_edited_control_value(node, &new);
        doc.set_control_caret(node, new_caret);
        Edited::Value
    } else if new_caret != caret || new_anchor.unwrap_or(new_caret) != anchor {
        doc.set_control_caret(node, new_caret);
        doc.set_control_anchor(node, new_anchor);
        Edited::Selection
    } else {
        Edited::Unchanged
    }
}

fn toggle_control(doc: &mut Document, node: NodeId, control: Control) -> bool {
    let now = f::checkedness(doc, node);
    let want = control == Control::Radio || !now;
    want != now && doc.set_control_checked(node, want)
}

fn range_target(
    doc: &Document,
    node: NodeId,
    key: Key,
    style: Option<&lode_css::ComputedStyle>,
) -> Option<f64> {
    let d = doc.element(node)?;
    let cur = f::range_value(doc, node)?;
    let p = f::range_params(d);
    let span = p.max - p.min;
    // One step (1% of the range for `any`) and a page (10% of the range in whole steps).
    let unit = p.step.unwrap_or(span / 100.0);
    let page_step = match p.step {
        Some(s) => (span * 0.1 / s).round().max(1.0) * s,
        None => span / 10.0,
    };
    let target = match key {
        Key::ArrowRight | Key::ArrowLeft | Key::ArrowUp | Key::ArrowDown => {
            let vertical = style.is_some_and(|s| s.writing_mode.is_vertical());
            let rtl = style.is_some_and(|s| s.direction == lode_css::Direction::Rtl);
            let add = match key {
                Key::ArrowRight => vertical || !rtl,
                Key::ArrowLeft => !vertical && rtl,
                Key::ArrowDown => vertical && !rtl,
                _ => !vertical || rtl,
            };
            if add { cur + unit } else { cur - unit }
        }
        Key::PageUp => cur + page_step,
        Key::PageDown => cur - page_step,
        Key::Home => p.min,
        Key::End => p.max,
        _ => return None,
    };

    Some(target)
}

fn step_number(d: &mut Document, node: NodeId, key: Key) -> bool {
    let Some(e) = d.element(node) else {
        return false;
    };
    let mut scale = lode_dom::numeric::Scale::new(e, "number");
    scale.step.get_or_insert(1.);
    let old = f::current_text(d, node);
    if let Some(value) = scale
        .advance(
            f::parse_float(&old),
            if key == Key::ArrowUp { 1 } else { -1 },
        )
        .and_then(|v| lode_dom::numeric::format("number", v))
        && value != old
    {
        d.commit_text_edit(node);
        d.push_control_undo(node);
        d.set_edited_control_value(node, &value);

        true
    } else {
        false
    }
}

impl View {
    fn handle_id(&self, node: NodeHandle) -> Option<NodeId> {
        node.resolve(&self.page.as_ref()?.document)
    }

    /// The current value of a form control, `None` for a node that is not one: the text of a
    /// text field or `textarea` (a password's real text), the `value` of the selected option of a
    /// `select` (else its label), the `value` attribute of a checkbox or radio (default `on`), the
    /// sanitized value of a `range` (a number such as `50`) or `color` input (`#rrggbb`).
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
            "input" => f::control_value(doc, id),
            _ => None,
        }
    }

    /// Sets the value of a `range` input (sanitized like a value typed by the user) or of a text field or `textarea` (the caret goes to the end; `maxlength` is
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
        } else if doc
            .element(id)
            .is_some_and(|d| f::input_type(d) == Some(f::InputType::Range))
        {
            doc.set_control_range(id, value)
        } else if doc.is_element(id, "select") {
            let hit = f::options(doc, id)
                .into_iter()
                .find(|&o| option_value(doc, o) == value);
            hit.is_some_and(|o| doc.set_control_selected(id, o))
        } else {
            false
        };
        if ok {
            page.vertical_goal = None;
            page.reveal = Some(id);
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
        self.notify_control(id, None);
    }
    fn notify_control(&mut self, id: NodeId, input: Option<(&str, Option<&str>)>) {
        if let Some(p) = self.page.as_mut() {
            p.document.mark_interaction(id, true);
        }
        self.events.push_back(ViewEvent::FormControlChanged {
            node: NodeHandle::of(id),
        });
        self.state_changed();
        if self.dom_listening() {
            if let Some((kind, data)) = input {
                self.input_event(id, kind, data, false);
            } else {
                self.control_event(id, "input");
                self.control_event(id, "change");
            }
        }
    }

    fn input_event(&mut self, id: NodeId, kind: &str, data: Option<&str>, before: bool) -> bool {
        self.dom_dispatch(HostTarget::Node(id), &text_event(kind, data, before))
    }

    fn control_event(&mut self, node: NodeId, ty: &str) {
        use lode_js::dom::{HostEvent, HostTarget};
        self.dom_dispatch(HostTarget::Node(node), &HostEvent::new(ty, true, false));
    }

    pub(crate) fn commit_edit(&mut self, node: NodeId) {
        if self
            .page
            .as_mut()
            .is_some_and(|p| p.document.commit_text_edit(node))
        {
            self.control_event(node, "change");
        }
    }

    /// The caret moved without the value changing: repaint (the display list holds the caret).
    fn caret_moved(&mut self) {
        self.flush_rendering(false);
        let scroll_y = self.scroll_y;
        if let Some(page) = self.page.as_mut() {
            page.apply_reveal();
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
        if modifiers.alt {
            return false;
        }
        let Some((node, control)) = self.focused_control() else {
            return false;
        };
        if modifiers.ctrl || modifiers.meta {
            return match control {
                Control::Text { .. } => self.field_command(node, key, modifiers),
                _ => false,
            };
        }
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
            Control::Range => {
                if key == Key::Enter {
                    self.implicit_submit(node);
                    return true;
                }
                self.key_range(node, key)
            }
            Control::Button => {
                if matches!(key, Key::Enter | Key::Space) {
                    if self.dom_mouse(
                        "click",
                        node,
                        (0., 0.),
                        crate::PointerButton::Primary,
                        modifiers,
                    ) {
                        self.activate_button(node);
                    }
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
                let Some(page) = self.page.as_mut() else {
                    return false;
                };
                if page
                    .document
                    .step_control_selected(node, step, modifiers.shift)
                {
                    self.control_changed(node);
                }
                true
            }
            Control::Text { number: true, .. }
                if matches!(key, Key::ArrowUp | Key::ArrowDown) && self.editable(node) =>
            {
                let Some(page) = self.page.as_mut() else {
                    return false;
                };
                if step_number(&mut page.document, node, key) {
                    self.control_changed(node);
                }
                true
            }
            Control::Text { multiline, .. } => {
                // Implicit submission needs no editable field (a read-only one submits too).
                if key == Key::Enter && !multiline {
                    self.commit_edit(node);
                    self.implicit_submit(node);
                    return true;
                }
                let Some(edit) = key_edit(key, multiline) else {
                    return false;
                };
                // Moving (and selecting with Shift) is allowed in a read-only field.
                let moves = !matches!(edit, Edit::Insert(_) | Edit::Backspace | Edit::Delete);
                let extend = modifiers.shift && moves;
                if !self.editable(node) && !extend {
                    return false;
                }
                self.edit_text(
                    node,
                    &edit,
                    extend,
                    if key == Key::Enter {
                        "insertLineBreak"
                    } else {
                        "insertText"
                    },
                );
                true
            }
        }
    }

    /// [`crate::InputEvent::Text`]: typed text for the focused editable text control.
    pub(crate) fn text_input(&mut self, text: &str, kind: &str) {
        let Some((node, Control::Text { multiline, number })) = self.focused_control() else {
            return;
        };
        if !self.editable(node) {
            return;
        }
        let ins = clean_insert(text, multiline, number);
        if !ins.is_empty() {
            self.edit_text(node, &Edit::Insert(ins), false, kind);
        }
    }

    /// The caret target of ArrowUp / ArrowDown in the textarea `node` for `edit`: flushes the
    /// rendering so the layout matches the value, then moves one visual line, keeping the
    /// preferred x of a previous vertical move. `None` for another edit, a one-line field or a
    /// control without a box.
    fn page_vertical_move(&mut self, node: NodeId, edit: &Edit) -> Option<(usize, Option<f32>)> {
        if !matches!(edit, Edit::Up | Edit::Down) {
            return None;
        }
        self.flush_rendering(false);
        let page = self.page.as_ref()?;
        if f::text_control(&page.document, node) != Some(true) {
            return None;
        }
        let caret = page.document.control_caret(node);
        let goal = page
            .vertical_goal
            .filter(|g| g.node == node && g.caret == caret)
            .map(|g| g.x);
        visual_target(&page.document, &page.layout, node, *edit == Edit::Up, goal)
    }

    /// Applies `edit` to the control. `extend` (Shift) keeps the anchor, so the move selects;
    /// otherwise a selection is replaced by an insertion, removed by Backspace or Delete,
    /// collapsed by Left and Right, and dropped by the other moves.
    fn edit_text(&mut self, node: NodeId, edit: &Edit, extend: bool, kind: &str) {
        let vertical = matches!(edit, Edit::Up | Edit::Down);
        if !vertical && let Some(page) = self.page.as_mut() {
            page.vertical_goal = None;
        }
        let input = edit_input(edit, kind);
        // Listeners can change the selection, value, editability and focus.
        // Re-read them after dispatch before applying the default edit.
        if self.dom_listening()
            && let Some((kind, data)) = input
            && (!self.input_event(node, kind, data, true)
                || !self.editable(node)
                || !matches!(self.focused_control(),Some((id,Control::Text{..})) if id==node))
        {
            return;
        }
        let visual = if vertical {
            self.page_vertical_move(node, edit)
        } else {
            None
        };
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let target = visual.as_ref().map(|(caret, _)| *caret);
        let result = edit_field(&mut page.document, node, edit, extend, target);
        if vertical {
            page.vertical_goal = visual.and_then(|(_, goal)| {
                goal.map(|x| VerticalGoal {
                    node,
                    caret: page.document.control_caret(node),
                    x,
                })
            });
        }
        match result {
            Edited::Unchanged => {}
            Edited::Value => {
                page.reveal = Some(node);
                self.notify_control(node, input);
                self.control_event(node, "selectionchange");
            }
            Edited::Selection => {
                page.reveal = Some(node);
                if extend {
                    self.clear_selection();
                }
                self.caret_moved();
                if extend {
                    self.control_event(node, "select");
                }
                self.control_event(node, "selectionchange");
            }
        }
    }

    /// Ctrl or Meta + A, C, X, V, Z (shift: redo) and Y in a focused text control. Returns
    /// whether the key was taken.
    fn field_command(&mut self, node: NodeId, key: Key, modifiers: Modifiers) -> bool {
        let Key::Char(c) = key else {
            return false;
        };
        let lower = c.to_ascii_lowercase();
        if matches!(lower, 'z' | 'y') && !modifiers.alt {
            let redo = lower == 'y' || modifiers.shift;
            return self.field_history(node, redo);
        }
        if modifiers.shift {
            return false;
        }
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        let doc = &mut page.document;
        let value = selectable_text(doc, node);
        let sel = doc.control_selection(node);
        let password = doc
            .element(node)
            .is_some_and(|d| f::input_type(d) == Some(f::InputType::Password));
        let cut = c.eq_ignore_ascii_case(&'x');
        match c.to_ascii_lowercase() {
            'a' => {
                let all = (0, value.chars().count());
                doc.set_control_anchor(node, Some(0));
                doc.set_control_caret(node, all.1);
                page.vertical_goal = None;
                if sel != Some(all) {
                    page.reveal = Some(node);
                    self.clear_selection();
                    self.caret_moved();
                    self.control_event(node, "select");
                    self.control_event(node, "selectionchange");
                }
                true
            }
            'c' | 'x' => {
                // Without a selection of its own the field leaves a copy to the document.
                let Some((s, e)) = sel else {
                    return cut;
                };
                if password {
                    return true;
                }
                let text: String = value.chars().skip(s).take(e - s).collect();
                self.events.push_back(ViewEvent::CopyRequested { text });
                if cut && self.editable(node) {
                    self.edit_text(node, &Edit::Backspace, false, "deleteByCut");
                }
                true
            }
            // The embedder pastes with `InputEvent::Text`.
            'v' => true,
            _ => false,
        }
    }

    /// Ctrl or Meta + Z (undo), Shift + Z or Y (redo) in a focused text control. The history
    /// holds value-changing edits only; selection moves do not add a step. A read-only field
    /// takes the key and changes nothing.
    fn field_history(&mut self, node: NodeId, redo: bool) -> bool {
        if !self.editable(node) {
            return true;
        }
        let kind = if redo { "historyRedo" } else { "historyUndo" };
        // Listeners can cancel the command, move focus or make the field read-only.
        if self.dom_listening()
            && (!self.input_event(node, kind, None, true)
                || !self.editable(node)
                || !matches!(self.focused_control(), Some((id, Control::Text { .. })) if id == node))
        {
            return true;
        }
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        let changed = if redo {
            page.document.redo_control(node)
        } else {
            page.document.undo_control(node)
        };
        if changed {
            page.vertical_goal = None;
            page.reveal = Some(node);
            self.notify_control(node, Some((kind, None)));
            self.control_event(node, "selectionchange");
        }
        true
    }

    /// The text of the selection in the focused text field, if it has one (empty for a
    /// password, which is never copied).
    pub(crate) fn field_selected_text(&self) -> Option<String> {
        let (node, Control::Text { .. }) = self.focused_control()? else {
            return None;
        };
        let doc = &self.page.as_ref()?.document;
        let (s, e) = doc.control_selection(node)?;
        if doc
            .element(node)
            .is_some_and(|d| f::input_type(d) == Some(f::InputType::Password))
        {
            return Some(String::new());
        }
        Some(
            selectable_text(doc, node)
                .chars()
                .skip(s)
                .take(e - s)
                .collect(),
        )
    }

    /// Whether a press at the viewport point is on an enabled text field or textarea.
    pub(crate) fn press_in_text_field(&self, x: f32, y: f32) -> bool {
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        self.locate(x, y).is_some_and(|(el, _, _)| {
            matches!(classify(&page.document, el), Some(Control::Text { .. }))
        })
    }

    /// Toggles a checkbox, or checks a radio.
    fn toggle(&mut self, node: NodeId, control: Control) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.document;
        if toggle_control(doc, node, control) {
            self.control_changed(node);
        }
    }

    /// A key for the focused slider; false for a key it does not use.
    fn key_range(&mut self, node: NodeId, key: Key) -> bool {
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let doc = &page.document;
        let Some(target) = range_target(doc, node, key, page.styles.get(node)) else {
            return false;
        };
        self.set_range(node, target);
        true
    }

    /// Sets the slider `node` to `value` (sanitized); a change emits the event.
    fn set_range(&mut self, node: NodeId, value: f64) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.document;
        if change_range(doc, node, value) {
            self.control_changed(node);
        }
    }

    /// Sets the slider `node` from a viewport point: the thumb centre follows the pointer.
    fn set_range_from_point(&mut self, node: NodeId, x: f32, y: f32) {
        let scroll_y = self.scroll_y;
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if let Some(value) = page.with_paint_tree(scroll_y, |t| {
            range_at(&page.document, t, node, (x + page.scroll_x, y + scroll_y))
        }) {
            self.set_range(node, value);
        }
    }

    /// A primary press at the element `target` (after focus moved) at the viewport point
    /// `(x, y)`: remembers the control, button or label the click will activate and, in a
    /// focused text control, puts the caret at the pointer (a double click selects the word, a
    /// triple click the line, and Shift + click extends the selection from the anchor when the
    /// control was already focused, `was_focused`) and starts a drag selection.
    pub(crate) fn forms_press(
        &mut self,
        target: Option<NodeId>,
        x: f32,
        y: f32,
        modifiers: Modifiers,
        was_focused: bool,
    ) {
        self.pointer.control_press = None;
        let (Some(page), Some(t)) = (self.page.as_ref(), target) else {
            return;
        };
        let t = resolve_list_option(&page.document, t).unwrap_or(t);
        self.pointer.control_press = click_target(&page.document, t);
        self.pointer.range_drag = None;
        if classify(&page.document, t) == Some(Control::Range) {
            self.pointer.range_drag = Some(t);
            self.set_range_from_point(t, x, y);
            return;
        }
        if classify(&page.document, t) == Some(Control::Select) {
            if page.document.focus() == Some(t) {
                self.select_click(t, y, modifiers);
            }
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        if !matches!(classify(&page.document, t), Some(Control::Text { .. }))
            || page.document.focus() != Some(t)
        {
            return;
        }
        let clicks = self.click_count();
        let doc = &page.document;
        let text = f::current_text(doc, t);
        let len = text.chars().count();
        let (boundary, cell) = page.caret_at(self.scroll_y, t, x, y).unwrap_or((len, len));
        let (anchor, caret) = if modifiers.shift && clicks == 1 && was_focused {
            // Shift + click keeps the anchor (the caret when nothing is selected) and moves the
            // caret to the pointer, extending the selection.
            (doc.control_anchor(t), boundary)
        } else {
            field_click(
                &text,
                f::text_control(doc, t) == Some(true),
                clicks,
                boundary,
                cell,
            )
        };
        if clicks == 1 {
            self.pointer.field_drag = Some(FieldDrag {
                path: Vec::new(),
                node: t,
                frame_origin: (0.0, 0.0),
                auto: None,
            });
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        page.document.set_control_anchor(t, Some(anchor));
        page.document.set_control_caret(t, caret);
        page.document.activate_date_field(t, boundary);
        page.vertical_goal = None;
        page.reveal = Some(t);
        self.clear_selection();
        self.caret_moved();
    }

    /// A primary press on a focused list-box `select` at the viewport `y` with `modifiers`:
    /// a plain click selects the row under the pointer, Ctrl or Meta + click toggles it in a
    /// `multiple` list box, and Shift + click selects the range from the anchor. A disabled
    /// select or option, a drop-down and a click outside the rows do nothing.
    fn select_click(&mut self, select: NodeId, y: f32, modifiers: Modifiers) {
        let scroll_y = self.scroll_y;
        let option = {
            let Some(page) = self.page.as_ref() else {
                return;
            };
            let doc = &page.document;
            let Some(d) = doc.element(select) else {
                return;
            };
            if !f::select_is_list_box(d) || f::is_disabled(doc, select) {
                return;
            }
            page.list_box_option_at(scroll_y, select, y)
        };
        let Some(option) = option else {
            return;
        };
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.document;
        let changed = choose_option(doc, select, option, modifiers);
        if changed {
            self.control_changed(select);
        }
    }

    /// The pointer moved to `(x, y)` while a press that put the caret in a field is held: the
    /// caret follows, the anchor stays where the press was. A pointer outside the content box
    /// clamps the caret to the nearest visible grapheme boundary and arms the auto-scroll timer.
    pub(crate) fn forms_drag(&mut self, x: f32, y: f32) {
        if let Some(r) = self.pointer.range_drag {
            self.set_range_from_point(r, x, y);
            return;
        }
        let Some(drag) = self.pointer.field_drag.clone() else {
            return;
        };
        if !(x.is_finite() && y.is_finite()) {
            self.pointer.pause_field_scroll();
            return;
        }
        if drag.path.is_empty() {
            self.drag_page_field(&drag, x, y);
        } else {
            self.drag_frame_field(&drag, x, y);
        }
    }

    /// A drag step in the page's text control: updates the caret and arms auto-scroll.
    fn drag_page_field(&mut self, drag: &FieldDrag, x: f32, y: f32) {
        let node = drag.node;
        let scroll_y = self.scroll_y;
        let (content, boundary, old) = {
            let Some(page) = self.page.as_ref() else {
                return;
            };
            if page.document.focus() != Some(node) {
                self.pointer.pause_field_scroll();
                return;
            }
            let Some(content) = page.field_content_rect_vp(scroll_y, node) else {
                return;
            };
            let Some((boundary, _)) = page.field_point_clamped(scroll_y, node, x, y) else {
                return;
            };
            (content, boundary, page.document.control_caret(node))
        };
        let outside = point_outside((x, y), content);
        if let Some(page) = self.page.as_mut()
            && outside
        {
            page.reveal = None;
        }
        if old != boundary {
            if let Some(page) = self.page.as_mut() {
                page.document.set_control_caret(node, boundary);
                page.vertical_goal = None;
                page.reveal = (!outside).then_some(node);
            }
            self.clear_selection();
            self.caret_moved();
        }
        self.set_field_auto(x, y, outside);
    }

    /// A drag step in a frame's text control: updates the caret and arms auto-scroll.
    fn drag_frame_field(&mut self, drag: &FieldDrag, x: f32, y: f32) {
        let node = drag.node;
        let client = (x - drag.frame_origin.0, y - drag.frame_origin.1);
        let (content, boundary) = {
            let Some(page) = self.page.as_ref() else {
                return;
            };
            let Some(frame) = page.subframes.frame_at(&drag.path) else {
                return;
            };
            if frame.document().focus() != Some(node) {
                self.pointer.pause_field_scroll();
                return;
            }
            let Some(content) = page.subframes.field_content_rect(&drag.path, node) else {
                return;
            };
            let Some((boundary, _)) = page.subframes.field_point_clamped(&drag.path, node, client)
            else {
                return;
            };
            (content, boundary)
        };
        let outside = point_outside(client, content);
        let mut changed = false;
        if let Some(page) = self.page.as_mut()
            && page
                .subframes
                .set_field_caret(&drag.path, node, boundary, !outside)
        {
            page.paint_stale = true;
            changed = true;
        }
        if changed {
            self.clear_selection();
            self.flush_rendering(false);
            self.invalidate_frame();
            self.wake();
        }
        self.set_field_auto(x, y, outside);
    }

    /// Records (or clears) the auto-scroll request for the field drag.
    fn set_field_auto(&mut self, x: f32, y: f32, outside: bool) {
        let mut wake = false;
        if let Some(drag) = self.pointer.field_drag.as_mut() {
            if outside {
                let due = drag.auto.and_then(|a| a.due);
                let was = drag.auto.is_some();
                drag.auto = Some(FieldAutoScroll { x, y, due });
                wake = !was;
            } else {
                drag.auto = None;
            }
        }
        if wake {
            self.wake();
        }
    }

    /// Auto-scrolls a dragged field's scroll container toward the pointer, one bounded step per
    /// frame (`FRAME_INTERVAL`, at most [`MAX_FIELD_SCROLL_STEP`] CSS px, no catch-up).
    pub(crate) fn field_drag_tick(&mut self, now: Instant) -> Option<Instant> {
        let drag = self.pointer.field_drag.clone()?;
        let auto = drag.auto?;
        if self.hidden {
            self.pointer.pause_field_scroll();
            return None;
        }
        let Some(due) = auto.due else {
            let wake = now.checked_add(crate::script_loop::FRAME_INTERVAL)?;
            if let Some(a) = self
                .pointer
                .field_drag
                .as_mut()
                .and_then(|d| d.auto.as_mut())
            {
                a.due = Some(wake);
            }
            return Some(wake);
        };
        if now < due {
            return Some(due);
        }
        let moved = if drag.path.is_empty() {
            self.field_scroll_step_page(&drag, auto.x, auto.y)
        } else {
            self.field_scroll_step_frame(&drag, auto.x, auto.y)
        };
        if !moved {
            self.pointer.pause_field_scroll();
            return None;
        }
        self.field_update_after_scroll(&drag, auto.x, auto.y);
        let still = self
            .pointer
            .field_drag
            .as_ref()
            .is_some_and(|d| d.auto.is_some());
        if !still {
            return None;
        }
        let wake = now.checked_add(crate::script_loop::FRAME_INTERVAL)?;
        if let Some(a) = self
            .pointer
            .field_drag
            .as_mut()
            .and_then(|d| d.auto.as_mut())
        {
            a.due = Some(wake);
        }
        Some(wake)
    }

    /// One clamped scroll step of the page's field toward the pointer; false when nothing moved.
    fn field_scroll_step_page(&mut self, drag: &FieldDrag, x: f32, y: f32) -> bool {
        let node = drag.node;
        let scroll_y = self.scroll_y;
        let delta = {
            let Some(page) = self.page.as_ref() else {
                return false;
            };
            if page.document.focus() != Some(node) {
                return false;
            }
            let Some(content) = page.field_content_rect_vp(scroll_y, node) else {
                return false;
            };
            field_edge_delta((x, y), content)
        };
        if delta == (0.0, 0.0) {
            return false;
        }
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        let Some(c) = page.scrollers.get(&node).copied() else {
            return false;
        };
        let (ox, oy) = page.offset(node);
        let to = c.clamp((ox + delta.0, oy + delta.1));
        if to == (ox, oy) {
            return false;
        }
        page.set_offset(node, to);
        true
    }

    /// One clamped scroll step of a frame's field toward the pointer; false when nothing moved.
    fn field_scroll_step_frame(&mut self, drag: &FieldDrag, x: f32, y: f32) -> bool {
        let node = drag.node;
        let client = (x - drag.frame_origin.0, y - drag.frame_origin.1);
        let delta = {
            let Some(page) = self.page.as_ref() else {
                return false;
            };
            let Some(frame) = page.subframes.frame_at(&drag.path) else {
                return false;
            };
            if frame.document().focus() != Some(node) {
                return false;
            }
            let Some(content) = page.subframes.field_content_rect(&drag.path, node) else {
                return false;
            };
            field_edge_delta(client, content)
        };
        if delta == (0.0, 0.0) {
            return false;
        }
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        page.subframes
            .scroll_field_by(&drag.path, node, delta.0, delta.1)
    }

    /// After an auto-scroll step: moves the caret to the nearest visible grapheme boundary and
    /// repaints the changed scroll offset and highlight.
    fn field_update_after_scroll(&mut self, drag: &FieldDrag, x: f32, y: f32) {
        let node = drag.node;
        if drag.path.is_empty() {
            let scroll_y = self.scroll_y;
            let boundary = {
                let Some(page) = self.page.as_ref() else {
                    return;
                };
                if page.document.focus() != Some(node) {
                    self.pointer.pause_field_scroll();
                    return;
                }
                let Some((boundary, _)) = page.field_point_clamped(scroll_y, node, x, y) else {
                    return;
                };
                if page.document.control_caret(node) == boundary {
                    None
                } else {
                    Some(boundary)
                }
            };
            if let Some(page) = self.page.as_mut() {
                page.reveal = None;
                if let Some(boundary) = boundary {
                    page.document.set_control_caret(node, boundary);
                    page.vertical_goal = None;
                }
            }
            if boundary.is_some() {
                self.clear_selection();
            }
        } else {
            let client = (x - drag.frame_origin.0, y - drag.frame_origin.1);
            let boundary = {
                let Some(page) = self.page.as_ref() else {
                    return;
                };
                let Some(frame) = page.subframes.frame_at(&drag.path) else {
                    return;
                };
                if frame.document().focus() != Some(node) {
                    self.pointer.pause_field_scroll();
                    return;
                }
                let Some((boundary, _)) =
                    page.subframes.field_point_clamped(&drag.path, node, client)
                else {
                    return;
                };
                (frame.document().control_caret(node) != boundary).then_some(boundary)
            };
            if let Some(boundary) = boundary {
                if let Some(page) = self.page.as_mut() {
                    page.subframes
                        .set_field_caret(&drag.path, node, boundary, false);
                }
                self.clear_selection();
            }
        }
        if let Some(page) = self.page.as_mut() {
            page.paint_stale = true;
        }
        self.flush_rendering(false);
        self.invalidate_frame();
        self.wake();
    }

    /// A primary release at the element `target`: a click if the press began on the same
    /// control, button or label.
    pub(crate) fn forms_release(&mut self, target: Option<NodeId>) {
        self.pointer.clear_field_drag();
        self.pointer.range_drag = None;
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
pub(crate) fn click_target(doc: &Document, t: NodeId) -> Option<NodeId> {
    for n in std::iter::once(t).chain(doc.flat_ancestors(t).take(MAX_CLICK_ANCESTORS)) {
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

/// Whether an `option` of a list box paints a row: neither it nor its `optgroup` parent is
/// `display: none` (mirrors the box generator's filter).
/// The list-box `select` of a list-box `option` `node` (`None` for anything else, and for an
/// option of a drop-down).
pub(crate) fn list_option_select(doc: &Document, node: NodeId) -> Option<NodeId> {
    let e = doc.element(node)?;
    if e.namespace != lode_dom::Namespace::Html || e.name != "option" {
        return None;
    }
    let select = f::select_of(doc, node)?;
    let sd = doc.element(select)?;
    (sd.namespace == lode_dom::Namespace::Html && sd.name == "select" && f::select_is_list_box(sd))
        .then_some(select)
}

/// `node`, or the list-box `select` that owns it when it is a list-box option row.
pub(crate) fn resolve_list_option(doc: &Document, node: NodeId) -> Option<NodeId> {
    list_option_select(doc, node).or(Some(node))
}

/// Whether `node` is an `option` of a list box.
pub(crate) fn is_list_box_option(doc: &Document, node: NodeId) -> bool {
    list_option_select(doc, node).is_some()
}

fn option_shown(doc: &Document, styles: &lode_css::StyledDocument, option: NodeId) -> bool {
    if styles
        .get(option)
        .is_some_and(|s| s.display == lode_css::Display::None)
    {
        return false;
    }
    let group = doc.node(option).parent().filter(|&p| {
        doc.element(p)
            .is_some_and(|e| e.namespace == lode_dom::Namespace::Html && e.name == "optgroup")
    });
    group.is_none_or(|g| {
        styles
            .get(g)
            .is_some_and(|s| s.display != lode_css::Display::None)
    })
}

// ---- the caret, selection highlight and scrolling ----

/// The box of `node` that has lines and the document position of its content-box origin (layout
/// coordinates are parent-relative; `frame` is the position of the parent's content-box origin).
fn find_box(b: &LayoutBox, node: NodeId, frame: Point) -> Option<(&LayoutBox, Point)> {
    let own = lode_layout::content_origin(b, frame);
    if b.node == Some(node) && !b.lines.is_empty() {
        return Some((b, own));
    }
    for line in &b.lines {
        for a in &line.atomics {
            if let Some(r) = find_box(&a.layout, node, own) {
                return Some(r);
            }
        }
    }
    b.children.iter().find_map(|c| find_box(c, node, own))
}

/// The layout box generated for `node` (a replaced control has no lines) and the document
/// position of its content-box origin.
fn find_node_box(b: &LayoutBox, node: NodeId, frame: Point) -> Option<(&LayoutBox, Point)> {
    let own = lode_layout::content_origin(b, frame);
    if b.node == Some(node) {
        return Some((b, own));
    }
    for line in &b.lines {
        for a in &line.atomics {
            if let Some(r) = find_node_box(&a.layout, node, own) {
                return Some(r);
            }
        }
    }
    b.children.iter().find_map(|c| find_node_box(c, node, own))
}

fn find_box_mut(b: &mut LayoutBox, node: NodeId) -> Option<&mut LayoutBox> {
    if b.node == Some(node) && !b.lines.is_empty() {
        return Some(b);
    }
    let LayoutBox {
        children, lines, ..
    } = b;
    for a in lines.atomics_mut() {
        if let Some(r) = find_box_mut(&mut a.layout, node) {
            return Some(r);
        }
    }
    children.iter_mut().find_map(|c| find_box_mut(c, node))
}

/// What a control shows for its value: a password's bullets.
fn shown_text(doc: &Document, node: NodeId) -> String {
    let value = selectable_text(doc, node);
    let password = doc
        .element(node)
        .is_some_and(|d| f::input_type(d) == Some(f::InputType::Password));
    if password {
        value.chars().map(|_| '\u{2022}').collect()
    } else {
        value
    }
}

/// `r`, relative to the content-box origin `own` of its box, in document px.
fn moved(r: Rect, own: Point) -> Rect {
    Rect {
        x: own.x + r.x,
        y: own.y + r.y,
        ..r
    }
}

/// One text fragment of a control (or a line without text, an empty line of a `textarea`) and
/// the bytes of the shown text it holds.
struct Span {
    /// The line's rectangle.
    line: Rect,
    /// The index of the line in the box (visual lines in layout order).
    line_index: usize,
    /// Indices of the line and of the fragment in it; `None` for a line without text.
    at: Option<(usize, usize)>,
    start: usize,
    end: usize,
}

/// The fragments of `node`'s box matched to `shown` in order (a fragment's text is looked up
/// after the previous one, which skips a dropped wrap space or a line break) and the lines
/// without fragments between them. `own` is the document position of the content-box origin of
/// `bx` (the lines are relative to it); the `line` rectangles are in document px.
fn spans(shown: &str, bx: &LayoutBox, node: NodeId, own: Point) -> Vec<Span> {
    let mut out = Vec::new();
    let mut pos = 0;
    for (li, line) in bx.lines.iter().enumerate() {
        let mut any = false;
        for (fi, fr) in line.fragments.iter().enumerate() {
            if fr.node != node {
                continue;
            }
            let Some(rel) = shown[pos..].find(&*fr.text) else {
                continue;
            };
            any = true;
            let (start, end) = (pos + rel, pos + rel + fr.text.len());
            pos = end;
            out.push(Span {
                line: moved(line.rect, own),
                line_index: li,
                at: Some((li, fi)),
                start,
                end,
            });
        }
        if !any {
            // An empty line: past the break that ended the line before.
            if li > 0 && shown[pos..].starts_with('\n') {
                pos += 1;
            }
            out.push(Span {
                line: moved(line.rect, own),
                line_index: li,
                at: None,
                start: pos,
                end: pos,
            });
        }
    }
    out
}

/// The x (document px) of byte offset `b` of the shown text in `sp`, the first x
/// (`first_x`) for a line without text.
fn span_caret_x(shown: &str, bx: &LayoutBox, own: Point, sp: &Span, b: usize, first_x: f32) -> f32 {
    match sp.at {
        Some((li, fi)) => {
            let fr = &bx.lines[li].fragments[fi];
            let k = shown[sp.start..b.min(sp.end).max(sp.start)].chars().count();
            let bounds = boundaries(fr);
            own.x + fr.origin.x + bounds[k.min(bounds.len() - 1)]
        }
        None => first_x,
    }
}

/// The caret of `node` after moving one laid-out visual line up or down, from `tree`:
/// `(new caret, preferred x)`. The preferred x is the `goal` of an earlier move in the same
/// sequence, or the caret's current x; it is `None` when the move went past the first or last
/// line (to the start or the end of the value). `None` when the control has no laid-out box.
fn visual_target(
    doc: &Document,
    tree: &LayoutTree,
    node: NodeId,
    up: bool,
    goal: Option<f32>,
) -> Option<(usize, Option<f32>)> {
    let shown = shown_text(doc, node);
    let caret = doc.control_caret(node);
    let total = shown.chars().count();
    let b = byte_of(&shown, caret);
    let (bx, own) = find_box(tree.root.as_ref()?, node, Point::default())?;
    let content = Rect {
        x: own.x,
        y: own.y,
        ..bx.dimensions.content
    };
    let first = bx.lines.first()?;
    let first_x = first
        .fragments
        .iter()
        .find(|fr| fr.node == node)
        .map_or(content.x, |fr| own.x + fr.origin.x);
    let list = spans(&shown, bx, node, own);
    // The line the caret is on and its x.
    let mut current: Option<(f32, usize)> = None;
    for sp in &list {
        if b < sp.start || b > sp.end {
            continue;
        }
        let x = span_caret_x(&shown, bx, own, sp, b, first_x);
        current = Some((x, sp.line_index));
        if b < sp.end {
            break;
        }
    }
    let (cur_x, cur_line) = match current {
        Some(c) => c,
        None => {
            // Past the last fragment (trailing line breaks the layout gave no line): a line
            // below the last one.
            let last = list.last()?;
            (first_x, last.line_index.saturating_add(1))
        }
    };
    let goal_x = goal.unwrap_or(cur_x);
    let target = if up {
        cur_line.checked_sub(1)
    } else if cur_line + 1 < bx.lines.len() {
        Some(cur_line + 1)
    } else {
        None
    };
    let Some(target_line) = target else {
        return Some((if up { 0 } else { total }, None));
    };
    // The caret boundary of the target line nearest to `goal_x`. Only grapheme cluster
    // boundaries are candidates (and the ends of the line's fragments).
    let clusters = lode_text::grapheme_boundaries(&shown);
    let is_cluster =
        |pos: usize| pos == 0 || pos == shown.len() || clusters.binary_search(&pos).is_ok();
    let mut best: Option<(usize, f32)> = None;
    let mut best_d = f32::INFINITY;
    let mut empty_line: Option<usize> = None;
    for sp in &list {
        if sp.line_index != target_line {
            continue;
        }
        let Some((li, fi)) = sp.at else {
            let at = shown[..sp.start.min(shown.len())].chars().count();
            empty_line.get_or_insert(at);
            continue;
        };
        let fr = &bx.lines[li].fragments[fi];
        let bounds = boundaries(fr);
        let chars = fr.text.chars().count();
        let before = shown[..sp.start.min(shown.len())].chars().count();
        // The byte offset of each char boundary of the fragment, in order (linear in its
        // characters; `boundaries` has one entry per char boundary).
        let mut next_byte = fr
            .text
            .char_indices()
            .map(|(b, _)| b)
            .chain(std::iter::once(fr.text.len()));
        for (k, &local) in bounds.iter().enumerate() {
            if k > chars {
                break;
            }
            let Some(byte) = next_byte.next() else {
                break;
            };
            let pos = sp.start + byte;
            if k != 0 && k != chars && !is_cluster(pos) {
                continue;
            }
            let local = if local.is_finite() { local } else { 0.0 };
            let x = own.x + fr.origin.x + local;
            let d = (x - goal_x).abs();
            if best.is_none() || d < best_d {
                best_d = d;
                best = Some((before + k, x));
            }
        }
    }
    let caret = match best {
        Some((at, _)) => at,
        None => empty_line.unwrap_or(0),
    };
    Some((caret.min(total), Some(goal_x)))
}

/// Where the caret of a control is in a layout.
struct CaretPos {
    x: f32,
    y: f32,
    height: f32,
    content: Rect,
}

/// The caret of the text control `node` (`None` without a box).
fn caret_geometry(doc: &Document, tree: &LayoutTree, node: NodeId) -> Option<CaretPos> {
    let shown = shown_text(doc, node);
    let b = byte_of(&shown, doc.control_caret(node));
    let (bx, own) = find_box(tree.root.as_ref()?, node, Point::default())?;
    let content = Rect {
        x: own.x,
        y: own.y,
        ..bx.dimensions.content
    };
    let first = bx.lines.first()?;
    let first_x = first
        .fragments
        .iter()
        .find(|fr| fr.node == node)
        .map_or(content.x, |fr| own.x + fr.origin.x);
    if shown.is_empty() {
        return Some(CaretPos {
            x: first_x,
            y: own.y + first.rect.y,
            height: first.rect.height,
            content,
        });
    }
    let list = spans(&shown, bx, node, own);
    let mut at = None;
    for sp in &list {
        if b < sp.start || b > sp.end {
            continue;
        }
        let x = match sp.at {
            Some((li, fi)) => {
                let fr = &bx.lines[li].fragments[fi];
                let k = shown[sp.start..b].chars().count();
                let bounds = boundaries(fr);
                own.x + fr.origin.x + bounds[k.min(bounds.len() - 1)]
            }
            None => first_x,
        };
        at = Some((x, sp.line.y, sp.line.height));
        if b < sp.end {
            break;
        }
    }
    let (x, y, height) = match at {
        Some(a) => a,
        None => {
            // Past the last fragment: after trailing line breaks, on a line without text.
            let last = list.last()?;
            let breaks = shown[last.end.min(b)..b].matches('\n').count() as f32;
            (
                first_x,
                last.line.y + last.line.height * breaks.max(1.0),
                last.line.height,
            )
        }
    };
    Some(CaretPos {
        x,
        y,
        height,
        content,
    })
}

/// The caret of the focused editable text control as a display item (a 1 px wide
/// [`DisplayItem::SolidRect`] in its `caret-color`, or the text colour for `auto`), `None`
/// when nothing is focused, the control
/// is not editable, has a selection, has no box, or the caret lies outside its content box.
pub(crate) fn caret_item(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
) -> Option<DisplayItem> {
    let node = doc.focus()?;
    let Some(Control::Text { .. }) = classify(doc, node) else {
        return None;
    };
    if !f::is_read_write(doc, node) || doc.control_selection(node).is_some() {
        return None;
    }
    let g = caret_geometry(doc, tree, node)?;
    let x = g.x.round();
    if x < g.content.x || x > g.content.x + g.content.width {
        return None;
    }
    let style = styles.get(node)?;
    let color = style.caret_color.unwrap_or(style.color);
    Some(DisplayItem::SolidRect {
        rect: Rect {
            x,
            y: g.y,
            width: 1.0,
            height: g.height,
        },
        color,
    })
}

impl Page {
    /// The list-box `select` option row at the viewport height `y` (`None` when `select` is
    /// not a list box, it has no shown option rows, `y` is outside the rows, or `y` is on a
    /// non-selectable `optgroup` label row). Options are in the same order as
    /// [`lode_dom::forms::list_box_rows`].
    pub(crate) fn list_box_option_at(
        &self,
        scroll_y: f32,
        select: NodeId,
        y: f32,
    ) -> Option<NodeId> {
        self.with_paint_tree(scroll_y, |tree| {
            list_option(&self.document, &self.styles, tree, select, y + scroll_y)
        })
    }

    /// The char offsets (nearest cluster boundary, and start of the cluster under the point) of
    /// the viewport point `(x, y)` in the text control `node`, from the layout as painted.
    pub(crate) fn caret_at(
        &self,
        scroll_y: f32,
        node: NodeId,
        x: f32,
        y: f32,
    ) -> Option<(usize, usize)> {
        self.with_paint_tree(scroll_y, |tree| {
            field_point(&self.document, tree, node, x + self.scroll_x, y + scroll_y)
        })
    }

    /// The content box of the text control `node` in the viewport coordinates of a page
    /// scrolled to `scroll_y`.
    pub(crate) fn field_content_rect_vp(&self, scroll_y: f32, node: NodeId) -> Option<Rect> {
        self.with_paint_tree(scroll_y, |tree| field_content_rect(tree, node))
            .map(|r| Rect {
                x: r.x - self.scroll_x,
                y: r.y - scroll_y,
                ..r
            })
    }

    /// The char offsets of the viewport point `(x, y)` clamped to the content box of the text
    /// control `node`: the nearest visible grapheme boundary while a drag is outside the box.
    pub(crate) fn field_point_clamped(
        &self,
        scroll_y: f32,
        node: NodeId,
        x: f32,
        y: f32,
    ) -> Option<(usize, usize)> {
        self.with_paint_tree(scroll_y, |tree| {
            let content = field_content_rect(tree, node)?;
            let (px, py) = clamp_to_rect((x + self.scroll_x, y + scroll_y), content);
            field_point(&self.document, tree, node, px, py)
        })
    }

    /// Scrolls the control in `reveal` (the unscrolled layout is fresh) by the least that puts
    /// its caret inside the content box: horizontally, and vertically for a `textarea`.
    pub(crate) fn apply_reveal(&mut self) {
        let Some(node) = self.reveal.take() else {
            return;
        };
        if self.document.focus() != Some(node) {
            return;
        }
        if let Some(to) = reveal_offset(&self.document, &self.layout, node, self.offset(node)) {
            self.set_offset(node, to);
        }
    }

    /// Marks the fragments of the focused field's selected chars for the painter (the
    /// highlight of document selection) and clears the marks of the last call.
    pub(crate) fn apply_field_marks(&mut self) {
        mark_field(
            &self.document,
            &self.styles,
            &mut self.layout,
            &mut self.field_marked,
        );
    }
}

pub(crate) fn list_option(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    tree: &LayoutTree,
    select: NodeId,
    dy: f32,
) -> Option<NodeId> {
    if !dy.is_finite() {
        return None;
    }

    let sd = doc.element(select)?;
    if sd.namespace != lode_dom::Namespace::Html
        || sd.name != "select"
        || !f::select_is_list_box(sd)
    {
        return None;
    }
    let shown: Vec<NodeId> = f::list_box_rows(doc, select)
        .into_iter()
        .filter_map(|row| match row {
            f::ListBoxRow::Option { option, .. } if option_shown(doc, styles, option) => {
                Some(option)
            }
            _ => None,
        })
        .collect();
    if shown.is_empty() {
        return None;
    }

    let (bx, own) = find_node_box(tree.root.as_ref()?, select, Point::default())?;
    option_row_at(bx, own, &shown, dy)
}

/// The shown option row of `parent` (whose content-box origin is `frame`) whose border box
/// holds the document y `dy`, in tree order.
fn option_row_at(parent: &LayoutBox, frame: Point, shown: &[NodeId], dy: f32) -> Option<NodeId> {
    for c in &parent.children {
        if let Some(n) = c.node
            && shown.contains(&n)
        {
            let r = lode_layout::placed_border_box(c, frame);
            if dy >= r.y && dy < r.y + r.height {
                return Some(n);
            }
        }
        let own = lode_layout::content_origin(c, frame);
        if let Some(n) = option_row_at(c, own, shown, dy) {
            return Some(n);
        }
    }
    for line in &parent.lines {
        for a in &line.atomics {
            let own = lode_layout::content_origin(&a.layout, frame);
            if let Some(n) = option_row_at(&a.layout, own, shown, dy) {
                return Some(n);
            }
        }
    }
    None
}

fn choose_option(doc: &mut Document, select: NodeId, option: NodeId, modifiers: Modifiers) -> bool {
    if modifiers.shift {
        doc.set_control_range_selected(select, option)
    } else if modifiers.ctrl || modifiers.meta {
        doc.toggle_control_selected(select, option)
    } else {
        doc.click_control_selected(select, option)
    }
}

pub(crate) fn range_at(
    doc: &Document,
    t: &LayoutTree,
    node: NodeId,
    (x, y): (f32, f32),
) -> Option<f64> {
    let p = f::range_params(doc.element(node)?);
    let (b, own) = find_node_box(t.root.as_ref()?, node, Point::default())?;
    let content = b.dimensions.content;
    let (position, length) = if b.style.writing_mode.is_vertical() {
        (y - own.y, content.height)
    } else {
        (x - own.x, content.width)
    };
    let r = content.height.min(content.width) / 2.0;
    let track = length - 2.0 * r;
    let frac = if track > 0.0 && position.is_finite() {
        let t = f64::from(((position - r) / track).clamp(0.0, 1.0));
        if b.style.direction == lode_css::Direction::Rtl {
            1.0 - t
        } else {
            t
        }
    } else {
        0.0
    };
    Some(p.min + frac * (p.max - p.min))
}

fn change_range(doc: &mut Document, node: NodeId, value: f64) -> bool {
    let before = f::control_value(doc, node);
    doc.set_control_range(node, &f::format_number(value)) && f::control_value(doc, node) != before
}

fn field_click(
    text: &str,
    multiline: bool,
    clicks: u32,
    boundary: usize,
    cell: usize,
) -> (usize, usize) {
    match clicks {
        2 => word_range(text, cell),
        3 if multiline => {
            let (s, e) = line_around(text, byte_of(text, cell));
            (text[..s].chars().count(), text[..e].chars().count())
        }
        3 => (0, text.chars().count()),
        _ => (boundary, boundary),
    }
}

pub(crate) fn field_point(
    doc: &Document,
    tree: &LayoutTree,
    node: NodeId,
    dx: f32,
    dy: f32,
) -> Option<(usize, usize)> {
    let shown = shown_text(doc, node);
    if shown.is_empty() {
        return Some((0, 0));
    }

    if !(dx.is_finite() && dy.is_finite()) {
        return None;
    }

    let (bx, own) = find_box(tree.root.as_ref()?, node, Point::default())?;
    let list = spans(&shown, bx, node, own);
    // The line under the point (else the nearest), then the nearest fragment of it.
    let dist = |sp: &Span| {
        let (top, bottom) = (sp.line.y, sp.line.y + sp.line.height);
        let v = if dy < top {
            top - dy
        } else if dy > bottom {
            dy - bottom
        } else {
            0.0
        };
        let h = sp.at.map_or(0.0, |(li, fi)| {
            let fr = &bx.lines[li].fragments[fi];
            let (l, r) = (own.x + fr.origin.x, own.x + fr.origin.x + fr.width);
            if dx < l {
                l - dx
            } else if dx > r {
                dx - r
            } else {
                0.0
            }
        });
        (v, h)
    };
    let sp = list.iter().min_by(|a, b| {
        dist(a)
            .partial_cmp(&dist(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    })?;
    let before = shown[..sp.start].chars().count();
    let (near, cell) = match sp.at {
        Some((li, fi)) => {
            let fr = &bx.lines[li].fragments[fi];
            let bounds = boundaries(fr);
            let local = dx - (own.x + fr.origin.x);
            let len = fr.text.chars().count();
            (
                before + nearest_boundary(&bounds, local).min(len),
                before + char_at(&bounds, local).min(len.saturating_sub(1)),
            )
        }
        None => (before, before),
    };
    let n = shown.chars().count();
    let near = snap_to_cluster(&shown, near.min(n));
    // The cluster under the point starts at the boundary at or before it.
    let b = byte_of(&shown, cell.min(n));
    let start = lode_text::grapheme_boundaries(&shown)
        .into_iter()
        .rfind(|&x| x <= b)
        .unwrap_or(0);
    Some((near, shown[..start].chars().count()))
}

/// The largest scroll step of a field's auto-scroll per frame, in CSS px.
pub(crate) const MAX_FIELD_SCROLL_STEP: f32 = 16.0;

/// The content box of the text control `node` in the coordinates of `tree` (the field's own
/// and ancestor scroll offsets applied). `None` without a box.
pub(crate) fn field_content_rect(tree: &LayoutTree, node: NodeId) -> Option<Rect> {
    let (bx, own) = find_node_box(tree.root.as_ref()?, node, Point::default())?;
    let c = bx.dimensions.content;
    Some(Rect {
        x: own.x,
        y: own.y,
        width: c.width.max(0.0),
        height: c.height.max(0.0),
    })
}

/// The point nearest to `(x, y)` inside `r` (non-finite coordinates are unchanged).
pub(crate) fn clamp_to_rect((x, y): (f32, f32), r: Rect) -> (f32, f32) {
    if !(x.is_finite() && y.is_finite()) {
        return (x, y);
    }
    let (x1, y1) = (r.x + r.width.max(0.0), r.y + r.height.max(0.0));
    (x.clamp(r.x, x1), y.clamp(r.y, y1))
}

/// Whether `point` lies outside the content box `r` (non-finite coordinates are outside).
fn point_outside((x, y): (f32, f32), r: Rect) -> bool {
    !(x.is_finite() && y.is_finite())
        || x < r.x
        || x > r.x + r.width
        || y < r.y
        || y > r.y + r.height
}

/// The scroll delta (CSS px, bounded by [`MAX_FIELD_SCROLL_STEP`]) toward `pos` when it is
/// outside `start..=end`; 0 when inside or the range is empty.
fn axis_edge_delta(pos: f32, start: f32, end: f32) -> f32 {
    if !pos.is_finite() || end <= start {
        return 0.0;
    }
    let (distance, sign) = if pos < start {
        (start - pos, -1.0)
    } else if pos > end {
        (pos - end, 1.0)
    } else {
        return 0.0;
    };
    sign * distance.clamp(1.0, MAX_FIELD_SCROLL_STEP)
}

/// The per-axis scroll delta toward `point` when it leaves the content box `r`.
fn field_edge_delta(point: (f32, f32), r: Rect) -> (f32, f32) {
    (
        axis_edge_delta(point.0, r.x, r.x + r.width),
        axis_edge_delta(point.1, r.y, r.y + r.height),
    )
}

pub(crate) fn reveal_offset(
    doc: &Document,
    tree: &LayoutTree,
    node: NodeId,
    (ox, oy): (f32, f32),
) -> Option<(f32, f32)> {
    let g = caret_geometry(doc, tree, node)?;
    let c = g.content;
    let x = g.x.round();
    let nx = if x - ox < c.x {
        x - c.x
    } else if x - ox > c.x + c.width - 1.0 {
        x - (c.x + c.width - 1.0)
    } else {
        ox
    };
    let area = f::text_control(doc, node) == Some(true);
    let ny = if !area {
        oy
    } else if g.y - oy < c.y {
        g.y - c.y
    } else if g.y + g.height - oy > c.y + c.height {
        g.y + g.height - (c.y + c.height)
    } else {
        oy
    };

    ((nx, ny) != (ox, oy)).then_some((nx, ny))
}

/// Sets the hover highlight mark on the fragments of the option row `option` of the page's or
/// a frame's layout, clearing the mark of the row `marked` held before. Returns whether the
/// layout changed.
pub(crate) fn mark_option_hover(
    layout: &mut LayoutTree,
    option: Option<NodeId>,
    marked: &mut Option<NodeId>,
) -> bool {
    let old = marked.take();
    let mut changed = false;
    if let Some(old) = old
        && let Some(bx) = layout.root.as_mut().and_then(|r| find_box_mut(r, old))
    {
        for fr in bx.lines.iter_mut().flat_map(|l| l.fragments.iter_mut()) {
            if fr.option_hovered {
                fr.option_hovered = false;
                changed = true;
            }
        }
    }
    if let Some(n) = option
        && let Some(bx) = layout.root.as_mut().and_then(|r| find_box_mut(r, n))
    {
        for fr in bx.lines.iter_mut().flat_map(|l| l.fragments.iter_mut()) {
            if !fr.option_hovered {
                fr.option_hovered = true;
                changed = true;
            }
        }
        *marked = Some(n);
    }
    changed
}

pub(crate) fn mark_field(
    doc: &Document,
    styles: &lode_css::StyledDocument,
    layout: &mut LayoutTree,
    field_marked: &mut Option<NodeId>,
) {
    let want = doc
        .focus()
        .filter(|&n| matches!(classify(doc, n), Some(Control::Text { .. })))
        .and_then(|n| doc.control_selection(n).map(|s| (n, s)));
    if want.is_none() && field_marked.is_none() {
        return;
    }
    if let Some(old) = field_marked.take()
        && let Some(bx) = layout.root.as_mut().and_then(|r| find_box_mut(r, old))
    {
        for fr in bx.lines.iter_mut().flat_map(|l| l.fragments.iter_mut()) {
            fr.selection = None;
        }
    }
    let Some((node, (s, e))) = want else {
        return;
    };
    let shown = shown_text(doc, node);
    let (sb, eb) = (byte_of(&shown, s), byte_of(&shown, e));
    let highlight = crate::selection::highlight_style(doc, styles, Some(node));
    let Some(bx) = layout.root.as_mut().and_then(|r| find_box_mut(r, node)) else {
        return;
    };
    let mut marked = false;
    // Only the text ranges are used here, not the positions.
    for sp in spans(&shown, bx, node, Point::default()) {
        let (lo, hi) = (sb.max(sp.start), eb.min(sp.end));
        let Some((li, fi)) = sp.at else { continue };
        if lo >= hi {
            continue;
        }
        let fr: &mut TextFragment = &mut bx.lines[li].fragments[fi];
        let bounds = boundaries(fr);
        let at = |b: usize| {
            let k = shown[sp.start..b].chars().count();
            bounds[k.min(bounds.len() - 1)]
        };
        let (p, q) = (at(lo), at(hi));
        fr.selection = Some(TextSelection {
            start: p.min(q),
            end: p.max(q),
            shadows: highlight.shadows.clone(),
            background: highlight
                .background_color
                .unwrap_or(lode_css::Color::TRANSPARENT),
            color: highlight.color,
        });
        marked = true;
    }
    if marked {
        *field_marked = Some(node);
    }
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
    fn removing_chars_and_snapping_to_clusters() {
        assert_eq!(remove_chars("h\u{e9}llo", 1, 3), "hlo");
        assert_eq!(remove_chars("abc", 0, 0), "abc");
        assert_eq!(remove_chars("abc", 2, 99), "ab");
        // `e` + combining acute (chars 1 and 2) is one cluster: boundaries 0, 1, 3.
        let s = "ae\u{301}b";
        assert_eq!(snap_to_cluster(s, 0), 0);
        assert_eq!(snap_to_cluster(s, 1), 1);
        assert_eq!(
            snap_to_cluster(s, 2),
            1,
            "a tie goes to the earlier boundary"
        );
        assert_eq!(snap_to_cluster(s, 3), 3);
        assert_eq!(snap_to_cluster(s, 99), 4);
        assert_eq!(snap_to_cluster("", 0), 0);
    }

    #[test]
    fn cleaning() {
        assert_eq!(clean_insert("a\r\nb\tc\u{7}", true, false), "a\nbc");
        assert_eq!(clean_insert("a\nb", false, false), "ab");
        assert_eq!(clean_insert("1a.5e-x", false, true), "1.5e-");
    }

    #[test]
    fn field_scroll_deltas_are_bounded_toward_the_pointer() {
        let r = Rect {
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 40.0,
        };
        assert_eq!(field_edge_delta((25.0, 40.0), r), (0.0, 0.0));
        assert_eq!(field_edge_delta((10.0, 20.0), r), (0.0, 0.0));
        assert_eq!(field_edge_delta((11.0, 61.0), r), (0.0, 1.0));
        assert_eq!(field_edge_delta((9.0, 19.0), r), (-1.0, -1.0));
        assert_eq!(field_edge_delta((1.0e30, -1.0e30), r), (16.0, -16.0));
        // Non-finite points and degenerate boxes never step.
        assert_eq!(field_edge_delta((f32::NAN, 40.0), r), (0.0, 0.0));
        assert_eq!(field_edge_delta((f32::INFINITY, 40.0), r), (0.0, 0.0));
        let empty = Rect { width: 0.0, ..r };
        assert_eq!(field_edge_delta((100.0, 40.0), empty), (0.0, 0.0));
        // Clamping keeps hostile points inside the content box.
        assert_eq!(clamp_to_rect((1.0e30, -1.0e30), r), (40.0, 20.0));
        let (nx, ny) = clamp_to_rect((f32::NAN, 40.0), r);
        assert!(nx.is_nan() && ny == 40.0, "non-finite values pass through");
    }
}
