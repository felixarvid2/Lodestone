//! What a page asks for before its parser gets there.
//!
//! The parser stops at every classic script until it has arrived and run, so without help the
//! scripts of a page arrive one after the other and its style sheets after them all. [`Scan`]
//! reads the source once ahead, without running anything, and the scripts and style sheets it
//! finds are requested together. That changes when a request is made, not what it may do: the
//! same policy checks run, under the policy that the whole source declares, and nothing of the
//! scan is used but the answers. An element that turns out to ask for something else (a script
//! wrote a `<base>`, say) makes its own request.
//!
//! [`ParseSheets`] holds the style sheets while the page parses. As HTML has it, a script waits
//! for the `<link>` sheets before it (here two seconds in all, like the first paint), and the
//! layout that it asks for has them.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use lode_css::Stylesheet;
use lode_dom::{Document, NodeId};
use lode_net::{Csp, Fetcher, ReferrerPolicy};
use url::Url;

use crate::stylesheets::{self, FetchMode, SheetCache, SheetServices};
use crate::{Encoding, ResourcePolicy, base_url, csp, referrer, script};

/// The largest source that is read ahead; the time is linear in it.
const MAX_SCAN_BYTES: usize = 8 << 20;

/// What the source of a page names.
pub(crate) struct Scan {
    pub(crate) document: Document,
    /// The classic scripts with a `src`, in order.
    pub(crate) scripts: Vec<NodeId>,
    pub(crate) links: Vec<NodeId>,
    /// The header's policies and those of the source.
    pub(crate) csp: Arc<Csp>,
}

impl Scan {
    /// `None` for a page without scripts: its parser never waits.
    pub(crate) fn new(html: &str, header: &Csp) -> Option<Self> {
        let scripts = html.len() <= MAX_SCAN_BYTES
            && html
                .as_bytes()
                .windows(7)
                .any(|w| w.eq_ignore_ascii_case(b"<script"));
        if !scripts {
            return None;
        }
        let document = lode_html::parse_with_options(
            html,
            lode_html::ParserOptions {
                scripting: true,
                ..Default::default()
            },
        );
        let (mut scripts, mut links) = (Vec::new(), Vec::new());
        for node in document.descendants(document.root()) {
            let Some(el) = document.element(node) else {
                continue;
            };
            let list = match el.name.as_str() {
                "script" if el.attr("src").is_some() => &mut scripts,
                "link" => &mut links,
                _ => continue,
            };
            if !document.in_template_contents(node) {
                list.push(node);
            }
        }
        scripts.retain(|&node| script::is_external_classic(&document, node));
        Some(Scan {
            csp: Arc::new(csp::document_csp(&document, header.clone())),
            document,
            scripts,
            links,
        })
    }
}

/// The style sheets of a page that is being parsed.
pub(crate) struct ParseSheets {
    pub(crate) cache: SheetCache,
    pub(crate) url: Url,
    pub(crate) allow_file: bool,
    pub(crate) fetcher: Option<Arc<dyn Fetcher>>,
    /// The embedder's policy behind `csp`.
    pub(crate) policy: Option<Arc<dyn ResourcePolicy>>,
    pub(crate) live_csp: Option<csp::LiveCsp>,
    /// What the whole source declares.
    pub(crate) csp: Arc<Csp>,
    pub(crate) header_referrer: ReferrerPolicy,
    pub(crate) encoding: Encoding,
    pub(crate) mode: FetchMode,
    /// How long scripts may still wait for sheets.
    pub(crate) left: Duration,
    /// The last collection, and what it was made from.
    pub(crate) last: Option<((usize, u64), Vec<Stylesheet>)>,
}

impl ParseSheets {
    /// Requests the sheets that the scan found.
    pub(crate) fn preload(&mut self, scan: &Scan) {
        let base = base_url::document_base(&scan.document, &self.url);
        let policy = referrer::document_policy(&scan.document, self.header_referrer);
        let (cache, services) = self.services(&base, policy);
        stylesheets::preload_links(&scan.document, &scan.links, &services, cache);
    }

    fn services<'a>(
        &'a mut self,
        base: &'a Url,
        referrer_policy: ReferrerPolicy,
    ) -> (&'a mut SheetCache, SheetServices<'a>) {
        (
            &mut self.cache,
            SheetServices {
                document_url: &self.url,
                top_level_url: None,
                base_url: base,
                allow_file: self.allow_file,
                fetcher: self.fetcher.as_ref(),
                policy: self.policy.as_ref(),
                referrer_policy,
                csp: &self.csp,
                document_encoding: self.encoding,
            },
        )
    }

    /// Before a script runs: waits for the sheets of the links that the parser has seen.
    pub(crate) fn wait(&mut self, doc: &Document) {
        // Sheets that are fetched on this thread have to be here before the script: its time
        // is limited, and the layout that it asks for would spend it on the network.
        if matches!(self.mode, FetchMode::Inline(_)) {
            let csp = Arc::clone(&self.csp);
            self.collect(doc, &csp);
        }
        if !self.left.is_zero() {
            let base = base_url::document_base(doc, &self.url);
            let took = self.cache.wait_for_links(doc, &base, self.left);
            self.left = self.left.saturating_sub(took);
        }
    }

    /// Whether a sheet arrived since the last collection.
    pub(crate) fn arrived(&mut self) -> bool {
        self.cache.receive_early();
        (self.last.as_ref()).is_some_and(|((arrivals, _), _)| *arrivals != self.cache.arrivals)
    }

    /// The sheets of the document so far, whose policy so far is `csp`. `None` while that is not
    /// the one the sheets are fetched under: then the inline ones have to do.
    pub(crate) fn collect(&mut self, doc: &Document, csp: &Csp) -> Option<&[Stylesheet]> {
        if *csp != *self.csp {
            return None;
        }
        self.cache.receive_early();
        let made_from = (self.cache.arrivals, fingerprint(doc));
        if self.last.as_ref().is_none_or(|(of, _)| *of != made_from) {
            let base = base_url::document_base(doc, &self.url);
            let policy = referrer::document_policy(doc, self.header_referrer);
            let mode = self.mode;
            let (cache, services) = self.services(&base, policy);
            let loaded = stylesheets::author_sheets(doc, &services, cache, mode);
            // The page reports them once it is built.
            cache.keep_blocked(loaded.newly_blocked);
            self.last = Some((made_from, loaded.sheets));
        }
        self.last.as_ref().map(|(_, sheets)| &sheets[..])
    }
}

/// A hash of everything in `doc` that its sheets are made from.
fn fingerprint(doc: &Document) -> u64 {
    let mut hash = DefaultHasher::new();
    for node in doc.descendants(doc.root()) {
        let Some(el) = doc.element(node) else {
            continue;
        };
        if !matches!(el.name.as_str(), "link" | "style" | "base") {
            continue;
        }
        (node, &el.name).hash(&mut hash);
        for a in &el.attrs {
            (&a.name, &a.value).hash(&mut hash);
        }
        if el.name == "style" {
            doc.text_content(node).hash(&mut hash);
        }
    }
    doc.adopted_styles().hash(&mut hash);
    doc.registered_properties().hash(&mut hash);
    doc.shadow_sheets_in_use().hash(&mut hash);
    hash.finish()
}
