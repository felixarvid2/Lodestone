//! Form control state read from attributes (HTML §4.10, §4.16.3 and §15.5 "Form controls").
//!
//! The selector engine, box generation, form submission and JavaScript bindings share
//! these readers. Content attributes supply the initial values of unedited controls.
//!
//! User and script edits are kept apart from the attributes, in [`FormState`] (a map inside the
//! [`Document`], written with `Document::set_control_*`): the readers below prefer that state
//! over the attribute, so an edited control keeps its content attributes (`:default` still
//! follows `checked` / `selected`) and a navigation, which builds a new document, starts clean.
//! A write is logged in the mutation log as a change of the attribute it shadows (`value`,
//! `checked`, `selected`), so the usual restyle and relayout apply.
//!
//! Every scan is bounded: at most [`MAX_SCAN_NODES`] nodes are visited per query, at most
//! [`MAX_ANCESTOR_STEPS`] ancestors, and at most [`MAX_CONTROL_CHARS`] characters of a value are
//! produced, so hostile markup (a select with a million options, a million radio buttons) costs
//! bounded work per query.

use crate::date_fields::date_fields;
use crate::{Document, ElementData, Mutation, Namespace, NodeData, NodeId};

/// Nodes visited by one scan of a subtree (the options of a `select`, the members of a radio
/// group, the buttons of a form).
pub const MAX_SCAN_NODES: usize = 16384;
/// Ancestors visited when looking for a `form`, `fieldset`, `select` or editing host.
pub const MAX_ANCESTOR_STEPS: usize = 512;
/// Characters of a text field's value or a textarea's content that are used.
pub const MAX_CONTROL_CHARS: usize = 1 << 19;
/// Characters of a button's or an option's label and of a placeholder.
pub const MAX_LABEL_CHARS: usize = 2000;
/// Undo steps kept per text control (the oldest are dropped).
pub const MAX_UNDO_STEPS: usize = 64;
/// Controls per document whose undo history is kept; a new one drops the others.
pub const MAX_UNDO_CONTROLS: usize = 32;
/// Bytes of text in the undo histories of a document. Past it the other controls' histories go,
/// then the oldest steps.
pub const MAX_UNDO_BYTES: usize = 16 << 20;

/// Script can choose an explicit direction even for a collapsed selection.
/// Editor changes derive it from the live anchor and caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionDirection {
    None,
    Forward,
    Backward,
}

#[derive(Clone, Copy, Debug)]
struct SelectionAnchor {
    index: usize,
    direction: Option<SelectionDirection>,
}

/// One point in a text control's edit history: its value, caret and selection anchor (the
/// anchor is `None` when the selection was collapsed).
#[derive(Clone, Debug)]
struct UndoState {
    value: String,
    caret: usize,
    anchor: Option<usize>,
}

/// The undo and redo stacks of one text control. Neither stack is longer than
/// [`MAX_UNDO_STEPS`].
#[derive(Clone, Debug, Default)]
struct History {
    undo: Vec<UndoState>,
    redo: Vec<UndoState>,
}

impl History {
    fn bytes(&self) -> usize {
        let steps = self.undo.iter().chain(&self.redo);
        steps.map(|s| s.value.len()).sum()
    }
}

/// The edited state of the form controls of one document: values of text fields and
/// textareas, checkedness of checkboxes and radios, the chosen option of a `select`, and the
/// caret (a character index into the value) and the selection anchor next to it (the caret is the
/// selection's focus). Entries exist only for controls the user or the
/// embedder changed; each value holds at most [`MAX_CONTROL_CHARS`] characters.
#[derive(Clone, Debug, Default)]
pub struct FormState {
    pub(crate) values: crate::NodeMap<String>,
    checked: crate::NodeMap<bool>,
    /// The checkboxes whose `indeterminate` a script set.
    indeterminate: crate::NodeSet,
    // An empty vector is an explicit empty selection, distinct from the HTML default.
    selected: crate::NodeMap<Vec<NodeId>>,
    // The anchor (where a Shift range starts) and cursor (the keyboard position) of a
    // list-box `select`; cleared by scripts and reset.
    select_anchor: crate::NodeMap<NodeId>,
    select_cursor: crate::NodeMap<NodeId>,
    detached_options: crate::NodeMap<bool>,
    files: crate::NodeSet,
    edited: Option<(NodeId, String)>,
    carets: crate::NodeMap<usize>,
    anchors: crate::NodeMap<SelectionAnchor>,
    /// What the user entered in date and time inputs.
    pub(crate) fields: crate::NodeMap<Box<crate::date_fields::DateFields>>,
    history: crate::NodeMap<History>,
}

impl FormState {
    /// Whether no control was edited.
    fn is_empty(&self) -> bool {
        self.values.is_empty()
            && self.checked.is_empty()
            && self.indeterminate.is_empty()
            && self.selected.is_empty()
            && self.select_anchor.is_empty()
            && self.select_cursor.is_empty()
            && self.detached_options.is_empty()
            && self.files.is_empty()
            && self.edited.is_none()
            && self.carets.is_empty()
            && self.anchors.is_empty()
            && self.fields.is_empty()
            && self.history.is_empty()
    }

    /// Drops the entries of freed nodes (see `Document::collect`).
    pub(crate) fn forget(&mut self, ids: &[NodeId]) {
        if ids.is_empty() || self.is_empty() {
            return;
        }
        let gone: crate::NodeSet = ids.iter().copied().collect();
        self.files.retain(|k| !gone.contains(k));
        self.values.retain(|k, _| !gone.contains(k));
        self.checked.retain(|k, _| !gone.contains(k));
        self.indeterminate.retain(|k| !gone.contains(k));
        self.selected.retain(|k, v| {
            let empty = v.is_empty();
            v.retain(|node| !gone.contains(node));
            !gone.contains(k) && (empty || !v.is_empty())
        });
        self.select_anchor
            .retain(|k, v| !gone.contains(k) && !gone.contains(v));
        self.select_cursor
            .retain(|k, v| !gone.contains(k) && !gone.contains(v));
        self.detached_options.retain(|k, _| !gone.contains(k));
        self.edited = self.edited.take().filter(|(n, _)| !gone.contains(n));
        self.carets.retain(|k, _| !gone.contains(k));
        self.anchors.retain(|k, _| !gone.contains(k));
        self.fields.retain(|k, _| !gone.contains(k));
        self.history.retain(|k, _| !gone.contains(k));
    }
}

impl Document {
    /// Move the edited state onto the fresh counterpart of an input or
    /// textarea during cross-document adoption. The value is already bounded.
    /// Moving it preserves dirty flags even when it equals the default, without
    /// synthesizing attribute mutations. A pending blur belongs to the old view.
    pub fn adopt_input_state(&mut self, old: NodeId, dest: &mut Document, new: NodeId) {
        if !self.is_html_element(old)
            || !(self.is_element(old, "input") || self.is_element(old, "textarea"))
            || !dest.is_html_element(new)
            || self.element(old).map(|e| &e.name) != dest.element(new).map(|e| &e.name)
        {
            return;
        }
        if let Some(value) = self.form.values.remove(&old) {
            dest.form.values.insert(new, value);
        }
        if let Some(checked) = self.form.checked.remove(&old) {
            dest.form.checked.insert(new, checked);
        }
        if self.form.indeterminate.remove(&old) {
            dest.form.indeterminate.insert(new);
        }
        if let Some(caret) = self.form.carets.remove(&old) {
            dest.form.carets.insert(new, caret);
        }
        if let Some(anchor) = self.form.anchors.remove(&old) {
            dest.form.anchors.insert(new, anchor);
        }
        if let Some(fields) = self.form.fields.remove(&old) {
            dest.form.fields.insert(new, fields);
        }
        if let Some(history) = self.form.history.remove(&old) {
            dest.form.history.insert(new, history);
        }
        self.form.edited.take_if(|(node, _)| *node == old);
    }

    /// Only the presence of files participates in validity. The page owns
    /// the actual bytes and names. Reset and leaving the file state drop this flag.
    pub fn files_selected(&self, n: NodeId) -> bool {
        self.form.files.contains(&n)
    }
    pub fn set_files_selected(&mut self, n: NodeId, selected: bool) {
        let changed = if selected && self.element(n).and_then(input_type) == Some(InputType::File) {
            self.form.files.insert(n)
        } else {
            self.form.files.remove(&n)
        };
        if changed {
            // Required inputs, their forms and fieldsets can change validity.
            // There is no content attribute change to report to observers.
            self.record(Mutation::State {
                node: n,
                what: crate::States::OTHER,
            });
        }
    }

    /// The attribute change already invalidates style. The HTML file keyword
    /// is ASCII case insensitive, so changing only its spelling keeps the files.
    pub(crate) fn file_type_changed(&mut self, n: NodeId) {
        if self.files_selected(n)
            && !self
                .element(n)
                .and_then(|e| e.attr("type"))
                .is_some_and(|ty| ty.eq_ignore_ascii_case("file"))
        {
            self.form.files.remove(&n);
        }
    }
    /// Sets the current value of the text field or textarea `node` (line breaks are removed
    /// for a field; at most [`MAX_CONTROL_CHARS`] characters are kept) and puts the caret at
    /// its end. A programmatic write clears the control's undo history. Returns false, changing
    /// nothing, for any other node.
    pub fn set_control_value(&mut self, node: NodeId, value: &str) -> bool {
        if !self.write_control_value(node, value) {
            return false;
        }
        // A value set by a script or the embedder starts a new editing history.
        self.form.history.remove(&node);
        true
    }

    /// Sets the value of the text field or textarea `node` for a user edit, keeping its undo
    /// and redo history (call [`Document::push_control_undo`] first for a value change).
    pub fn set_edited_control_value(&mut self, node: NodeId, value: &str) -> bool {
        self.write_control_value(node, value)
    }

    fn write_control_value(&mut self, node: NodeId, value: &str) -> bool {
        let Some(kind) = text_kind(self, node) else {
            return false;
        };
        let v: String = match kind {
            TextKind::Area => value.replace("\r\n", "\n").replace('\r', "\n"),
            TextKind::Field(_) => value.chars().filter(|&c| c != '\n' && c != '\r').collect(),
        }
        .chars()
        .take(MAX_CONTROL_CHARS)
        .collect();
        let end = v.chars().count();
        let changed = current_text(self, node) != v || self.form.fields.contains_key(&node);
        self.form.fields.remove(&node);
        self.form.values.insert(node, v);
        self.form.carets.insert(node, end);
        self.form.anchors.remove(&node);
        if changed {
            self.record(Mutation::Attribute {
                node,
                name: "value".to_owned(),
            });
        }
        true
    }

    /// Sets the value of the `range` input `node` to `value` after the value sanitization
    /// algorithm (clamped to `min..=max`, snapped to the step, see [`sanitize_range`]). Returns
    /// false, changing nothing, for any other node.
    pub fn set_control_range(&mut self, node: NodeId, value: &str) -> bool {
        let Some(d) = self.element(node) else {
            return false;
        };
        if input_type(d) != Some(InputType::Range) {
            return false;
        }
        let v = format_number(sanitize_range(d, Some(value)));
        let changed = control_value(self, node).as_deref() != Some(v.as_str());
        self.form.values.insert(node, v);
        if changed {
            self.record(Mutation::Attribute {
                node,
                name: "value".to_owned(),
            });
        }
        true
    }

    /// Sets the current colour without changing the attribute used for reset.
    pub fn set_control_color(&mut self, node: NodeId, value: &str) -> bool {
        if self.element(node).and_then(input_type) != Some(InputType::Color) {
            return false;
        }
        let value = sanitize_color(value);
        let changed = control_value(self, node).as_ref() != Some(&value);
        self.form.values.insert(node, value);
        if changed {
            self.record(Mutation::Attribute {
                node,
                name: "value".to_owned(),
            });
        }
        true
    }

    /// Sets the checkedness of the checkbox or radio `node`. Checking a radio unchecks the
    /// other radios of its group. Returns false, changing nothing, for any other node.
    pub fn set_control_checked(&mut self, node: NodeId, checked: bool) -> bool {
        let Some(d) = self.element(node) else {
            return false;
        };
        let ty = input_type(d);
        if !matches!(ty, Some(InputType::Checkbox | InputType::Radio)) {
            return false;
        }
        self.set_input_checked(node, checked)
    }

    /// The HTMLInputElement.checked property exists for every input type.
    /// Only radio inputs affect other members of their group.
    pub fn set_input_checked(&mut self, node: NodeId, checked: bool) -> bool {
        let Some(ty) = self.element(node).and_then(input_type) else {
            return false;
        };
        if ty == InputType::Radio && checked {
            for other in radio_group(self, node) {
                if other != node {
                    self.write_checked(other, false);
                }
            }
        }
        self.write_checked(node, checked);
        true
    }

    /// `HTMLInputElement.indeterminate`: a look of a checkbox that only script sets.
    pub fn input_indeterminate(&self, node: NodeId) -> bool {
        self.form.indeterminate.contains(&node)
    }

    pub fn set_input_indeterminate(&mut self, node: NodeId, on: bool) {
        let changed = if on {
            self.form.indeterminate.insert(node)
        } else {
            self.form.indeterminate.remove(&node)
        };
        if changed {
            self.record(Mutation::Attribute {
                node,
                name: "checked".to_owned(),
            });
        }
    }

    fn write_checked(&mut self, node: NodeId, checked: bool) {
        if checkedness(self, node) != checked {
            self.record(Mutation::Attribute {
                node,
                name: "checked".to_owned(),
            });
        }
        self.form.checked.insert(node, checked);
    }

    /// Selects only `option` in `select` (drop-down, single-selection list box, or a `multiple`
    /// list box) and clears its list-box anchor and cursor. Returns false, changing nothing,
    /// when `select` is not a `select`, or `option` is not one of its options or is disabled.
    pub fn set_control_selected(&mut self, select: NodeId, option: NodeId) -> bool {
        if !self.is_select_option(select, option) {
            return false;
        }
        self.set_options(select, vec![option]);
        true
    }

    /// Whether `select` is a `select` element, `option` is one of its options and `option` is
    /// not disabled.
    fn is_select_option(&self, select: NodeId, option: NodeId) -> bool {
        self.element(select)
            .is_some_and(|d| html(d) && d.name == "select")
            && options(self, select).contains(&option)
            && !is_disabled(self, option)
    }

    /// A user plain click on `option` of the list-box `select`: selects only `option` and sets
    /// the list-box anchor and cursor to it. Returns whether the selection changed; false,
    /// changing nothing, when `select` is not a list box, or `option` is not one of its options
    /// or is disabled.
    pub fn click_control_selected(&mut self, select: NodeId, option: NodeId) -> bool {
        if !self.is_list_box_option(select, option) {
            return false;
        }
        let changed = self.write_selected(select, vec![option]);
        self.form.select_anchor.insert(select, option);
        self.form.select_cursor.insert(select, option);
        changed
    }

    /// Whether `select` is a list box, `option` is one of its options and `option` is not
    /// disabled.
    fn is_list_box_option(&self, select: NodeId, option: NodeId) -> bool {
        self.element(select)
            .is_some_and(|d| html(d) && d.name == "select" && select_is_list_box(d))
            && options(self, select).contains(&option)
            && !is_disabled(self, option)
    }

    /// A user Ctrl/Meta + click on `option` of the list-box `select`: in a `multiple` list box
    /// it toggles `option` and keeps the others selected, while without `multiple` it selects
    /// only `option`. The anchor and cursor become `option`. Returns whether the selection
    /// changed; false, changing nothing, when `select` is not a list box, or `option` is not
    /// one of its options or is disabled.
    pub fn toggle_control_selected(&mut self, select: NodeId, option: NodeId) -> bool {
        if !self.is_list_box_option(select, option) {
            return false;
        }
        let multiple = self
            .element(select)
            .is_some_and(|d| has_attr(d, "multiple"));
        let before = selected_options(self, select);
        let choices = if multiple {
            let mut choices = before.clone();
            if let Some(i) = choices.iter().position(|&o| o == option) {
                choices.remove(i);
            } else {
                choices.push(option);
            }
            choices
        } else {
            vec![option]
        };
        let changed = self.write_selected(select, choices);
        self.form.select_anchor.insert(select, option);
        self.form.select_cursor.insert(select, option);
        changed
    }

    /// A user Shift + click on `option` of the list-box `select`: in a `multiple` list box it
    /// selects the enabled options from the anchor to `option` (in tree order) and keeps the
    /// anchor; without `multiple` it selects only `option`. The cursor becomes `option` (and
    /// the anchor too when it had none). Returns whether the selection changed; false,
    /// changing nothing, when `select` is not a list box, or `option` is not one of its options
    /// or is disabled.
    pub fn set_control_range_selected(&mut self, select: NodeId, option: NodeId) -> bool {
        if !self.is_list_box_option(select, option) {
            return false;
        }
        let multiple = self
            .element(select)
            .is_some_and(|d| has_attr(d, "multiple"));
        let opts = options(self, select);
        let anchor = self
            .form
            .select_anchor
            .get(&select)
            .copied()
            .filter(|a| opts.contains(a))
            .unwrap_or(option);
        let choices = if multiple {
            let ai = opts.iter().position(|&o| o == anchor).unwrap_or(0);
            let oi = opts.iter().position(|&o| o == option).unwrap_or(ai);
            let (lo, hi) = if ai <= oi { (ai, oi) } else { (oi, ai) };
            opts[lo..=hi]
                .iter()
                .copied()
                .filter(|&o| !is_disabled(self, o))
                .collect()
        } else {
            vec![option]
        };
        let changed = self.write_selected(select, choices);
        self.form.select_anchor.insert(select, anchor);
        self.form.select_cursor.insert(select, option);
        changed
    }

    /// An arrow-key step of `step` (`-1` for ArrowUp, `1` for ArrowDown) in the focused
    /// `select`: moves to the previous or next enabled option (skipping disabled options). In
    /// a `multiple` list box `extend` (Shift) selects the enabled options from the anchor to
    /// the new cursor, keeping the anchor; without `extend` (or without `multiple`) only the
    /// target is selected and the anchor and cursor move to it. Returns whether the selection
    /// changed; false when `select` is not a `select`, has no such option, or `step` is 0.
    pub fn step_control_selected(&mut self, select: NodeId, step: isize, extend: bool) -> bool {
        let Some(sd) = self.element(select) else {
            return false;
        };
        if !html(sd) || sd.name != "select" || step == 0 {
            return false;
        }
        let multiple = has_attr(sd, "multiple");
        let list_box = select_is_list_box(sd);
        let opts = options(self, select);
        if opts.is_empty() {
            return false;
        }
        let enabled = |o: &&NodeId| !is_disabled(self, **o);
        let cursor = if list_box {
            self.form
                .select_cursor
                .get(&select)
                .copied()
                .filter(|c| opts.contains(c))
                .or_else(|| selected_options(self, select).first().copied())
        } else {
            selected_options(self, select).first().copied()
        };
        let at = cursor.and_then(|c| opts.iter().position(|&o| o == c));
        let target = match (at, step.signum()) {
            (Some(i), -1) => opts[..i].iter().rev().find(enabled).copied(),
            (Some(i), 1) => opts[i + 1..].iter().find(enabled).copied(),
            (None, -1) => opts.iter().rev().find(enabled).copied(),
            (None, 1) => opts.iter().find(enabled).copied(),
            _ => None,
        };
        let Some(target) = target else {
            return false;
        };
        if !list_box {
            return self.set_options(select, vec![target]);
        }
        let (anchor, choices) = if extend && multiple {
            let anchor = self
                .form
                .select_anchor
                .get(&select)
                .copied()
                .filter(|a| opts.contains(a))
                .or(cursor)
                .unwrap_or(target);
            let ai = opts.iter().position(|&o| o == anchor).unwrap_or(0);
            let ti = opts.iter().position(|&o| o == target).unwrap_or(ai);
            let (lo, hi) = if ai <= ti { (ai, ti) } else { (ti, ai) };
            let choices = opts[lo..=hi]
                .iter()
                .copied()
                .filter(|&o| !is_disabled(self, o))
                .collect();
            (anchor, choices)
        } else {
            (target, vec![target])
        };
        let changed = self.write_selected(select, choices);
        self.form.select_anchor.insert(select, anchor);
        self.form.select_cursor.insert(select, target);
        changed
    }

    /// Set selectedness without modifying defaultSelected. Unlike a user
    /// gesture, a script can select a disabled option, or clear a select.
    pub fn select_index(&mut self, select: NodeId, index: Option<usize>) {
        if !self.is_element(select, "select") {
            return;
        }
        let choice = index.and_then(|i| options(self, select).get(i).copied());
        self.set_options(select, choice.into_iter().collect());
    }

    /// The option.selected setter preserves other choices in a multiple list.
    pub fn set_option_selected(&mut self, option: NodeId, selected: bool) {
        if !self.is_element(option, "option") {
            return;
        }
        let Some(select) = select_of(self, option) else {
            self.form.detached_options.insert(option, selected);
            return;
        };
        let mut choices = selected_options(self, select);
        if selected
            && !self
                .element(select)
                .is_some_and(|e| has_attr(e, "multiple"))
        {
            choices.clear();
        }
        choices.retain(|&id| id != option);
        if selected {
            choices.push(option)
        }
        self.set_options(select, choices);
    }

    fn set_options(&mut self, select: NodeId, choices: Vec<NodeId>) -> bool {
        let changed = self.write_selected(select, choices);
        self.form.select_anchor.remove(&select);
        self.form.select_cursor.remove(&select);
        changed
    }

    /// Stores `choices` as the selected options of `select`, logs the `selected` attribute
    /// change when the effective selection changes, and returns whether it changed.
    fn write_selected(&mut self, select: NodeId, choices: Vec<NodeId>) -> bool {
        let before = selected_options(self, select);
        self.form.selected.insert(select, choices);
        let after = selected_options(self, select);
        let changed = before != after;
        if changed {
            for node in before.into_iter().chain(after) {
                self.record(Mutation::Attribute {
                    node,
                    name: "selected".to_owned(),
                });
            }
        }
        changed
    }

    /// A user edit to a text field is committed at blur or Enter.
    pub fn mark_text_edit(&mut self, node: NodeId, previous: String) {
        if self.form.edited.as_ref().map(|e| e.0) != Some(node) {
            self.form.edited = Some((node, previous));
        }
    }

    pub fn commit_text_edit(&mut self, node: NodeId) -> bool {
        self.form
            .edited
            .take_if(|e| e.0 == node)
            .is_some_and(|(_, original)| original != current_text(self, node))
    }

    /// Set a script selection and invalidate the selection paint.
    pub fn set_text_selection(&mut self, node: NodeId, anchor: usize, caret: usize) {
        if text_kind(self, node).is_none() {
            return;
        }
        self.set_control_caret(node, caret);
        self.set_control_anchor(node, Some(anchor));
        if self.focus() == Some(node) {
            self.record(Mutation::State {
                node,
                what: crate::States::CARET,
            });
        }
    }

    /// Store script direction alongside the anchor so reset, collection and
    /// subsequent user edits cannot leave stale metadata on a JS wrapper.
    pub fn set_directed_selection(
        &mut self,
        node: NodeId,
        start: usize,
        end: usize,
        direction: SelectionDirection,
    ) {
        let start = start.min(end);
        let (anchor, caret) = if direction == SelectionDirection::Backward {
            (end, start)
        } else {
            (start, end)
        };
        self.set_text_selection(node, anchor, caret);
        if let Some(a) = self.form.anchors.get_mut(&node) {
            a.direction = Some(direction);
        }
    }

    /// The selection direction exposed by text controls.
    pub fn control_direction(&self, node: NodeId) -> SelectionDirection {
        if let Some(d) = self.form.anchors.get(&node).and_then(|a| a.direction) {
            return d;
        }
        match self.control_anchor(node).cmp(&self.control_caret(node)) {
            std::cmp::Ordering::Greater => SelectionDirection::Backward,
            std::cmp::Ordering::Less => SelectionDirection::Forward,
            std::cmp::Ordering::Equal => SelectionDirection::None,
        }
    }

    /// The caret of the text field or textarea `node` as a character index into its value
    /// (the end of the value if it was never placed).
    ///
    /// The active field of a date or time input is its selection.
    pub fn control_caret(&self, node: NodeId) -> usize {
        if let Some(f) = date_fields(self, node) {
            return f.active_range().1;
        }
        let len = current_text(self, node).chars().count();
        self.form.carets.get(&node).map_or(len, |&c| c.min(len))
    }

    /// Places the caret (clamped to the value). The caret is not part of the rendering state
    /// of the document, so nothing is logged; the caller repaints.
    pub fn set_control_caret(&mut self, node: NodeId, caret: usize) {
        if text_kind(self, node).is_some() {
            let len = current_text(self, node).chars().count();
            self.form.carets.insert(node, caret.min(len));
            if let Some(a) = self.form.anchors.get_mut(&node) {
                a.direction = None;
            }
        }
    }

    /// The selection anchor of the text field or textarea `node` (a character index; the caret
    /// is the other end), equal to the caret when nothing is selected.
    pub fn control_anchor(&self, node: NodeId) -> usize {
        if let Some(f) = date_fields(self, node) {
            return f.active_range().0;
        }
        let len = current_text(self, node).chars().count();
        self.form
            .anchors
            .get(&node)
            .map_or_else(|| self.control_caret(node), |a| a.index.min(len))
    }

    /// Places (`Some`, clamped) or removes the selection anchor. Nothing is logged: like the
    /// caret, the selection is painted by the caller's repaint.
    pub fn set_control_anchor(&mut self, node: NodeId, anchor: Option<usize>) {
        match anchor {
            Some(a) if text_kind(self, node).is_some() => {
                let len = current_text(self, node).chars().count();
                self.form.anchors.insert(
                    node,
                    SelectionAnchor {
                        index: a.min(len),
                        direction: None,
                    },
                );
            }
            _ => {
                self.form.anchors.remove(&node);
            }
        }
    }

    /// The selected characters of the text field or textarea `node` as `start..end` character
    /// indices, `None` when the anchor and the caret coincide.
    pub fn control_selection(&self, node: NodeId) -> Option<(usize, usize)> {
        let (a, c) = (self.control_anchor(node), self.control_caret(node));
        (a != c).then(|| (a.min(c), a.max(c)))
    }

    /// Drops the selection of every control (the document selection took over).
    pub fn clear_control_anchors(&mut self) {
        self.form.anchors.clear();
    }

    /// The current state of the text control `node` as an undo step, or `None` for any other
    /// node.
    fn undo_state(&self, node: NodeId) -> Option<UndoState> {
        text_kind(self, node)?;
        Some(UndoState {
            value: current_text(self, node),
            caret: self.control_caret(node),
            anchor: self
                .control_selection(node)
                .map(|_| self.control_anchor(node)),
        })
    }

    /// Records the state of the text control `node` before a user edit, drops its redo stack
    /// and keeps at most [`MAX_UNDO_STEPS`] undo steps. At most [`MAX_UNDO_CONTROLS`] controls
    /// of a document keep a history: a new one drops the others.
    pub fn push_control_undo(&mut self, node: NodeId) {
        let Some(state) = self.undo_state(node) else {
            return;
        };
        if !self.form.history.contains_key(&node) && self.form.history.len() >= MAX_UNDO_CONTROLS {
            self.form.history.retain(|k, _| *k == node);
        }
        let history = self.form.history.entry(node).or_default();
        if history.undo.len() >= MAX_UNDO_STEPS {
            history.undo.remove(0);
        }
        history.undo.push(state);
        history.redo.clear();
        self.trim_history(node);
    }

    /// Keeps the histories within [`MAX_UNDO_BYTES`]; that of `node` is the last to lose steps.
    fn trim_history(&mut self, node: NodeId) {
        let mut bytes: usize = self.form.history.values().map(History::bytes).sum();
        if bytes <= MAX_UNDO_BYTES {
            return;
        }
        self.form.history.retain(|k, _| *k == node);
        let Some(history) = self.form.history.get_mut(&node) else {
            return;
        };
        bytes = history.bytes();
        while bytes > MAX_UNDO_BYTES {
            // The step farthest from the present on the longer side.
            let steps = if history.undo.len() >= history.redo.len() {
                &mut history.undo
            } else {
                &mut history.redo
            };
            if steps.is_empty() {
                break;
            }
            bytes -= steps.remove(0).value.len();
        }
    }

    /// Takes back the last edit of the text control `node`, restoring its value, caret and
    /// selection, and returns whether it changed. The state before the undo becomes the redo
    /// step.
    pub fn undo_control(&mut self, node: NodeId) -> bool {
        let Some(current) = self.undo_state(node) else {
            return false;
        };
        let Some(history) = self.form.history.get_mut(&node) else {
            return false;
        };
        let Some(state) = history.undo.pop() else {
            return false;
        };
        if history.redo.len() >= MAX_UNDO_STEPS {
            history.redo.remove(0);
        }
        history.redo.push(current);
        self.trim_history(node);
        self.restore_undo_state(node, state);
        true
    }

    /// Replays the last undone edit of the text control `node`, restoring its value, caret and
    /// selection, and returns whether it changed.
    pub fn redo_control(&mut self, node: NodeId) -> bool {
        let Some(current) = self.undo_state(node) else {
            return false;
        };
        let Some(history) = self.form.history.get_mut(&node) else {
            return false;
        };
        let Some(state) = history.redo.pop() else {
            return false;
        };
        if history.undo.len() >= MAX_UNDO_STEPS {
            history.undo.remove(0);
        }
        history.undo.push(current);
        self.trim_history(node);
        self.restore_undo_state(node, state);
        true
    }

    fn restore_undo_state(&mut self, node: NodeId, state: UndoState) {
        let changed = current_text(self, node) != state.value;
        self.form.values.insert(node, state.value);
        if changed {
            self.record(Mutation::Attribute {
                node,
                name: "value".to_owned(),
            });
        }
        self.set_control_caret(node, state.caret);
        self.set_control_anchor(node, state.anchor);
    }
}

/// A control that holds editable text.
#[derive(Copy, Clone)]
enum TextKind {
    Field(InputType),
    Area,
}

fn text_kind(doc: &Document, node: NodeId) -> Option<TextKind> {
    let d = doc.element(node)?;
    if !html(d) {
        return None;
    }
    match d.name.as_str() {
        "input" => input_type(d)
            .filter(|t| t.is_text_field())
            .map(TextKind::Field),
        "textarea" => Some(TextKind::Area),
        _ => None,
    }
}

/// Whether `node` is a one-line text field (`input` of a text type) or a `textarea`, and
/// whether it is the latter.
pub fn text_control(doc: &Document, node: NodeId) -> Option<bool> {
    text_kind(doc, node).map(|k| matches!(k, TextKind::Area))
}

/// The current value of a text field or textarea `node`, edited or initial (empty for any
/// other node). A password's value is the real text, not the bullets it shows.
pub fn current_text(doc: &Document, node: NodeId) -> String {
    match (text_kind(doc, node), doc.element(node)) {
        (Some(TextKind::Field(ty)), Some(d)) => doc
            .form
            .values
            .get(&node)
            .cloned()
            .unwrap_or_else(|| input_value(d, ty)),
        (Some(TextKind::Area), _) => textarea_value(doc, node),
        _ => String::new(),
    }
}

/// The checkedness of a checkbox or radio `node`: edited, else its `checked` attribute.
pub fn checkedness(doc: &Document, node: NodeId) -> bool {
    doc.form
        .checked
        .get(&node)
        .copied()
        .unwrap_or_else(|| doc.element(node).is_some_and(|d| has_attr(d, "checked")))
}

/// The radio buttons in the group of the radio `node` (same non-empty `name`, same form owner
/// or none, same tree), `node` included; at most [`MAX_SCAN_NODES`] nodes are scanned. A radio
/// without a name is a group of its own.
pub fn radio_group(doc: &Document, node: NodeId) -> Vec<NodeId> {
    let Some(d) = doc.element(node) else {
        return Vec::new();
    };
    let name = d.attr("name").unwrap_or("");
    if name.is_empty() {
        return vec![node];
    }
    let form = form_owner(doc, node);
    doc.tree_descendants(form.unwrap_or_else(|| doc.tree_root(node)))
        .take(MAX_SCAN_NODES)
        .filter(|&n| {
            doc.element(n).is_some_and(|e| {
                input_type(e) == Some(InputType::Radio) && e.attr("name") == Some(name)
            }) && form_owner(doc, n) == form
        })
        .collect()
}

/// The `type` of an `<input>` (HTML §4.10.5.1), reduced to the types this engine renders.
/// Every other keyword (`date`, `time`, `datetime-local`, `month`, `week`, `image`, ...) and a
/// missing or invalid `type` is [`InputType::Text`]: those types are rendered as plain text
/// fields (there are no date or time pickers).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum InputType {
    Text,
    Password,
    Search,
    Email,
    Url,
    Tel,
    Number,
    Checkbox,
    Radio,
    Submit,
    Reset,
    Button,
    Hidden,
    /// A slider ([`range_value`]); drawn as a track and a thumb.
    Range,
    /// A colour well ([`color_value`]); drawn as a swatch, there is no picker.
    Color,
    /// A submit button that shows an image (`src`, or `alt` without one).
    Image,
    /// A file chooser button. The JS host owns picked files and FileList objects.
    File,
}

impl InputType {
    /// The state of the `type` attribute value `v` (ASCII case-insensitive).
    pub fn parse(v: Option<&str>) -> InputType {
        let Some(v) = v else {
            return InputType::Text;
        };
        let v = v.trim_matches(|c: char| c.is_ascii_whitespace());
        const TABLE: [(&str, InputType); 15] = [
            ("password", InputType::Password),
            ("search", InputType::Search),
            ("email", InputType::Email),
            ("url", InputType::Url),
            ("tel", InputType::Tel),
            ("number", InputType::Number),
            ("checkbox", InputType::Checkbox),
            ("radio", InputType::Radio),
            ("submit", InputType::Submit),
            ("image", InputType::Image),
            ("reset", InputType::Reset),
            ("hidden", InputType::Hidden),
            ("range", InputType::Range),
            ("color", InputType::Color),
            ("file", InputType::File),
        ];
        if v.eq_ignore_ascii_case("button") {
            return InputType::Button;
        }
        TABLE
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(v))
            .map_or(InputType::Text, |(_, t)| *t)
    }

    /// A one-line text field: shows a value or a placeholder and can be read-write.
    pub fn is_text_field(self) -> bool {
        matches!(
            self,
            InputType::Text
                | InputType::Password
                | InputType::Search
                | InputType::Email
                | InputType::Url
                | InputType::Tel
                | InputType::Number
        )
    }

    /// `submit`, `reset` or `button`: a push button that shows its `value`.
    pub fn is_push_button(self) -> bool {
        matches!(
            self,
            InputType::Submit | InputType::Reset | InputType::Button
        )
    }

    /// Types for which the `required` attribute applies.
    fn supports_required(self) -> bool {
        self.is_text_field() || matches!(self, InputType::Checkbox | InputType::Radio)
    }
}

fn html(d: &ElementData) -> bool {
    d.namespace == Namespace::Html
}

/// The type of `d` when it is an HTML `<input>`.
pub fn input_type(d: &ElementData) -> Option<InputType> {
    (html(d) && d.name == "input").then(|| InputType::parse(d.attr("type")))
}

/// Whether `d` is a check box or a radio button.
pub fn is_check(d: &ElementData) -> bool {
    matches!(input_type(d), Some(InputType::Checkbox | InputType::Radio))
}

/// Whether `d` shows the image its `src` names: an `<img>` or an `<input type=image>`.
pub fn is_image(d: &ElementData) -> bool {
    match d.name.as_str() {
        "img" => true,
        "input" => input_type(d) == Some(InputType::Image),
        _ => false,
    }
}

/// Elements the `form` attribute applies to (HTML §4.10.18.3 "form owner"; `object`, `output`
/// and the like are not rendered, only the ones with a state here matter).
fn is_form_associated(d: &ElementData) -> bool {
    html(d)
        && matches!(
            d.name.as_str(),
            "button" | "fieldset" | "input" | "select" | "textarea" | "object" | "output"
        )
}

/// Most nodes searched for the labels of a control and the controls of a form.
pub const MAX_FORM_ID_SCAN: usize = 200_000;

/// The first element in tree order with `id`, in the tree of `near`.
pub fn find_by_id(doc: &Document, near: NodeId, id: &str) -> Option<NodeId> {
    let root = doc.tree_root(near);
    if doc.element(root).is_some_and(|e| e.id() == Some(id)) {
        return Some(root);
    }
    doc.element_by_id(root, id)
}

/// The form owner of `node` (HTML §4.10.18.3): for a form-associated element (`button`,
/// `fieldset`, `input`, `select`, `textarea`) with a `form` attribute, the `form` element of the
/// same tree whose `id` is that value (none if there is no such form, even when the element is
/// inside another form); otherwise the nearest `form` ancestor, within [`MAX_ANCESTOR_STEPS`].
///
/// The parser's "form element pointer" is not recorded in the DOM. It only matters for controls
/// that end up outside their form's subtree through misnested markup (a form in a table); and
/// the parser never nests forms, so the nearest ancestor is the owner. For nested forms built
/// with DOM edits the nearest ancestor wins (the spec would use the one at insertion time).
pub fn form_owner(doc: &Document, node: NodeId) -> Option<NodeId> {
    if let Some(d) = doc.element(node)
        && (is_form_associated(d) || doc.is_associated(node))
        && let Some(id) = d.attr("form")
    {
        return find_by_id(doc, node, id)
            .filter(|&n| doc.is_html_element(n) && doc.is_element(n, "form"));
    }
    std::iter::successors(doc.dom_parent(node), |&a| doc.dom_parent(a))
        .take(MAX_ANCESTOR_STEPS)
        .find(|&a| doc.element(a).is_some_and(|e| html(e) && e.name == "form"))
}

fn has_attr(d: &ElementData, name: &str) -> bool {
    d.attr(name).is_some()
}

/// `:disabled` (HTML §4.16.3): a `button`, `input`, `select`, `textarea`, `fieldset`,
/// `optgroup` or `option` that has `disabled` (an `option` also when its `optgroup` has it), or
/// a form control inside a disabled `fieldset` unless it is inside that fieldset's first
/// `legend` child.
pub fn is_disabled(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if !html(d) {
        return false;
    }
    match d.name.as_str() {
        _ if doc.is_associated(node) => has_attr(d, "disabled") || in_disabled_fieldset(doc, node),
        "button" | "input" | "select" | "textarea" | "fieldset" => {
            has_attr(d, "disabled") || in_disabled_fieldset(doc, node)
        }
        "optgroup" => has_attr(d, "disabled"),
        "option" => {
            has_attr(d, "disabled")
                || doc
                    .node(node)
                    .parent()
                    .and_then(|p| doc.element(p))
                    .is_some_and(|p| html(p) && p.name == "optgroup" && has_attr(p, "disabled"))
        }
        _ => false,
    }
}

fn in_disabled_fieldset(doc: &Document, node: NodeId) -> bool {
    let mut child = node;
    let up = std::iter::successors(doc.dom_parent(node), |&a| doc.dom_parent(a));
    for a in up.take(MAX_ANCESTOR_STEPS) {
        if let Some(e) = doc.element(a)
            && html(e)
            && e.name == "fieldset"
            && has_attr(e, "disabled")
        {
            let first_legend = doc.children(a).find(|&c| {
                doc.element(c)
                    .is_some_and(|l| html(l) && l.name == "legend")
            });
            if first_legend != Some(child) {
                return true;
            }
        }
        child = a;
    }
    false
}

/// `:enabled`: a form control that [`is_disabled`] is false for.
pub fn is_enabled(doc: &Document, node: NodeId) -> bool {
    doc.element(node).is_some_and(|d| {
        html(d)
            && matches!(
                d.name.as_str(),
                "button" | "input" | "select" | "textarea" | "fieldset" | "optgroup" | "option"
            )
    }) && !is_disabled(doc, node)
}

/// The `option` elements of `select`: its option children and those of its `optgroup`
/// children, in tree order, at most [`MAX_SCAN_NODES`] nodes inspected.
pub fn options(doc: &Document, select: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut budget = MAX_SCAN_NODES;
    let is = |n: NodeId, name: &str| doc.element(n).is_some_and(|e| html(e) && e.name == name);
    for c in doc.children(select) {
        if budget == 0 {
            break;
        }
        budget -= 1;
        if is(c, "option") {
            out.push(c);
        } else if is(c, "optgroup") {
            for o in doc.children(c) {
                if budget == 0 {
                    break;
                }
                budget -= 1;
                if is(o, "option") {
                    out.push(o);
                }
            }
        }
    }
    out
}

/// The largest display size of a list box (rows shown); larger `size` values are clamped.
pub const MAX_SELECT_ROWS: u32 = 1000;
/// Characters of option labels painted in one list box; later options are not painted.
pub const MAX_LIST_BOX_CHARS: usize = 64 * 1024;

/// A list box (`multiple`, or `size` above 1) rather than a drop-down.
pub fn select_is_list_box(d: &ElementData) -> bool {
    has_attr(d, "multiple")
        || d.attr("size")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .is_some_and(|n| n > 1)
}

/// The display size of a `select` in rows (HTML §4.10.7): a positive `size` attribute, else 4
/// with `multiple`, else 1, clamped to [`MAX_SELECT_ROWS`].
pub fn select_display_size(d: &ElementData) -> u32 {
    let size = d
        .attr("size")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&n| n > 0);
    size.unwrap_or(if has_attr(d, "multiple") { 4 } else { 1 })
        .min(MAX_SELECT_ROWS)
}

/// One row a list box paints: a non-selectable `optgroup` label or an `option` with its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListBoxRow {
    /// The label row of a shown `optgroup` (its `label` attribute, whitespace collapsed).
    Group { group: NodeId, text: String },
    /// An `option` row with its label and selectedness.
    Option {
        option: NodeId,
        text: String,
        selected: bool,
    },
}

/// The rows a list box `select` paints, in tree order: every shown `optgroup`'s label
/// (HTML §4.10.10, when its `label` is present and non-empty) followed by the `option`s of the
/// select and of its groups, each with its label ([`option_label`]) and whether it is selected
/// ([`selected_options`]). Empty for a drop-down and for any other node. The scan visits at
/// most [`MAX_SCAN_NODES`] nodes and returns at most [`MAX_LIST_BOX_CHARS`] characters of
/// option and group labels; later rows are not returned.
pub fn list_box_rows(doc: &Document, select: NodeId) -> Vec<ListBoxRow> {
    let Some(d) = doc.element(select) else {
        return Vec::new();
    };
    if !html(d) || d.name != "select" || !select_is_list_box(d) {
        return Vec::new();
    }
    let chosen = selected_options(doc, select);
    let is = |n: NodeId, name: &str| doc.element(n).is_some_and(|e| html(e) && e.name == name);
    let mut chars = 0usize;
    let mut rows = Vec::new();
    let mut budget = MAX_SCAN_NODES;
    // Adds `row` unless its label would pass the total label cap; false means the cap is
    // reached and the scan stops.
    let mut push = |rows: &mut Vec<ListBoxRow>, row: ListBoxRow| {
        let len = match &row {
            ListBoxRow::Group { text, .. } | ListBoxRow::Option { text, .. } => {
                text.chars().count()
            }
        };
        if !rows.is_empty() && chars + len > MAX_LIST_BOX_CHARS {
            return false;
        }
        chars += len;
        rows.push(row);
        true
    };
    'rows: for c in doc.children(select) {
        if budget == 0 {
            break;
        }
        budget -= 1;
        if is(c, "option") {
            let row = ListBoxRow::Option {
                option: c,
                text: option_label(doc, c),
                selected: chosen.contains(&c),
            };
            if !push(&mut rows, row) {
                break 'rows;
            }
        } else if is(c, "optgroup") {
            let text = optgroup_label(doc, c);
            if !text.is_empty() && !push(&mut rows, ListBoxRow::Group { group: c, text }) {
                break 'rows;
            }
            for o in doc.children(c) {
                if budget == 0 {
                    break;
                }
                budget -= 1;
                if is(o, "option") {
                    let row = ListBoxRow::Option {
                        option: o,
                        text: option_label(doc, o),
                        selected: chosen.contains(&o),
                    };
                    if !push(&mut rows, row) {
                        break 'rows;
                    }
                }
            }
            if budget == 0 {
                break 'rows;
            }
        }
    }
    rows
}

/// The selected options of `select` (HTML §4.10.7 "selectedness setting algorithm"): for a
/// drop-down the last option with `selected`, or else the first option that is not disabled;
/// for a single-selection list box the last option with `selected` (no implicit first
/// selection); for a `multiple` list box every option with `selected`.
pub fn selected_options(doc: &Document, select: NodeId) -> Vec<NodeId> {
    let Some(sd) = doc.element(select) else {
        return Vec::new();
    };
    let opts = options(doc, select);
    let multiple = has_attr(sd, "multiple");
    if let Some(chosen) = doc.form.selected.get(&select) {
        let mut live: Vec<_> = opts
            .iter()
            .copied()
            .filter(|o| chosen.contains(o))
            .collect();
        if !multiple {
            live.truncate(1);
        }
        if chosen.is_empty() || !live.is_empty() {
            return live;
        }
    }
    let marked = |o: &NodeId| {
        doc.form
            .detached_options
            .get(o)
            .copied()
            .unwrap_or_else(|| doc.element(*o).is_some_and(|e| has_attr(e, "selected")))
    };
    if multiple {
        return opts.into_iter().filter(marked).collect();
    }
    if let Some(&last) = opts.iter().rev().find(|o| marked(o)) {
        return vec![last];
    }
    if select_is_list_box(sd) {
        return Vec::new();
    }
    opts.into_iter()
        .find(|&o| !is_disabled(doc, o))
        .into_iter()
        .collect()
}

/// The `select` that owns `option` (its parent, or its `optgroup`'s parent).
pub fn select_of(doc: &Document, option: NodeId) -> Option<NodeId> {
    let p = doc.node(option).parent()?;
    let pe = doc.element(p)?;
    if html(pe) && pe.name == "select" {
        return Some(p);
    }
    if html(pe) && pe.name == "optgroup" {
        let g = doc.node(p).parent()?;
        return doc
            .element(g)
            .filter(|e| html(e) && e.name == "select")
            .map(|_| g);
    }
    None
}

/// Whether `option` is selected.
pub fn option_is_selected(doc: &Document, option: NodeId) -> bool {
    match select_of(doc, option) {
        Some(s) => selected_options(doc, s).contains(&option),
        None => doc
            .form
            .detached_options
            .get(&option)
            .copied()
            .unwrap_or_else(|| doc.element(option).is_some_and(|e| has_attr(e, "selected"))),
    }
}

/// `:checked`: a checkbox or radio input with `checked`, or a selected `option`.
pub fn is_checked(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if !html(d) {
        return false;
    }
    match d.name.as_str() {
        "input" => {
            matches!(input_type(d), Some(InputType::Checkbox | InputType::Radio))
                && checkedness(doc, node)
        }
        "option" => option_is_selected(doc, node),
        _ => false,
    }
}

/// `:default`: a checkbox or radio with `checked`, an option with `selected`, or the default
/// button of a form (its first submit button in tree order).
pub fn is_default(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if !html(d) {
        return false;
    }
    match d.name.as_str() {
        "input" | "button" if is_submit_button(d) => {
            let Some(form) = form_owner(doc, node) else {
                return false;
            };
            doc.descendants(form).take(MAX_SCAN_NODES).find(|&n| {
                doc.element(n)
                    .is_some_and(|e| html(e) && is_submit_button(e))
                    && form_owner(doc, n) == Some(form)
            }) == Some(node)
        }
        "input" => {
            matches!(input_type(d), Some(InputType::Checkbox | InputType::Radio))
                && has_attr(d, "checked")
        }
        "option" => has_attr(d, "selected"),
        _ => false,
    }
}

/// A submit button: `input type=submit` or `type=image`, or a `button` whose type is not `button` / `reset`.
pub fn is_submit_button(d: &ElementData) -> bool {
    match d.name.as_str() {
        "input" => matches!(input_type(d), Some(InputType::Submit | InputType::Image)),
        "button" => {
            let t = d.attr("type").unwrap_or("").trim();
            d.attr("commandfor").is_none()
                && !(t.eq_ignore_ascii_case("button") || t.eq_ignore_ascii_case("reset"))
        }
        _ => false,
    }
}

/// `:indeterminate`: a checkbox whose `indeterminate` a script set, a radio button whose group has
/// no checked member, or a `progress` without a usable `value` ([`progress_fraction`]). The group
/// is the radios with the same non-empty `name` under the same form (or the same tree root); a
/// radio without a name is a group of its own.
pub fn is_indeterminate(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if !html(d) {
        return false;
    }
    if d.name == "progress" {
        return progress_fraction(doc, node).is_none();
    }
    if input_type(d) == Some(InputType::Checkbox) {
        return doc.input_indeterminate(node);
    }
    if input_type(d) != Some(InputType::Radio) || checkedness(doc, node) {
        return false;
    }
    !radio_group(doc, node)
        .into_iter()
        .any(|n| checkedness(doc, n))
}

/// The text of a `textarea` (its child text, the initial value): CRLF and CR become LF, at
/// most [`MAX_CONTROL_CHARS`] characters.
pub fn textarea_value(doc: &Document, node: NodeId) -> String {
    if let Some(v) = doc.form.values.get(&node) {
        return v.clone();
    }
    let mut out = String::new();
    let mut n = 0;
    'all: for c in doc.children(node).take(MAX_SCAN_NODES) {
        if let NodeData::Text(t) = doc.data(c) {
            let mut prev_cr = false;
            for ch in t.chars() {
                if n >= MAX_CONTROL_CHARS {
                    break 'all;
                }
                match ch {
                    '\r' => {
                        out.push('\n');
                        prev_cr = true;
                    }
                    '\n' if prev_cr => {
                        prev_cr = false;
                        continue;
                    }
                    c => {
                        out.push(c);
                        prev_cr = false;
                    }
                }
                n += 1;
            }
        }
    }
    out
}

/// The initial value of a text field `d` (its `value` attribute) after the value sanitization
/// algorithm (HTML §4.10.5.1): line breaks removed; `email` and `url` also trimmed; `number`
/// is empty unless it parses as a finite number.
pub fn input_value(d: &ElementData, ty: InputType) -> String {
    let t = d.attr("type").unwrap_or("").to_ascii_lowercase();
    let raw = d.attr("value").unwrap_or("");
    if crate::numeric::temporal(&t) {
        return crate::numeric::sanitize(&t, raw);
    }
    sanitize_input_value(raw, ty)
}

/// Apply the same text field sanitization to the initial value and script assignments. The other
/// types keep the value as it is: a hidden field can hold a whole document.
pub fn sanitize_input_value(raw: &str, ty: InputType) -> String {
    if !ty.is_text_field() {
        return raw.to_owned();
    }
    let mut s: String = raw
        .chars()
        .filter(|&c| c != '\n' && c != '\r')
        .take(MAX_CONTROL_CHARS)
        .collect();
    match ty {
        InputType::Email | InputType::Url => {
            s = s.trim_matches(|c: char| c.is_ascii_whitespace()).to_owned();
        }
        InputType::Number if crate::numeric::parse("number", raw).is_none() => s.clear(),
        _ => {}
    }
    s
}

// ---- range, color, progress and meter ----

/// Parses a floating-point number (HTML §2.3.4.3 "valid floating-point number", leading and
/// trailing ASCII white space allowed): an optional `-`, digits with an optional fraction (`.5`
/// is valid, `5.` and `+5` are not) and an optional exponent. `None` for anything else and for a
/// value that is not finite. Unlike the HTML "rules for parsing", a number followed by junk is an
/// error here.
pub fn parse_float(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
    let b = t.as_bytes();
    if b.is_empty() || b.len() > 400 {
        return None;
    }
    let mut i = usize::from(b[0] == b'-');
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    let int = digits(&mut i);
    let mut frac = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac = digits(&mut i);
        if frac == 0 {
            return None;
        }
    }
    if int + frac == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'-' | b'+')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A number as the shortest text that reads back as the same value at 9 decimals (`50`, `0.3`).
pub fn format_number(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let v = if v.abs() < 1e15 {
        (v * 1e9).round() / 1e9
    } else {
        v
    };
    if v == 0.0 {
        "0".to_owned()
    } else {
        format!("{v}")
    }
}

/// The attributes that shape a `range` input (HTML §4.10.5.1.13): `min` (default 0), `max`
/// (default 100, never below `min`) and `step` (default 1; `None` for `any`; a missing, invalid
/// or non-positive value is 1).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RangeParams {
    pub min: f64,
    pub max: f64,
    pub step: Option<f64>,
}

/// The [`RangeParams`] of `d`.
pub fn range_params(d: &ElementData) -> RangeParams {
    let min = d.attr("min").and_then(parse_float).unwrap_or(0.0);
    let max = d
        .attr("max")
        .and_then(parse_float)
        .unwrap_or(100.0)
        .max(min);
    let step = match d
        .attr("step")
        .map(|s| s.trim_matches(|c: char| c.is_ascii_whitespace()))
    {
        Some(s) if s.eq_ignore_ascii_case("any") => None,
        Some(s) => Some(parse_float(s).filter(|&v| v > 0.0).unwrap_or(1.0)),
        None => Some(1.0),
    };
    RangeParams { min, max, step }
}

impl RangeParams {
    /// The default value: the midpoint of `min` and `max`.
    pub fn default_value(&self) -> f64 {
        self.min / 2.0 + self.max / 2.0
    }

    /// `v` clamped to `min..=max` and, unless the step is `any`, moved to the nearest value
    /// `min + n * step` that is not above `max` (a tie goes up). There is no loop: `n` comes
    /// from `f64` arithmetic.
    pub fn sanitize(&self, v: f64) -> f64 {
        let v = if v.is_finite() {
            v
        } else {
            self.default_value()
        };
        let v = v.clamp(self.min, self.max);
        let Some(step) = self.step else {
            return v;
        };
        let top = ((self.max - self.min) / step + 1e-9).floor();
        let n = ((v - self.min) / step + 0.5)
            .floor()
            .clamp(0.0, top.max(0.0));
        let out = self.min + n * step;
        if out.is_finite() {
            out.min(self.max)
        } else {
            self.min
        }
    }

    /// The position of `v` between `min` and `max`, 0 to 1 (0 when they are equal).
    pub fn fraction(&self, v: f64) -> f64 {
        let span = self.max - self.min;
        if span > 0.0 && span.is_finite() {
            ((v - self.min) / span).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// The value of a `range` input with the attributes `d` for the raw text `raw` (`None` or text
/// that is not a number: the default value), sanitized (see [`RangeParams::sanitize`]).
pub fn sanitize_range(d: &ElementData, raw: Option<&str>) -> f64 {
    let p = range_params(d);
    let n = raw
        .and_then(parse_float)
        .unwrap_or_else(|| p.default_value());
    if let Some(step) = p.step
        && d.attr("min").and_then(parse_float).is_none()
        && let Some(base) = d.attr("value").and_then(parse_float)
    {
        let first = base + ((p.min - base) / step).ceil() * step;
        if first.is_finite() && first >= p.min && first <= p.max {
            return RangeParams { min: first, ..p }.sanitize(n);
        }
    }
    p.sanitize(n)
}

/// The current value of the `range` input `node`: the edited value, else its `value`
/// attribute, sanitized. `None` for any other node.
pub fn range_value(doc: &Document, node: NodeId) -> Option<f64> {
    let d = doc.element(node)?;
    (input_type(d) == Some(InputType::Range)).then(|| {
        let raw = doc
            .form
            .values
            .get(&node)
            .map(String::as_str)
            .or_else(|| d.attr("value"));
        sanitize_range(d, raw)
    })
}

/// The value of an `input type=color` `d` after sanitization: its `value` as `#rrggbb` in
/// lowercase when that is a valid simple colour (`#` and six hex digits), else `#000000`.
pub fn color_value(d: &ElementData) -> String {
    sanitize_color(d.attr("value").unwrap_or(""))
}

fn sanitize_color(v: &str) -> String {
    let b = v.as_bytes();
    if b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit) {
        v.to_ascii_lowercase()
    } else {
        "#000000".to_owned()
    }
}

/// The red, green and blue of [`color_value`].
pub fn color_rgb(d: &ElementData) -> [u8; 3] {
    rgb(&color_value(d))
}

/// The swatch reflects edits to the live value until a form reset.
pub fn current_color_rgb(doc: &Document, node: NodeId) -> Option<[u8; 3]> {
    let d = doc.element(node)?;
    (input_type(d) == Some(InputType::Color)).then(|| rgb(&current_color(doc, node, d)))
}

fn current_color(doc: &Document, node: NodeId, d: &ElementData) -> String {
    doc.form
        .values
        .get(&node)
        .map_or_else(|| color_value(d), |v| sanitize_color(v))
}

fn rgb(v: &str) -> [u8; 3] {
    let c = |i: usize| u8::from_str_radix(&v[i..i + 2], 16).unwrap_or(0);
    [c(1), c(3), c(5)]
}

/// The value of a `range` or `color` input as submitted and read by `View::form_value`: the
/// sanitized number as text, or `#rrggbb`. `None` for any other node.
pub fn control_value(doc: &Document, node: NodeId) -> Option<String> {
    let d = doc.element(node)?;
    match input_type(d)? {
        InputType::Range => range_value(doc, node).map(format_number),
        InputType::Color => Some(current_color(doc, node, d)),
        _ => None,
    }
}

/// The state of a `progress` element: `Some(fraction)` (0 to 1) when it is determinate, `None`
/// when it is indeterminate (HTML §4.10.13). `max` is the attribute when it is a number above 0,
/// else 1; `value` must be a number (a negative one is 0, one above `max` is `max`); without a
/// usable `value` the bar is indeterminate.
pub fn progress_fraction(doc: &Document, node: NodeId) -> Option<f64> {
    let d = doc.element(node)?;
    let max = d
        .attr("max")
        .and_then(parse_float)
        .filter(|&m| m > 0.0)
        .unwrap_or(1.0);
    let v = d.attr("value").and_then(parse_float)?;
    Some((v.max(0.0).min(max) / max).clamp(0.0, 1.0))
}

/// Which region of a `meter` the value is in, compared with the optimum (HTML §4.10.14).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MeterRegion {
    Optimum,
    Suboptimal,
    EvenLessGood,
}

/// What a `meter` shows: the position of the value (0 to 1) and its region.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MeterState {
    pub fraction: f64,
    pub region: MeterRegion,
}

/// The state of a meter from its (optional, parsed) attributes, with the clamping rules of HTML
/// §4.10.14: `min` 0, `max` 1 (not below `min`), `value` 0 clamped to `min..=max`, `low` =
/// `min`, `high` = `max` (both clamped to `min..=max`, `high` not below `low`), `optimum` =
/// the midpoint (clamped). The low region is below `low`, the high region above `high`; a value in
/// the optimum's region is optimum, one in an adjacent region suboptimal and one two regions
/// away even less good.
pub fn meter_state_of(
    value: Option<f64>,
    min: Option<f64>,
    max: Option<f64>,
    low: Option<f64>,
    high: Option<f64>,
    optimum: Option<f64>,
) -> MeterState {
    let min = min.unwrap_or(0.0);
    let max = max.unwrap_or(1.0).max(min);
    let value = value.unwrap_or(0.0).clamp(min, max);
    let low = low.unwrap_or(min).clamp(min, max);
    let high = high.unwrap_or(max).clamp(min, max).max(low);
    let optimum = optimum.unwrap_or(min / 2.0 + max / 2.0).clamp(min, max);
    // 0: below `low`, 1: between, 2: above `high`.
    let zone = |x: f64| {
        if x < low {
            0i32
        } else if x > high {
            2
        } else {
            1
        }
    };
    let region = match (zone(optimum) - zone(value)).abs() {
        0 => MeterRegion::Optimum,
        1 => MeterRegion::Suboptimal,
        _ => MeterRegion::EvenLessGood,
    };
    let span = max - min;
    let fraction = if span > 0.0 && span.is_finite() {
        ((value - min) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    MeterState { fraction, region }
}

/// The [`MeterState`] of the `meter` element `node`; `None` for any other node.
pub fn meter_state(doc: &Document, node: NodeId) -> Option<MeterState> {
    let d = doc.element(node)?;
    if !html(d) || d.name != "meter" {
        return None;
    }
    let num = |n: &str| d.attr(n).and_then(parse_float);
    Some(meter_state_of(
        num("value"),
        num("min"),
        num("max"),
        num("low"),
        num("high"),
        num("optimum"),
    ))
}

/// What an `input type=file` shows: the button label and the "nothing chosen" text (there is no
/// file picker, so a file is never chosen).
pub const FILE_INPUT_TEXT: &str = "No file chosen";

/// The text on the button of `<input type=file>`, for one file and for several.
pub const FILE_BUTTON_TEXT: [&str; 2] = ["Choose File", "Choose Files"];

/// What a control paints inside itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlText {
    pub text: String,
    /// The text is a placeholder (drawn grey).
    pub placeholder: bool,
}

/// The text a control shows, or `None` for an element that shows no generated text (a
/// `button` lays out its children; checkbox, radio and hidden inputs draw no text).
/// - Text fields: the value (a password as U+2022 bullets), else the `placeholder`.
/// - Date and time inputs: their fields, filled or not.
/// - `input type=submit|reset|button`: the `value`, else "Submit" / "Reset" / "".
/// - `textarea`: its text, else the `placeholder`.
/// - `select`: the label of the first selected option (empty for a list box without a
///   selection); a list box paints its options as rows instead (see [`list_box_rows`]).
pub fn control_text(doc: &Document, node: NodeId) -> Option<ControlText> {
    let d = doc.element(node)?;
    if !html(d) {
        return None;
    }
    let shown = |text: String| ControlText {
        text,
        placeholder: false,
    };
    let placeholder = |d: &ElementData| ControlText {
        text: d
            .attr("placeholder")
            .unwrap_or("")
            .chars()
            .filter(|&c| c != '\r')
            .take(MAX_LABEL_CHARS)
            .collect(),
        placeholder: true,
    };
    match d.name.as_str() {
        "input" => {
            let ty = input_type(d)?;
            if let Some(f) = date_fields(doc, node) {
                return Some(shown(f.pieces().into_iter().map(|p| p.text).collect()));
            }
            if ty.is_text_field() {
                let v = current_text(doc, node);
                if v.is_empty() {
                    let mut p = placeholder(d);
                    p.text.retain(|c| c != '\n');
                    return Some(p);
                }
                return Some(shown(if ty == InputType::Password {
                    v.chars().map(|_| '\u{2022}').collect()
                } else {
                    v
                }));
            }
            if ty.is_push_button() {
                return Some(shown(if let Some(v) = d.attr("value") {
                    v.chars()
                        .filter(|&c| c != '\n' && c != '\r')
                        .take(MAX_LABEL_CHARS)
                        .collect()
                } else {
                    match ty {
                        InputType::Submit => "Submit".to_owned(),
                        InputType::Reset => "Reset".to_owned(),
                        _ => String::new(),
                    }
                }));
            }
            if ty == InputType::File {
                return Some(shown(FILE_INPUT_TEXT.to_owned()));
            }
            None
        }
        "textarea" => {
            let v = textarea_value(doc, node);
            Some(if v.is_empty() {
                placeholder(d)
            } else {
                shown(v)
            })
        }
        "select" => {
            let label = selected_options(doc, node)
                .first()
                .map(|&o| option_label(doc, o))
                .unwrap_or_default();
            Some(shown(label))
        }
        _ => None,
    }
}

/// The label of an `option` (HTML §4.10.10): `label` if present and non-empty, else its text
/// with white space stripped and collapsed. At most [`MAX_LABEL_CHARS`] characters.
pub fn option_label(doc: &Document, option: NodeId) -> String {
    let Some(d) = doc.element(option) else {
        return String::new();
    };
    let raw: String = match d.attr("label") {
        Some(l) if !l.is_empty() => l.chars().take(MAX_LABEL_CHARS).collect(),
        _ => {
            let mut s = String::new();
            for n in doc.descendants(option).take(MAX_SCAN_NODES) {
                if let NodeData::Text(t) = doc.data(n) {
                    s.extend(t.chars().take(MAX_LABEL_CHARS));
                    if s.len() >= MAX_LABEL_CHARS {
                        break;
                    }
                }
            }
            s
        }
    };
    collapse_label(&raw)
}

/// The label of an `optgroup` (HTML §4.10.10): its `label` attribute with white space
/// collapsed, or empty when absent or empty. At most [`MAX_LABEL_CHARS`] characters.
fn optgroup_label(doc: &Document, group: NodeId) -> String {
    let Some(d) = doc.element(group) else {
        return String::new();
    };
    let Some(label) = d.attr("label").filter(|l| !l.is_empty()) else {
        return String::new();
    };
    let raw: String = label.chars().take(MAX_LABEL_CHARS).collect();
    collapse_label(&raw)
}

/// Runs of non-whitespace joined by one space, at most [`MAX_LABEL_CHARS`] characters.
fn collapse_label(raw: &str) -> String {
    let mut out = String::new();
    for w in raw.split(|c: char| c.is_ascii_whitespace()) {
        if w.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out.chars().take(MAX_LABEL_CHARS).collect()
}

/// `:placeholder-shown`: a text field or `textarea` with a non-empty `placeholder` and an
/// empty value.
pub fn is_placeholder_shown(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if !html(d) || d.attr("placeholder").is_none_or(str::is_empty) {
        return false;
    }
    match d.name.as_str() {
        "input" => {
            input_type(d).is_some_and(|t| t.is_text_field()) && current_text(doc, node).is_empty()
        }
        "textarea" => textarea_value(doc, node).is_empty(),
        _ => false,
    }
}

/// Whether the keyboard types into `node` when it has the focus: a text field, a `textarea`, a
/// drop-down list or an editing host. It shows its focus however it got it.
pub fn takes_text(doc: &Document, node: NodeId) -> bool {
    text_control(doc, node).is_some()
        || (doc.element(node)).is_some_and(|d| html(d) && d.name == "select")
        || is_read_write(doc, node)
}

/// `:read-write`: a text field or `textarea` that is neither `readonly` nor disabled, or an
/// element in an editing host (the nearest `contenteditable` ancestor-or-self with a valid
/// value: `""`, `true` or `plaintext-only` edit, `false` does not).
pub fn is_read_write(doc: &Document, node: NodeId) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if !html(d) {
        return false;
    }
    let field = match d.name.as_str() {
        "input" => input_type(d).is_some_and(InputType::is_text_field),
        "textarea" => true,
        _ => false,
    };
    if field {
        return !has_attr(d, "readonly") && !is_disabled(doc, node);
    }
    std::iter::once(node)
        .chain(doc.ancestors(node).take(MAX_ANCESTOR_STEPS))
        .filter_map(|n| doc.element(n))
        .find_map(|e| {
            let v = e.attr("contenteditable")?.trim();
            if v.is_empty()
                || v.eq_ignore_ascii_case("true")
                || v.eq_ignore_ascii_case("plaintext-only")
            {
                Some(true)
            } else if v.eq_ignore_ascii_case("false") {
                Some(false)
            } else {
                None
            }
        })
        .unwrap_or(doc.design_mode)
}

/// `:required` (`required == true`) or `:optional` (`false`): the `required` attribute applies
/// to `select`, `textarea` and the `input` types that support it.
pub fn matches_required(doc: &Document, node: NodeId, required: bool) -> bool {
    let Some(d) = doc.element(node) else {
        return false;
    };
    if !html(d) {
        return false;
    }
    let applies = match d.name.as_str() {
        "input" => input_type(d).is_some_and(InputType::supports_required),
        "select" | "textarea" => true,
        _ => false,
    };
    applies && has_attr(d, "required") == required
}

// ---- submission and reset ----

/// Most controls a form submits or resets.
pub const MAX_FORM_CONTROLS: usize = 10_000;

/// The value of an `option` (HTML §4.10.10): its `value` attribute, else its text with white
/// space stripped and collapsed (not its `label`).
pub fn option_value(doc: &Document, option: NodeId) -> String {
    if let Some(v) = doc.element(option).and_then(|e| e.attr("value")) {
        return v.chars().take(MAX_CONTROL_CHARS).collect();
    }
    let mut raw = String::new();
    for n in doc.descendants(option).take(MAX_SCAN_NODES) {
        if let NodeData::Text(t) = doc.data(n) {
            raw.extend(t.chars().take(MAX_CONTROL_CHARS));
            if raw.len() >= MAX_CONTROL_CHARS {
                break;
            }
        }
    }
    let mut out = String::new();
    for w in raw.split(|c: char| c.is_ascii_whitespace()) {
        if w.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out.chars().take(MAX_CONTROL_CHARS).collect()
}

/// The `button`, `input`, `select` and `textarea` elements owned by `form` ([`form_owner`]), in
/// tree order, template contents excluded, at most [`MAX_FORM_CONTROLS`] plus one (the extra one
/// tells the caller that there are more).
pub fn form_controls(doc: &Document, form: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    for n in doc
        .tree_descendants(doc.tree_root(form))
        .take(MAX_FORM_ID_SCAN)
    {
        let Some(d) = doc.element(n) else { continue };
        if !html(d)
            || !(matches!(
                d.name.as_str(),
                "button" | "input" | "select" | "textarea" | "fieldset" | "object" | "output"
            ) || doc.is_associated(n))
            || doc.in_template_contents(n)
            || form_owner(doc, n) != Some(form)
        {
            continue;
        }
        if out.len() > MAX_FORM_CONTROLS {
            break;
        }
        out.push(n);
    }
    out
}

impl Document {
    /// Resets the user state of the form control `node` (its value, checkedness or selected
    /// option, caret and undo history) to what its content attributes say, as the form reset
    /// algorithm does (HTML §4.10.18.4). A change is logged like the writes of `set_control_*`.
    pub fn reset_control(&mut self, node: NodeId) {
        self.set_files_selected(node, false);
        self.mark_interaction(node, false);
        self.reset_reaction(node);
        self.form.carets.remove(&node);
        self.form.anchors.remove(&node);
        self.form.history.remove(&node);
        let fields = self.form.fields.remove(&node).is_some();
        if self.form.values.remove(&node).is_some() || fields {
            self.record(Mutation::Attribute {
                node,
                name: "value".to_owned(),
            });
        }
        if self.form.checked.remove(&node).is_some() {
            self.record(Mutation::Attribute {
                node,
                name: "checked".to_owned(),
            });
        }
        self.commit_text_edit(node);
        if self.is_element(node, "select") && !self.form.detached_options.is_empty() {
            for option in options(self, node) {
                self.form.detached_options.remove(&option);
            }
        }
        self.form.select_anchor.remove(&node);
        self.form.select_cursor.remove(&node);
        if let Some(chosen) = self.form.selected.remove(&node) {
            let now = selected_options(self, node);
            for o in now.into_iter().chain(chosen) {
                self.record(Mutation::Attribute {
                    node: o,
                    name: "selected".to_owned(),
                });
            }
        }
    }

    /// Resets every control owned by `form`; returns how many were visited.
    pub fn reset_form(&mut self, form: NodeId) -> usize {
        let controls = form_controls(self, form);
        for &c in &controls {
            self.reset_control(c);
        }
        controls.len()
    }
}

/// Why [`entry_list`] gave up.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EntryListError {
    /// More than [`MAX_FORM_CONTROLS`] entries.
    TooManyEntries,
    /// More than the byte limit given by the caller (names and values together, before encoding).
    TooLarge,
}

/// The text direction a text control submits in its `dirname` entry (HTML §4.10.19.2).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TextDirection {
    Ltr,
    Rtl,
}

impl TextDirection {
    /// `"ltr"` or `"rtl"`, the two values a `dirname` entry carries.
    pub fn as_str(self) -> &'static str {
        match self {
            TextDirection::Ltr => "ltr",
            TextDirection::Rtl => "rtl",
        }
    }
}

/// The direction `dirname` uses for `node` from its `dir` attributes when no computed direction
/// is at hand: the nearest `ltr` or `rtl` `dir` attribute at or above `node` through the flat
/// tree, `ltr` without one (HTML §3.2.6.4, without `dir=auto`'s content scan; the view uses
/// the computed direction, which knows the styles). A phone number input without a `dir`
/// attribute is `ltr`.
pub fn html_direction(doc: &Document, node: NodeId) -> TextDirection {
    let mut cur = Some(node);
    for _ in 0..MAX_ANCESTOR_STEPS {
        let Some(n) = cur else { break };
        if let Some(d) = doc.element(n)
            && d.namespace == Namespace::Html
        {
            match d.attr("dir") {
                Some(v) if v.eq_ignore_ascii_case("rtl") => return TextDirection::Rtl,
                Some(v) if v.eq_ignore_ascii_case("ltr") => return TextDirection::Ltr,
                Some(v) if v.eq_ignore_ascii_case("auto") => return TextDirection::Ltr,
                _ => {}
            }
            if d.name == "input"
                && d.attr("type")
                    .is_some_and(|t| t.trim().eq_ignore_ascii_case("tel"))
            {
                return TextDirection::Ltr;
            }
        }
        cur = doc.flat_parent(n);
    }
    TextDirection::Ltr
}

/// The value of `node`'s `dirname` attribute when `node` takes part in direction submission
/// (HTML §4.10.19.2, §4.10.22.4): a text `input` (Text, Search, Tel, URL, Email or Password
/// state; not Number or the date and time types) or a `textarea` with a non-empty `dirname`
/// attribute.
pub fn submitted_dirname(doc: &Document, node: NodeId) -> Option<&str> {
    let d = doc.element(node)?;
    if d.namespace != Namespace::Html {
        return None;
    }
    let takes = match d.name.as_str() {
        "textarea" => true,
        "input" => input_type(d).is_some_and(|t| {
            matches!(
                t,
                InputType::Text
                    | InputType::Search
                    | InputType::Tel
                    | InputType::Url
                    | InputType::Email
                    | InputType::Password
            )
        }),
        _ => false,
    };
    if !takes {
        return None;
    }
    d.attr("dirname").filter(|v| !v.is_empty())
}

/// Replaces every CR not followed by LF, and every LF not preceded by CR, by CRLF.
fn normalize_newlines(s: &str) -> String {
    if !s.contains(['\r', '\n']) {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            c => out.push(c),
        }
    }
    out
}

/// How a form is submitted (`method` / `formmethod`; HTML §4.10.18.6). Every unknown value is
/// `Get`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FormMethod {
    Get,
    Post,
    Dialog,
}

/// How a `POST` body is encoded (`enctype` / `formenctype`). Every unknown value is
/// `Urlencoded`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FormEnctype {
    Urlencoded,
    Multipart,
    TextPlain,
}

/// The `formmethod` of `submitter` if it has one, else the `method` of `form`.
pub fn submission_method(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> FormMethod {
    let v = submission_attr(doc, form, submitter, "formmethod", "method").unwrap_or("");
    let v = v.trim_matches(|c: char| c.is_ascii_whitespace());
    if v.eq_ignore_ascii_case("post") {
        FormMethod::Post
    } else if v.eq_ignore_ascii_case("dialog") {
        FormMethod::Dialog
    } else {
        FormMethod::Get
    }
}

/// The `formenctype` of `submitter` if it has one, else the `enctype` of `form`.
pub fn submission_enctype(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> FormEnctype {
    let v = submission_attr(doc, form, submitter, "formenctype", "enctype").unwrap_or("");
    let v = v.trim_matches(|c: char| c.is_ascii_whitespace());
    if v.eq_ignore_ascii_case("multipart/form-data") {
        FormEnctype::Multipart
    } else if v.eq_ignore_ascii_case("text/plain") {
        FormEnctype::TextPlain
    } else {
        FormEnctype::Urlencoded
    }
}

/// Whether submitting `form` with `submitter` is a `multipart/form-data` `POST`.
pub fn is_multipart_post(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> bool {
    submission_method(doc, form, submitter) == FormMethod::Post
        && submission_enctype(doc, form, submitter) == FormEnctype::Multipart
}

fn submission_attr<'a>(
    doc: &'a Document,
    form: NodeId,
    submitter: Option<NodeId>,
    over: &str,
    own: &str,
) -> Option<&'a str> {
    submitter
        .and_then(|s| doc.element(s))
        .and_then(|e| e.attr(over))
        .or_else(|| doc.element(form).and_then(|e| e.attr(own)))
}

/// One entry of [`entry_list_with_files`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A string entry (CRLF newlines).
    Text { name: String, value: String },
    /// The `input type=file` `control` with the (CRLF-normalized) `name`. The files themselves
    /// are not in the document: the caller resolves the control's selection, and a control
    /// without one stands for one empty file with an empty name (HTML §4.10.21.4).
    File { name: String, control: NodeId },
}

/// The entry list of `form` (HTML §4.10.21.4 "constructing the entry list") for a submission
/// started by `submitter` (a submit button, or `None`), as `(name, value)` pairs with CRLF
/// newlines, in tree order. Read from the current [`FormState`], so what the user typed is what
/// is submitted.
///
/// Included: controls owned by `form` that are not disabled (itself or through a disabled
/// `fieldset`), not inside a `datalist`, and have a non-empty `name`:
/// - text fields (every `input` type that is not listed below), `hidden` fields (an `input
///   type=hidden name=_charset_` submits `UTF-8`) and `textarea`s: the current text;
/// - checked checkboxes and radios: the `value` attribute, default `on`;
/// - every selected, not disabled `option` of a `select`: its value ([`option_value`]).
///   A list box contributes one entry per selected option (only one without `multiple`,
///   none when a single-selection list box has no selection);
/// - the `submitter`, if it is a `button` or `input type=submit` (value: its `value` attribute,
///   else the empty string; the localized default label is not submitted).
///
/// - `range` and `color` inputs: their sanitized value ([`range_value`] as text, [`color_value`]).
///
/// A one-line text field or `textarea` with a non-empty `dirname` attribute (and a non-empty
/// `name`, since controls without one are skipped) contributes a further entry right after its
/// own: its name is the `dirname` attribute and its value is `ltr` or `rtl` from `direction`,
/// the control's direction (HTML §4.10.19.2). It counts as an entry and its bytes against the
/// limits like any other.
///
/// Left out: other buttons, `input type=file` (only [`entry_list_with_files`], for
/// `multipart/form-data`, lists them) and `type=image` (no image buttons), and everything the
/// engine does not model. `limit` is the most bytes of names and values together.
pub fn entry_list(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
    limit: usize,
    direction: &dyn Fn(NodeId) -> TextDirection,
) -> Result<Vec<(String, String)>, EntryListError> {
    Ok(entries(doc, form, submitter, limit, false, direction)?
        .into_iter()
        .filter_map(|e| match e {
            Entry::Text { name, value } => Some((name, value)),
            Entry::File { .. } => None,
        })
        .collect())
}

/// [`entry_list`] with the `input type=file` controls in their tree-order places, as
/// [`Entry::File`] (the `multipart/form-data` entry list). The same filters and limits apply;
/// each file control counts as one entry and its name against `limit`.
pub fn entry_list_with_files(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
    limit: usize,
    direction: &dyn Fn(NodeId) -> TextDirection,
) -> Result<Vec<Entry>, EntryListError> {
    entries(doc, form, submitter, limit, true, direction)
}

fn entries(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
    limit: usize,
    files: bool,
    direction: &dyn Fn(NodeId) -> TextDirection,
) -> Result<Vec<Entry>, EntryListError> {
    let mut out: Vec<Entry> = Vec::new();
    let mut bytes = 0usize;
    let mut count = |out: &Vec<Entry>, n: &str, v: &str| {
        bytes = bytes.saturating_add(n.len()).saturating_add(v.len());
        if out.len() >= MAX_FORM_CONTROLS {
            return Err(EntryListError::TooManyEntries);
        }
        if bytes > limit {
            return Err(EntryListError::TooLarge);
        }
        Ok(())
    };
    let mut push = |out: &mut Vec<Entry>, name: &str, value: Option<&str>, file: Option<NodeId>| {
        let n = normalize_newlines(name);
        if let Some(control) = file {
            count(out, &n, "")?;
            out.push(Entry::File { name: n, control });
        } else {
            let v = normalize_newlines(value.unwrap_or(""));
            count(out, &n, &v)?;
            out.push(Entry::Text { name: n, value: v });
        }
        Ok(())
    };
    let controls = form_controls(doc, form);
    if controls.len() > MAX_FORM_CONTROLS {
        return Err(EntryListError::TooManyEntries);
    }
    for n in controls {
        let Some(d) = doc.element(n) else { continue };
        if is_disabled(doc, n)
            || doc.ancestors(n).take(MAX_ANCESTOR_STEPS).any(|a| {
                doc.element(a)
                    .is_some_and(|e| html(e) && e.name == "datalist")
            })
        {
            continue;
        }
        let name = d.attr("name").unwrap_or("");
        if let Some(items) = doc.validation.associated.get(&n) {
            for (key, value) in items {
                let key = if key.is_empty() { name } else { key };
                if !key.is_empty() {
                    push(&mut out, key, Some(value), None)?
                }
            }
            continue;
        }
        if input_type(d) == Some(InputType::Image) {
            // Where it was clicked, for which its upper left corner stands here.
            if submitter == Some(n) {
                let dot = if name.is_empty() { "" } else { "." };
                push(&mut out, &format!("{name}{dot}x"), Some("0"), None)?;
                push(&mut out, &format!("{name}{dot}y"), Some("0"), None)?;
            }
            continue;
        }
        if name.is_empty() {
            continue;
        }
        match d.name.as_str() {
            "button" => {
                if submitter == Some(n) {
                    push(&mut out, name, d.attr("value"), None)?;
                }
            }
            "select" => {
                for o in selected_options(doc, n) {
                    if !is_disabled(doc, o) {
                        push(&mut out, name, Some(&option_value(doc, o)), None)?;
                    }
                }
            }
            "textarea" => {
                push(&mut out, name, Some(&current_text(doc, n)), None)?;
                if let Some(dir) = submitted_dirname(doc, n) {
                    push(&mut out, dir, Some(direction(n).as_str()), None)?;
                }
            }
            "input" => {
                let raw_type = d.attr("type").map(str::trim);
                if raw_type.is_some_and(|t| t.eq_ignore_ascii_case("file")) {
                    if files {
                        push(&mut out, name, None, Some(n))?;
                    }
                    continue;
                }
                let Some(ty) = input_type(d) else { continue };
                match ty {
                    InputType::Checkbox | InputType::Radio => {
                        if checkedness(doc, n) {
                            let v: String = d
                                .attr("value")
                                .unwrap_or("on")
                                .chars()
                                .take(MAX_CONTROL_CHARS)
                                .collect();
                            push(&mut out, name, Some(&v), None)?;
                        }
                    }
                    InputType::Submit => {
                        if submitter == Some(n) {
                            push(&mut out, name, d.attr("value"), None)?;
                        }
                    }
                    InputType::Reset | InputType::Button | InputType::File | InputType::Image => {}
                    InputType::Range | InputType::Color => {
                        push(
                            &mut out,
                            name,
                            Some(&control_value(doc, n).unwrap_or_default()),
                            None,
                        )?;
                    }
                    InputType::Hidden => {
                        if name.eq_ignore_ascii_case("_charset_") {
                            let own = doc.element(form).and_then(|e| e.attr("accept-charset"));
                            let charset = own.map_or_else(|| doc.charset(), |_| "UTF-8");
                            push(&mut out, name, Some(charset), None)?;
                        } else {
                            push(&mut out, name, Some(&input_value(d, ty)), None)?;
                        }
                    }
                    _ => {
                        push(&mut out, name, Some(&current_text(doc, n)), None)?;
                        if let Some(dir) = submitted_dirname(doc, n) {
                            push(&mut out, dir, Some(direction(n).as_str()), None)?;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Apply the native entry-list limits and newline rules to formdata event edits.
pub fn edited_entry_list(
    mut entries: Vec<(String, String)>,
    limit: usize,
) -> Result<Vec<(String, String)>, EntryListError> {
    if entries.len() > MAX_FORM_CONTROLS {
        return Err(EntryListError::TooManyEntries);
    }
    let mut remaining = limit;
    for (name, value) in &mut entries {
        for part in [name, value] {
            if part.len() > remaining {
                return Err(EntryListError::TooLarge);
            }
            *part = normalize_newlines(part);
            remaining = remaining
                .checked_sub(part.len())
                .ok_or(EntryListError::TooLarge)?;
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Attribute;

    fn el(doc: &mut Document, parent: NodeId, name: &str, attrs: &[(&str, &str)]) -> NodeId {
        let n = doc.create_element(
            name,
            attrs.iter().map(|(k, v)| Attribute::new(*k, *v)).collect(),
        );
        doc.append_child(parent, n).unwrap();
        n
    }

    fn root() -> (Document, NodeId) {
        let doc = Document::new();
        let r = doc.root();
        (doc, r)
    }

    #[test]
    fn input_types_parse_and_unknown_is_text() {
        assert_eq!(InputType::parse(Some("CheckBox")), InputType::Checkbox);
        assert_eq!(InputType::parse(Some(" radio ")), InputType::Radio);
        assert_eq!(InputType::parse(Some("BUTTON")), InputType::Button);
        assert_eq!(InputType::parse(Some("datetime-local")), InputType::Text);
        assert_eq!(InputType::parse(Some("")), InputType::Text);
        assert_eq!(InputType::parse(None), InputType::Text);
    }

    #[test]
    fn disabled_fieldset_skips_first_legend() {
        let (mut d, r) = root();
        let fs = el(&mut d, r, "fieldset", &[("disabled", "")]);
        let lg = el(&mut d, fs, "legend", &[]);
        let in_legend = el(&mut d, lg, "input", &[]);
        let lg2 = el(&mut d, fs, "legend", &[]);
        let in_legend2 = el(&mut d, lg2, "input", &[]);
        let inner = el(&mut d, fs, "input", &[]);
        let div = el(&mut d, fs, "div", &[]);
        assert!(is_disabled(&d, fs));
        assert!(!is_disabled(&d, in_legend));
        assert!(is_disabled(&d, in_legend2));
        assert!(is_disabled(&d, inner));
        assert!(!is_disabled(&d, div));
        assert!(!is_enabled(&d, div));
        assert!(is_enabled(&d, in_legend));
    }

    #[test]
    fn select_selection_rules() {
        let (mut d, r) = root();
        let s = el(&mut d, r, "select", &[]);
        let o1 = el(&mut d, s, "option", &[("disabled", "")]);
        let o2 = el(&mut d, s, "option", &[]);
        let g = el(&mut d, s, "optgroup", &[]);
        let o3 = el(&mut d, g, "option", &[("selected", "")]);
        let o4 = el(&mut d, g, "option", &[("selected", "")]);
        assert_eq!(selected_options(&d, s), vec![o4]);
        assert!(is_checked(&d, o4) && !is_checked(&d, o3) && !is_checked(&d, o2));
        assert!(is_default(&d, o3) && is_default(&d, o4));
        assert!(is_disabled(&d, o1));
        // No `selected`: the first option that is not disabled.
        let s2 = el(&mut d, r, "select", &[]);
        let _a = el(&mut d, s2, "option", &[("disabled", "")]);
        let b = el(&mut d, s2, "option", &[]);
        assert_eq!(selected_options(&d, s2), vec![b]);
        // A list box has no implicit selection; `multiple` keeps every selected option.
        let s3 = el(&mut d, r, "select", &[("size", "3")]);
        el(&mut d, s3, "option", &[]);
        assert!(selected_options(&d, s3).is_empty());
        let s4 = el(&mut d, r, "select", &[("multiple", "")]);
        let m1 = el(&mut d, s4, "option", &[("selected", "")]);
        let m2 = el(&mut d, s4, "option", &[("selected", "")]);
        assert_eq!(selected_options(&d, s4), vec![m1, m2]);
    }

    #[test]
    fn select_display_size_defaults_and_caps() {
        let (mut d, r) = root();
        let mut size = |attrs: &[(&str, &str)]| {
            let n = el(&mut d, r, "select", attrs);
            select_display_size(d.element(n).unwrap())
        };
        assert_eq!(size(&[]), 1);
        assert_eq!(size(&[("multiple", "")]), 4);
        assert_eq!(size(&[("size", "3")]), 3);
        assert_eq!(size(&[("size", "1")]), 1);
        assert_eq!(size(&[("size", "1"), ("multiple", "")]), 1);
        // Zero, negative and garbage are ignored: 4 with `multiple`, else 1.
        assert_eq!(size(&[("size", "0"), ("multiple", "")]), 4);
        assert_eq!(size(&[("size", "0")]), 1);
        assert_eq!(size(&[("size", "-3")]), 1);
        assert_eq!(size(&[("size", "abc"), ("multiple", "")]), 4);
        assert_eq!(size(&[("size", "99999999")]), MAX_SELECT_ROWS);
    }

    #[test]
    fn list_box_rows_are_the_options_in_order() {
        let (mut d, r) = root();
        // A drop-down has no rows.
        let dd = el(&mut d, r, "select", &[]);
        el(&mut d, dd, "option", &[]);
        assert!(list_box_rows(&d, dd).is_empty());
        let s = el(&mut d, r, "select", &[("size", "3")]);
        let o1 = el(&mut d, s, "option", &[]);
        d.append_text(o1, " One  two ");
        let g = el(&mut d, s, "optgroup", &[]);
        let o2 = el(&mut d, g, "option", &[("label", "Two"), ("selected", "")]);
        let o3 = el(&mut d, g, "option", &[]);
        let rows = list_box_rows(&d, s);
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0],
            ListBoxRow::Option {
                option: o1,
                text: "One two".into(),
                selected: false,
            }
        );
        assert_eq!(
            rows[1],
            ListBoxRow::Option {
                option: o2,
                text: "Two".into(),
                selected: true,
            }
        );
        assert_eq!(
            rows[2],
            ListBoxRow::Option {
                option: o3,
                text: String::new(),
                selected: false,
            }
        );
        // A `multiple` list box has every selected option selected.
        let m = el(&mut d, r, "select", &[("multiple", "")]);
        let a = el(&mut d, m, "option", &[("selected", "")]);
        let b = el(&mut d, m, "option", &[]);
        let c = el(&mut d, m, "option", &[("selected", "")]);
        let rows: Vec<(NodeId, bool)> = list_box_rows(&d, m)
            .into_iter()
            .filter_map(|r| match r {
                ListBoxRow::Option {
                    option, selected, ..
                } => Some((option, selected)),
                ListBoxRow::Group { .. } => None,
            })
            .collect();
        assert_eq!(rows, vec![(a, true), (b, false), (c, true)]);
    }

    #[test]
    fn list_box_group_labels_lead_their_options() {
        let (mut d, r) = root();
        let s = el(&mut d, r, "select", &[("size", "4")]);
        let before = el(&mut d, s, "option", &[]);
        d.append_text(before, "Before");
        let g = el(&mut d, s, "optgroup", &[("label", "  Group \t one ")]);
        let o1 = el(&mut d, g, "option", &[]);
        d.append_text(o1, "One");
        let o2 = el(&mut d, g, "option", &[("selected", "")]);
        d.append_text(o2, "Two");
        let empty = el(&mut d, s, "optgroup", &[("label", "")]);
        let o3 = el(&mut d, empty, "option", &[]);
        d.append_text(o3, "Three");
        let no_label = el(&mut d, s, "optgroup", &[]);
        let o4 = el(&mut d, no_label, "option", &[]);
        d.append_text(o4, "Four");
        let rows = list_box_rows(&d, s);
        assert_eq!(rows.len(), 6);
        assert!(matches!(
            &rows[0],
            ListBoxRow::Option { option, text, selected: false } if *option == before && text == "Before"
        ));
        assert_eq!(
            rows[1],
            ListBoxRow::Group {
                group: g,
                text: "Group one".into(),
            }
        );
        assert_eq!(
            rows[2],
            ListBoxRow::Option {
                option: o1,
                text: "One".into(),
                selected: false,
            }
        );
        assert_eq!(
            rows[3],
            ListBoxRow::Option {
                option: o2,
                text: "Two".into(),
                selected: true,
            }
        );
        // Empty and missing labels produce no group row; their options still do.
        assert_eq!(
            rows[4],
            ListBoxRow::Option {
                option: o3,
                text: "Three".into(),
                selected: false,
            }
        );
        assert_eq!(
            rows[5],
            ListBoxRow::Option {
                option: o4,
                text: "Four".into(),
                selected: false,
            }
        );
    }

    #[test]
    fn list_box_rows_are_capped() {
        let (mut d, r) = root();
        let s = el(&mut d, r, "select", &[("size", "3")]);
        for _ in 0..(MAX_SCAN_NODES + 100) {
            el(&mut d, s, "option", &[("label", "x")]);
        }
        assert_eq!(list_box_rows(&d, s).len(), MAX_SCAN_NODES);
        // The total label text of one list box is capped.
        let s2 = el(&mut d, r, "select", &[("multiple", "")]);
        let long = "x".repeat(MAX_LABEL_CHARS);
        for _ in 0..40 {
            el(&mut d, s2, "option", &[("label", long.as_str())]);
        }
        let rows = list_box_rows(&d, s2);
        let total: usize = rows
            .iter()
            .map(|r| match r {
                ListBoxRow::Option { text, .. } | ListBoxRow::Group { text, .. } => {
                    text.chars().count()
                }
            })
            .sum();
        assert!(total <= MAX_LIST_BOX_CHARS);
        assert_eq!(rows.len(), MAX_LIST_BOX_CHARS / MAX_LABEL_CHARS);
        // Group labels count against the same caps as option labels.
        let s3 = el(&mut d, r, "select", &[("multiple", "")]);
        for _ in 0..40 {
            let g = el(&mut d, s3, "optgroup", &[("label", long.as_str())]);
            el(&mut d, g, "option", &[("label", "x")]);
        }
        let rows = list_box_rows(&d, s3);
        let total: usize = rows
            .iter()
            .map(|r| match r {
                ListBoxRow::Option { text, .. } | ListBoxRow::Group { text, .. } => {
                    text.chars().count()
                }
            })
            .sum();
        assert!(total <= MAX_LIST_BOX_CHARS);
        assert!(rows.len() < 80);
    }

    #[test]
    fn option_scan_is_bounded() {
        let (mut d, r) = root();
        let s = el(&mut d, r, "select", &[]);
        for _ in 0..(MAX_SCAN_NODES + 100) {
            el(&mut d, s, "option", &[]);
        }
        assert_eq!(options(&d, s).len(), MAX_SCAN_NODES);
    }

    #[test]
    fn option_labels() {
        let (mut d, r) = root();
        let s = el(&mut d, r, "select", &[]);
        let o = el(&mut d, s, "option", &[]);
        d.append_text(o, "  Hello \n  world ");
        assert_eq!(option_label(&d, o), "Hello world");
        let o2 = el(&mut d, s, "option", &[("label", "Short")]);
        d.append_text(o2, "Long text");
        assert_eq!(option_label(&d, o2), "Short");
        assert_eq!(control_text(&d, s).unwrap().text, "Hello world");
    }

    #[test]
    fn control_texts() {
        let (mut d, r) = root();
        let t = el(&mut d, r, "input", &[("value", "ab\ncd")]);
        assert_eq!(control_text(&d, t).unwrap().text, "abcd");
        let p = el(&mut d, r, "input", &[("placeholder", "Name")]);
        let ct = control_text(&d, p).unwrap();
        assert!(ct.placeholder && ct.text == "Name");
        let pw = el(
            &mut d,
            r,
            "input",
            &[("type", "password"), ("value", "abc")],
        );
        assert_eq!(
            control_text(&d, pw).unwrap().text,
            "\u{2022}\u{2022}\u{2022}"
        );
        let n = el(&mut d, r, "input", &[("type", "number"), ("value", "x")]);
        assert_eq!(control_text(&d, n).unwrap().text, "");
        let n2 = el(&mut d, r, "input", &[("type", "number"), ("value", "12.5")]);
        assert_eq!(control_text(&d, n2).unwrap().text, "12.5");
        let sb = el(&mut d, r, "input", &[("type", "submit")]);
        assert_eq!(control_text(&d, sb).unwrap().text, "Submit");
        let rb = el(&mut d, r, "input", &[("type", "reset"), ("value", "")]);
        assert_eq!(control_text(&d, rb).unwrap().text, "");
        let ck = el(&mut d, r, "input", &[("type", "checkbox")]);
        assert!(control_text(&d, ck).is_none());
        let btn = el(&mut d, r, "button", &[]);
        assert!(control_text(&d, btn).is_none());
        let ta = el(&mut d, r, "textarea", &[]);
        d.append_text(ta, "a\r\nb");
        assert_eq!(control_text(&d, ta).unwrap().text, "a\nb");
        let long = "x".repeat(MAX_CONTROL_CHARS * 3);
        let big = el(&mut d, r, "input", &[("value", long.as_str())]);
        assert_eq!(
            control_text(&d, big).unwrap().text.chars().count(),
            MAX_CONTROL_CHARS
        );
    }

    #[test]
    fn placeholder_shown_and_read_write() {
        let (mut d, r) = root();
        let a = el(&mut d, r, "input", &[("placeholder", "p")]);
        let b = el(&mut d, r, "input", &[("placeholder", "p"), ("value", "v")]);
        let c = el(&mut d, r, "input", &[("placeholder", ""), ("type", "text")]);
        let ro = el(&mut d, r, "input", &[("readonly", "")]);
        let cb = el(
            &mut d,
            r,
            "input",
            &[("type", "checkbox"), ("placeholder", "p")],
        );
        assert!(is_placeholder_shown(&d, a));
        assert!(!is_placeholder_shown(&d, b));
        assert!(!is_placeholder_shown(&d, c));
        assert!(!is_placeholder_shown(&d, cb));
        assert!(is_read_write(&d, a));
        assert!(!is_read_write(&d, ro));
        let ce = el(&mut d, r, "div", &[("contenteditable", "true")]);
        let inner = el(&mut d, ce, "p", &[]);
        let off = el(&mut d, ce, "p", &[("contenteditable", "false")]);
        assert!(is_read_write(&d, ce) && is_read_write(&d, inner));
        assert!(!is_read_write(&d, off));
    }

    #[test]
    fn radio_groups_and_progress() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        let a = el(&mut d, f, "input", &[("type", "radio"), ("name", "g")]);
        let b = el(&mut d, f, "input", &[("type", "radio"), ("name", "g")]);
        let other = el(&mut d, r, "input", &[("type", "radio"), ("name", "g")]);
        assert!(is_indeterminate(&d, a) && is_indeterminate(&d, b));
        d.set_attribute(b, "checked", "");
        assert!(!is_indeterminate(&d, a));
        assert!(!is_indeterminate(&d, b));
        // Outside the form: a group of its own.
        assert!(is_indeterminate(&d, other));
        let p = el(&mut d, r, "progress", &[]);
        let p2 = el(&mut d, r, "progress", &[("value", "1")]);
        assert!(is_indeterminate(&d, p) && !is_indeterminate(&d, p2));
    }

    #[test]
    fn selection_anchor_is_clamped_and_cleared_by_new_values() {
        let (mut d, r) = root();
        let t = el(&mut d, r, "input", &[("value", "hello")]);
        let c = el(&mut d, r, "input", &[("type", "checkbox")]);
        assert_eq!(d.control_selection(t), None);
        d.set_control_caret(t, 4);
        d.set_control_anchor(t, Some(1));
        assert_eq!(d.control_selection(t), Some((1, 4)));
        d.set_control_caret(t, 0);
        assert_eq!(d.control_selection(t), Some((0, 1)));
        d.set_control_anchor(t, Some(99));
        assert_eq!(d.control_anchor(t), 5);
        d.set_control_anchor(t, Some(0));
        assert_eq!(d.control_selection(t), None);
        d.set_control_anchor(t, Some(2));
        assert!(d.set_control_value(t, "ab"));
        assert_eq!(
            d.control_selection(t),
            None,
            "a new value drops the selection"
        );
        d.set_control_anchor(t, Some(0));
        d.reset_control(t);
        assert_eq!(d.control_selection(t), None);
        // Only text controls hold one.
        d.set_control_anchor(c, Some(0));
        assert_eq!(d.control_selection(c), None);
        d.set_control_anchor(t, Some(0));
        d.clear_control_anchors();
        assert_eq!(d.control_anchor(t), d.control_caret(t));
    }

    #[test]
    fn explicit_selection_direction_expires_with_the_editor_state() {
        use SelectionDirection::{Backward, Forward, None as Undirected};
        let (mut d, r) = root();
        let t = el(&mut d, r, "input", &[("value", "abc")]);
        d.set_directed_selection(t, 0, 2, Undirected);
        assert_eq!(d.control_direction(t), Undirected);
        assert_eq!(d.control_selection(t), Some((0, 2)));
        d.set_control_caret(t, 1);
        assert_eq!(d.control_direction(t), Forward);
        d.set_directed_selection(t, 2, 2, Backward);
        assert_eq!(d.control_direction(t), Backward);
        d.set_control_value(t, "xy");
        assert_eq!(d.control_direction(t), Undirected);
        d.set_directed_selection(t, 1, 2, Backward);
        assert_eq!((d.control_anchor(t), d.control_caret(t)), (2, 1));
        d.reset_control(t);
        assert_eq!(d.control_direction(t), Undirected);
    }

    #[test]
    fn required_optional_default_button() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        let t = el(&mut d, f, "input", &[("required", "")]);
        let o = el(&mut d, f, "input", &[]);
        let h = el(&mut d, f, "input", &[("type", "hidden"), ("required", "")]);
        let s1 = el(&mut d, f, "button", &[]);
        let s2 = el(&mut d, f, "input", &[("type", "submit")]);
        assert!(matches_required(&d, t, true) && !matches_required(&d, t, false));
        assert!(matches_required(&d, o, false));
        assert!(!matches_required(&d, h, true) && !matches_required(&d, h, false));
        assert!(is_default(&d, s1) && !is_default(&d, s2));
    }

    #[test]
    fn adoption_moves_even_an_equal_dirty_value_without_attribute_mutations() {
        let (mut source, r) = root();
        let old = el(&mut source, r, "input", &[("value", "initial")]);
        assert!(source.set_control_value(old, "initial"));
        source.mark_text_edit(old, "before".into());
        let (mut dest, r) = root();
        let new = el(&mut dest, r, "input", &[("value", "initial")]);
        source.enable_mutation_log();
        dest.enable_mutation_log();
        source.adopt_input_state(old, &mut dest, new);
        assert!(!source.has_pending_mutations());
        assert!(!dest.has_pending_mutations());
        assert!(!source.commit_text_edit(old));
        assert!(!dest.commit_text_edit(new));
        source.set_attribute(old, "value", "old");
        dest.set_attribute(new, "value", "new");
        assert_eq!(current_text(&source, old), "old");
        assert_eq!(current_text(&dest, new), "initial");
        dest.reset_control(new);
        assert_eq!(current_text(&dest, new), "new");
    }

    #[test]
    fn edited_state_shadows_attributes_and_is_logged() {
        let (mut d, r) = root();
        d.enable_mutation_log();
        let t = el(&mut d, r, "input", &[("value", "a"), ("placeholder", "p")]);
        let c = el(&mut d, r, "input", &[("type", "checkbox"), ("checked", "")]);
        d.take_mutations();
        assert!(d.set_control_value(t, "xyz"));
        assert_eq!(current_text(&d, t), "xyz");
        assert_eq!(d.control_caret(t), 3);
        assert_eq!(d.element(t).unwrap().attr("value"), Some("a"));
        assert!(!is_placeholder_shown(&d, t));
        assert!(d.set_control_value(t, ""));
        assert!(is_placeholder_shown(&d, t));
        assert!(d.has_pending_mutations());
        d.take_mutations();
        assert!(d.set_control_checked(c, false));
        assert!(!is_checked(&d, c) && is_default(&d, c));
        assert!(d.has_pending_mutations());
        d.take_mutations();
        assert!(d.set_control_checked(c, false));
        assert!(!d.has_pending_mutations(), "no change, no record");
        // Not controls of that kind.
        assert!(!d.set_control_value(c, "x"));
        assert!(!d.set_control_checked(t, true));
    }

    #[test]
    fn radio_groups_and_select_state() {
        let (mut d, r) = root();
        let f1 = el(&mut d, r, "form", &[]);
        let a = el(
            &mut d,
            f1,
            "input",
            &[("type", "radio"), ("name", "g"), ("checked", "")],
        );
        let b = el(&mut d, f1, "input", &[("type", "radio"), ("name", "g")]);
        let out = el(&mut d, r, "input", &[("type", "radio"), ("name", "g")]);
        assert_eq!(radio_group(&d, a), vec![a, b]);
        assert_eq!(radio_group(&d, out), vec![out]);
        assert!(d.set_control_checked(b, true));
        assert!(!is_checked(&d, a) && is_checked(&d, b));
        assert!(!is_indeterminate(&d, a));
        let s = el(&mut d, r, "select", &[]);
        let o1 = el(&mut d, s, "option", &[]);
        let o2 = el(&mut d, s, "option", &[]);
        let o3 = el(&mut d, s, "option", &[("disabled", "")]);
        assert!(d.set_control_selected(s, o2));
        assert_eq!(selected_options(&d, s), vec![o2]);
        assert!(is_checked(&d, o2) && !is_checked(&d, o1));
        assert!(!d.set_control_selected(s, o3), "disabled");
        assert!(!d.set_control_selected(s, a), "not an option");
    }

    #[test]
    fn list_box_clicks_ranges_and_steps() {
        let (mut d, r) = root();
        // A single-selection list box has no implicit selection; clicks, Shift, Ctrl and
        // arrows all keep at most one option selected.
        let s = el(&mut d, r, "select", &[("size", "3")]);
        let o1 = el(&mut d, s, "option", &[]);
        let od = el(&mut d, s, "option", &[("disabled", "")]);
        let o2 = el(&mut d, s, "option", &[]);
        let o3 = el(&mut d, s, "option", &[]);
        assert!(selected_options(&d, s).is_empty());
        assert!(d.click_control_selected(s, o2));
        assert_eq!(selected_options(&d, s), vec![o2]);
        assert!(!d.click_control_selected(s, o2), "already selected");
        assert!(!d.click_control_selected(s, od), "disabled");
        assert!(d.toggle_control_selected(s, o1));
        assert_eq!(selected_options(&d, s), vec![o1]);
        assert!(d.set_control_range_selected(s, o3));
        assert_eq!(selected_options(&d, s), vec![o3]);
        assert!(d.step_control_selected(s, -1, false));
        assert_eq!(selected_options(&d, s), vec![o2], "skips the disabled od");
        assert!(d.step_control_selected(s, -1, false));
        assert_eq!(selected_options(&d, s), vec![o1], "skips the disabled od");
        assert!(d.step_control_selected(s, 1, false));
        assert_eq!(selected_options(&d, s), vec![o2]);
        assert!(d.step_control_selected(s, 1, false));
        assert_eq!(selected_options(&d, s), vec![o3]);
        assert!(!d.step_control_selected(s, 1, false));
        assert_eq!(selected_options(&d, s), vec![o3], "at the end");
        // A `multiple` list box keeps several selected options.
        let m = el(&mut d, r, "select", &[("multiple", "")]);
        let m1 = el(&mut d, m, "option", &[]);
        let md = el(&mut d, m, "option", &[("disabled", "")]);
        let m2 = el(&mut d, m, "option", &[]);
        let m3 = el(&mut d, m, "option", &[]);
        assert!(d.click_control_selected(m, m1));
        assert_eq!(selected_options(&d, m), vec![m1]);
        assert!(d.toggle_control_selected(m, m3));
        assert_eq!(selected_options(&d, m), vec![m1, m3]);
        assert!(d.toggle_control_selected(m, m1));
        assert_eq!(selected_options(&d, m), vec![m3]);
        assert!(d.click_control_selected(m, m1));
        assert!(d.set_control_range_selected(m, m3));
        assert_eq!(
            selected_options(&d, m),
            vec![m1, m2, m3],
            "range skips the disabled md"
        );
        assert!(!d.click_control_selected(m, md), "disabled");
        assert_eq!(selected_options(&d, m), vec![m1, m2, m3]);
        // The cursor is m3 after the range: ArrowUp moves to m2, then to m1 skipping md.
        assert!(d.step_control_selected(m, -1, false));
        assert_eq!(selected_options(&d, m), vec![m2]);
        assert!(d.step_control_selected(m, -1, false));
        assert_eq!(selected_options(&d, m), vec![m1]);
        // Shift + Arrow extends from the anchor (m1) to m2, selecting both.
        assert!(d.step_control_selected(m, 1, true));
        assert_eq!(selected_options(&d, m), vec![m1, m2]);
        // A plain click on a row replaces a multiple selection with that row.
        assert!(d.click_control_selected(m, m2));
        assert_eq!(selected_options(&d, m), vec![m2]);
        // Scripts clear the anchor and cursor: the next arrow starts from the selection.
        d.select_index(m, Some(3));
        assert_eq!(selected_options(&d, m), vec![m3]);
        assert!(d.step_control_selected(m, -1, false));
        assert_eq!(selected_options(&d, m), vec![m2]);
        // `set_control_selected` selects only one option even in a multiple list box.
        assert!(d.set_control_selected(m, m3));
        assert_eq!(selected_options(&d, m), vec![m3]);
        d.set_option_selected(m1, true);
        assert_eq!(selected_options(&d, m), vec![m1, m3]);
        // Reset restores the content attributes (no selection here) and clears the position.
        d.reset_control(s);
        assert!(selected_options(&d, s).is_empty());
        // A non-multiple toggle selects only the clicked option.
        assert!(d.toggle_control_selected(s, o2));
        assert_eq!(selected_options(&d, s), vec![o2]);
    }

    #[test]
    fn set_control_value_is_bounded_and_strips_breaks() {
        let (mut d, r) = root();
        let t = el(&mut d, r, "input", &[]);
        let ta = el(&mut d, r, "textarea", &[]);
        d.set_control_value(t, &"a\n".repeat(600_000));
        assert_eq!(current_text(&d, t).chars().count(), MAX_CONTROL_CHARS);
        assert!(!current_text(&d, t).contains('\n'));
        d.set_control_value(ta, "a\r\nb\rc");
        assert_eq!(textarea_value(&d, ta), "a\nb\nc");
    }

    fn pairs(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> Vec<(String, String)> {
        entry_list(doc, form, submitter, 1 << 20, &|n| html_direction(doc, n)).unwrap()
    }

    fn p(n: &str, v: &str) -> (String, String) {
        (n.to_owned(), v.to_owned())
    }

    #[test]
    fn entry_list_in_tree_order_with_defaults() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        el(&mut d, f, "input", &[("name", "t"), ("value", "hi")]);
        el(&mut d, f, "input", &[("name", "nm")]);
        el(
            &mut d,
            f,
            "input",
            &[("type", "hidden"), ("name", "h"), ("value", "x")],
        );
        el(
            &mut d,
            f,
            "input",
            &[("type", "checkbox"), ("name", "c"), ("checked", "")],
        );
        el(&mut d, f, "input", &[("type", "checkbox"), ("name", "off")]);
        el(
            &mut d,
            f,
            "input",
            &[("type", "radio"), ("name", "r"), ("value", "1")],
        );
        el(
            &mut d,
            f,
            "input",
            &[
                ("type", "radio"),
                ("name", "r"),
                ("value", "2"),
                ("checked", ""),
            ],
        );
        el(&mut d, f, "input", &[("value", "nameless")]);
        el(&mut d, f, "input", &[("type", "file"), ("name", "up")]);
        el(&mut d, f, "input", &[("type", "image"), ("name", "img")]);
        el(&mut d, f, "input", &[("type", "button"), ("name", "b")]);
        el(&mut d, f, "input", &[("type", "reset"), ("name", "rs")]);
        let ta = el(&mut d, f, "textarea", &[("name", "ta")]);
        let tx = d.create_text("l1\nl2");
        d.append_child(ta, tx).unwrap();
        assert_eq!(
            pairs(&d, f, None),
            vec![
                p("t", "hi"),
                p("nm", ""),
                p("h", "x"),
                p("c", "on"),
                p("r", "2"),
                p("ta", "l1\r\nl2"),
            ]
        );
        // An image button names the place it was clicked at.
        let image = d
            .descendants(f)
            .find(|&n| d.element(n).and_then(input_type) == Some(InputType::Image));
        let sent = pairs(&d, f, image);
        assert_eq!(sent.len(), 8);
        assert!(sent.contains(&p("img.x", "0")) && sent.contains(&p("img.y", "0")));
    }

    #[test]
    fn entry_list_reads_the_edited_state_and_selects() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        let t = el(&mut d, f, "input", &[("name", "t"), ("value", "old")]);
        let c = el(
            &mut d,
            f,
            "input",
            &[("type", "checkbox"), ("name", "c"), ("value", "v")],
        );
        let s = el(&mut d, f, "select", &[("name", "s")]);
        let _o1 = el(&mut d, s, "option", &[("value", "a")]);
        let o2 = el(&mut d, s, "option", &[]);
        let ot = d.create_text("  two \n words ");
        d.append_child(o2, ot).unwrap();
        let m = el(&mut d, f, "select", &[("name", "m"), ("multiple", "")]);
        el(&mut d, m, "option", &[("value", "1"), ("selected", "")]);
        el(&mut d, m, "option", &[("value", "2")]);
        el(
            &mut d,
            m,
            "option",
            &[("value", "3"), ("selected", ""), ("disabled", "")],
        );
        el(&mut d, m, "option", &[("value", "4"), ("selected", "")]);
        d.set_control_value(t, "new & \"x\"");
        d.set_control_checked(c, true);
        d.set_control_selected(s, o2);
        assert_eq!(
            pairs(&d, f, None),
            vec![
                p("t", "new & \"x\""),
                p("c", "v"),
                p("s", "two words"),
                p("m", "1"),
                p("m", "4"),
            ]
        );
    }

    #[test]
    fn entry_list_includes_only_the_submitter_among_buttons() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        let b1 = el(&mut d, f, "button", &[("name", "b1"), ("value", "one")]);
        let b2 = el(&mut d, f, "button", &[("name", "b2"), ("value", "two")]);
        let i = el(&mut d, f, "input", &[("type", "submit"), ("name", "i")]);
        assert_eq!(pairs(&d, f, None), Vec::<(String, String)>::new());
        assert_eq!(pairs(&d, f, Some(b2)), vec![p("b2", "two")]);
        assert_eq!(pairs(&d, f, Some(i)), vec![p("i", "")]);
        assert_eq!(pairs(&d, f, Some(b1)), vec![p("b1", "one")]);
    }

    #[test]
    fn entry_list_skips_disabled_and_datalist_controls() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        el(&mut d, f, "input", &[("name", "a"), ("disabled", "")]);
        let fs = el(&mut d, f, "fieldset", &[("disabled", "")]);
        el(&mut d, fs, "input", &[("name", "b")]);
        let lg = el(&mut d, fs, "legend", &[]);
        el(&mut d, lg, "input", &[("name", "in_legend")]);
        let dl = el(&mut d, f, "datalist", &[]);
        el(&mut d, dl, "input", &[("name", "dl")]);
        let s = el(&mut d, f, "select", &[("name", "s"), ("multiple", "")]);
        el(
            &mut d,
            s,
            "option",
            &[("value", "x"), ("selected", ""), ("disabled", "")],
        );
        assert_eq!(pairs(&d, f, None), vec![p("in_legend", "")]);
    }

    #[test]
    fn form_attribute_and_nested_forms() {
        let (mut d, r) = root();
        let f1 = el(&mut d, r, "form", &[("id", "f1")]);
        let f2 = el(&mut d, r, "form", &[("id", "f2")]);
        el(&mut d, f1, "input", &[("name", "in1")]);
        // Inside f1 but owned by f2.
        el(&mut d, f1, "input", &[("name", "moved"), ("form", "f2")]);
        // Outside any form, owned by f1.
        el(&mut d, r, "input", &[("name", "outside"), ("form", "f1")]);
        // A `form` value that names no form: no owner, even inside a form.
        el(&mut d, f2, "input", &[("name", "orphan"), ("form", "nope")]);
        el(&mut d, f2, "input", &[("name", "in2")]);
        assert_eq!(pairs(&d, f1, None), vec![p("in1", ""), p("outside", "")]);
        assert_eq!(pairs(&d, f2, None), vec![p("moved", ""), p("in2", "")]);
        // Nearest ancestor for nested forms built with DOM edits.
        let inner = el(&mut d, f1, "form", &[]);
        el(&mut d, inner, "input", &[("name", "deep")]);
        assert_eq!(pairs(&d, inner, None), vec![p("deep", "")]);
        assert!(!pairs(&d, f1, None).contains(&p("deep", "")));
    }

    #[test]
    fn entry_list_newlines_charset_and_limits() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        let ta = el(&mut d, f, "textarea", &[("name", "a\nb")]);
        d.set_control_value(ta, "x\ry\r\nz\n");
        el(
            &mut d,
            f,
            "input",
            &[("type", "hidden"), ("name", "_charset_"), ("value", "zz")],
        );
        assert_eq!(
            pairs(&d, f, None),
            vec![p("a\r\nb", "x\r\ny\r\nz\r\n"), p("_charset_", "UTF-8")]
        );
        assert_eq!(
            entry_list(&d, f, None, 10, &|n| html_direction(&d, n)),
            Err(EntryListError::TooLarge)
        );
        let big = el(&mut d, r, "form", &[]);
        for _ in 0..MAX_FORM_CONTROLS + 5 {
            el(&mut d, big, "input", &[("name", "n")]);
        }
        assert_eq!(
            entry_list(&d, big, None, usize::MAX, &|n| html_direction(&d, n)).map(|v| v.len()),
            Err(EntryListError::TooManyEntries)
        );
    }

    #[test]
    fn reset_restores_the_content_attributes() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        let t = el(&mut d, f, "input", &[("name", "t"), ("value", "init")]);
        let c = el(&mut d, f, "input", &[("type", "checkbox"), ("checked", "")]);
        let s = el(&mut d, f, "select", &[]);
        let o1 = el(&mut d, s, "option", &[]);
        let o2 = el(&mut d, s, "option", &[]);
        let other = el(&mut d, r, "input", &[("value", "keep")]);
        d.set_control_value(t, "typed");
        d.set_control_value(other, "kept");
        d.set_control_checked(c, false);
        d.set_control_selected(s, o2);
        assert_eq!(d.reset_form(f), 3);
        assert_eq!(current_text(&d, t), "init");
        assert!(checkedness(&d, c));
        assert_eq!(selected_options(&d, s), vec![o1]);
        assert_eq!(current_text(&d, other), "kept");
    }

    fn range_el(attrs: &[(&str, &str)]) -> (Document, NodeId) {
        let (mut d, r) = root();
        let mut a = vec![("type", "range")];
        a.extend_from_slice(attrs);
        let n = el(&mut d, r, "input", &a);
        (d, n)
    }

    fn range_text(attrs: &[(&str, &str)]) -> String {
        let (d, n) = range_el(attrs);
        control_value(&d, n).unwrap()
    }

    #[test]
    fn range_defaults_and_step_snapping() {
        assert_eq!(range_text(&[]), "50");
        assert_eq!(range_text(&[("min", "10"), ("max", "20")]), "15");
        // The default is snapped too: the midpoint of 0..10 is 5, steps are 0, 4, 8.
        assert_eq!(range_text(&[("max", "10"), ("step", "4")]), "4");
        // A missing min uses the value content attribute as the step base.
        assert_eq!(
            range_text(&[("max", "10"), ("step", "3"), ("value", "5")]),
            "5"
        );
        assert_eq!(
            range_text(&[("max", "10"), ("step", "4"), ("value", "99")]),
            "7"
        );
        // Nearest step, a tie goes up.
        assert_eq!(
            range_text(&[("min", "0"), ("max", "10"), ("step", "3"), ("value", "5")]),
            "6"
        );
        assert_eq!(
            range_text(&[("min", "0"), ("max", "10"), ("step", "4"), ("value", "6")]),
            "8"
        );
        assert_eq!(
            range_text(&[("min", "0"), ("max", "10"), ("step", "4"), ("value", "5")]),
            "4"
        );
        // Steps count from `min`.
        assert_eq!(
            range_text(&[("min", "1"), ("max", "10"), ("step", "3"), ("value", "5")]),
            "4"
        );
        // The value is clamped, and never above `max` when the last step is short of it.
        assert_eq!(
            range_text(&[("min", "0"), ("max", "10"), ("step", "4"), ("value", "99")]),
            "8"
        );
        assert_eq!(range_text(&[("value", "-7")]), "0");
        // A fractional step does not leave float noise.
        assert_eq!(
            range_text(&[
                ("max", "1"),
                ("step", "0.1"),
                ("value", "0.30000000000000004")
            ]),
            "0.3"
        );
        assert_eq!(
            range_text(&[("max", "1"), ("step", "0.1"), ("value", "0.7")]),
            "0.7"
        );
    }

    #[test]
    fn range_with_min_above_max_and_any_step() {
        // max < min: max becomes min, everything is min.
        assert_eq!(
            range_text(&[("min", "20"), ("max", "10"), ("value", "15")]),
            "20"
        );
        assert_eq!(range_text(&[("min", "5"), ("max", "5")]), "5");
        // `any` keeps the value (clamped) unsnapped; the default is the midpoint.
        assert_eq!(range_text(&[("step", "any"), ("value", "33.33")]), "33.33");
        assert_eq!(range_text(&[("step", "ANY"), ("max", "1")]), "0.5");
        assert_eq!(range_text(&[("step", "any"), ("value", "400")]), "100");
        // Invalid steps are 1.
        for step in ["0", "-2", "abc", ""] {
            assert_eq!(
                range_text(&[("min", "0"), ("step", step), ("value", "2.6")]),
                "3",
                "{step}"
            );
        }
    }

    #[test]
    fn range_rejects_invalid_numbers() {
        for bad in ["", "abc", "1e", "+5", "5.", "0x10", "1 2", "inf", "NaN"] {
            assert_eq!(range_text(&[("value", bad)]), "50", "{bad:?}");
        }
        assert_eq!(range_text(&[("value", " 12 ")]), "12");
        assert_eq!(range_text(&[("value", ".5e1")]), "5");
        assert_eq!(range_text(&[("min", "abc"), ("max", "40")]), "20");
        // Huge numbers neither panic nor overflow.
        let _ = range_text(&[("min", "-1e308"), ("max", "1e308"), ("value", "1e308")]);
        let _ = range_text(&[("step", "1e-300"), ("value", "33")]);
        assert_eq!(parse_float(&"9".repeat(500)), None);
    }

    #[test]
    fn range_edits_are_sanitized_logged_and_reset() {
        let (mut d, n) = range_el(&[("max", "10"), ("step", "2"), ("value", "4")]);
        d.enable_mutation_log();
        d.take_mutations();
        assert!(d.set_control_range(n, "7"));
        assert_eq!(control_value(&d, n).as_deref(), Some("8"));
        assert!(!d.take_mutations().records.is_empty());
        // The same value again is no change.
        assert!(d.set_control_range(n, "8"));
        assert!(d.take_mutations().records.is_empty());
        // Not a range input.
        let t = el(&mut d, n, "input", &[]);
        assert!(!d.set_control_range(t, "1"));
        d.reset_control(n);
        assert_eq!(control_value(&d, n).as_deref(), Some("4"));
    }

    #[test]
    fn range_is_submitted_with_its_sanitized_value() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        let a = el(
            &mut d,
            f,
            "input",
            &[
                ("type", "range"),
                ("name", "a"),
                ("value", "400"),
                ("max", "10"),
            ],
        );
        el(&mut d, f, "input", &[("type", "range"), ("name", "b")]);
        el(
            &mut d,
            f,
            "input",
            &[("type", "color"), ("name", "c"), ("value", "#ABCDEF")],
        );
        el(
            &mut d,
            f,
            "input",
            &[("type", "color"), ("name", "d"), ("value", "blue")],
        );
        el(&mut d, f, "input", &[("type", "file"), ("name", "e")]);
        el(
            &mut d,
            f,
            "input",
            &[("type", "range"), ("name", "g"), ("disabled", "")],
        );
        assert!(d.set_control_range(a, "3.4"));
        assert_eq!(
            entry_list(&d, f, None, 1000, &|n| html_direction(&d, n)).unwrap(),
            vec![
                ("a".to_owned(), "3".to_owned()),
                ("b".to_owned(), "50".to_owned()),
                ("c".to_owned(), "#abcdef".to_owned()),
                ("d".to_owned(), "#000000".to_owned()),
            ]
        );
    }

    #[test]
    fn color_values_are_lowercase_hex_or_black() {
        let c = |v: Option<&str>| {
            let (mut d, r) = root();
            let a: Vec<(&str, &str)> = [("type", "color")]
                .into_iter()
                .chain(v.map(|v| ("value", v)))
                .collect();
            let n = el(&mut d, r, "input", &a);
            let e = d.element(n).unwrap();
            (color_value(e), color_rgb(e))
        };
        assert_eq!(c(None), ("#000000".to_owned(), [0, 0, 0]));
        assert_eq!(c(Some("#FfA500")), ("#ffa500".to_owned(), [255, 165, 0]));
        for bad in [
            "#fff",
            "red",
            "#12345g",
            "#1234567",
            " #123456",
            "123456",
            "#12345\u{e9}",
        ] {
            assert_eq!(c(Some(bad)).0, "#000000", "{bad:?}");
        }
    }

    #[test]
    fn input_types_range_color_file() {
        assert_eq!(InputType::parse(Some("RANGE")), InputType::Range);
        assert_eq!(InputType::parse(Some(" color")), InputType::Color);
        assert_eq!(InputType::parse(Some("file")), InputType::File);
        // Date and time types stay text fields.
        for t in ["date", "time", "datetime-local", "month", "week"] {
            assert_eq!(InputType::parse(Some(t)), InputType::Text, "{t}");
        }
        assert!(!InputType::Range.is_text_field());
        let (mut d, r) = root();
        let f = el(&mut d, r, "input", &[("type", "file")]);
        assert_eq!(control_text(&d, f).unwrap().text, FILE_INPUT_TEXT);
        assert!(FILE_INPUT_TEXT.starts_with("No file"));
        assert!(FILE_INPUT_TEXT.ends_with("No file chosen"));
    }

    #[test]
    fn progress_fraction_clamps_and_detects_indeterminate() {
        let p = |attrs: &[(&str, &str)]| {
            let (mut d, r) = root();
            let n = el(&mut d, r, "progress", attrs);
            (progress_fraction(&d, n), is_indeterminate(&d, n))
        };
        assert_eq!(p(&[]), (None, true));
        assert_eq!(p(&[("value", "abc")]), (None, true));
        assert_eq!(p(&[("value", "0")]), (Some(0.0), false));
        assert_eq!(p(&[("value", "0.25")]), (Some(0.25), false));
        assert_eq!(p(&[("value", "2"), ("max", "8")]), (Some(0.25), false));
        assert_eq!(p(&[("value", "9"), ("max", "8")]), (Some(1.0), false));
        assert_eq!(p(&[("value", "-1")]), (Some(0.0), false));
        // `max` that is not above 0 or not a number is 1.
        assert_eq!(p(&[("value", "0.5"), ("max", "0")]), (Some(0.5), false));
        assert_eq!(p(&[("value", "0.5"), ("max", "-4")]), (Some(0.5), false));
        assert_eq!(p(&[("value", "0.5"), ("max", "x")]), (Some(0.5), false));
    }

    #[test]
    fn meter_regions_and_clamping() {
        use MeterRegion::*;
        let m = |v, min, max, low, high, opt| meter_state_of(Some(v), min, max, low, high, opt);
        let reg = |s: MeterState| s.region;
        // Optimum in the middle region.
        let (lo, hi) = (Some(3.0), Some(7.0));
        let (z, t) = (Some(0.0), Some(10.0));
        assert_eq!(reg(m(5.0, z, t, lo, hi, Some(5.0))), Optimum);
        assert_eq!(reg(m(1.0, z, t, lo, hi, Some(5.0))), Suboptimal);
        assert_eq!(reg(m(9.0, z, t, lo, hi, Some(5.0))), Suboptimal);
        // Optimum high: middle suboptimal, low even less good.
        assert_eq!(reg(m(9.0, z, t, lo, hi, Some(9.0))), Optimum);
        assert_eq!(reg(m(5.0, z, t, lo, hi, Some(9.0))), Suboptimal);
        assert_eq!(reg(m(2.0, z, t, lo, hi, Some(9.0))), EvenLessGood);
        // Optimum low mirrors it.
        assert_eq!(reg(m(1.0, z, t, lo, hi, Some(1.0))), Optimum);
        assert_eq!(reg(m(5.0, z, t, lo, hi, Some(1.0))), Suboptimal);
        assert_eq!(reg(m(8.0, z, t, lo, hi, Some(1.0))), EvenLessGood);
        // The boundaries belong to the middle region.
        assert_eq!(reg(m(3.0, z, t, lo, hi, Some(5.0))), Optimum);
        assert_eq!(reg(m(7.0, z, t, lo, hi, Some(5.0))), Optimum);
        // Defaults: min 0, max 1, value 0, low = min, high = max, optimum = midpoint.
        let d = meter_state_of(None, None, None, None, None, None);
        assert_eq!((d.fraction, d.region), (0.0, Optimum));
        // Clamping: value into min..max, low and high into min..max, high not below low,
        // optimum into min..max.
        let s = meter_state_of(Some(99.0), z, t, Some(-5.0), Some(50.0), Some(99.0));
        assert_eq!((s.fraction, s.region), (1.0, Optimum));
        let s = meter_state_of(Some(5.0), z, t, Some(8.0), Some(2.0), Some(0.0));
        // `high` is raised to `low` (8): 5 is below it, in the low region with the optimum.
        assert_eq!((s.fraction, s.region), (0.5, Optimum));
        // max below min becomes min: a flat gauge with fraction 0.
        let s = meter_state_of(Some(4.0), Some(5.0), Some(1.0), None, None, None);
        assert_eq!(s.fraction, 0.0);
        let s = meter_state_of(
            Some(f64::MAX),
            Some(-f64::MAX),
            Some(f64::MAX),
            None,
            None,
            None,
        );
        assert!(s.fraction.is_finite());
    }

    #[test]
    fn meter_state_reads_the_attributes() {
        let (mut d, r) = root();
        let n = el(
            &mut d,
            r,
            "meter",
            &[
                ("value", "2"),
                ("min", "0"),
                ("max", "10"),
                ("low", "3"),
                ("high", "7"),
                ("optimum", "9"),
            ],
        );
        let s = meter_state(&d, n).unwrap();
        assert_eq!((s.fraction, s.region), (0.2, MeterRegion::EvenLessGood));
        let p = el(&mut d, r, "progress", &[]);
        assert_eq!(meter_state(&d, p), None);
    }

    #[test]
    fn method_enctype_and_the_multipart_entry_list() {
        let (mut doc, r) = root();
        let form = el(
            &mut doc,
            r,
            "form",
            &[("method", " POST "), ("enctype", "Multipart/Form-Data")],
        );
        el(&mut doc, form, "input", &[("name", "t"), ("value", "1")]);
        let f = el(
            &mut doc,
            form,
            "input",
            &[("type", "FILE"), ("name", "f\n")],
        );
        el(&mut doc, form, "input", &[("type", "file")]);
        el(
            &mut doc,
            form,
            "input",
            &[("type", "file"), ("name", "off"), ("disabled", "")],
        );
        let get = el(&mut doc, form, "button", &[("formmethod", "dialog")]);
        let text = el(&mut doc, form, "button", &[("formenctype", "text/plain")]);
        assert!(is_multipart_post(&doc, form, None));
        assert_eq!(submission_method(&doc, form, Some(get)), FormMethod::Dialog);
        assert_eq!(
            submission_enctype(&doc, form, Some(text)),
            FormEnctype::TextPlain
        );
        assert!(!is_multipart_post(&doc, form, Some(text)));
        assert_eq!(
            entry_list_with_files(&doc, form, None, 1 << 20, &|n| html_direction(&doc, n)).unwrap(),
            vec![
                Entry::Text {
                    name: "t".into(),
                    value: "1".into()
                },
                Entry::File {
                    name: "f\r\n".into(),
                    control: f
                },
            ]
        );
        // The text encodings leave file controls out, as before.
        assert_eq!(
            entry_list(&doc, form, None, 1 << 20, &|n| html_direction(&doc, n)).unwrap(),
            vec![("t".to_owned(), "1".to_owned())]
        );
        // A file control's name counts against the limit and the entry count.
        assert_eq!(
            entry_list_with_files(&doc, form, None, 3, &|n| html_direction(&doc, n)),
            Err(EntryListError::TooLarge)
        );
    }

    #[test]
    fn dirname_entries_follow_text_fields_and_textareas() {
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[("dir", "rtl")]);
        el(
            &mut d,
            f,
            "input",
            &[("name", "t"), ("value", "x"), ("dirname", "t.dir")],
        );
        el(
            &mut d,
            f,
            "textarea",
            &[("name", "a"), ("dirname", "a\ndir")],
        );
        el(
            &mut d,
            f,
            "input",
            &[("name", "l"), ("dirname", "l.dir"), ("dir", "ltr")],
        );
        // Checkbox, empty `dirname`, no `name`, and hidden inputs do not submit a direction.
        el(
            &mut d,
            f,
            "input",
            &[
                ("type", "checkbox"),
                ("name", "c"),
                ("checked", ""),
                ("dirname", "c.dir"),
            ],
        );
        el(&mut d, f, "input", &[("name", "e"), ("dirname", "")]);
        el(&mut d, f, "input", &[("dirname", "noname.dir")]);
        el(
            &mut d,
            f,
            "input",
            &[("type", "hidden"), ("name", "h"), ("dirname", "h.dir")],
        );
        // `dirname` applies to text states, not `number` (HTML §4.10.19.2).
        el(
            &mut d,
            f,
            "input",
            &[
                ("type", "number"),
                ("name", "n"),
                ("value", "5"),
                ("dirname", "n.dir"),
            ],
        );
        assert_eq!(
            pairs(&d, f, None),
            vec![
                p("t", "x"),
                p("t.dir", "rtl"),
                p("a", ""),
                p("a\r\ndir", "rtl"),
                p("l", ""),
                p("l.dir", "ltr"),
                p("c", "on"),
                p("e", ""),
                p("h", ""),
                p("n", "5"),
            ]
        );
        // The caller's direction (the computed direction in the view) is what is submitted.
        assert_eq!(
            entry_list(&d, f, None, 1 << 20, &|_| TextDirection::Ltr).unwrap()[1],
            p("t.dir", "ltr")
        );
        // A phone input without `dir` is `ltr`; other controls inherit from their ancestors.
        let (mut d, r) = root();
        let div = el(&mut d, r, "div", &[("dir", "rtl")]);
        let tel = el(&mut d, div, "input", &[("type", "tel")]);
        let text = el(&mut d, div, "input", &[]);
        assert_eq!(html_direction(&d, tel), TextDirection::Ltr);
        assert_eq!(html_direction(&d, text), TextDirection::Rtl);
        // The extra entry counts against the byte limit (name and value).
        let (mut d, r) = root();
        let f = el(&mut d, r, "form", &[]);
        el(&mut d, f, "input", &[("name", "a"), ("dirname", "d")]);
        assert_eq!(
            entry_list(&d, f, None, 4, &|n| html_direction(&d, n)),
            Err(EntryListError::TooLarge)
        );
        assert_eq!(
            entry_list(&d, f, None, 5, &|n| html_direction(&d, n))
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn undo_and_redo_are_bounded_and_cleared_by_scripts_and_reset() {
        let (mut d, r) = root();
        let t = el(&mut d, r, "input", &[("value", "hello")]);
        d.set_control_caret(t, 5);
        d.set_control_anchor(t, Some(1));
        d.push_control_undo(t);
        assert!(d.set_edited_control_value(t, "h"));
        assert_eq!(d.control_selection(t), None);
        assert!(d.undo_control(t));
        assert_eq!(current_text(&d, t), "hello");
        assert_eq!(d.control_caret(t), 5);
        assert_eq!(d.control_selection(t), Some((1, 5)));
        assert!(d.redo_control(t));
        assert_eq!(current_text(&d, t), "h");
        assert_eq!(d.control_caret(t), 1);
        assert_eq!(d.control_selection(t), None);
        assert!(d.undo_control(t));
        assert!(!d.undo_control(t));

        // A new edit after undo clears the redo steps.
        assert!(d.set_edited_control_value(t, "he"));
        d.push_control_undo(t);
        assert!(d.set_edited_control_value(t, "hey"));
        assert!(d.undo_control(t));
        assert_eq!(current_text(&d, t), "he");
        d.push_control_undo(t);
        assert!(d.set_edited_control_value(t, "hex"));
        assert!(!d.redo_control(t));

        // At most MAX_UNDO_STEPS steps are kept.
        let long = el(&mut d, r, "textarea", &[]);
        for i in 0..(MAX_UNDO_STEPS + 5) {
            d.push_control_undo(long);
            assert!(d.set_edited_control_value(long, &"a".repeat(i + 1)));
        }
        let mut steps = 0;
        while d.undo_control(long) {
            steps += 1;
        }
        assert_eq!(steps, MAX_UNDO_STEPS);
        assert_eq!(current_text(&d, long).chars().count(), 5);
        let mut redos = 0;
        while d.redo_control(long) {
            redos += 1;
        }
        assert_eq!(redos, MAX_UNDO_STEPS);
        assert_eq!(current_text(&d, long).chars().count(), MAX_UNDO_STEPS + 5);

        // A programmatic value or a reset starts a new history.
        d.push_control_undo(t);
        assert!(d.set_edited_control_value(t, "x"));
        assert!(d.set_control_value(t, "q"));
        assert!(!d.undo_control(t) && !d.redo_control(t));
        d.push_control_undo(t);
        assert!(d.set_edited_control_value(t, "qr"));
        d.reset_control(t);
        assert!(!d.undo_control(t));

        // Long values count by their bytes: the other control's steps go first.
        d.push_control_undo(t);
        assert!(d.set_edited_control_value(t, "z"));
        let area = el(&mut d, r, "textarea", &[]);
        let big = "a".repeat(MAX_CONTROL_CHARS);
        for i in 0..MAX_UNDO_STEPS {
            d.push_control_undo(area);
            assert!(d.set_edited_control_value(area, &format!("{i}{}", &big[2..])));
        }
        let bytes = |d: &Document| d.form.history.values().map(History::bytes).sum::<usize>();
        assert!(bytes(&d) <= MAX_UNDO_BYTES);
        assert!(!d.undo_control(t));
        let mut steps = 0;
        while d.undo_control(area) {
            assert!(bytes(&d) <= MAX_UNDO_BYTES);
            steps += 1;
        }
        assert!(
            (16..=MAX_UNDO_BYTES / big.len() + 1).contains(&steps),
            "{steps}"
        );

        // Non-text controls have no history.
        let c = el(&mut d, r, "input", &[("type", "checkbox")]);
        d.push_control_undo(c);
        assert!(!d.undo_control(c) && !d.redo_control(c));

        // Adoption moves the history with the value.
        let (mut source, sr) = root();
        let old = el(&mut source, sr, "input", &[("value", "a")]);
        source.push_control_undo(old);
        assert!(source.set_edited_control_value(old, "b"));
        let (mut dest, dr) = root();
        let new = el(&mut dest, dr, "input", &[("value", "a")]);
        source.adopt_input_state(old, &mut dest, new);
        assert!(dest.undo_control(new));
        assert_eq!(current_text(&dest, new), "a");
    }
}
