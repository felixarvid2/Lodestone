//! Same-document navigation, scroll restore and embedder error pages (M3.5).
//!
//! - A navigation to the current document's URL that only changes the fragment (a link click,
//!   `load_url`, back or forward between such entries) does not fetch or rebuild the page: it
//!   pushes (or selects) a history entry, scrolls and emits `UrlChanged` with the navigation's
//!   id. No `NavigationStarted` and no `LoadFinished`: nothing loads. The delegate is still
//!   asked (a deny is `LoadFailed { Denied }`).
//! - The scroll target of a fragment is the element with that `id` (tried as written, then
//!   percent-decoded), else the first `<a name>`; an empty fragment, `top` (any case) and a
//!   fragment that matches nothing scroll to the top. The spec leaves the scroll alone for a
//!   missing target; this engine goes to the top, so that loading `#missing` and clicking it show
//!   the same position. The target's position is the top of its scroll snap area (its border
//!   box grown by its `scroll-margin`); an element without a box of its own (an empty inline
//!   `<a name>`, `display: none`) uses the first box or text that follows it in tree order.
//!   Scroll containers around the target scroll it to their top edge too (the page then scrolls
//!   to where the target ended up), as do each container's `scroll-padding`-inset region and
//!   the viewport's (the root element's); see the `scroll` module. Horizontal alignment is not
//!   done.
//! - Every history entry remembers the scroll position it had when it was left; back and forward
//!   restore it (clamped to the document), after the page was rebuilt or between fragment
//!   entries. Reload and new navigations start at the top (or the fragment's target).

use std::rc::Rc;

use lode_dom::{NodeId, NodeMap, NodeSet};
use lode_layout::{LayoutBox, Rect};

use crate::{
    Encoding, HistoryEntry, LoadError, NavTarget, NavigationCause, NavigationDecision,
    NavigationId, NavigationRequest, Origin, Source, Url, View, ViewEvent,
};

/// Bounded, case-insensitive search over the text of one inline flow at a
/// time. KMP retains only the prefix table and the origins of the last
/// needle-length characters. A match can span text nodes, comments and inline
/// markup, but never a block, a hard break or a non-searchable subtree.
pub(crate) fn first_text_match(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    query: &str,
) -> Option<NodeId> {
    use lode_css::{ContentVisibility, Display};
    use lode_dom::NodeData;

    let needle: Vec<_> = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return None;
    }
    let mut prefix = vec![0; needle.len()];
    let mut matched = 0;
    for i in 1..needle.len() {
        while matched > 0 && needle[i] != needle[matched] {
            matched = prefix[matched - 1]
        }
        if needle[i] == needle[matched] {
            matched += 1
        }
        prefix[i] = matched;
    }
    let mut origins = vec![doc.root(); needle.len()];
    let mut at = 0;
    matched = 0;
    let mut remaining = 1usize << 20;
    // At most a next sibling and a boundary per level. Do not recurse into
    // untrusted markup or allocate a list proportional to a wide sibling set.
    let mut stack = vec![(doc.root(), false)];
    while let Some((id, exit)) = stack.pop() {
        if exit {
            matched = 0;
            continue;
        }
        let node = doc.get(id)?;
        if let Some(next) = node.next_sibling() {
            stack.push((next, false))
        }
        match node.data() {
            NodeData::Text(text) => {
                remaining = remaining.checked_sub(text.len())?;
                for c in text.chars().flat_map(char::to_lowercase) {
                    origins[at] = id;
                    at = (at + 1) % needle.len();
                    while matched > 0 && needle[matched] != c {
                        matched = prefix[matched - 1]
                    }
                    if needle[matched] == c {
                        matched += 1
                    }
                    if matched == needle.len() {
                        return Some(origins[at]);
                    }
                }
            }
            NodeData::Element(el) => {
                let hidden = el.attr("hidden");
                let until = hidden.is_some_and(|s| s.eq_ignore_ascii_case("until-found"));
                let style = styles.get(id);
                if matches!(
                    el.name.as_str(),
                    "script" | "style" | "head" | "template" | "br"
                ) || hidden.is_some() && !until
                    || style.is_some_and(|s| {
                        s.display == Display::None
                            || !until && s.content_visibility == ContentVisibility::Hidden
                    })
                {
                    matched = 0;
                    continue;
                }
                if until
                    || doc.is_details(id)
                    || style
                        .is_some_and(|s| !matches!(s.display, Display::Inline | Display::Contents))
                {
                    matched = 0;
                    stack.push((id, true))
                }
            }
            _ => {}
        }
        if let Some(child) = node.first_child() {
            stack.push((child, false))
        }
    }
    None
}

/// Both URLs are equal when their fragments are ignored.
fn same_except_fragment(a: &Url, b: &Url) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    a.set_fragment(None);
    b.set_fragment(None);
    a == b
}

/// Percent-decodes `s` as UTF-8 (invalid escapes stay as written, invalid bytes become U+FFFD).
pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The element a fragment names: `id` (as written, then decoded), else the first `a[name]`.
pub(crate) fn indicated_element(doc: &lode_dom::Document, fragment: &str) -> Option<NodeId> {
    let decoded = percent_decode(fragment);
    let all: Vec<NodeId> = doc.tree_descendants(doc.root()).collect();
    let by_id = |want: &str| {
        all.iter()
            .copied()
            .find(|&n| doc.element(n).and_then(|e| e.id()) == Some(want))
    };
    let by_name = |want: &str| {
        all.iter().copied().find(|&n| {
            doc.element(n)
                .is_some_and(|e| e.name == "a" && e.attr("name") == Some(want))
        })
    };
    by_id(fragment)
        .or_else(|| by_id(&decoded))
        .or_else(|| by_name(fragment))
        .or_else(|| by_name(&decoded))
}

/// Smallest y of every node that has a box, a line, a text run or an inline fragment, in
/// document px. Layout coordinates are parent-relative, so the walk accumulates the offsets of
/// the boxes above on an explicit stack.
fn collect_positions(root: &LayoutBox, out: &mut NodeMap<f32>) {
    let mut put = |n: NodeId, y: f32| {
        let e = out.entry(n).or_insert(y);
        *e = e.min(y);
    };
    // (box, document position of its parent's content-box origin)
    let mut stack: Vec<(&LayoutBox, lode_layout::Point)> =
        vec![(root, lode_layout::Point::default())];
    while let Some((b, frame)) = stack.pop() {
        let own = lode_layout::content_origin(b, frame);
        if let Some(n) = b.node {
            put(n, lode_layout::placed_border_box(b, frame).y);
        }
        for line in &b.lines {
            for f in &line.fragments {
                put(f.node, own.y + line.rect.y);
            }
            for ib in &line.inline_boxes {
                put(ib.node, own.y + ib.rect.y);
            }
        }
        // The order does not matter: the minimum is taken.
        stack.extend(b.children.iter().map(|c| (c, own)));
        for line in &b.lines {
            stack.extend(line.atomics.iter().map(|a| (&a.layout, own)));
        }
    }
}

/// The node whose box a fragment names (the target, else the next node with a box in tree
/// order) and its top in unscrolled layout coordinates; `None` for the top of the page (an
/// empty fragment, `top`, a missing target). The node is `None` when nothing follows the target
/// (the end of the document).
pub(crate) fn fragment_target(
    doc: &lode_dom::Document,
    layout: &lode_layout::LayoutTree,
    fragment: &str,
) -> Option<(Option<NodeId>, f32)> {
    if fragment.is_empty() {
        return None;
    }
    let target = indicated_element(doc, fragment)?;
    let root = layout.root.as_ref()?;
    let mut positions = NodeMap::default();
    collect_positions(root, &mut positions);
    let found = doc
        .descendants(doc.root())
        .skip_while(|&n| n != target)
        .find_map(|n| positions.get(&n).map(|y| (n, *y)));
    Some(match found {
        Some((n, y)) => (Some(n), y.max(0.0)),
        None => (None, layout.document_height.max(0.0)),
    })
}

impl View {
    /// Handles `target` as a same-document navigation if it is one; false means "load it".
    pub(crate) fn try_same_document(
        &mut self,
        id: NavigationId,
        cause: NavigationCause,
        target: &NavTarget,
    ) -> bool {
        let (Some(cur), Some(page)) = (self.history_index, self.page.as_ref()) else {
            return false;
        };
        let Some(current) = self.history.get(cur) else {
            return false;
        };
        let (url, traverse) = match target {
            NavTarget::Push(e) | NavTarget::Replace(e)
                if matches!(
                    cause,
                    NavigationCause::Embedder
                        | NavigationCause::LinkClick
                        | NavigationCause::Script
                ) && matches!(e.source, Source::Url)
                    && (e.url.fragment().is_some()
                        || (cause == NavigationCause::Script && page.url.fragment().is_some()))
                    && same_except_fragment(&page.url, &e.url) =>
            {
                (e.url.clone(), None)
            }
            NavTarget::Traverse { index, entry }
                if cause == NavigationCause::BackForward
                    && self
                        .history
                        .get(*index)
                        .is_some_and(|t| t.doc == current.doc) =>
            {
                (entry.url.clone(), Some(*index))
            }
            _ => return false,
        };
        let mut url = url;
        let text = crate::text_fragment::take_directive(&mut url);
        let request = NavigationRequest {
            url: url.clone(),
            cause,
            referrer: None,
            replaces: false,
            post: None,
        };
        if self.delegate.navigation_request(&request) == NavigationDecision::Deny {
            self.fail_load(id, url.to_string(), LoadError::Denied);
            self.navigation_signal("denied");
            return true;
        }
        let old_url = page.url.clone();
        self.save_scroll();
        let y = match traverse {
            Some(index) => {
                self.history_index = Some(index);
                if self.history[index].manual {
                    self.scroll_y
                } else {
                    self.history[index].scroll
                }
            }
            None => {
                let current = &self.history[cur];
                let mut entry = HistoryEntry::new(url.clone(), current.source.clone());
                entry.doc = current.doc;
                entry.manual = current.manual;
                let replace = current.url == url || matches!(target, NavTarget::Replace(_));
                if current.url == url {
                    entry.state = current.state.clone();
                }
                let y = match self.show_text_fragment(text.as_deref()) {
                    Some(y) => y,
                    None => self.scroll_to_fragment(url.fragment().unwrap_or("")),
                };
                if replace {
                    self.history[cur] = entry;
                } else {
                    self.history.truncate(cur + 1);
                    self.history.push(entry);
                    self.history_index = Some(cur + 1);
                }
                y
            }
        };
        if let Some(page) = self.page.as_mut() {
            page.url = url.clone();
            page.base = crate::base_url::document_base(&page.document, &url);
        }
        let target_changed = self.set_fragment_target(url.fragment());
        let before = self.scroll_y;
        self.set_scroll(y);
        if let Some(e) = self.history_index.and_then(|i| self.history.get_mut(i)) {
            e.scroll = self.scroll_y;
        }
        self.events.push_back(ViewEvent::UrlChanged {
            nav: id,
            url: url.clone(),
        });
        self.same_document_events(old_url, url, traverse.is_some());
        if self.scroll_y != before || target_changed {
            self.invalidate_frame();
        }
        true
    }

    /// Updates the document's `:target` element to the one `fragment` names (`None` for no
    /// fragment, an empty one or one that names nothing) when an author sheet uses `:target` or
    /// `:target-within`. Returns whether the target changed; the document logs the state change,
    /// so the next rendering update restyles the elements the old and new chains reach.
    pub(crate) fn set_fragment_target(&mut self, fragment: Option<&str>) -> bool {
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        if !page.target_rules {
            return false;
        }
        let wanted = fragment
            .filter(|f| !f.is_empty())
            .and_then(|f| indicated_element(&page.document, f));
        page.document.set_target(wanted)
    }

    /// Index and length of this View's committed session history. A host
    /// switching renderers can distinguish traversal from URL replacement
    /// without inspecting the state or URLs of inactive documents.
    pub fn history_position(&self) -> Option<(usize, usize)> {
        self.history_index.map(|index| (index, self.history.len()))
    }

    /// Stores the current scroll position in the current history entry.
    pub(crate) fn save_scroll(&mut self) {
        let y = self.scroll_y;
        if let Some(e) = self.history_index.and_then(|i| self.history.get_mut(i)) {
            e.scroll = y;
        }
    }

    /// Scrolls to `y`, clamped to the document (no event; callers invalidate).
    pub(crate) fn set_scroll(&mut self, y: f32) {
        self.scroll_y = if y.is_finite() { y } else { 0.0 };
        self.clamp_scroll();
        let scroll_y = self.scroll_y;
        if let Some(page) = self.page.as_mut().filter(|p| p.paint_follows_scroll()) {
            page.rebuild_paint(scroll_y);
            self.counters.display_list_builds += 1;
        }
    }

    /// The scroll offset of the current page's URL fragment (`0` without one); scrolls the
    /// target's scroll containers.
    pub(crate) fn fragment_scroll_y(&mut self) -> f32 {
        let fragment = self
            .page
            .as_ref()
            .and_then(|p| p.url.fragment().map(str::to_owned));
        fragment.map_or(0.0, |f| self.scroll_to_fragment(&f))
    }

    // Snapshot ids, then validate them again after every beforematch handler.
    pub(crate) fn reveal_until_found(&mut self, node: NodeId) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let doc = &page.document;
        let path: Vec<_> = std::iter::once(node)
            .chain(doc.flat_ancestors(node))
            .take(256)
            .collect();
        let mut changed = false;
        for id in path {
            let Some(page) = self.page.as_ref() else {
                return;
            };
            let doc = &page.document;
            if doc.get(node).is_none()
                || doc.get(id).is_none()
                || !doc.is_flat_inclusive_ancestor(id, node)
            {
                break;
            }
            let hidden = doc
                .element(id)
                .and_then(|e| e.attr("hidden"))
                .is_some_and(|v| v.eq_ignore_ascii_case("until-found"));
            let details = doc.is_details(id)
                && id != node
                && doc.element(id).is_some_and(|e| e.attr("open").is_none())
                && !doc
                    .first_summary(id)
                    .is_some_and(|s| doc.is_flat_inclusive_ancestor(s, node));
            if !hidden && !details {
                continue;
            }
            if hidden {
                self.dom_event_at(
                    &[],
                    id,
                    &lode_js::dom::HostEvent::new("beforematch", true, false),
                );
            }
            let Some(page) = self.page.as_mut() else {
                return;
            };
            let doc = &mut page.document;
            if doc.get(node).is_none()
                || doc.get(id).is_none()
                || !doc.is_inclusive_ancestor(doc.root(), node)
                || !doc.is_flat_inclusive_ancestor(id, node)
            {
                break;
            }
            if hidden {
                if !doc
                    .element(id)
                    .and_then(|e| e.attr("hidden"))
                    .is_some_and(|v| v.eq_ignore_ascii_case("until-found"))
                {
                    break;
                }
                doc.remove_attribute(id, "hidden");
            }
            if details {
                doc.set_attribute(id, "open", "");
            }
            changed = true;
        }
        if changed {
            self.state_changed();
            self.flush_rendering(false);
        }
    }

    /// The embedding application supplies the search and must explicitly grant it.
    /// Search only text nodes in the current document. No data leaves the view.
    pub fn find_in_page(&mut self, query: &str) -> bool {
        if query.is_empty() || query.len() > 1024 {
            return false;
        }
        let Some(host) = self
            .page
            .as_ref()
            .and_then(|p| p.script.as_ref())
            .and_then(|s| s.windows.clone())
        else {
            return false;
        };
        let origin = std::cell::RefCell::new(None);
        let request = crate::WebRequest::FindInPage;
        let grant = host.permission(request.clone(), &|s| {
            origin.replace(Some(s));
        });
        if let Some(origin) = origin.into_inner() {
            self.events
                .push_back(ViewEvent::WebPermission { origin, request })
        }
        if grant != crate::WebDecision::Grant {
            return false;
        }
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let Some(target) = first_text_match(&page.document, &page.styles, query) else {
            return false;
        };
        self.reveal_until_found(target);
        let Some(page) = self.page.as_ref() else {
            return false;
        };
        let mut positions = NodeMap::default();
        if let Some(root) = page.layout.root.as_ref() {
            collect_positions(root, &mut positions)
        }
        let Some(&y) = positions.get(&target) else {
            return false;
        };
        self.set_scroll(y);
        true
    }

    /// Aligns the fragment's target to the top of each scroll container around it and returns
    /// the page offset that does the same for the viewport (`0` for no target).
    pub(crate) fn scroll_to_fragment(&mut self, fragment: &str) -> f32 {
        let Some(page) = self.page.as_ref() else {
            return 0.0;
        };
        if let Some(target) = indicated_element(&page.document, fragment) {
            self.reveal_until_found(target);
        }
        let Some(page) = self.page.as_ref() else {
            return 0.;
        };
        let Some((node, y)) = fragment_target(&page.document, &page.layout, fragment) else {
            return 0.0;
        };
        let Some(node) = node else {
            return y;
        };
        let mut wanted = NodeSet::default();
        wanted.insert(node);
        let rect = page.element_rects(&wanted).get(&node).copied();
        let rect = Rect {
            y,
            ..rect.unwrap_or(Rect {
                x: 0.0,
                y,
                width: 0.0,
                height: 0.0,
            })
        };
        // The target's scroll snap area (see `reveal_in_containers`) is aligned to the padded top
        // edge of each container, then of the viewport (the root element's `scroll-padding`).
        let target = self.reveal_in_containers(node, rect, true);
        self.reveal_viewport_x(target);
        let y = target.y;
        let y = (y - self.viewport_padding().top).max(0.0);
        self.snap_viewport_y(y)
    }

    /// The current document's origin: that of its URL, except for HTML given to
    /// [`View::load_html`] and for error pages, which are opaque whatever their URL says
    /// (design D10). This identity gates web storage and cookies before parsing starts.
    /// Stylesheet and image requests still use the document URL as initiator.
    pub fn document_origin(&self) -> Option<&Origin> {
        self.page.as_ref().map(|p| &p.origin)
    }

    /// Shows `html` as the page for `failed_url` after a failed load (the embedder's own error
    /// page; with [`crate::EngineConfig::error_pages`] the engine does this itself with a built-in
    /// page). A new history entry is committed for `failed_url`, so reload and a later
    /// back/forward retry the real URL; the page has an opaque origin, emits `UrlChanged` (no
    /// `LoadFinished`) and runs at once, whatever the [`crate::LoadMode`]. Navigations in flight
    /// are cancelled; no delegate call (the embedder asked for it).
    pub fn load_error_page(&mut self, html: &str, failed_url: Url) -> NavigationId {
        let id = NavigationId(self.next_navigation);
        self.next_navigation += 1;
        self.abort_inflight();
        let entry = HistoryEntry::new(failed_url.clone(), Source::Url);
        let target = NavTarget::Push(entry);
        self.prepare_script_position(&target);
        self.commit_page(
            id,
            failed_url,
            Rc::from(html),
            Encoding::Utf8,
            Origin::opaque(),
            false,
        );
        self.record_history(target, None, None);
        id
    }
}
