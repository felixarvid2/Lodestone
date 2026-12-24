//! CSS animations and transitions in a view (Level 1; the model is in `lode_css::Transitions`).
//!
//! Keyframes use the same style update, clock and event queue. A paused or filled
//! animation keeps its values without requesting a frame. Animation events carry
//! `animationName` in place of `propertyName`.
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
//!    `propertyName`, `elapsedTime` and `pseudoElement`: a transition of a `::before`, `::after`
//!    or `::marker` box goes to its element, with `pseudoElement` naming the box);
//! 3. runs the rendering update, which restyles incrementally with the animated values applied
//!    on top of the cascade and lays out again. Between the restyle and the layout the new
//!    styles are compared with the last after-change styles ([`settle`]): style changes start,
//!    reverse or cancel transitions, and the elements concerned are restyled again before the
//!    update's one layout (one `FrameInvalidated`). A full restyle (a sheet change, a resize)
//!    does the same, with the replaced styles as the before-change styles; a document with
//!    container queries decides them once its passes converged, and lays out once more when an
//!    animated value changed.
//!
//! A transition started inside a pump starts at that pump's `now`; one started by a rendering
//! update outside a pump (a script reading layout, `View::mutate` in immediate mode) starts at
//! the next pump. While transitions run, or events wait, `PumpStatus::next_wakeup` is `now` plus
//! one frame (1/60 s): never `now` itself, so a view with running transitions does not busy-loop.
//!
//! # Frame documents
//!
//! Each `<iframe>` document has its own `lode_css::Transitions` (in its `FrameDoc`), driven by
//! the same pump: step 1 also advances the transitions of every frame document and dispatches
//! their events in the frame's script context. The elements whose animated values changed are
//! restyled incrementally at the frame's next refresh, as on the page (`lode_css::restyle`, then
//! [`settle`], then a layout or, for a paint-only change, only the display list), falling back
//! to a full restyle where the page does. A full restyle of a frame (a resize, a sheet change)
//! decides its transitions with the replaced styles as the before-change styles. Both happen at
//! the pump's `now`. The transitions go away with the document (a navigation of the frame, its removal).
//! A pump with no animating frame does not walk the frames (`FrameSet::animating`). The frames'
//! events go out under one budget per pump (`frames::EventBudget`: at most 256, and none past
//! 16 ms once one went out); the rest wait for the next pump. A frame whose `<iframe>` left the
//! tree or changed its `src` / `srcdoc` is not ticked (its listeners do not run) before the
//! synchronisation that drops or replaces its document.
//!
//! `getComputedStyle` reads the styles of the last rendering update, so it returns the animated
//! value.
//!
//! # Scroll-driven animations
//!
//! An animation on a `scroll()` or `view()` timeline is one of these animations with the
//! timeline's progress in place of the clock: the same keyframes, fill and events. After a
//! layout or a scroll, `Page::refresh_scroll_animations` tells `Transitions::set_timelines`
//! where the scrollers and subjects are. Frame documents do not do that yet, so theirs are
//! inactive.

use std::time::Instant;

use crate::{Page, View};

/// A transition event's `pseudoElement`: the generated box that transitions, empty for the
/// element itself.
pub(crate) fn pseudo_name(which: Option<lode_css::PseudoElement>) -> &'static str {
    match which {
        Some(lode_css::PseudoElement::Before) => "::before",
        Some(lode_css::PseudoElement::After) => "::after",
        Some(lode_css::PseudoElement::Marker) => "::marker",
        _ => "",
    }
}

/// Compares the page's first styles with nothing: records the after-change styles later style
/// changes transition from (see `lode_css::Transitions::after_style`), and starts the
/// transitions of the elements and boxes with a starting style (`@starting-style`: none had a
/// before-change style, CSS Transitions 2 §3.3). Returns whether any started: their elements
/// are marked for a restyle, which the caller runs before anything reads the page.
pub(crate) fn first_styles(page: &mut Page) -> bool {
    if !page.transitions.needs_scan(&page.styles) {
        page.transitions.clear_inserted();
        return false;
    }
    let changed = page
        .transitions
        .after_style(&page.document, &mut page.styles, None);
    for &n in &changed {
        page.dirty.animate_element(&page.document, n);
    }
    !changed.is_empty()
}

/// What [`settle`] needs besides the styles: the inputs of a restyle.
pub(crate) struct RestyleInputs<'a> {
    pub(crate) doc: &'a lode_dom::Document,
    pub(crate) sheets: &'a [&'a lode_css::Stylesheet],
    pub(crate) viewport: lode_css::Viewport,
    pub(crate) fonts: &'a dyn lode_css::FontMetricsSource,
    /// The CSS environment variables (`env()`) the styles were computed with.
    pub(crate) environment: lode_css::Environment,
}

/// What [`settle`] did.
pub(crate) enum Settled {
    /// No animated value changed.
    Unchanged,
    /// The elements whose animated values changed were restyled.
    Restyled(lode_css::RestyleOutcome),
    /// Animated values changed, but the incremental restyle could not run: the caller restyles
    /// the whole document (with the new animated values).
    RestyleAll,
}

/// Decides the transitions of the styles a rendering update just computed, before their layout:
/// compares them with the last after-change styles and starts, reverses or cancels transitions
/// (see `lode_css::Transitions::after_style`), then restyles the elements whose animated values
/// changed, so that the update's one layout shows them.
pub(crate) fn settle(
    inputs: &RestyleInputs<'_>,
    styles: &mut lode_css::StyledDocument,
    transitions: &mut lode_css::Transitions,
    now: Option<Instant>,
) -> Settled {
    if !transitions.needs_scan(styles) {
        transitions.clear_inserted();
        return Settled::Unchanged;
    }
    let changed = transitions.after_style(inputs.doc, styles, now);
    if changed.is_empty() {
        return Settled::Unchanged;
    }
    let roots: Vec<lode_css::DirtyRoot> = changed
        .iter()
        .filter(|&&n| inputs.doc.contains(n))
        .map(|&n| lode_css::DirtyRoot::new(n).with(lode_css::DirtyKind::Animated))
        .collect();
    match lode_css::restyle_animated_with_environment(
        inputs.doc,
        inputs.sheets,
        inputs.viewport,
        styles,
        &roots,
        inputs.fonts,
        transitions.overrides(),
        &inputs.environment,
    ) {
        Some(o) => Settled::Restyled(o),
        None => Settled::RestyleAll,
    }
}

/// Notes the subtrees a mutation batch inserted: their elements have no before-change style
/// (see `lode_css::Transitions::note_inserted`). One set entry per inserted root, kept until the
/// next rendering update decides the transitions.
pub(crate) fn note_inserted(page: &mut Page, batch: &lode_dom::MutationBatch) {
    page.transitions.note_mutations(batch);
}

impl View {
    /// Advances the page's transitions to `now`, marks what changed and dispatches the queued
    /// transition events.
    pub(crate) fn tick_transitions(&mut self, now: Instant) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        // The frame documents' transitions (each document runs its own).
        if page.subframes.animating() {
            let mut reported = Vec::new();
            let mut budget = crate::frames::EventBudget::new();
            let env = page.layout_env();
            if page.subframes.tick_transitions(
                now,
                &page.document,
                &mut budget,
                &mut reported,
                &env,
            ) {
                page.paint_stale = true;
            }
            self.frame_events(reported);
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.transitions.running() == 0 && !page.transitions.has_events() {
            return;
        }
        let changed = page.transitions.tick(now);
        for n in changed {
            page.dirty.animate_element(&page.document, n);
        }
        let events = page.transitions.take_events();
        if events.is_empty() || page.script.is_none() {
            return;
        }
        for e in events {
            let mut event = lode_js::dom::HostEvent::new(e.kind.event_type(), true, false);
            if let Some(name) = e.animation_name {
                event.animation = Some((name.to_string(), f64::from(e.elapsed)));
            } else {
                event.transition = Some((
                    e.custom_property
                        .as_deref()
                        .unwrap_or(e.property)
                        .to_string(),
                    f64::from(e.elapsed),
                ));
            }
            event.pseudo_element = crate::transitions::pseudo_name(e.pseudo).to_owned();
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
        (page.transitions.running() > 0
            || page.transitions.has_events()
            || page.subframes.animating())
        .then(|| now + crate::script_loop::FRAME_INTERVAL)
    }
}
