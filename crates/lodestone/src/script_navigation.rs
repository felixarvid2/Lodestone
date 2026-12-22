//! Page-initiated navigation. The JS realm holds a projection of the current
//! history entry. pushState/replaceState are immediately visible there. The
//! view applies those edits when it gets its page back, and performs at most
//! one queued navigation per pump, never re-entering a running script.

use std::{cell::RefCell, rc::Rc};

use lode_dom::{Document, NodeId};
use lode_js::dom::{
    HostEvent, HostTarget,
    navigation::{Edit, Follow, Navigation, Position, Request},
};

use crate::{
    HistoryEntry, NavTarget, NavigationCause, NavigationId, Source, Url, View, ViewEvent,
    base_url::document_base,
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
    // Parsing and the initial load event precede the host's history commit.
    active: bool,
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
        let model = Navigation::new(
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
                    request => request,
                };
                let action = match request {
                    Request::Frame { .. } => return,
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
                        plan: submit::plan(
                            doc,
                            source,
                            source,
                            &document_base(doc, source),
                            form,
                            submitter,
                            entries,
                            files,
                            policy(),
                        ),
                    },
                };
                enqueue(&mut queue.borrow_mut(), action);
            },
        );
        Self {
            model: Rc::new(RefCell::new(model)),
            pending,
            frames,
            active: false,
        }
    }
}

impl ScriptNavigation {
    /// The model of a frame document at `url`: as [`ScriptNavigation::inert`], except that a
    /// form submission a frame script asks for (`form.submit()`, `requestSubmit()`) is queued
    /// as a plan for the view (see `View::apply_frame_form_plan`); loads and traversals are
    /// still dropped. `referrer_source` replaces the document URL as the submission's referrer
    /// source (a `blob:` document's `blob:` URL, which sends none).
    pub(crate) fn frame(
        url: Url,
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
        let model = Navigation::new(
            url,
            position,
            document_base,
            can_rewrite,
            move |doc, source, request| {
                if let Request::Submit {
                    form,
                    submitter,
                    entries,
                    files,
                } = request
                {
                    let policy = crate::referrer::document_policy(doc, header_policy);
                    // A frame has one: the last.
                    *queue.borrow_mut() = vec![Action::Submit {
                        form,
                        plan: submit::plan(
                            doc,
                            source,
                            referrer_source.as_ref().unwrap_or(source),
                            &document_base(doc, source),
                            form,
                            submitter,
                            entries,
                            files,
                            policy,
                        ),
                    }];
                }
            },
        );
        Self {
            model: Rc::new(RefCell::new(model)),
            pending,
            frames: Rc::default(),
            active: false,
        }
    }

    /// The form submission a frame script queued, if any (see [`ScriptNavigation::frame`]).
    pub(crate) fn take_submit(&self) -> Option<submit::Plan> {
        match self.pending.borrow_mut().pop() {
            Some(Action::Submit { plan, .. }) => Some(plan),
            _ => None,
        }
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

    pub(crate) fn apply_script_history(&mut self) {
        let Some(nav) = self.script_navigation().filter(|n| n.active) else {
            return;
        };
        if !nav.pending.borrow().is_empty() {
            self.wake();
        }
        let edits = nav.model.borrow_mut().take_edits();
        for edit in edits {
            let Some(i) = self.history_index else { return };
            match edit {
                Edit::Restoration(manual) => self.history[i].manual = manual,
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
        }
    }

    pub(crate) fn has_script_request(&self) -> bool {
        self.script_navigation()
            .is_some_and(|nav| !nav.pending.borrow().is_empty() || !nav.frames.borrow().is_empty())
    }

    /// Whether `window.open(url, target)` is a new view: `_blank`, or a name no frame has.
    fn opens_view(&self, target: &str) -> bool {
        !["", "_self", "_parent", "_top"]
            .iter()
            .any(|k| target.eq_ignore_ascii_case(k))
            && self.named_frame(target).is_none()
    }

    pub(crate) fn run_script_request(&mut self) {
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
