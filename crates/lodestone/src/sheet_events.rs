//! The `load` and `error` events of `<link rel=stylesheet>`, `<link rel=preload as=style>` and
//! `<style>` elements (HTML §4.2.4, §4.2.6 and §4.6.7).
//!
//! A collection of a document's sheets (`stylesheets::author_sheets`) reports what each of these
//! elements loads and whether it is there with everything it imports. An element gets one event
//! per load: when it first names a sheet, when it names another one (`href`, `crossorigin`, the
//! text of a `<style>`), and when it comes back after a collection that did not see it. A sheet
//! that failed, or that imports one that failed, gives `error`. The document's owner dispatches
//! the events after the rendering update that applied the sheet and before the window's `load`,
//! never inside a script.
//!
//! The `media` attribute of an `as=style` preload is ignored. The `link_preload` module has the
//! other kinds of preload, whose events come the same way.

use lode_dom::{NodeId, NodeMap};
use url::Url;

use crate::crossorigin::CrossOrigin;
use crate::link_preload::PreloadKey;

/// Most `<link rel=preload as=style>` elements of a document that load.
pub(crate) const MAX_STYLE_PRELOADS: usize = 64;

/// What an element loads; an element that loads something else gets a new event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The sheet of a stylesheet `<link>`.
    Link(Url, CrossOrigin),
    /// The sheet a `<link rel=preload as=style>` fetches without applying it.
    Preload(Url, CrossOrigin),
    /// The file another `<link rel=preload>` fetches.
    File(PreloadKey),
    /// The text of a `<style>`, as a hash.
    Style(u64),
}

/// One element a collection saw: what it loads, and whether that worked (`None`: pending).
pub(crate) type Seen = (NodeId, Source, Option<bool>);

/// The events of one document's elements, kept in its `SheetCache`.
#[derive(Debug, Default)]
pub(crate) struct SheetEvents {
    /// Whether the document runs scripts: without them nothing is recorded.
    enabled: bool,
    /// The elements of the last collection, with whether the event of their load was queued.
    seen: NodeMap<(Source, bool)>,
    /// Events not dispatched yet: the element, and `load` or `error`.
    ready: Vec<(NodeId, bool)>,
}

impl SheetEvents {
    pub(crate) fn enable(&mut self) {
        self.enabled = true;
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    /// Takes over what a collection saw, in tree order, and queues the events that are due.
    pub(crate) fn collected(&mut self, seen: Vec<Seen>) {
        if !self.enabled {
            return;
        }
        let mut last = std::mem::take(&mut self.seen);
        for (node, source, outcome) in seen {
            let queued = last
                .remove(&node)
                .is_some_and(|(before, queued)| queued && before == source);
            if let (false, Some(ok)) = (queued, outcome) {
                self.ready.push((node, ok));
            }
            self.seen
                .insert(node, (source, queued || outcome.is_some()));
        }
    }

    /// What is only preloaded arrived (or failed) between two collections.
    pub(crate) fn preloaded(&mut self, what: &Source, ok: bool) {
        let mut nodes: Vec<NodeId> = Vec::new();
        for (node, (source, queued)) in &mut self.seen {
            if !*queued && source == what {
                *queued = true;
                nodes.push(*node);
            }
        }
        nodes.sort_unstable();
        self.ready.extend(nodes.into_iter().map(|n| (n, ok)));
    }

    pub(crate) fn is_ready(&self) -> bool {
        !self.ready.is_empty()
    }

    pub(crate) fn take(&mut self) -> Vec<(NodeId, bool)> {
        std::mem::take(&mut self.ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(name: &str) -> Source {
        let url = Url::parse(&format!("https://a.test/{name}")).unwrap();
        Source::Link(url, CrossOrigin::None)
    }

    fn nodes() -> (NodeId, NodeId) {
        let mut doc = lode_dom::Document::new();
        (
            doc.create_element("link", Vec::new()),
            doc.create_element("style", Vec::new()),
        )
    }

    #[test]
    fn one_event_per_load() {
        let (a, b) = nodes();
        let mut events = SheetEvents::default();
        events.collected(vec![(a, link("x"), Some(true))]);
        assert!(!events.is_ready(), "off until enabled");
        events.enable();
        events.collected(vec![
            (a, link("x"), None),
            (b, Source::Style(1), Some(true)),
        ]);
        assert_eq!(events.take(), [(b, true)]);
        // The link arrives; the style is seen again as it was.
        events.collected(vec![
            (a, link("x"), Some(false)),
            (b, Source::Style(1), Some(true)),
        ]);
        assert_eq!(events.take(), [(a, false)]);
        // The style has another text, and the link is gone; then it is back.
        events.collected(vec![(b, Source::Style(2), Some(true))]);
        assert_eq!(events.take(), [(b, true)]);
        events.collected(vec![(a, link("x"), Some(true))]);
        assert_eq!(events.take(), [(a, true)]);
        assert!(!events.is_ready());
    }

    #[test]
    fn a_preload_reports_when_it_arrives_and_not_again_when_collected() {
        let (a, b) = nodes();
        let url = Url::parse("https://a.test/x").unwrap();
        let preload = Source::Preload(url.clone(), CrossOrigin::None);
        let mut events = SheetEvents::default();
        events.enable();
        events.collected(vec![(a, preload.clone(), None), (b, link("x"), None)]);
        events.preloaded(&url, CrossOrigin::None, true);
        assert_eq!(events.take(), [(a, true)], "not the link that applies it");
        events.collected(vec![(a, preload, Some(true)), (b, link("x"), Some(true))]);
        assert_eq!(events.take(), [(b, true)]);
    }
}
