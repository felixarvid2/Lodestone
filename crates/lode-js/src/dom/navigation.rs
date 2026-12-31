//! Location, history and form submission. The host owns session history and
//! performs all loads after script returns. State changes are visible now.

pub(super) mod form;
pub(super) mod state;
pub(super) use form::{form_members, install_request_submit};
pub use state::{HistoryState, MAX_STATE_BYTES};
pub(super) use state::{install_copier, lend};

use std::{cell::RefCell, rc::Rc};

use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, NativeFunction, js_string,
    property::{Attribute, PropertyDescriptor},
};
use boa_gc::{Finalize, GcRefCell, Trace};
use lode_dom::{Document, NodeId};
use url::Url;

use super::{
    Builder, Shared, accessor, events, getter, illegal, interfaces, lazy, method, this_document,
    type_error,
};

pub const MAX_URL_BYTES: usize = 16 * 1024;
pub const MAX_HISTORY_ENTRIES: usize = 256;
pub const MAX_ACTIONS: usize = 256;
/// The most ancestor origins `location.ancestorOrigins` lists (nearest first). Further
/// ancestors are dropped; the host also stops after this many.
pub const MAX_ANCESTOR_ORIGINS: usize = 256;

/// The host's current position, including the state restored on reload.
#[derive(Clone, Debug)]
pub struct Position {
    pub index: usize,
    pub length: usize,
    pub state: Option<HistoryState>,
    pub manual: bool,
}

#[derive(Debug)]
pub enum Edit {
    State {
        url: Url,
        replace: bool,
        state: Option<HistoryState>,
    },
    Restoration(bool),
    /// `location` went to a fragment of this document. The host scrolls there and sends
    /// `hashchange` after the script; `url` still has its fragment directive.
    Fragment {
        old: Url,
        url: Url,
        replace: bool,
    },
}

#[derive(Debug)]
pub enum Request {
    Load {
        url: Url,
        replace: bool,
    },
    Traverse(i32),
    /// `location.replace()` or `location.href = …` of the window that an `iframe` of this document
    /// shows.
    Frame {
        iframe: NodeId,
        url: Url,
    },
    /// The same of `window.top`, or of `window.parent` where that is another.
    Above {
        top: bool,
        url: Url,
    },
    /// A link a script clicked (`a.click()`) or `window.open()`.
    Follow(Follow),
    /// A script clicked this link, whose URL is a `javascript:` one.
    LinkScript(NodeId),
    Submit {
        form: NodeId,
        submitter: Option<NodeId>,
        entries: Option<Vec<(String, String)>>,
        /// The selected files, read only for a `multipart/form-data` `POST` (see
        /// [`FormFiles`](super::fetch::FormFiles)); the host refuses the submission on an error.
        files: Result<super::fetch::FormFiles, super::fetch::FormFilesError>,
    },
}

/// Following a link for a script. The host decides what navigates, as for a click by the user,
/// with the differences that `activated` says whether the page may open a new view now.
#[derive(Debug)]
pub struct Follow {
    /// The clicked link; `None` for `window.open()`.
    pub node: Option<NodeId>,
    pub url: Url,
    /// The browsing context name `window.open()` was given.
    pub target: Option<String>,
    /// Transient user activation, consumed when the target is `_blank`.
    pub activated: bool,
}

type Schedule = dyn Fn(&Document, &Url, Request);

pub struct Navigation {
    url: Url,
    /// What script reads for `url`, if that only stands for it (see [`Navigation::show`]).
    shown: Option<Url>,
    position: Position,
    revision: u64,
    edits: Vec<Edit>,
    actions: usize,
    /// The window's `load` event has been dispatched.
    loaded: bool,
    /// Going to a fragment is an [`Edit::Fragment`], not a [`Request::Load`].
    fragments_now: bool,
    base: fn(&Document, &Url) -> Url,
    can_rewrite: fn(&Url, &Url) -> bool,
    schedule: Box<Schedule>,
}

/// Takes the fragment directive off `url` and returns it: what follows `:~:` in the fragment is
/// for the browser (`#:~:text=…` names a text to show), and a document's URL never has it.
pub fn take_fragment_directive(url: &mut Url) -> Option<String> {
    let (fragment, directive) = url.fragment()?.split_once(":~:")?;
    let (fragment, directive) = (fragment.to_owned(), directive.to_owned());
    url.set_fragment((!fragment.is_empty()).then_some(&fragment));
    Some(directive)
}

impl std::fmt::Debug for Navigation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Navigation")
            .field("actions", &self.actions)
            .finish_non_exhaustive()
    }
}

impl Navigation {
    pub fn new(
        url: Url,
        position: Position,
        base: fn(&Document, &Url) -> Url,
        can_rewrite: fn(&Url, &Url) -> bool,
        schedule: impl Fn(&Document, &Url, Request) + 'static,
    ) -> Self {
        Self {
            url,
            shown: None,
            position,
            revision: 0,
            edits: vec![],
            actions: 0,
            loaded: false,
            fragments_now: false,
            base,
            can_rewrite,
            schedule: Box::new(schedule),
        }
    }
    /// The window's `load` event is over: what the page navigates to from now on gets a history
    /// entry of its own.
    pub fn set_loaded(&mut self) {
        self.loaded = true;
    }
    /// From now on `location` changes at once when it goes to a fragment of this document, as in
    /// HTML ("navigate to a fragment"), and the host takes an [`Edit::Fragment`].
    pub fn fragments_at_once(&mut self) {
        self.fragments_now = true;
    }
    /// Whether the host has a fragment to go to.
    pub fn has_fragment_edit(&self) -> bool {
        self.edits
            .iter()
            .any(|e| matches!(e, Edit::Fragment { .. }))
    }
    /// Current document URL, including synchronous same-document edits.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// `location` and `document.URL` say `shown`: an `about:` or `blob:` document has the URL of
    /// the document that made it for its requests and navigations, not for script to see.
    pub fn show(&mut self, shown: Url) {
        self.shown = (shown != self.url).then_some(shown);
    }

    /// The URL script reads.
    fn shown(&self) -> &Url {
        self.shown.as_ref().unwrap_or(&self.url)
    }

    fn move_to(&mut self, mut url: Url) {
        take_fragment_directive(&mut url);
        if let Some(mut shown) = self.shown.take() {
            shown.set_fragment(url.fragment());
            let mut here = self.url.clone();
            here.set_fragment(url.fragment());
            self.shown = (here == url).then_some(shown);
        }
        self.url = url;
        self.revision += 1;
    }

    pub fn take_edits(&mut self) -> Vec<Edit> {
        std::mem::take(&mut self.edits)
    }
    pub fn set_url(&mut self, url: Url) {
        self.move_to(url);
    }
    pub fn restore(&mut self, url: Url, position: Position) {
        self.position = position;
        self.move_to(url);
    }
    /// Refuses once the page has made [`MAX_ACTIONS`] navigation requests, without charging one:
    /// work done for a request (reading a form's files) waits until it can be made.
    fn check_quota(&self, s: &Shared) -> JsResult<()> {
        if self.actions >= MAX_ACTIONS {
            return Err(s.exc("QuotaExceededError", "too many navigation requests"));
        }
        Ok(())
    }
    fn charge(&mut self, s: &Shared) -> JsResult<()> {
        self.check_quota(s)?;
        self.actions += 1;
        Ok(())
    }
    fn request(&mut self, s: &Shared, req: Request) -> JsResult<JsValue> {
        self.charge(s)?;
        let doc = s.doc()?;
        (self.schedule)(&doc, &self.url, req);
        Ok(JsValue::undefined())
    }
    /// Whether `url` differs from that of the document at most in the fragment.
    fn same_document(&self, url: &Url) -> bool {
        url[..url::Position::AfterQuery] == self.url[..url::Position::AfterQuery]
    }
    /// Navigates the page as `location` does. A page that goes on before it has loaded, without
    /// the user having asked for it, replaces its history entry (HTML, "Location-object
    /// navigate"): Back would only lead to a page that leaves again.
    fn go(&mut self, s: &Shared, url: Url, replace: bool, ctx: &Context) -> JsResult<JsValue> {
        let replace = replace || !(self.loaded || super::permissions::activation(ctx).0);
        if self.fragments_now
            && self.same_document(&url)
            && (url.fragment().is_some() || self.url.fragment().is_some())
        {
            return self.go_to_fragment(s, url, replace);
        }
        self.request(s, Request::Load { url, replace })
    }
    fn go_to_fragment(&mut self, s: &Shared, url: Url, replace: bool) -> JsResult<JsValue> {
        self.charge(s)?;
        let old = self.url.clone();
        let replace = replace || url == old || self.position.index + 1 >= MAX_HISTORY_ENTRIES;
        if !replace {
            self.position.index += 1;
            self.position.length = self.position.index + 1;
        }
        if url != old {
            self.position.state = None;
        }
        self.move_to(url.clone());
        self.edits.push(Edit::Fragment { old, url, replace });
        Ok(JsValue::undefined())
    }
    fn edit(
        &mut self,
        shared: &Shared,
        url: Url,
        state: Option<HistoryState>,
        replace: bool,
    ) -> JsResult<JsValue> {
        let pos = &self.position;
        if (!replace && pos.index + 1 >= MAX_HISTORY_ENTRIES)
            || (replace
                && pos.length > MAX_HISTORY_ENTRIES
                && pos.state.is_none()
                && state.is_some())
        {
            return Err(shared.exc("QuotaExceededError", "the history is full"));
        }
        self.charge(shared)?;
        if !replace {
            self.position.index += 1;
            self.position.length = self.position.index + 1;
        }
        self.position.state = state.clone();
        self.move_to(url);
        let url = self.url.clone();
        self.edits.push(Edit::State {
            url,
            state,
            replace,
        });
        Ok(JsValue::undefined())
    }
}

#[derive(JsData, Trace, Finalize)]
struct Location {
    /// The one `DOMStringList` that this `Location` returns from `ancestorOrigins`.
    ancestor_origins: GcRefCell<Option<JsObject>>,
}
#[derive(JsData, Trace, Finalize)]
struct History {
    cache: GcRefCell<Option<(u64, JsValue)>>,
}

type Nav = Rc<RefCell<Navigation>>;

fn nav(shared: &Shared) -> JsResult<Nav> {
    shared
        .navigation
        .borrow()
        .clone()
        .ok_or_else(|| shared.exc("InvalidStateError", "no browsing context"))
}

fn location(this: &JsValue, ctx: &Context) -> JsResult<(Rc<Shared>, Nav)> {
    if !this.as_object().is_some_and(|o| o.is::<Location>()) {
        return Err(illegal());
    }
    let shared = events::shared_of(ctx)?;
    let handle = nav(&shared)?;
    Ok((shared, handle))
}
fn history(this: &JsValue, ctx: &Context) -> JsResult<(Rc<Shared>, Nav)> {
    if !this.as_object().is_some_and(|o| o.is::<History>()) {
        return Err(illegal());
    }
    let shared = events::shared_of(ctx)?;
    let handle = nav(&shared)?;
    Ok((shared, handle))
}

fn string(s: &str) -> JsValue {
    JsString::from(s).into()
}

fn text(shared: &Shared, v: &JsValue, ctx: &mut Context) -> JsResult<String> {
    let s = v.to_string(ctx)?;
    let error = || shared.exc("QuotaExceededError", "the URL is too long");
    if s.len() > MAX_URL_BYTES {
        return Err(error());
    }
    let s = s.to_std_string_escaped();
    if s.len() > MAX_URL_BYTES {
        return Err(error());
    }
    Ok(s)
}

fn resolve(shared: &Shared, n: &Navigation, input: &str) -> JsResult<Url> {
    let doc = shared.doc()?;
    join(&doc, &(n.base)(&doc, &n.url), input)
        .ok_or_else(|| shared.exc("SyntaxError", "invalid URL"))
}

/// A reference of the document `doc`: its query is in the encoding of that.
fn join(doc: &lode_dom::Document, base: &Url, input: &str) -> Option<Url> {
    let charset = doc.charset();
    if input.is_ascii() || !super::encodes(charset) {
        return base.join(input).ok();
    }
    Url::options()
        .base_url(Some(base))
        .encoding_override(Some(&|text: &str| super::encode_text(text, charset).into()))
        .parse(input)
        .ok()
}

fn check_url(shared: &Shared, url: &Url) -> JsResult<()> {
    if url.as_str().len() > MAX_URL_BYTES {
        return Err(shared.exc("QuotaExceededError", "the URL is too long"));
    }
    if url.scheme() == "javascript" {
        return Err(shared.exc("SecurityError", "javascript URLs are disabled"));
    }
    Ok(())
}

fn navigate(
    shared: &Shared,
    args: &[JsValue],
    replace: bool,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let handle = nav(shared)?;
    let input = text(
        shared,
        args.first()
            .ok_or_else(|| type_error("a URL is required"))?,
        ctx,
    )?;
    let mut n = handle.borrow_mut();
    let url = resolve(shared, &n, &input)?;
    check_url(shared, &url)?;
    n.go(shared, url, replace, ctx)
}

fn href(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, n) = location(this, ctx)?;
    Ok(string(n.borrow().shown().as_str()))
}
/// Another window that a script can send elsewhere with `location`.
pub(super) enum Other {
    /// The window of an iframe of this document.
    Frame(NodeId),
    Top,
    Parent,
}

/// Navigates the window `other`, for `location` of its stub.
pub(super) fn navigate_other(
    shared: &Shared,
    other: Option<Other>,
    url: &JsValue,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let input = text(shared, url, ctx)?;
    let handle = nav(shared)?;
    let mut n = handle.borrow_mut();
    let url = resolve(shared, &n, &input)?;
    check_url(shared, &url)?;
    let request = match other {
        Some(Other::Frame(iframe)) => Request::Frame { iframe, url },
        Some(Other::Top) => Request::Above { top: true, url },
        Some(Other::Parent) => Request::Above { top: false, url },
        // Another ancestor, or a frame that this document does not show.
        None => return Ok(JsValue::undefined()),
    };
    n.request(shared, request)
}

/// The nodes searched for a `<base target>`.
const MAX_BASE_SCAN: usize = 100_000;

/// `follow(link)` or `follow(null, url, target)`: queues a [`Request::Follow`]. Answers whether
/// it may navigate: not a link without a usable URL, and not a new view without user activation.
pub(super) fn follow(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let link = args.first().ok_or_else(illegal)?;
    let (shared, node, url, target) = if link.is_null() {
        let s = events::shared_of(ctx)?;
        if s.navigation.borrow().is_none() {
            return Ok(false.into());
        }
        let raw = text(&s, args.get(1).ok_or_else(illegal)?, ctx)?;
        let target = text(&s, args.get(2).ok_or_else(illegal)?, ctx)?;
        let url = resolve(&s, &nav(&s)?.borrow(), &raw)?;
        check_url(&s, &url)?;
        (s, None, url, Some(target))
    } else {
        let (id, s) = super::this_element(link)?;
        if s.navigation.borrow().is_none() {
            return Ok(false.into());
        }
        let attr = |name| {
            super::read(&s, id, |d| {
                d.element(id).and_then(|e| e.attr(name)).map(str::to_owned)
            })
        };
        let raw = attr("href")?.unwrap_or_default();
        let target = match attr("target")? {
            Some(target) => Some(target),
            None => super::read(&s, id, |d| {
                let base = d.descendants(d.root()).take(MAX_BASE_SCAN).find(|&n| {
                    d.is_html_element(n)
                        && d.is_element(n, "base")
                        && d.element(n).is_some_and(|e| e.attr("target").is_some())
                })?;
                d.element(base)?.attr("target").map(str::to_owned)
            })?,
        };
        // A link to nowhere does nothing and does not throw.
        let Ok(url) = resolve(&s, &nav(&s)?.borrow(), &raw) else {
            return Ok(false.into());
        };
        // The host decides whether the script of a `javascript:` link runs, as for the user.
        if url.scheme() == "javascript" {
            nav(&s)?.borrow_mut().request(&s, Request::LinkScript(id))?;
            return Ok(true.into());
        }
        if check_url(&s, &url).is_err() {
            return Ok(false.into());
        }
        (s, Some(id), url, target)
    };
    // A name of `window.open()` that no frame has is a new view too; only the host knows. One
    // activation is one new view, so it is spent whenever there could be one.
    let name = target.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    let blank = name == "_blank";
    let new_view =
        blank || node.is_none() && !matches!(name.as_str(), "" | "_self" | "_parent" | "_top");
    let activated = if new_view {
        super::permissions::activate(ctx)
    } else {
        super::permissions::activation(ctx).0
    };
    if blank && !activated {
        return Ok(false.into());
    }
    // A link of this document to a place in it: there at once, as with `location.hash`.
    if let Some(id) = node
        && matches!(name.as_str(), "" | "_self")
        && url.fragment().is_some()
        && !super::read(&shared, id, |d| {
            d.element(id).is_some_and(|e| e.attr("download").is_some())
        })?
    {
        let handle = nav(&shared)?;
        let mut n = handle.borrow_mut();
        if n.fragments_now && n.same_document(&url) {
            n.go_to_fragment(&shared, url, false)?;
            return Ok(true.into());
        }
    }
    nav(&shared)?.borrow_mut().request(
        &shared,
        Request::Follow(Follow {
            node,
            url,
            target: target.filter(|_| node.is_none()),
            activated,
        }),
    )?;
    Ok((!new_view || activated).into())
}

fn assign(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (s, _) = location(this, ctx)?;
    navigate(&s, args, false, ctx)
}

/// `location.ancestorOrigins`: the origins of the ancestor windows, nearest first. One
/// `DOMStringList` is made the first time it is read and returned on every later read (HTML,
/// the `Location` interface).
fn ancestor_origins(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (shared, _) = location(this, ctx)?;
    let object = this.as_object().ok_or_else(illegal)?;
    let loc = object.downcast_ref::<Location>().ok_or_else(illegal)?;
    if let Some(list) = loc.ancestor_origins.borrow().as_ref() {
        return Ok(list.clone().into());
    }
    let origins: Vec<String> = super::windows::host_of(&shared)
        .map(|host| host.ancestor_origins())
        .unwrap_or_default()
        .into_iter()
        .take(MAX_ANCESTOR_ORIGINS)
        .collect();
    let list = super::string_list::new(&shared.protos.dom_string_list, origins, ctx)?;
    *loc.ancestor_origins.borrow_mut() = Some(list.clone());
    Ok(list.into())
}

fn location_members(b: &mut Builder<'_>) {
    accessor(b, "href", href, assign);
    method(b, "toString", 0, href);
    method(b, "assign", 1, assign);
    method(b, "replace", 1, |this, args, ctx| {
        let (s, _) = location(this, ctx)?;
        navigate(&s, args, true, ctx)
    });
    method(b, "reload", 0, |this, _, ctx| {
        let (s, n) = location(this, ctx)?;
        n.borrow_mut().request(&s, Request::Traverse(0))
    });
    accessor(
        b,
        "hash",
        |this, _, ctx| {
            let (_, n) = location(this, ctx)?;
            let n = n.borrow();
            Ok(string(
                n.url
                    .fragment()
                    .filter(|v| !v.is_empty())
                    .map_or("", |_| &n.url[url::Position::AfterQuery..]),
            ))
        },
        |this, args, ctx| {
            let (s, n) = location(this, ctx)?;
            let hash = text(&s, args.first().unwrap_or(&JsValue::undefined()), ctx)?;
            let mut n = n.borrow_mut();
            let mut url = n.url.clone();
            url.set_fragment(Some(hash.strip_prefix('#').unwrap_or(&hash)));
            check_url(&s, &url)?;
            // An empty fragment is the same as none here.
            if url.fragment().unwrap_or("") == n.url.fragment().unwrap_or("") {
                return Ok(JsValue::undefined());
            }
            n.go(&s, url, false, ctx)
        },
    );
    getter(b, "protocol", |this, _, ctx| {
        Ok(string(&format!(
            "{}:",
            location(this, ctx)?.1.borrow().shown().scheme()
        )))
    });
    getter(b, "host", |this, _, ctx| {
        Ok(string(
            &location(this, ctx)?.1.borrow().shown()
                [url::Position::BeforeHost..url::Position::AfterPort],
        ))
    });
    getter(b, "hostname", |this, _, ctx| {
        Ok(string(
            location(this, ctx)?
                .1
                .borrow()
                .shown()
                .host_str()
                .unwrap_or(""),
        ))
    });
    getter(b, "port", |this, _, ctx| {
        Ok(string(
            &location(this, ctx)?
                .1
                .borrow()
                .shown()
                .port()
                .map(|p| p.to_string())
                .unwrap_or_default(),
        ))
    });
    getter(b, "origin", |this, _, ctx| {
        Ok(string(
            &location(this, ctx)?
                .1
                .borrow()
                .shown()
                .origin()
                .ascii_serialization(),
        ))
    });
    getter(b, "ancestorOrigins", ancestor_origins);
    accessor(
        b,
        "pathname",
        |this, _, ctx| Ok(string(location(this, ctx)?.1.borrow().shown().path())),
        |this, args, ctx| set_part(this, args, ctx, false),
    );
    accessor(
        b,
        "search",
        |this, _, ctx| {
            let (_, n) = location(this, ctx)?;
            let n = n.borrow();
            Ok(string(
                n.shown().query().filter(|v| !v.is_empty()).map_or("", |_| {
                    &n.shown()[url::Position::AfterPath..url::Position::AfterQuery]
                }),
            ))
        },
        |this, args, ctx| set_part(this, args, ctx, true),
    );
}

fn set_part(this: &JsValue, args: &[JsValue], ctx: &mut Context, query: bool) -> JsResult<JsValue> {
    let (s, n) = location(this, ctx)?;
    let input = text(&s, args.first().unwrap_or(&JsValue::undefined()), ctx)?;
    let mut n = n.borrow_mut();
    let mut url = n.url.clone();
    if query {
        url.set_query(if input.is_empty() {
            None
        } else {
            Some(input.strip_prefix('?').unwrap_or(&input))
        });
    } else {
        if url.cannot_be_a_base() {
            return Ok(JsValue::undefined());
        }
        url.set_path(&input);
    }
    check_url(&s, &url)?;
    n.go(&s, url, false, ctx)
}

fn update(this: &JsValue, args: &[JsValue], replace: bool, ctx: &mut Context) -> JsResult<JsValue> {
    let (s, n) = history(this, ctx)?;
    let [data, unused, ..] = args else {
        return Err(type_error("history update requires two arguments"));
    };
    unused.to_string(ctx)?;
    let input = args
        .get(2)
        .filter(|v| !v.is_null_or_undefined())
        .map(|v| text(&s, v, ctx))
        .transpose()?;
    let state = HistoryState::copy(data, &s.protos.dom_exception, ctx)?;
    let mut n = n.borrow_mut();
    let url = match input.filter(|x| !x.is_empty()) {
        Some(value) => {
            resolve(&s, &n, &value).map_err(|_| s.exc("SecurityError", "invalid history URL"))?
        }
        None => n.url.clone(),
    };
    check_url(&s, &url)?;
    if !(n.can_rewrite)(&n.url, &url) {
        return Err(s.exc("SecurityError", "cannot rewrite the document URL"));
    }
    n.edit(&s, url, Some(state), replace)?;
    drop(n);
    signal(ctx, if replace { "replace" } else { "push" })
}

fn state(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, n) = history(this, ctx)?;
    let n = n.borrow();
    let o = this.as_object().ok_or_else(illegal)?;
    let h = o.downcast_ref::<History>().ok_or_else(illegal)?;
    if let Some((revision, value)) = &*h.cache.borrow()
        && *revision == n.revision
    {
        return Ok(value.clone());
    }
    let result = match &n.position.state {
        Some(data) => data.read(ctx)?,
        None => JsValue::null(),
    };
    *h.cache.borrow_mut() = Some((n.revision, result.clone()));
    Ok(result)
}

pub(super) fn current_state(ctx: &mut Context) -> JsResult<JsValue> {
    let obj = ctx.global_object().get(js_string!("history"), ctx)?;
    state(&obj, &[], ctx)
}

fn history_members(b: &mut Builder<'_>) {
    getter(b, "length", |this, _, ctx| {
        Ok((history(this, ctx)?.1.borrow().position.length as f64).into())
    });
    getter(b, "state", state);
    accessor(
        b,
        "scrollRestoration",
        |this, _, ctx| {
            Ok(string(if history(this, ctx)?.1.borrow().position.manual {
                "manual"
            } else {
                "auto"
            }))
        },
        |this, args, ctx| {
            let (s, n) = history(this, ctx)?;
            let mode = args.first().cloned().unwrap_or_default().to_string(ctx)?;
            let manual = if mode == js_string!("manual") {
                true
            } else if mode == js_string!("auto") {
                false
            } else {
                return Ok(JsValue::undefined());
            };
            let mut n = n.borrow_mut();
            if n.position.manual != manual {
                n.charge(&s)?;
                n.position.manual = manual;
                n.edits.push(Edit::Restoration(manual));
            }
            Ok(JsValue::undefined())
        },
    );
    method(b, "pushState", 2, |this, args, ctx| {
        update(this, args, false, ctx)
    });
    method(b, "replaceState", 2, |this, args, ctx| {
        update(this, args, true, ctx)
    });
    method(b, "go", 0, |this, args, ctx| {
        let (s, n) = history(this, ctx)?;
        let delta = args
            .first()
            .map(|v| v.to_i32(ctx))
            .transpose()?
            .unwrap_or(0);
        n.borrow_mut().request(&s, Request::Traverse(delta))
    });
    method(b, "back", 0, |this, _, ctx| {
        let (s, n) = history(this, ctx)?;
        n.borrow_mut().request(&s, Request::Traverse(-1))
    });
    method(b, "forward", 0, |this, _, ctx| {
        let (s, n) = history(this, ctx)?;
        n.borrow_mut().request(&s, Request::Traverse(1))
    });
}

pub(super) fn request_url(s: &Shared, input: &str) -> JsResult<Url> {
    let handle = nav(s)?;
    let url = resolve(s, &handle.borrow(), input)?;
    check_url(s, &url)?;
    Ok(url)
}

pub(super) fn font_url(s: &Shared, input: &str) -> Option<Url> {
    base_uri(s)?.join(input).ok()
}

pub(super) fn base_uri(s: &Shared) -> Option<Url> {
    if s.parsed.is_none() {
        return super::markup::address::base_uri(s);
    }
    let navigation = s.navigation.borrow();
    let n = navigation.as_ref()?.borrow();
    let d = s.doc().ok()?;
    // Script sees the blob URL as its document base. Keep the creator URL
    // for the host's resource loads and policy checks.
    let fallback = if n.shown().scheme() == "blob" {
        n.shown()
    } else {
        &n.url
    };
    Some((n.base)(&d, fallback))
}

/// `document.URL`: what script reads for [`document_url`].
pub(super) fn shown_url(s: &Shared) -> Option<Url> {
    if let Some(address) = s.address.get() {
        return Some(address.shown.clone());
    }
    Some(s.navigation.borrow().as_ref()?.borrow().shown().clone())
}

pub(super) fn document_url(s: &Shared) -> Option<Url> {
    Some(s.navigation.borrow().as_ref()?.borrow().url.clone())
}

pub(super) fn document_members(b: &mut Builder<'_>) {
    accessor(
        b,
        "location",
        |this, _, ctx| {
            let (_, s) = this_document(this)?;
            if s.navigation.borrow().is_none() {
                return Ok(JsValue::null());
            }
            ctx.global_object().get(js_string!("location"), ctx)
        },
        |this, args, ctx| {
            let (_, s) = this_document(this)?;
            if s.navigation.borrow().is_none() {
                return Ok(JsValue::undefined());
            }
            navigate(&s, args, false, ctx)
        },
    );
}

impl crate::JsCtx<'_> {
    /// Connects an active page to its session history. No capability is
    /// installed on a document created by DOMParser.
    pub fn attach_navigation(&mut self, nav: Nav) -> Result<(), crate::JsError> {
        let shared = self
            .dom
            .as_ref()
            .ok_or_else(|| crate::JsError::Thrown("no document".into()))?;
        if shared.navigation.borrow().is_some() {
            return Err(crate::JsError::Thrown("navigation already attached".into()));
        }
        install(&mut self.ctx).map_err(crate::convert_error)?;
        super::timeline::set_url(&self.ctx, nav.borrow().url());
        *shared.navigation.borrow_mut() = Some(nav);
        defer_api(&mut self.ctx).map_err(crate::convert_error)
    }
}

fn install(ctx: &mut Context) -> JsResult<()> {
    let loc = interfaces::define(ctx, "Location", None, location_members)?;
    let hist = interfaces::define(ctx, "History", None, history_members)?;
    super::legacy::name_late("Location", ctx)?;
    super::legacy::name_late("History", ctx)?;
    let location = JsObject::from_proto_and_data(
        loc.proto,
        Location {
            ancestor_origins: GcRefCell::new(None),
        },
    );
    let history = JsObject::from_proto_and_data(
        hist.proto,
        History {
            cache: GcRefCell::new(None),
        },
    );
    ctx.register_global_property(
        js_string!("history"),
        history,
        Attribute::ENUMERABLE | super::fixed(ctx),
    )?;
    let get = NativeFunction::from_copy_closure_with_captures(
        |_, _, o: &JsObject, _| Ok(o.clone().into()),
        location,
    )
    .to_js_function(ctx.realm());
    let set = NativeFunction::from_fn_ptr(|_, args, ctx| {
        let shared = events::shared_of(ctx)?;
        navigate(&shared, args, false, ctx)
    })
    .to_js_function(ctx.realm());
    let deletable = super::fixed(ctx).contains(Attribute::CONFIGURABLE);
    ctx.global_object().define_property_or_throw(
        js_string!("location"),
        PropertyDescriptor::builder()
            .get(get)
            .set(set)
            .enumerable(true)
            .configurable(deletable),
        ctx,
    )?;
    Ok(())
}

pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("navigation/api.js"),
    hooks: &[entry_info],
};

struct Api(JsObject);

fn defer_api(ctx: &mut Context) -> JsResult<()> {
    // A history write can trigger the first install *after* the native
    // position changed. Seed the projection with the original snapshot.
    let first = entry_info(&JsValue::undefined(), &[], ctx)?;
    let capture = lazy::capture(ctx, include_str!("navigation/capture.js"))?;
    let ops =
        capture
            .as_callable()
            .ok_or_else(illegal)?
            .call(&JsValue::undefined(), &[first], ctx)?;
    let global = ctx.global_object();
    let ensure = lazy::Lazy::of(ctx)?.defer_with(
        ctx,
        &BINDING,
        &[
            (&global, "Navigation", lazy::HIDDEN),
            (&global, "NavigationHistoryEntry", lazy::HIDDEN),
            (&global, "NavigateEvent", lazy::HIDDEN),
            (&global, "navigation", lazy::REPLACEABLE),
        ],
        Some(ops),
    )?;
    ctx.insert_data(Api(ensure));
    Ok(())
}

pub(super) fn signal(ctx: &mut Context, reason: &str) -> JsResult<JsValue> {
    if let Some(api) = ctx.get_data::<Api>() {
        let ensure = api.0.clone();
        let cb = ensure
            .call(&JsValue::undefined(), &[], ctx)?
            .as_callable()
            .ok_or_else(illegal)?;
        cb.call(&JsValue::undefined(), &[string(reason)], ctx)?;
    }
    Ok(JsValue::undefined())
}

// Only the active document's own position is exposed. Cross-document
// history slots, including their URLs and state, are never enumerated.
fn entry_info(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    use boa_engine::object::builtins::JsArray;
    let s = events::shared_of(ctx)?;
    if args.len() == 2 {
        return HistoryState::copy(&args[1], &s.protos.dom_exception, ctx)?.read(ctx);
    }
    let handle = nav(&s)?;
    if let Some(v) = args.first() {
        let raw = text(&s, v, ctx)?;
        let n = handle.borrow();
        let url = resolve(&s, &n, &raw)?;
        check_url(&s, &url)?;
        let fragment = url[..url::Position::AfterQuery] == n.url[..url::Position::AfterQuery]
            && (url.fragment().is_some() || n.url.fragment().is_some());
        let can = (n.can_rewrite)(&n.url, &url);
        return Ok(
            JsArray::from_iter([string(url.as_str()), fragment.into(), can.into()], ctx).into(),
        );
    }
    let (index, url, data, revision) = {
        let n = handle.borrow();
        (
            n.position.index,
            string(n.url.as_str()),
            n.position.state.clone(),
            n.revision,
        )
    };
    let value = match data {
        Some(data) => data.read(ctx)?,
        None => JsValue::undefined(),
    };
    Ok(JsArray::from_iter(
        [(index as f64).into(), url, value, (revision as f64).into()],
        ctx,
    )
    .into())
}
