//! CSS transitions in a view (CSS Transitions Level 1; the model is in `lode_css::Transitions`).
//!
//! # Time and frames
//!
//! Time comes only from [`View::pump`]'s `now`; nothing reads the clock. Each pump:
//!
//! 1. advances the page's transitions to `now` (`tick_transitions`): finished ones are dropped,
//!    the animated values of the others are updated and their elements are marked for a restyle
//!    of their own style (children follow through inheritance, as for any style change);
//! 2. dispatches the queued `transitionrun` / `transitionstart` / `transitionend` /
//!    `transitioncancel` events to the page's script, in the order they happened (each with
//!    `propertyName`, `elapsedTime` and an empty `pseudoElement`);
//! 3. runs the rendering update, which restyles incrementally with the animated values applied
//!    on top of the cascade and lays out again. After every rendering update the styles are
//!    compared with the last after-change styles (`after_style`): style changes start, reverse
//!    or cancel transitions, and the elements concerned are restyled again in the same update.
//!
//! A transition started inside a pump starts at that pump's `now`; one started by a rendering
//! update outside a pump (a script reading layout, `View::mutate` in immediate mode) starts at
//! the next pump. While transitions run, or events wait, `PumpStatus::next_wakeup` is `now` plus
//! one frame (1/60 s): never `now` itself, so a view with running transitions does not busy-loop.
//!
//! `getComputedStyle` reads the styles of the last rendering update, so it returns the animated
//! value. `Element.getAnimations()` and the Web Animations API are not implemented.

use std::time::Instant;

use crate::{Page, View};

/// Compares the page's styles with the last after-change styles and starts or cancels
/// transitions (see `lode_css::Transitions::after_style`); marks the elements whose animated
/// values changed for a restyle and returns whether there were any.
pub(crate) fn after_style(page: &mut Page, now: Option<Instant>) -> bool {
    if !page.transitions.needs_scan(&page.styles) {
        return false;
    }
    let changed = page
        .transitions
        .after_style(&page.document, &mut page.styles, now);
    for &n in &changed {
        page.dirty.restyle_element(&page.document, n);
    }
    !changed.is_empty()
}

/// Notes the elements a mutation batch took out of the tree: they have no before-change style
/// when they come back (see `lode_css::Transitions::note_removed`).
pub(crate) fn note_removed(page: &mut Page, batch: &lode_dom::MutationBatch) {
    if !page.transitions.needs_scan(&page.styles) {
        return;
    }
    for m in &batch.records {
        if let lode_dom::Mutation::Children { removed, .. } = m {
            for &n in removed {
                page.transitions
                    .note_removed(&page.document, &page.styles, n);
            }
        }
    }
}

impl View {
    /// Advances the page's transitions to `now`, marks what changed and dispatches the queued
    /// transition events.
    pub(crate) fn tick_transitions(&mut self, now: Instant) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.transitions.running() == 0 && !page.transitions.has_events() {
            return;
        }
        let changed = page.transitions.tick(now);
        for n in changed {
            page.dirty.restyle_element(&page.document, n);
        }
        let events = page.transitions.take_events();
        if events.is_empty() || page.script.is_none() {
            return;
        }
        for e in events {
            let mut event = lode_js::dom::HostEvent::new(e.kind.event_type(), true, false);
            event.transition = Some((e.property.to_string(), f64::from(e.elapsed)));
            self.run_in_page(|host, doc| {
                if doc.get(e.node).is_some() {
                    host.dispatch(doc, lode_js::dom::HostTarget::Node(e.node), &event);
                }
            });
        }
    }

    /// When the page's transitions want the next frame: one frame after `now` while any run or
    /// events wait.
    pub(crate) fn transitions_wakeup(&self, now: Instant) -> Option<Instant> {
        let page = self.page.as_ref()?;
        (page.transitions.running() > 0 || page.transitions.has_events())
            .then(|| now + crate::script_loop::FRAME_INTERVAL)
    }
}
