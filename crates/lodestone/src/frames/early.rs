//! Frame documents that scripts reach before the page has taken their frames in.
//!
//! An `iframe` without a source shows `about:blank` from the moment it is in a document, and a
//! script fills that in at once: `document.body.append(iframe)`, then
//! `iframe.contentWindow.x = 1` and `iframe.contentDocument.body.append(...)`. The page takes a
//! frame in only when it is next brought up to date, which is after the script. So the document
//! is made when a script first asks for it, with its context, inside the call that asks; and
//! the [`FrameDoc`](super::FrameDoc) of that frame then [starts out](WindowTree::take_early) with
//! it, and with all that scripts did to it.
//!
//! What such a document may do comes from the document its frame is in, as for any `about:blank`:
//! the origin, the policy in force and the rest is in the [`Nursery`] of that one. A frame that
//! scripts cannot reach (an opaque origin, no scripts) gets no early document, and neither does
//! one that loads something: what it shows until then is not worth a context.
//!
//! Until it is taken in, the document has no layout: nothing in it has a box.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lode_dom::{Document, NodeId};
use lode_html::Encoding;
use lode_js::dom::windows::{BlankFrame, WindowId};
use lode_net::{Csp, Fetcher, Origin, ReferrerPolicy};
use url::Url;

use super::shared::Retired;
use super::{FrameEnv, MAX_FRAME_DEPTH, Sandbox, blank_url, is_blank, without_fragment};
use crate::frame_script::{FrameScript, FrameSheets, MAX_SCRIPTED_FRAMES};
use crate::net::{NoReferrer, ScriptNet};
use crate::storage::PageStorage;
use crate::windows::{Tree, WindowHandle, WindowTree};

/// What every script of a frame starts with, from the view.
#[derive(Clone)]
pub(crate) struct Services {
    pub fetcher: Option<Arc<dyn Fetcher>>,
    pub net: ScriptNet,
    pub storage: Option<Rc<PageStorage>>,
    pub outer_origins: Option<Vec<Origin>>,
    pub environment: lode_css::Environment,
}

impl Services {
    pub(super) fn of(env: &FrameEnv) -> Option<Services> {
        Some(Services {
            fetcher: env.fetcher.clone(),
            net: env.script.clone()?,
            storage: env.storage.clone(),
            outer_origins: env.outer_origins.clone(),
            environment: env.environment,
        })
    }
}

/// What the document of a window gives to those of its frames, for as long as it is there.
pub(crate) struct Nursery {
    pub services: Services,
    pub sandbox: Sandbox,
    pub origin: Origin,
    pub origin_url: Url,
    pub referrer_url: Url,
    /// The base URL without a `<base>`.
    pub fallback_base: Url,
    /// The policy in force in the document.
    pub policy: Rc<dyn Fn(&Document) -> Csp>,
    pub referrer_policy: ReferrerPolicy,
    /// See [`super::Owner`].
    pub chain: Vec<Url>,
    pub origins: Vec<Origin>,
}

/// What the scripts of a frame document are made of.
pub(super) struct Side<'a> {
    pub services: &'a Services,
    pub window: Option<&'a WindowHandle>,
    pub fetcher: Option<Arc<dyn Fetcher>>,
    /// The origins of the documents around, the page's first.
    pub above: &'a [Origin],
    pub top_level: Option<&'a Url>,
    pub origin: &'a Origin,
    pub sandbox: Sandbox,
    /// What stands for the document in policy checks, its own URL and its referrer source.
    pub urls: (Url, Url, Url),
    pub csp: Csp,
    pub referrer_policy: ReferrerPolicy,
    pub referrer: Option<Url>,
    pub encoding: Encoding,
    pub name: String,
}

impl Side<'_> {
    pub(super) fn script(self, sheets: Rc<RefCell<FrameSheets>>) -> FrameScript {
        let Services { net, storage, .. } = self.services;
        let storage = storage.as_ref().map(|page| {
            let outer = self.services.outer_origins.iter().flatten();
            page.frame(self.origin, outer.chain(self.above))
        });
        if let (Some(storage), Some(window)) = (&storage, self.window) {
            window.set_storage(storage);
        }
        let sandbox = self.sandbox;
        let mut script = FrameScript::new(
            self.window,
            &ScriptNet {
                top_level: self.top_level.cloned(),
                strangers: (self.above.first()).is_some_and(|page| !page.is_opaque()),
                fetcher: self.fetcher,
                ..net.clone()
            },
            self.origin.clone(),
            self.urls,
            self.csp,
            self.referrer_policy,
            sheets.clone(),
        )
        .with_encoding(self.encoding)
        .with_storage(storage)
        .with_referrer(self.referrer)
        .with_name(self.name)
        .with_modals(!sandbox.active || sandbox.modals)
        .with_fullscreen(!sandbox.fullscreen_blocked);
        script.set_environment(self.services.environment);
        sheets.borrow_mut().cache.events.enable();
        script
    }
}

/// The transport of a document whose referrer source is `referrer_url`.
pub(super) fn transport(
    fetcher: Option<&Arc<dyn Fetcher>>,
    referrer_url: &Url,
) -> Option<Arc<dyn Fetcher>> {
    let fetcher = Arc::clone(fetcher?);
    Some(if referrer_url.scheme() == "blob" {
        NoReferrer::wrap(fetcher)
    } else {
        fetcher
    })
}

/// A document that waits for its frame to be taken in. It is in its context's cell.
pub(crate) struct Early {
    /// There until [`Early::into_parts`].
    parts: Option<(WindowHandle, FrameScript, Rc<RefCell<FrameSheets>>)>,
    pub sandbox: Sandbox,
}

impl Early {
    /// Takes the document out of the context's cell.
    pub(super) fn document(&self) -> Document {
        let Some((_, script, _)) = &self.parts else {
            return Document::new();
        };
        *script.host.layout_slot().borrow_mut() = None;
        std::mem::take(&mut *script.host.cell.borrow_mut())
    }

    pub(super) fn into_parts(mut self) -> (WindowHandle, FrameScript, Rc<RefCell<FrameSheets>>) {
        self.parts.take().expect("taken once")
    }
}

impl Drop for Early {
    /// The scripts of others may go on with a document whose frame went away.
    fn drop(&mut self) {
        if let Some((_, script, _)) = &self.parts {
            script.host.cancel_workers();
        }
    }
}

impl Nursery {
    /// What makes the document of the frame `iframe` in `doc`, the document of this nursery,
    /// whose window is `owner`; if scripts are to reach one now.
    pub(crate) fn blank(
        self: &Rc<Self>,
        tree: &Tree,
        (owner, iframe): (WindowId, NodeId),
        doc: &Document,
    ) -> Option<BlankFrame> {
        let el = doc.element(iframe)?;
        let sandbox = self.sandbox.for_frame(el);
        if self.origin.is_opaque()
            || !sandbox.allows_scripts()
            || sandbox.active && !sandbox.same_origin
            || self.chain.len() > MAX_FRAME_DEPTH
        {
            return None;
        }
        let base = crate::base_url::document_base(doc, &self.fallback_base);
        if !is_blank(el, &base) {
            return None;
        }
        let csp = (self.policy)(doc);
        let referrer_policy = crate::referrer::document_policy(doc, self.referrer_policy);
        let iframe_referrer_policy = crate::referrer::iframe_element_policy(el);
        let name = el.attr("name").unwrap_or_default().to_owned();
        let (tree, nursery) = (tree.clone(), self.clone());
        Some(Box::new(move |entry| {
            let origin = nursery.origin.clone();
            let place = (origin.clone(), blank_url());
            let window =
                WindowTree::register(&tree, Some((owner, iframe)), iframe_referrer_policy, place);
            let sheets = {
                let mut cache = crate::stylesheets::SheetCache::new(&nursery.origin_url, None);
                cache.set_origin(origin.clone());
                FrameSheets::shared(cache, base.clone(), origin.clone())
            };
            let services = &nursery.services;
            let mut script = Side {
                services,
                window: Some(&window),
                fetcher: transport(services.fetcher.as_ref(), &nursery.referrer_url),
                above: &nursery.origins,
                top_level: nursery.chain.first(),
                origin: &origin,
                sandbox,
                urls: (
                    nursery.origin_url.clone(),
                    blank_url(),
                    nursery.referrer_url.clone(),
                ),
                csp: csp.clone(),
                referrer_policy,
                referrer: None,
                encoding: Encoding::Utf8,
                name,
            }
            .script(sheets.clone());
            let options = lode_html::ParserOptions {
                scripting: true,
                ..Default::default()
            };
            let mut document = lode_html::parse_document_with_options("", options).document;
            script.host.observe_policy(&mut document);
            if !script.host.make_within(entry) {
                return;
            }
            *script.host.cell.borrow_mut() = document;
            *script.host.layout_slot().borrow_mut() = Some(Box::new(Retired));
            let mut chain = nursery.chain.clone();
            chain.push(without_fragment(&blank_url()));
            let mut origins = nursery.origins.clone();
            origins.push(origin.clone());
            let own = Nursery {
                services: services.clone(),
                sandbox,
                origin,
                origin_url: nursery.origin_url.clone(),
                referrer_url: nursery.referrer_url.clone(),
                fallback_base: base,
                policy: script.host.policy_so_far(),
                referrer_policy,
                chain,
                origins,
            };
            window.set_nursery(own);
            let early = Early {
                parts: Some((window, script, sheets)),
                sandbox,
            };
            WindowTree::keep_early(&tree, (owner, iframe), early);
        }))
    }
}

/// Whether one more document with scripts fits in a page that has `scripted`, its own included.
pub(crate) fn fits(scripted: usize) -> bool {
    scripted <= MAX_SCRIPTED_FRAMES
}
