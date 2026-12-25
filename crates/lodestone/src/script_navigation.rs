//! Page-initiated navigation. The JS realm holds a projection of the current
//! history entry. pushState/replaceState are immediately visible there. The
//! view applies those edits when it gets its page back, and performs at most
//! one queued navigation per pump, never re-entering a running script.

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use lode_dom::{Document, NodeId};
use lode_js::dom::{
    HostEvent, HostTarget,
    navigation::{Edit, Follow, Navigation, Position, Request},
};

use crate::{
    HistoryEntry, NavTarget, NavigationCause, NavigationId, Source, Url, View, ViewEvent,
    base_url::document_base,
    frames::{FrameDoc, without_fragment},
    pointer::{self, Link},
    referrer::NavReferrer,
    submit,
};

// HTML's URL rewrite rules. Comparing only the origin would also let a page
// rewrite credentials or change the path of a file URL.
pub(crate) fn can_rewrite(old: &Url, new: &Url) -> bool {
    if old.scheme() != new.scheme()
        || old.username() != new.username()
        || old.password() != new.password()
        || old.host() != new.host()
        || old.port() != new.port()
    {
        return false;
    }
    match old.scheme() {
        "http" | "https" => true,
        "file" => old.path() == new.path(),
        _ => old.path() == new.path() && old.query() == new.query(),
    }
}

enum Action {
    Load {
        entry: HistoryEntry,
        replace: bool,
    },
    Traverse(i32),
    Submit {
        form: NodeId,
        plan: submit::Plan,
    },
    Follow {
        link: Link,
        /// The page may open a new view (transient user activation).
        activated: bool,
        /// `window.open()`: a name no frame has is a new view, not this one.
        open: bool,
    },
    /// A script of a frame sent an ancestor elsewhere: `_top` or `_parent`.
    Above {
        url: Url,
        target: &'static str,
        referrer: Box<NavReferrer>,
    },
}

/// What a script of a frame document asks the view for.
pub(crate) enum FrameAction {
    Submit(submit::Plan),
    Reload,
    /// To follow a link, or to go somewhere itself (no `target`).
    Go {
        url: Url,
        target: Option<String>,
        referrer: Option<Box<NavReferrer>>,
        /// `window.open()`: a name no frame has is a new view, not this frame.
        open: bool,
    },
}

/// Form submissions that wait for the next pump; the oldest are dropped.
const MAX_SUBMISSIONS: usize = 16;

/// Queues `action`. Every form has a planned navigation of its own, which a later submission of
/// that form replaces (HTML §4.10.21.3): forms can have different targets. Of the others only
/// the last counts, as they all navigate the page.
fn enqueue(pending: &mut Vec<Action>, action: Action) {
    pending.retain(|a| match (a, &action) {
        (Action::Submit { form: a, .. }, Action::Submit { form: b, .. }) => a != b,
        (Action::Submit { .. }, _) | (_, Action::Submit { .. }) => true,
        _ => false,
    });
    let submissions = |a: &Action| matches!(a, Action::Submit { .. });
    if submissions(&action)
        && pending.iter().filter(|a| submissions(a)).count() >= MAX_SUBMISSIONS
        && let Some(oldest) = pending.iter().position(submissions)
    {
        pending.remove(oldest);
    }
    pending.push(action);
}

/// Frames that scripts of the page navigated and no pump has started yet; more are dropped.
const MAX_FRAME_REQUESTS: usize = 64;

/// `iframe.contentWindow.location.replace(url)`: the iframe, the URL and the referrer.
type FrameRequest = (NodeId, Url, NavReferrer);

pub(crate) struct ScriptNavigation {
    pub(crate) model: Rc<RefCell<Navigation>>,
    pending: Rc<RefCell<Vec<Action>>>,
    frames: Rc<RefCell<Vec<FrameRequest>>>,
    /// The clicked `javascript:` links whose scripts have not run (see [`link_script`]).
    scripts: LinkScripts,
    // Parsing and the initial load event precede the host's history commit.
    active: bool,
}

/// Clicked `javascript:` links whose scripts wait; more are dropped.
const MAX_LINK_SCRIPTS: usize = 16;

type LinkScripts = Rc<RefCell<VecDeque<String>>>;

/// The script of the `javascript:` link that a click on `node` activates: the nearest HTML
/// `<a href>` or `<area href>` from `node` up, unless a form control is nearer. It runs in the
/// link's own document only, so a link with another `target` than `_self` has none, nor does a
/// download.
fn link_script(doc: &Document, node: NodeId) -> Option<String> {
    let mut cur = Some(node);
    while let Some(n) = cur {
        if let Some(el) = doc.element(n).filter(|_| doc.is_html_element(n)) {
            match (el.name.as_str(), el.attr("href")) {
                ("a" | "area", Some(href)) => {
                    let own = pointer::link_target(doc, n)
                        .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("_self"));
                    if !own || el.attr("download").is_some() {
                        return None;
                    }
                    let url = Url::parse(href.trim()).ok()?;
                    let code = url.as_str().strip_prefix("javascript:")?;
                    return Some(crate::fragment::percent_decode(code));
                }
                ("button" | "input" | "select" | "textarea" | "label" | "summary", _) => {
                    return None;
                }
                _ => {}
            }
        }
        cur = doc.flat_parent(n);
    }
    None
}

fn queue_link_script(queue: &LinkScripts, doc: &Document, node: NodeId) -> bool {
    let mut queue = queue.borrow_mut();
    let script = (queue.len() < MAX_LINK_SCRIPTS)
        .then(|| link_script(doc, node))
        .flatten();
    let queued = script.is_some();
    queue.extend(script);
    queued
}

/// The link a script follows, with its attributes as they are now: the page can remove it before
/// the navigation runs.
fn link(doc: &Document, source: &Url, follow: Follow, policy: lode_net::ReferrerPolicy) -> Link {
    let Follow {
        node, url, target, ..
    } = follow;
    match node {
        Some(node) => Link {
            target: pointer::link_target(doc, node),
            // The page's origin is that of its URL, unless it is opaque: then nothing is.
            download: pointer::download_hint(doc, node, &url, |url| {
                lode_net::Origin::of(source).same_origin(&lode_net::Origin::of(url))
            }),
            referrer: crate::referrer::navigation_referrer(doc, node, source, policy),
            url,
        },
        None => Link {
            url,
            target,
            download: None,
            referrer: Some(Box::new(NavReferrer {
                source: source.clone(),
                policy,
            })),
        },
    }
}

impl ScriptNavigation {
    pub(crate) fn new(
        url: Url,
        target: Option<(Url, Position)>,
        header_policy: lode_net::ReferrerPolicy,
    ) -> Self {
        let mut position = target.map_or(
            Position {
                index: 0,
                length: 1,
                state: None,
                manual: false,
            },
            |(requested, mut pos)| {
                // The final response may be a redirect to another origin.
                if !can_rewrite(&requested, &url) {
                    pos.state = None;
                    pos.manual = false;
                }
                pos
            },
        );
        position.length = position.length.max(1);
        let pending = Rc::new(RefCell::new(Vec::new()));
        let queue = Rc::clone(&pending);
        let frames = Rc::new(RefCell::new(Vec::new()));
        let frame_queue = Rc::clone(&frames);
        let scripts = LinkScripts::default();
        let script_queue = Rc::clone(&scripts);
        let mut model = Navigation::new(
            url,
            position,
            document_base,
            can_rewrite,
            move |doc, source, request| {
                let policy = || crate::referrer::document_policy(doc, header_policy);
                let request = match request {
                    Request::Frame { iframe, url } => {
                        let mut frames = frame_queue.borrow_mut();
                        // The last navigation of a frame counts.
                        frames.retain(|(n, ..): &FrameRequest| *n != iframe);
                        if frames.len() < MAX_FRAME_REQUESTS {
                            let referrer = NavReferrer {
                                source: source.clone(),
                                policy: policy(),
                            };
                            frames.push((iframe, url, referrer));
                        }
                        return;
                    }
                    Request::LinkScript(node) => {
                        queue_link_script(&script_queue, doc, node);
                        return;
                    }
                    request => request,
                };
                let action = match request {
                    // The page is its own top.
                    Request::Frame { .. } | Request::Above { .. } | Request::LinkScript(_) => {
                        return;
                    }
                    Request::Load { url, replace } => {
                        let mut entry = HistoryEntry::new(url, Source::Url);
                        entry.referrer = Some(Box::new(NavReferrer {
                            source: source.clone(),
                            policy: policy(),
                        }));
                        Action::Load { entry, replace }
                    }
                    Request::Traverse(delta) => Action::Traverse(delta),
                    Request::Follow(follow) => Action::Follow {
                        activated: follow.activated,
                        open: follow.node.is_none(),
                        link: link(doc, source, follow, policy()),
                    },
                    Request::Submit {
                        form,
                        submitter,
                        entries,
                        files,
                    } => Action::Submit {
                        form,
                        // Snapshot successful controls and submitter overrides now.
                        plan: {
                            let direction = |node| lode_dom::forms::html_direction(doc, node);
                            submit::plan(
                                doc,
                                source,
                                source,
                                &document_base(doc, source),
                                form,
                                submitter,
                                entries,
                                files,
                                &direction,
                                policy(),
                            )
                        },
                    },
                };
                enqueue(&mut queue.borrow_mut(), action);
            },
        );
        model.fragments_at_once();
        Self {
            model: Rc::new(RefCell::new(model)),
            pending,
            frames,
            scripts,
            active: false,
        }
    }

    /// A click on `node` that nothing canceled: if that activates a `javascript:` link, its
    /// script runs in the document's own context at the next turn. Whether it did.
    pub(crate) fn click_link_script(&self, doc: &Document, node: NodeId) -> bool {
        queue_link_script(&self.scripts, doc, node)
    }

    pub(crate) fn has_link_script(&self) -> bool {
        !self.scripts.borrow().is_empty()
    }

    pub(crate) fn take_link_script(&self) -> Option<String> {
        self.scripts.borrow_mut().pop_front()
    }
}

impl ScriptNavigation {
    /// The model of a frame document at `url`: what its scripts ask for (`location`,
    /// `link.click()`, `form.submit()`) is queued for the view (see [`FrameAction`]), the last
    /// only. A frame has no history: traversals are dropped, but for a reload. `referrer_source`
    /// replaces the document URL as the referrer source (a `blob:` document's `blob:` URL, which
    /// sends none).
    pub(crate) fn frame(
        (url, shown): (Url, Url),
        referrer_source: Option<Url>,
        header_policy: lode_net::ReferrerPolicy,
    ) -> Self {
        let position = Position {
            index: 0,
            length: 1,
            state: None,
            manual: false,
        };
        let pending = Rc::new(RefCell::new(Vec::new()));
        let queue = Rc::clone(&pending);
        let scripts = LinkScripts::default();
        let script_queue = Rc::clone(&scripts);
        let mut model = Navigation::new(
            url,
            position,
            document_base,
            can_rewrite,
            move |doc, source, request| {
                let policy = crate::referrer::document_policy(doc, header_policy);
                let from = referrer_source.as_ref().unwrap_or(source);
                let action = match request {
                    Request::Load { url, replace } => {
                        let mut entry = HistoryEntry::new(url, Source::Url);
                        entry.referrer = Some(Box::new(NavReferrer {
                            source: from.clone(),
                            policy,
                        }));
                        Action::Load { entry, replace }
                    }
                    Request::Above { top, url } => Action::Above {
                        url,
                        target: if top { "_top" } else { "_parent" },
                        referrer: Box::new(NavReferrer {
                            source: from.clone(),
                            policy,
                        }),
                    },
                    Request::Traverse(0) => Action::Traverse(0),
                    Request::Traverse(_) | Request::Frame { .. } => return,
                    Request::LinkScript(node) => {
                        queue_link_script(&script_queue, doc, node);
                        return;
                    }
                    Request::Follow(follow) => Action::Follow {
                        activated: follow.activated,
                        open: follow.node.is_none(),
                        link: link(doc, from, follow, policy),
                    },
                    Request::Submit {
                        form,
                        submitter,
                        entries,
                        files,
                    } => Action::Submit {
                        form,
                        plan: {
                            let direction = |node| lode_dom::forms::html_direction(doc, node);
                            submit::plan(
                                doc,
                                source,
                                from,
                                &document_base(doc, source),
                                form,
                                submitter,
                                entries,
                                files,
                                &direction,
                                policy,
                            )
                        },
                    },
                };
                *queue.borrow_mut() = vec![action];
            },
        );
        model.show(shown);
        Self {
            model: Rc::new(RefCell::new(model)),
            pending,
            frames: Rc::default(),
            scripts,
            active: false,
        }
    }

    /// What a frame script asked for last, if anything (see [`ScriptNavigation::frame`]).
    pub(crate) fn take_action(&self) -> Option<FrameAction> {
        Some(match self.pending.borrow_mut().pop()? {
            Action::Submit { plan, .. } => FrameAction::Submit(plan),
            Action::Load { entry, .. } => FrameAction::Go {
                url: entry.url,
                target: None,
                referrer: entry.referrer,
                open: false,
            },
            Action::Above {
                url,
                target,
                referrer,
            } => FrameAction::Go {
                url,
                target: Some(target.into()),
                referrer: Some(referrer),
                open: false,
            },
            // A frame downloads nothing.
            Action::Follow { link, open, .. } if link.download.is_none() => FrameAction::Go {
                url: link.url,
                target: link.target,
                referrer: link.referrer,
                open,
            },
            Action::Traverse(_) => FrameAction::Reload,
            Action::Follow { .. } => return None,
        })
    }

    /// The document is at `url` now, by a fragment navigation. Returns where it was.
    pub(crate) fn moved(&self, url: &Url) -> Url {
        let mut model = self.model.borrow_mut();
        let old = model.url().clone();
        model.set_url(url.clone());
        old
    }
}

impl HistoryEntry {
    fn position(&self, index: usize, length: usize) -> Position {
        Position {
            index,
            length,
            state: self.state.clone(),
            manual: self.manual,
        }
    }
}

impl View {
    fn script_navigation(&self) -> Option<&ScriptNavigation> {
        self.page.as_ref()?.script.as_ref()?.navigation.as_ref()
    }

    /// The new realm needs its position before the parser runs the first script.
    pub(crate) fn prepare_script_position(&mut self, target: &NavTarget) {
        if !self.engine_config.scripting {
            return;
        }
        let len = self.history.len();
        self.next_script_position = match target {
            NavTarget::Push(e) => {
                let i = self.history_index.map_or(0, |i| i + 1);
                Some((e.url.clone(), e.position(i, i + 1)))
            }
            NavTarget::Replace(e) => Some((
                e.url.clone(),
                e.position(self.history_index.unwrap_or(0), len),
            )),
            NavTarget::Traverse { index, entry } => {
                Some((entry.url.clone(), entry.position(*index, len)))
            }
            NavTarget::Invalid { .. } => None,
        };
    }

    pub(crate) fn activate_script_history(&mut self) {
        if let Some(nav) = self
            .page
            .as_mut()
            .and_then(|p| p.script.as_mut())
            .and_then(|s| s.navigation.as_mut())
        {
            nav.active = true;
            self.apply_script_history();
        }
    }

    /// Takes over what the page's scripts did to the history. Edits from a fragment on wait for
    /// the next pump, which scrolls and dispatches (see [`View::go_to_script_fragments`]).
    pub(crate) fn apply_script_history(&mut self) {
        let Some(nav) = self.script_navigation().filter(|n| n.active) else {
            return;
        };
        let fragments = nav.model.borrow().has_fragment_edit();
        if fragments || !nav.pending.borrow().is_empty() || nav.has_link_script() {
            self.wake();
        }
        if !fragments {
            self.take_script_edits();
        }
    }

    /// The history edits of the page's scripts, in order; then the page scrolls to the last
    /// fragment they went to, and hears `hashchange` for each.
    fn go_to_script_fragments(&mut self) {
        let waits = self
            .script_navigation()
            .is_some_and(|n| n.active && n.model.borrow().has_fragment_edit());
        if !waits {
            return;
        }
        let moves = self.take_script_edits();
        let Some((_, last, text)) = moves.last().cloned() else {
            return;
        };
        let y = match self.show_text_fragment(text.as_deref()) {
            Some(y) => y,
            None => self.scroll_to_fragment(last.fragment().unwrap_or("")),
        };
        let target_changed = self.set_fragment_target(last.fragment());
        let before = self.scroll_y;
        self.set_scroll(y);
        self.save_scroll();
        for (old, new, _) in moves {
            self.fragment_events(old, new, false);
        }
        if self.scroll_y != before || target_changed {
            self.invalidate_frame();
        }
    }

    /// Goes to a fragment as far as the history and the document's URL are concerned; `None`:
    /// the embedder refused, and the scripts have the address before it again.
    fn commit_script_fragment(&mut self, mut url: Url, replace: bool) -> Option<Option<String>> {
        let i = self.history_index?;
        let text = crate::text_fragment::take_directive(&mut url);
        let id = NavigationId(self.next_navigation);
        self.next_navigation += 1;
        let request = crate::NavigationRequest {
            url: url.clone(),
            cause: NavigationCause::Script,
            referrer: None,
            replaces: false,
            post: None,
        };
        if self.delegate.navigation_request(&request) == crate::NavigationDecision::Deny {
            self.fail_load(id, url.to_string(), crate::LoadError::Denied);
            if let (Some(nav), Some(page)) = (self.script_navigation(), self.page.as_ref()) {
                let position = self.history[i].position(i, self.history.len());
                nav.model.borrow_mut().restore(page.url.clone(), position);
            }
            self.navigation_signal("denied");
            return None;
        }
        self.save_scroll();
        let current = &self.history[i];
        let mut entry = HistoryEntry::new(url.clone(), current.source.clone());
        entry.doc = current.doc;
        entry.manual = current.manual;
        if current.url == url {
            entry.state = current.state.clone();
        }
        if replace {
            self.history[i] = entry;
        } else {
            self.history.truncate(i + 1);
            self.history.push(entry);
            self.history_index = Some(i + 1);
        }
        if let Some(page) = self.page.as_mut() {
            page.base = document_base(&page.document, &url);
            page.url = url.clone();
        }
        self.events
            .push_back(ViewEvent::UrlChanged { nav: id, url });
        Some(text)
    }

    /// Applies the edits; returns the fragments gone to: the address before and after, and the
    /// text of the second (see the `text_fragment` module).
    fn take_script_edits(&mut self) -> Vec<(Url, Url, Option<String>)> {
        let mut moves = Vec::new();
        let Some(nav) = self.script_navigation() else {
            return moves;
        };
        let edits = nav.model.borrow_mut().take_edits();
        for edit in edits {
            let Some(i) = self.history_index else {
                return moves;
            };
            match edit {
                Edit::Restoration(manual) => self.history[i].manual = manual,
                Edit::Fragment { old, url, replace } => {
                    if let Some(text) = self.commit_script_fragment(url.clone(), replace) {
                        let mut url = url;
                        crate::text_fragment::take_directive(&mut url);
                        moves.push((old, url, text));
                    }
                }
                Edit::State {
                    url,
                    replace,
                    state,
                } => {
                    // A traversal in flight holds an index into the old history.
                    if !replace
                        && self
                            .inflight
                            .as_ref()
                            .is_some_and(|f| matches!(f.target, NavTarget::Traverse { .. }))
                    {
                        self.abort_inflight();
                    }
                    self.save_scroll();
                    let mut entry = self.history[i].clone();
                    entry.state = state;
                    entry.url = url.clone();
                    if replace {
                        self.history[i] = entry;
                    } else {
                        self.history.truncate(i + 1);
                        self.history.push(entry);
                        self.history_index = Some(i + 1);
                    }
                    if let Some(page) = self.page.as_mut().filter(|p| p.url != url) {
                        page.base = document_base(&page.document, &url);
                        page.url = url.clone();
                        let nav = NavigationId(self.next_navigation);
                        self.next_navigation += 1;
                        self.events.push_back(ViewEvent::UrlChanged { nav, url });
                    }
                }
            }
        }
        moves
    }

    pub(crate) fn navigation_signal(&mut self, reason: &str) {
        if self
            .page
            .as_ref()
            .and_then(|p| p.script.as_ref())
            .and_then(|s| s.el.as_ref())
            .is_some()
        {
            self.script_action(lode_js::dom::interaction::Action {
                kind: "navigation",
                text: reason.into(),
                ..Default::default()
            });
        }
    }

    pub(crate) fn same_document_events(&mut self, old: Url, new: Url, traversal: bool) {
        let (Some(nav), Some(i)) = (self.script_navigation(), self.history_index) else {
            return;
        };
        nav.model
            .borrow_mut()
            .restore(new.clone(), self.history[i].position(i, self.history.len()));
        self.fragment_events(old, new, traversal);
    }

    /// `popstate` (of a traversal) and `hashchange`, for a page that listens.
    fn fragment_events(&mut self, old: Url, new: Url, traversal: bool) {
        if !self.dom_listening() {
            return;
        }
        self.navigation_signal(if traversal { "traverse" } else { "fragment" });
        if traversal {
            self.dom_dispatch(
                HostTarget::Window,
                &HostEvent::new("popstate", false, false),
            );
        }
        if old.fragment() != new.fragment() {
            let event = HostEvent {
                hash_urls: Some((old.into(), new.into())),
                ..HostEvent::new("hashchange", false, false)
            };
            self.dom_dispatch(HostTarget::Window, &event);
        }
    }

    pub(crate) fn cancel_script_request(&self) {
        if let Some(nav) = self.script_navigation() {
            nav.pending.borrow_mut().clear();
            nav.frames.borrow_mut().clear();
            nav.scripts.borrow_mut().clear();
        }
    }

    pub(crate) fn has_script_request(&self) -> bool {
        self.script_navigation().is_some_and(|nav| {
            !nav.pending.borrow().is_empty()
                || nav.model.borrow().has_fragment_edit()
                || !nav.frames.borrow().is_empty()
                || nav.has_link_script()
        })
    }

    /// Carries out what a script of the frame at `path` asked for. It is no click: a new view does
    /// not open, and the view navigates only where a form that the script submits could do it.
    pub(crate) fn apply_frame_action(&mut self, path: &[NodeId], action: FrameAction) {
        let (url, target, referrer, open) = match action {
            FrameAction::Submit(plan) => return self.apply_frame_form_plan(path, plan, false),
            FrameAction::Reload => {
                // What `srcdoc` or a script wrote has no address to load it from.
                let url = (self.page.as_ref())
                    .and_then(|p| p.subframes.frame_at(path))
                    .filter(|frame| matches!(frame.urls().0.scheme(), "http" | "https"))
                    .and_then(FrameDoc::location);
                if let Some(url) = url {
                    let url = without_fragment(&url);
                    self.navigate_frame((path, path), url, None, false, None);
                }
                return;
            }
            FrameAction::Go {
                url,
                target,
                referrer,
                open,
            } => (url, target, referrer, open),
        };
        if open && self.opens_view(target.as_deref().unwrap_or("")) {
            return;
        }
        match self.frame_destination(path, target.as_deref(), false) {
            Some(pointer::FrameDest::Frame(dest)) => {
                if dest != path || !self.scroll_frame(path, &url) {
                    self.navigate_frame((path, &dest), url, referrer.map(|r| *r), false, None);
                }
            }
            Some(pointer::FrameDest::View)
                if url.scheme() != "blob" && self.frame_script_reaches_view(path) =>
            {
                let mut entry = HistoryEntry::new(url, Source::Url);
                entry.referrer = referrer;
                self.request(NavigationCause::Script, NavTarget::Push(entry));
            }
            _ => {}
        }
    }

    /// Goes to a fragment of the document in the frame at `path`, as its scripts know its URL
    /// (`pushState()` included). `false`: `url` is another document.
    pub(crate) fn scroll_frame(&mut self, path: &[NodeId], url: &Url) -> bool {
        let moved = (self.page.as_mut()).and_then(|p| p.subframes.scroll_frame(path, url));
        let Some((old, new)) = moved else {
            return false;
        };
        self.invalidate_frame();
        if old.fragment() != new.fragment() {
            let event = HostEvent {
                hash_urls: Some((old.into(), new.into())),
                ..HostEvent::new("hashchange", false, false)
            };
            self.frame_dispatch(path, HostTarget::Window, &event);
        }
        true
    }

    /// Whether `window.open(url, target)` is a new view: `_blank`, or a name no frame has.
    fn opens_view(&self, target: &str) -> bool {
        !["", "_self", "_parent", "_top"]
            .iter()
            .any(|k| target.eq_ignore_ascii_case(k))
            && self.named_frame(target).is_none()
    }

    pub(crate) fn run_script_request(&mut self) {
        self.go_to_script_fragments();
        let frames = self
            .script_navigation()
            .map(|nav| std::mem::take(&mut *nav.frames.borrow_mut()));
        for (iframe, url, referrer) in frames.unwrap_or_default() {
            self.navigate_frame((&[], &[iframe]), url, Some(referrer), false, None);
        }
        let pending = self
            .script_navigation()
            .map(|nav| std::mem::take(&mut *nav.pending.borrow_mut()));
        // Submissions to frames all run. Only one action can navigate the page: the last.
        let mut last = None;
        for action in pending.unwrap_or_default() {
            match action {
                Action::Submit { form, plan }
                    if plan.target().is_some_and(|t| self.named_frame(t).is_some()) =>
                {
                    self.apply_form_plan(form, plan);
                }
                action => last = Some(action),
            }
        }
        let Some(action) = last else {
            return;
        };
        match action {
            Action::Above { .. } => {}
            Action::Load { entry, replace } => {
                let target = if replace {
                    NavTarget::Replace(entry)
                } else {
                    NavTarget::Push(entry)
                };
                self.request(NavigationCause::Script, target);
            }
            Action::Traverse(0) => {
                self.reload();
            }
            Action::Traverse(delta) => {
                if let Some(i) = self
                    .history_index
                    .and_then(|i| i.checked_add_signed(delta as isize))
                    && i < self.history.len()
                {
                    self.request_traverse(i, NavigationCause::BackForward);
                }
            }
            Action::Submit { form, plan } => self.apply_form_plan(form, plan),
            Action::Follow {
                mut link,
                activated,
                open,
            } => {
                let target = link.target.as_deref().unwrap_or("");
                if open && self.opens_view(target) {
                    link.target = Some("_blank".into());
                }
                let blank = link
                    .target
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case("_blank"));
                // A script opens a new view only for the user.
                if !blank || activated {
                    self.follow_link(link, false, NavigationCause::Script);
                }
            }
        }
    }
}
