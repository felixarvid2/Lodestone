//! Native frame controls use the page's edit algorithms, but only dispatch into
//! their own document. Frame NodeIds are never exposed as page NodeHandles.
use super::*;

impl View {
    fn frame_control_doc(&self, path: &[NodeId]) -> Option<&Document> {
        Some(self.page.as_ref()?.subframes.frame_at(path)?.document())
    }

    fn set_frame_vertical_goal(&mut self, path: &[NodeId], goal: Option<VerticalGoal>) {
        if let Some(page) = self.page.as_mut() {
            page.subframes.set_vertical_goal(path, goal);
        }
    }

    /// The caret target of ArrowUp / ArrowDown in a frame textarea, from the frame's layout
    /// after flushing the rendering so the layout matches the value. `None` for another edit,
    /// a one-line field or a frame control without a box.
    fn frame_vertical_move(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        edit: &Edit,
    ) -> Option<(usize, Option<f32>)> {
        if !matches!(edit, Edit::Up | Edit::Down) {
            return None;
        }
        self.flush_rendering(false);
        let page = self.page.as_ref()?;
        let frame = page.subframes.frame_at(path)?;
        let doc = frame.document();
        if f::text_control(doc, node) != Some(true) {
            return None;
        }
        let caret = doc.control_caret(node);
        let goal = frame
            .vertical_goal()
            .filter(|g| g.node == node && g.caret == caret)
            .map(|g| g.x);
        visual_target(doc, frame.form_layout(), node, *edit == Edit::Up, goal)
    }

    pub(crate) fn update_frame_control(
        &mut self,
        path: &[NodeId],
        edit: impl FnOnce(&mut Document) -> bool,
    ) -> bool {
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        if !page.subframes.edit_control(path, edit) {
            return false;
        }
        page.paint_stale = true;
        self.invalidate_frame();
        self.wake();
        true
    }

    fn frame_control_event(&mut self, path: &[NodeId], node: NodeId, ty: &str) {
        self.frame_dispatch(
            path,
            HostTarget::Node(node),
            &HostEvent::new(ty, true, false),
        );
    }

    fn frame_value_changed(&mut self, path: &[NodeId], node: NodeId) {
        self.frame_control_event(path, node, "input");
        self.frame_control_event(path, node, "change");
    }

    pub(crate) fn commit_frame_edit(&mut self, path: &[NodeId], node: NodeId) {
        if self.update_frame_control(path, |doc| doc.commit_text_edit(node)) {
            self.frame_control_event(path, node, "change");
        }
    }

    pub(crate) fn activate_frame_control(&mut self, path: &[NodeId], node: NodeId) {
        let Some(doc) = self.frame_control_doc(path) else {
            return;
        };
        if !doc.ancestors(node).any(|n| n == doc.root()) {
            return;
        }
        let node = if doc.is_element(node, "label") {
            let Some(control) = crate::submit::labeled_control(doc, node) else {
                return;
            };
            if f::is_disabled(doc, control) {
                return;
            }
            self.focus_for_press(
                None,
                Some(&crate::frames::FramePoint {
                    path: path.to_vec(),
                    node: control,
                    client: (0., 0.),
                }),
            );
            control
        } else {
            node
        };
        let Some(doc) = self.frame_control_doc(path) else {
            return;
        };
        if crate::submit::button_kind(doc, node).is_some() {
            self.activate_frame_button(path, node, true);
        } else if let Some(control @ (Control::Radio | Control::Checkbox)) = classify(doc, node)
            && self.update_frame_control(path, |doc| toggle_control(doc, node, control))
        {
            self.frame_value_changed(path, node);
        }
    }

    pub(crate) fn frame_field_press(
        &mut self,
        point: &crate::frames::FramePoint,
        modifiers: Modifiers,
        was_focused: bool,
        x: f32,
        y: f32,
    ) {
        let path = &point.path;
        let Some(frame) = self.page.as_ref().and_then(|p| p.subframes.frame_at(path)) else {
            return;
        };
        let doc = frame.document();
        let node = resolve_list_option(doc, point.node).unwrap_or(point.node);
        if doc.focus() != Some(node) {
            return;
        }
        match classify(doc, node) {
            Some(Control::Range) => {
                if let Some(value) = frame.range_at(node, point.client)
                    && self.update_frame_control(path, |d| change_range(d, node, value))
                {
                    self.frame_value_changed(path, node);
                }
                return;
            }
            Some(Control::Select) => {
                if let Some(option) = frame.list_option(node, point.client.1)
                    && self
                        .update_frame_control(path, |d| choose_option(d, node, option, modifiers))
                {
                    self.frame_value_changed(path, node);
                }
                return;
            }
            Some(Control::Text { .. }) => {}
            _ => return,
        }
        let Some((boundary, cell)) = frame.field_point(node, point.client) else {
            return;
        };
        let clicks = self.click_count();
        let (anchor, caret) = if modifiers.shift && clicks == 1 && was_focused {
            (doc.control_anchor(node), boundary)
        } else {
            field_click(
                &f::current_text(doc, node),
                f::text_control(doc, node) == Some(true),
                clicks,
                boundary,
                cell,
            )
        };
        if clicks == 1 {
            self.pointer.field_drag = Some(crate::pointer::FieldDrag {
                path: path.to_vec(),
                node,
                frame_origin: (x - point.client.0, y - point.client.1),
                auto: None,
            });
        }
        self.clear_selection();
        self.set_frame_vertical_goal(path, None);
        self.update_frame_control(path, |d| {
            d.set_control_anchor(node, Some(anchor));
            d.set_control_caret(node, caret);
            d.activate_date_field(node, boundary);
            true
        });
    }

    pub(crate) fn frame_control_key(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        key: Key,
        mods: Modifiers,
    ) -> bool {
        let Some(doc) = self.frame_control_doc(path) else {
            return false;
        };
        if mods.alt || doc.focus() != Some(node) {
            return false;
        }
        let Some(control) = classify(doc, node) else {
            return false;
        };
        if mods.ctrl || mods.meta {
            if matches!(control, Control::Text { .. })
                && let Key::Char(c) = key
            {
                let lower = c.to_ascii_lowercase();
                if matches!(lower, 'z' | 'y') && !mods.alt {
                    let redo = lower == 'y' || mods.shift;
                    self.frame_history(path, node, redo);
                    return true;
                }
            }
            if !mods.shift
                && matches!(control, Control::Text { .. })
                && matches!(key, Key::Char('c' | 'C'))
                && let Some((start, end)) = doc.control_selection(node)
            {
                if doc
                    .element(node)
                    .is_some_and(|d| f::input_type(d) == Some(f::InputType::Password))
                {
                    return true;
                }
                let text = selectable_text(doc, node)
                    .chars()
                    .skip(start)
                    .take(end - start)
                    .collect();
                self.events.push_back(ViewEvent::CopyRequested { text });
                return true;
            }
            if matches!(control, Control::Text { .. }) && matches!(key, Key::Char('a' | 'A')) {
                self.set_frame_vertical_goal(path, None);
                if self.update_frame_control(path, |d| {
                    let len = f::current_text(d, node).chars().count();
                    if len == 0 || d.control_selection(node) == Some((0, len)) {
                        return false;
                    }
                    d.set_control_anchor(node, Some(0));
                    d.set_control_caret(node, len);
                    true
                }) {
                    self.clear_selection();
                    self.frame_control_event(path, node, "select");
                    self.frame_control_event(path, node, "selectionchange");
                }
                return true;
            }
            return false;
        }
        let changed = match control {
            Control::Checkbox | Control::Radio if key == Key::Space => {
                if self.dom_mouse_at(
                    path,
                    "click",
                    node,
                    (0., 0.),
                    crate::PointerButton::Primary,
                    mods,
                ) {
                    self.update_frame_control(path, |d| {
                        classify(d, node) == Some(control)
                            && d.focus() == Some(node)
                            && toggle_control(d, node, control)
                    })
                } else {
                    false
                }
            }
            Control::Select if matches!(key, Key::ArrowUp | Key::ArrowDown) => self
                .update_frame_control(path, |d| {
                    d.step_control_selected(
                        node,
                        if key == Key::ArrowUp { -1 } else { 1 },
                        mods.shift,
                    )
                }),
            Control::Range => {
                let style = self
                    .page
                    .as_ref()
                    .and_then(|p| p.subframes.frame_at(path))
                    .and_then(|f| f.range_style(node));
                let Some(target) = range_target(doc, node, key, style) else {
                    return false;
                };
                self.update_frame_control(path, |d| change_range(d, node, target))
            }
            Control::Text { number: true, .. }
                if matches!(key, Key::ArrowUp | Key::ArrowDown) && f::is_read_write(doc, node) =>
            {
                self.update_frame_control(path, |d| step_number(d, node, key))
            }
            Control::Text { multiline, .. } => {
                let Some(edit) = key_edit(key, multiline) else {
                    return false;
                };
                let kind = if key == Key::Enter {
                    "insertLineBreak"
                } else {
                    "insertText"
                };
                self.frame_edit(path, node, &edit, mods.shift, kind);
                return true;
            }
            _ => return false,
        };
        if changed {
            self.frame_value_changed(path, node);
        }
        true
    }

    pub(crate) fn frame_text_input(
        &mut self,
        path: &[NodeId],
        node: NodeId,
        text: &str,
        paste: bool,
    ) {
        let Some(doc) = self.frame_control_doc(path) else {
            return;
        };
        let Some(Control::Text { multiline, number }) = classify(doc, node) else {
            return;
        };
        let s = clean_insert(text, multiline, number);
        if !s.is_empty() {
            self.frame_edit(
                path,
                node,
                &Edit::Insert(s),
                false,
                if paste {
                    "insertFromPaste"
                } else {
                    "insertText"
                },
            );
        }
    }

    /// Undo or redo in a frame's focused text control, like Ctrl/Meta + Z / Y of the page
    /// (`View::field_history`).
    fn frame_history(&mut self, path: &[NodeId], node: NodeId, redo: bool) {
        let Some(doc) = self.frame_control_doc(path) else {
            return;
        };
        if !f::is_read_write(doc, node) || f::text_control(doc, node).is_none() {
            return;
        }
        let kind = if redo { "historyRedo" } else { "historyUndo" };
        if self.frame_dispatch_ready(path, HostTarget::Node(node), &text_event(kind, None, true))
            != Some(true)
        {
            return;
        }
        let mut changed = false;
        self.update_frame_control(path, |d| {
            if d.focus() != Some(node)
                || classify(d, node).is_none()
                || f::text_control(d, node).is_none()
                || !f::is_read_write(d, node)
            {
                return false;
            }
            changed = if redo {
                d.redo_control(node)
            } else {
                d.undo_control(node)
            };
            changed
        });
        if changed {
            self.set_frame_vertical_goal(path, None);
            self.frame_dispatch(path, HostTarget::Node(node), &text_event(kind, None, false));
            self.frame_control_event(path, node, "selectionchange");
        }
    }

    fn frame_edit(&mut self, path: &[NodeId], node: NodeId, edit: &Edit, shift: bool, kind: &str) {
        let input = edit_input(edit, kind);
        let extend = shift && input.is_none();
        let vertical = matches!(edit, Edit::Up | Edit::Down);
        if !vertical {
            self.set_frame_vertical_goal(path, None);
        }
        let Some(doc) = self.frame_control_doc(path) else {
            return;
        };
        let control = classify(doc, node);
        if let Some((kind, data)) = input
            && (!f::is_read_write(doc, node)
                || self.frame_dispatch_ready(
                    path,
                    HostTarget::Node(node),
                    &text_event(kind, data, true),
                ) != Some(true))
        {
            return;
        }
        let visual = if vertical {
            self.frame_vertical_move(path, node, edit)
        } else {
            None
        };
        let target = visual.as_ref().map(|(caret, _)| *caret);
        // beforeinput may move focus, remove the field, change its type or
        // make it read-only. Re-read selection, value and limits as well.
        let mut result = Edited::Unchanged;
        self.update_frame_control(path, |d| {
            if d.focus() != Some(node)
                || classify(d, node) != control
                || !d.ancestors(node).any(|n| n == d.root())
                || (input.is_some() && !f::is_read_write(d, node))
            {
                return false;
            }
            result = edit_field(d, node, edit, extend, target);
            result != Edited::Unchanged
        });
        if vertical {
            let goal = match visual {
                Some((_, Some(x))) => self
                    .page
                    .as_ref()
                    .and_then(|p| p.subframes.frame_at(path))
                    .and_then(|f| {
                        (f.document().focus() == Some(node)).then(|| VerticalGoal {
                            node,
                            caret: f.document().control_caret(node),
                            x,
                        })
                    }),
                _ => None,
            };
            self.set_frame_vertical_goal(path, goal);
        }
        if result == Edited::Unchanged {
            return;
        }
        if let Some((kind, data)) = input
            && result == Edited::Value
        {
            self.frame_dispatch(path, HostTarget::Node(node), &text_event(kind, data, false));
        } else if result == Edited::Value {
            self.frame_value_changed(path, node);
        }
        if extend {
            self.clear_selection();
            self.frame_control_event(path, node, "select");
        }
        self.frame_control_event(path, node, "selectionchange");
    }
}
