//! Keep the previous ancestor chain, including when layout moves under a stationary mouse.
use crate::{
    Modifiers, PointerButton, View,
    dom_events::{button_bit, mouse_event},
    pointer::Target,
};
use lode_dom::NodeId;
use lode_js::dom::HostEventKind;

#[derive(Default)]
pub(crate) struct Boundary {
    path: Vec<NodeId>,
    generation: u64,
    nodes: Vec<NodeId>,
    point: (f32, f32),
}

impl View {
    pub(crate) fn refresh_boundaries(&mut self) -> bool {
        let Some((x, y)) = self.pointer.last_point else {
            return false;
        };
        if self.scrollbar_dragging() {
            return false;
        }
        let target = (!self.over_scrollbar(x, y))
            .then(|| self.pointer_target(x, y))
            .flatten();
        self.update_boundaries(target.as_ref(), (x, y))
    }
    pub(crate) fn update_boundaries(
        &mut self,
        target: Option<&Target>,
        (x, y): (f32, f32),
    ) -> bool {
        if !self.dom_listening() {
            return false;
        }
        self.pointer.last_point = (x.is_finite() && y.is_finite()).then_some((x, y));
        let next = target
            .and_then(|t| t.dom_target(x, y))
            .filter(|(p, _, _)| self.press_allows(p))
            .and_then(|(path, node, point)| {
                let page = self.page.as_ref()?;
                let (doc, generation) = if path.is_empty() {
                    (&page.document, 0)
                } else {
                    let frame = page.subframes.frame_at(&path)?;
                    (frame.parts().0, frame.boundary_generation())
                };
                let nodes = std::iter::once(node)
                    .chain(doc.flat_ancestors(node))
                    .filter(|&n| doc.element(n).is_some())
                    .take(128)
                    .collect();
                Some(Boundary {
                    path,
                    point,
                    generation,
                    nodes,
                })
            })
            .unwrap_or_default();
        let old = std::mem::take(&mut self.pointer.boundary);
        let same = old.path == next.path && old.generation == next.generation;
        let common = if same {
            old.nodes
                .iter()
                .rev()
                .zip(next.nodes.iter().rev())
                .take_while(|(a, b)| a == b)
                .count()
        } else {
            0
        };
        let changed = !same || old.nodes != next.nodes;
        if changed {
            let send = |view: &mut Self, b: &Boundary, other: &Boundary, enter: bool| {
                let Some(&node) = b.nodes.first() else { return };
                if !b.path.is_empty()
                    && !view
                        .page
                        .as_ref()
                        .and_then(|p| p.subframes.frame_at(&b.path))
                        .is_some_and(|f| f.boundary_generation() == b.generation)
                {
                    return;
                }
                let point = if same && !enter && !other.nodes.is_empty() {
                    other.point
                } else {
                    b.point
                };
                let buttons = view.pointer.press.map_or(0, |(b, _)| button_bit(b));
                let mut e = mouse_event(
                    "",
                    point,
                    PointerButton::Primary,
                    buttons,
                    Modifiers::default(),
                    0,
                );
                if same {
                    e.related = other.nodes.first().copied()
                }
                let changed = &b.nodes[..b.nodes.len() - common];
                for prefix in ["pointer", "mouse"] {
                    let pointer = prefix == "pointer";
                    if pointer && view.touch_mouse {
                        continue;
                    }
                    e.kind = if pointer {
                        HostEventKind::Pointer
                    } else {
                        HostEventKind::Mouse
                    };
                    e.button = if pointer { -1 } else { 0 };
                    e.bubbles = true;
                    e.cancelable = true;
                    e.type_ = format!("{prefix}{}", if enter { "over" } else { "out" });
                    if e.related != Some(node) {
                        view.event_position(&b.path, node, point, &mut e);
                        view.dom_event_at(&b.path, node, &e);
                    }
                    e.bubbles = false;
                    e.cancelable = false;
                    e.type_ = format!("{prefix}{}", if enter { "enter" } else { "leave" });
                    for i in 0..changed.len() {
                        let id = changed[if enter { changed.len() - 1 - i } else { i }];
                        view.event_position(&b.path, id, point, &mut e);
                        view.dom_event_at(&b.path, id, &e);
                    }
                }
            };
            send(self, &old, &next, false);
            send(self, &next, &old, true);
        }
        self.pointer.boundary = next;
        changed
    }
}
