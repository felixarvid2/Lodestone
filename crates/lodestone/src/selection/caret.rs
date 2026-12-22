//! Optional keyboard browsing of rendered text in the top document.
//! Reuse selection's offsets and marks so ordinary layout, clipping and
//! scrolling also place the caret. Keep no layout or text across events.

use super::*;

#[derive(Default)]
pub(crate) struct Browsing {
    // At a soft wrap the same offset can end one run and start the next.
    // Always check this hint against the current layout before using it.
    hint: Option<usize>,
    column: Option<f32>,
}

#[derive(Clone, Copy)]
struct Stop {
    run: usize,
    local: usize,
}

fn selectable(r: &Run<'_>) -> bool {
    r.selectable && r.len > 0
}

fn locate(runs: &[Run<'_>], pos: TextPos, hint: Option<usize>) -> Option<Stop> {
    let matches = |r: &Run<'_>| {
        selectable(r) && r.node == pos.node && (r.start..=r.start + r.len).contains(&pos.offset)
    };
    let run = hint
        .filter(|&i| runs.get(i).is_some_and(matches))
        .or_else(|| runs.iter().position(matches))?;
    Some(Stop {
        run,
        local: pos.offset - runs[run].start,
    })
}

fn same_line(a: &Run<'_>, b: &Run<'_>) -> bool {
    a.block == b.block && a.line_no == b.line_no
}

fn edge(runs: &[Run<'_>], line: Option<usize>, end: bool) -> Option<Stop> {
    let mut choices = runs
        .iter()
        .enumerate()
        .filter(|(_, r)| selectable(r) && line.is_none_or(|i| same_line(r, &runs[i])));
    let (run, r) = if end {
        choices.next_back()?
    } else {
        choices.next()?
    };
    Some(Stop {
        run,
        local: if end { r.len } else { 0 },
    })
}

// Move a whole grapheme (or a Unicode word segment) in logical order.
// A style boundary on one line doesn't cost an extra keystroke.
fn advance(runs: &[Run<'_>], at: Stop, right: bool, word: bool) -> Stop {
    let mut here = at;
    let r = &runs[at.run];
    if (right && at.local == r.len) || (!right && at.local == 0) {
        let next = if right {
            (at.run + 1..runs.len()).find(|&i| selectable(&runs[i]))
        } else {
            (0..at.run).rev().find(|&i| selectable(&runs[i]))
        };
        let Some(run) = next else { return at };
        here = Stop {
            run,
            local: if right { 0 } else { runs[run].len },
        };
        if !same_line(r, &runs[run]) {
            return here;
        }
    }
    let text = &runs[here.run].frag.text;
    let index = if right {
        here.local
    } else {
        here.local.saturating_sub(1)
    };
    let (start, end) = if word {
        word_range(text, index)
    } else {
        let mut start = 0;
        for g in text.graphemes(true) {
            let end = start + g.chars().count();
            if end > index {
                return Stop {
                    local: if right { end } else { start },
                    ..here
                };
            }
            start = end;
        }
        return here;
    };
    Stop {
        local: if right { end } else { start },
        ..here
    }
}

impl Stop {
    fn pos(self, runs: &[Run<'_>]) -> TextPos {
        let r = &runs[self.run];
        TextPos {
            node: r.node,
            offset: r.start + self.local,
        }
    }

    fn x(self, runs: &[Run<'_>]) -> f32 {
        let r = &runs[self.run];
        let bx = boundaries(r.frag);
        r.origin_x + bx[self.local.min(bx.len() - 1)]
    }

    fn vertical(self, runs: &[Run<'_>], down: bool, x: f32) -> Self {
        let other_line = |&i: &usize| selectable(&runs[i]) && !same_line(&runs[i], &runs[self.run]);
        let line = if down {
            (self.run + 1..runs.len()).find(other_line)
        } else {
            (0..self.run).rev().find(other_line)
        };
        let Some(line) = line else { return self };
        let mut best = (f32::INFINITY, self);
        for (i, r) in runs.iter().enumerate() {
            if !same_line(r, &runs[line]) || !selectable(r) {
                continue;
            }
            let bx = boundaries(r.frag);
            let local = nearest_boundary(&bx, x - r.origin_x);
            let distance = (r.origin_x + bx[local] - x).abs();
            if distance < best.0 {
                best = (distance, Stop { run: i, local })
            }
        }
        best.1
    }
}

impl Page {
    fn reading_keys(&self) -> bool {
        !self.document.focus().is_some_and(|n| {
            crate::forms::focusable_control(&self.document, n)
                || self.document.edit_host(n).is_some()
        })
    }

    pub(super) fn caret_marks(&self, sel: Selection) -> Vec<Option<TextSelection>> {
        let Some(mode) = self.browsing.as_ref().filter(|_| self.reading_keys()) else {
            return vec![];
        };
        let runs = collect_runs(&self.document, &self.styles, &self.layout);
        let Some(at) = locate(&runs, sel.focus, mode.hint) else {
            return vec![];
        };
        let r = &runs[at.run];
        let start = (at.x(&runs) - r.origin_x).clamp(0., (r.frag.width - 2.).max(0.));
        let mut marks = vec![None; runs.len()];
        marks[at.run] = Some(TextSelection {
            shadows: None,
            start,
            end: start + 2.,
            background: r.frag.color,
            color: None,
        });
        marks
    }

    fn initial_stop(&self, scroll_y: f32) -> Option<TextPos> {
        self.with_paint_tree(scroll_y, |tree| {
            let runs = collect_runs(&self.document, &self.styles, tree);
            let run = runs
                .iter()
                .position(|r| selectable(r) && r.line.y + r.line.height > scroll_y)
                .or_else(|| runs.iter().position(selectable))?;
            Some(Stop { run, local: 0 }.pos(&runs))
        })
    }
}

impl View {
    /// Whether F7-style keyboard browsing is active in the top document.
    pub fn caret_browsing(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.browsing.is_some())
    }

    /// Enable or disable caret browsing for this document. A new document
    /// starts with it off. A real range stays selected when leaving the mode.
    pub fn set_caret_browsing(&mut self, enabled: bool) {
        if enabled == self.caret_browsing() {
            return;
        }
        self.flush_rendering(true);
        let Some(page) = self.page.as_mut() else {
            return;
        };
        page.browsing = enabled.then(Browsing::default);
        if enabled
            && page.selection.is_none()
            && page.reading_keys()
            && !page.subframes.has_selection()
            && let Some(pos) = page.initial_stop(self.scroll_y)
        {
            page.selection = Some(Selection {
                anchor: pos,
                focus: pos,
            });
        }
        page.rebuild_paint(self.scroll_y);
        self.counters.display_list_builds += 1;
        self.invalidate_frame();
    }

    pub(crate) fn caret_key(&mut self, key: Key, m: Modifiers) -> bool {
        use Key::*;
        if m.alt
            || !matches!(
                key,
                ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End
            )
        {
            return false;
        }
        let doc = m.ctrl || m.meta;
        if doc && matches!(key, ArrowUp | ArrowDown) {
            return false;
        }
        // The keydown handler or embedder may just have removed the
        // selected text. Resolve both offsets against the updated layout.
        self.flush_rendering(true);
        let Some(page) = self.page.as_ref().filter(|p| p.reading_keys()) else {
            return false;
        };
        let Some(mode) = &page.browsing else {
            return false;
        };
        let runs = collect_runs(&page.document, &page.styles, &page.layout);
        let Some(start) = edge(&runs, None, false) else {
            return false;
        };
        let old = page.selection.filter(|s| {
            locate(&runs, s.anchor, None).is_some() && locate(&runs, s.focus, mode.hint).is_some()
        });
        let current = old
            .and_then(|s| locate(&runs, s.focus, mode.hint))
            .unwrap_or(start);
        let mut column = None;
        let next = match key {
            Home | End => edge(&runs, (!doc).then_some(current.run), key == End).unwrap_or(current),
            ArrowUp | ArrowDown => {
                let x = mode.column.unwrap_or_else(|| current.x(&runs));
                column = Some(x);
                current.vertical(&runs, key == ArrowDown, x)
            }
            ArrowLeft | ArrowRight => {
                let right = key == ArrowRight;
                if !m.shift
                    && let Some(s) = old.filter(|s| !s.is_collapsed())
                    && let Some((a, b)) = DomOrder::build(&page.document).range(&s)
                {
                    locate(&runs, if right { b } else { a }, None).unwrap_or(current)
                } else {
                    advance(&runs, current, right, doc)
                }
            }
            _ => return false,
        };
        let focus = next.pos(&runs);
        let anchor = if m.shift {
            old.map_or_else(|| current.pos(&runs), |s| s.anchor)
        } else {
            focus
        };
        let mut range = Selection { anchor, focus };
        let mut dest = next;
        if !range.is_collapsed() {
            let first = atomic_range(&page.document, &page.styles, &runs, anchor.node);
            let last = atomic_range(&page.document, &page.styles, &runs, focus.node);
            if first.is_some() || last.is_some() {
                let order = DomOrder::build(&page.document);
                if let Some(unit) = first
                    && anchor != unit.focus
                    && anchor != unit.anchor
                {
                    let forward = order.range(&range).is_some_and(|(a, _)| a == anchor);
                    range.anchor = if forward { unit.anchor } else { unit.focus };
                }
                if let Some(unit) = last {
                    // Follow the moving end, including when reversing an
                    // already selected unit with Shift+Left or Shift+Right.
                    let from = current.pos(&runs);
                    let forward = order
                        .range(&Selection {
                            anchor: from,
                            focus,
                        })
                        .is_some_and(|(a, _)| a == from);
                    range.focus = if forward { unit.focus } else { unit.anchor };
                    dest = locate(&runs, range.focus, None).unwrap_or(next);
                }
            }
        }
        let rect = Rect {
            x: dest.x(&runs),
            width: 2.,
            ..runs[dest.run].line
        };
        if let Some(page) = self.page.as_mut() {
            page.browsing = Some(Browsing {
                hint: Some(dest.run),
                column,
            });
            page.selection = Some(range);
            page.subframes.clear_selection();
            if !range.is_collapsed() {
                page.document.clear_control_anchors();
            }
        }
        let at = self.reveal_in_containers(range.focus.node, rect, false);
        let height = self.viewport.css_size().height;
        // Preserve the outer margin at document edges when the destination
        // is visible there. A large header/footer must not hide the caret.
        let bottom = (self.document_height() - height).max(0.);
        if doc && key == Home && at.y + at.height <= height {
            self.scroll_page_by(-self.scroll_y);
        } else if doc && key == End && at.y >= bottom {
            self.scroll_page_by(bottom - self.scroll_y);
        } else if at.y < self.scroll_y {
            self.scroll_page_by(at.y - self.scroll_y);
        } else if at.y + at.height > self.scroll_y + height {
            self.scroll_page_by(at.y + at.height - self.scroll_y - height);
        }
        self.offsets_changed();
        true
    }
}
