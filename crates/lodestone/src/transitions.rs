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
//! # Out of view
//!
//! An animation that only changes `opacity`, `color` or `background-color` moves nothing, so an
//! element that is well outside the viewport with all it paints gets its new values once a
//! second, together with the others. Its events still come in time if the page listens to them. A
//! pump that finds it nearer goes on with every frame, and a script that reads the style of such
//! an element gets the current value. An animation in its delay wants no frame before its start.
//! In frame documents every animation out of its delay wants every frame.
//!
//! `getComputedStyle`, geometry and `getAnimations()` sample the running animations and
//! transitions at the document timeline's current time (the frame's time within a task, see
//! [`sample_at`]), so a script reads the animated value at its own frame.
//!
//! # Scroll-driven animations
//!
//! An animation on a `scroll()` or `view()` timeline is one of these animations with the
//! timeline's progress in place of the clock: the same keyframes, fill and events. After a
//! layout or a scroll, `Page::refresh_scroll_animations` tells `Transitions::set_timelines`
//! where the scrollers and subjects are. Frame documents do not do that yet, so theirs are
//! inactive.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use lode_css::PseudoElement;
use lode_dom::NodeId;

use crate::{Page, View};

/// How far outside the viewport (CSS px) an animation is that nobody sees.
const UNSEEN_MARGIN: f64 = 256.0;

/// Most elements looked at below an animated one; with more it counts as seen.
const UNSEEN_ELEMENTS: usize = 64;

/// How long the answers of [`Unseen`] hold while the layout changes.
const UNSEEN_FOR: Duration = Duration::from_millis(100);

/// Which animated elements and generated boxes are out of view, with all they paint: the animations
/// that only change colours, opacity or where a background is rest there
/// (`lode_css::Transitions::tick_seen`).
#[derive(Default)]
pub(crate) struct Unseen {
    /// The layout and the scroll position of the answers, and when they were made.
    at: Option<(Place, Instant)>,
    known: HashMap<(NodeId, Option<PseudoElement>), bool>,
    /// The answers may be older than the layout: another look is due then.
    again: Option<Instant>,
}

/// What decides where boxes are: a number that every layout and transform changes, the scroll
/// offsets of the page (their bits) and of its scroll containers.
pub(crate) type Place = (u64, [u32; 2], lode_dom::NodeMap<(f32, f32)>);

/// Whether `style` paints further outside its box than [`UNSEEN_MARGIN`] allows, or where only
/// painting tells.
fn paints_far(style: &lode_css::ComputedStyle) -> bool {
    let limit = UNSEEN_MARGIN as f32 / 2.0;
    let shadow = |x: f32, y: f32, blur: f32, spread: f32| {
        x.abs().max(y.abs()) + blur * 2.0 + spread.max(0.0) > limit
    };
    !style.filter.is_empty()
        || style.outline_width + style.outline_offset > limit
        || (style.box_shadow.iter()).any(|s| shadow(s.offset_x, s.offset_y, s.blur, s.spread))
        || (style.text_shadow.iter()).any(|s| shadow(s.offset_x, s.offset_y, s.blur, 0.0))
}

/// Whether the box at `[x, y, width, height]` in the viewport is out of view.
fn far([x, y, w, h]: [f64; 4], size: lode_layout::Size) -> bool {
    x + w < -UNSEEN_MARGIN
        || y + h < -UNSEEN_MARGIN
        || x > f64::from(size.width) + UNSEEN_MARGIN
        || y > f64::from(size.height) + UNSEEN_MARGIN
}

/// Whether a change that is only painted moves what the element shows, or lets it reach from out of
/// view into it: what decides a [`Place`] without a layout.
pub(crate) fn moves(old: &lode_css::ComputedStyle, new: &lode_css::ComputedStyle) -> bool {
    old.transform != new.transform
        || old.individual_transforms != new.individual_transforms
        || old.transform_origin != new.transform_origin
        || old.clip_path != new.clip_path
        || old.svg != new.svg
        || old.svg_own != new.svg_own
        || paints_far(old) != paints_far(new)
}

impl Page {
    /// Whether the background of `node` may be the one of the canvas, which is everywhere.
    fn paints_canvas(&self, node: NodeId) -> bool {
        let root = self.document.document_element();
        Some(node) == root
            || (self.document.element(node)).is_some_and(|e| e.name == "body")
                && self.document.dom_parent(node) == root
    }

    /// See [`Place`].
    pub(crate) fn place(&self, counters: &crate::DebugCounters, scroll_y: f32) -> Place {
        (
            counters.relayouts + self.moves,
            [self.scroll_x.to_bits(), scroll_y.to_bits()],
            self.offsets.clone(),
        )
    }
}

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

/// Samples the page's animations and transitions at the document timeline's current time when a
/// script read causes a style flush (Web Animations 1 §5.4, CSSOM View). Only elements with
/// animations are sampled: a page with none does constant work, nothing is painted, and the
/// changed elements are restyled through the ordinary dirty set. The timeline time is the
/// frame's time, so repeated reads in one task see the same values.
pub(crate) fn sample_at(page: &mut Page, now: Option<Instant>) {
    let Some(now) = now else {
        return;
    };
    for n in page.transitions.tick(now) {
        page.dirty.animate_element(&page.document, n);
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
            let mut budget = crate::frames::EventBudget::new(page.shared_frames());
            let env = page.layout_env();
            if page.subframes.tick_transitions(
                now,
                &page.document,
                &mut budget,
                &mut reported,
                &env,
            ) {
                page.frames_changed = true;
            }
            self.frame_events(reported);
            for (window, target, event) in std::mem::take(&mut budget.later) {
                if let Some((
                    crate::frame_script::Delivery::Done {
                        mutated, events, ..
                    },
                    url,
                )) = self.deliver_to_frame(window, target, &event)
                {
                    if let Some(page) = self.page.as_mut() {
                        page.paint_stale |= mutated;
                    }
                    self.frame_events(events.into_iter().map(|e| (url.clone(), e)).collect());
                }
            }
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.transitions.running() == 0 && !page.transitions.has_events() {
            return;
        }
        let place = page.place(&self.counters, self.scroll_y);
        let size = self.viewport.css_size();
        let mut unseen = std::mem::take(&mut page.unseen);
        unseen.again = None;
        if let Some((last, made)) = &unseen.at
            && *last != place
        {
            // A layout every frame would have it look for them every frame.
            let until = *made + UNSEEN_FOR;
            if (&last.1, &last.2) == (&place.1, &place.2) && now < until {
                unseen.again = Some(until);
            } else {
                unseen.at = None;
            }
        }
        if unseen.at.is_none() {
            unseen.known.clear();
            unseen.at = Some((place, now));
        }
        let mut transitions = std::mem::take(&mut page.transitions);
        let changed = {
            let page = &*page;
            let scrolled = std::cell::OnceCell::new();
            let known = &mut unseen.known;
            let scroll = (page.scroll_x, self.scroll_y);
            let mut look = |node: NodeId, pseudo: Option<PseudoElement>| {
                *known.entry((node, pseudo)).or_insert_with(|| {
                    if page.paints_canvas(node) {
                        return false;
                    }
                    let layout = if page.offsets.is_empty() {
                        &page.layout
                    } else {
                        scrolled
                            .get_or_init(|| lode_layout::apply_scroll(&page.layout, &page.offsets))
                    };
                    let doc = (&page.document, &page.styles, &*page.fonts.ctx);
                    let layout = (layout, &page.boxes);
                    if let Some(which) = pseudo {
                        let style = page.styles.pseudo(node, which);
                        return style.is_some_and(|s| !paints_far(s))
                            && crate::cssom::generated_near(doc, layout, scroll, (node, which))
                                .is_some_and(|boxes| boxes.into_iter().all(|b| far(b, size)));
                    }
                    let below = page.document.flat_descendants(node);
                    let all = std::iter::once(node).chain(below);
                    let mut left = UNSEEN_ELEMENTS;
                    all.filter(|&n| page.document.element(n).is_some())
                        .all(|n| {
                            left = left.saturating_sub(1);
                            let Some(style) = page.styles.get(n) else {
                                return left > 0;
                            };
                            let at = crate::cssom::viewport_box(doc, layout, scroll, n);
                            left > 0 && !paints_far(style) && at.is_none_or(|b| far(b, size))
                        })
                })
            };
            transitions.tick_seen(
                now,
                lode_css::Unseen {
                    unseen: &mut look,
                    heard: &mut || {
                        (page.script.as_ref()).is_some_and(|s| s.hears_animations(&page.document))
                    },
                },
            )
        };
        page.transitions = transitions;
        page.unseen = unseen;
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
            event.event_animation = Some(Box::new(lode_js::dom::HostAnimation {
                node: e.node,
                animation: *e.animation,
            }));
            self.run_in_page(|host, doc| {
                if doc.get(e.node).is_some() {
                    host.dispatch(doc, lode_js::dom::HostTarget::Node(e.node), &event);
                }
            });
        }
    }

    /// When the page's transitions want the next frame: one frame after `now` while any run or
    /// events wait, later when nobody sees those that run.
    pub(crate) fn transitions_wakeup(&self, now: Instant) -> Option<Instant> {
        let page = self.page.as_ref()?;
        let frame = crate::script_loop::FRAME_INTERVAL;
        if page.subframes.animating() {
            return Some(now + frame);
        }
        let wake = page.transitions.next_wakeup(now, frame)?;
        Some(page.unseen.again.map_or(wake, |again| wake.min(again)))
    }

    /// Whether the page's transitions want every frame.
    pub(crate) fn transitions_run(&self, now: Instant) -> bool {
        let frame = now + crate::script_loop::FRAME_INTERVAL;
        self.transitions_wakeup(now)
            .is_some_and(|wake| wake <= frame)
    }
}
