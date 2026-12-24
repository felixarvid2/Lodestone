//! What a page asks for before its parser gets there.
//!
//! The parser stops at every classic script until it has arrived and run, so without help the
//! scripts of a page arrive one after the other and its style sheets after them all. [`Scan`]
//! runs the source through the tokenizer alone, and the scripts (modules too), the style sheets
//! the fonts that it preloads and the first images it finds are requested together. That changes when a request is made, not what it may do: the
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
use lode_dom::{Attribute, Document, NodeId};
use lode_html::{TextState, Token, Tokenizer};
use lode_net::{Csp, Fetcher, ReferrerPolicy};
use url::Url;

use crate::stylesheets::{self, FetchMode, SheetCache, SheetServices};
use crate::{Encoding, ResourcePolicy, base_url, csp, referrer, script};

/// The largest source that is read ahead; the time is linear in it.
const MAX_SCAN_BYTES: usize = 8 << 20;
/// Most elements that are looked at. A page with more finds the rest as it is parsed.
const MAX_ELEMENTS: usize = 1024;
/// Most images among them: those at the top of the page.
const MAX_IMAGES: usize = 24;
const CSP: &str = "content-security-policy";

/// What the source of a page names.
pub(crate) struct Scan {
    /// Only the elements that matter here (see [`read`]).
    pub(crate) document: Document,
    /// The classic scripts with a `src`, in order, and the policy at each: a `<meta>` policy
    /// after a script does not apply to it.
    pub(crate) scripts: Vec<(NodeId, Arc<Csp>)>,
    /// The other scripts with a `src`, and the `modulepreload` links.
    pub(crate) modules: Vec<(NodeId, Arc<Csp>)>,
    pub(crate) links: Vec<NodeId>,
    /// The header's policies and those of the source.
    pub(crate) csp: Arc<Csp>,
}

impl Scan {
    /// `None` for a page without scripts, unless `always`: its parser never waits.
    pub(crate) fn new(html: &str, header: &Csp, always: bool) -> Option<Self> {
        let scripts = || {
            html.as_bytes()
                .windows(7)
                .any(|w| w.eq_ignore_ascii_case(b"<script"))
        };
        if html.len() > MAX_SCAN_BYTES || !(always || scripts()) {
            return None;
        }
        let document = read(html);
        let mut csp = Arc::new(header.clone());
        let (mut scripts, mut modules, mut links) = (Vec::new(), Vec::new(), Vec::new());
        for node in document.descendants(document.root()) {
            let Some(el) = document.element(node) else {
                continue;
            };
            match el.name.as_str() {
                "script" if script::is_external_classic(&document, node) => {
                    scripts.push((node, csp.clone()));
                }
                "script" => modules.push((node, csp.clone())),
                "link" => {
                    modules.push((node, csp.clone()));
                    links.push(node);
                }
                "meta" => {
                    if let Some(policy) = csp::meta_policy(&document, node) {
                        Arc::make_mut(&mut csp).extend(Csp::parse_meta(policy));
                    }
                }
                _ => {}
            }
        }
        Some(Scan {
            csp,
            document,
            scripts,
            modules,
            links,
        })
    }
}

fn is(attrs: &[(String, String)], name: &str, value: &str) -> bool {
    let value_of = |(n, v): &(String, String)| {
        n == name
            && v.split_ascii_whitespace()
                .any(|t| t.eq_ignore_ascii_case(value))
    };
    attrs.iter().any(value_of)
}

/// Whether a loader or a URL depends on the element.
fn matters(name: &str, attrs: &[(String, String)]) -> bool {
    let has = |name: &str| attrs.iter().any(|(n, _)| n == name);
    match name {
        "base" => has("href"),
        "meta" => is(attrs, "name", "referrer") || is(attrs, "http-equiv", CSP),
        "script" => has("src"),
        // A `data:` image (often the placeholder of a script's lazy loader) needs no request and
        // must not take the place of one that does.
        "img" => {
            let data = |v: &str| {
                v.trim_start()
                    .get(..5)
                    .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
            };
            let src = attrs.iter().any(|(n, v)| n == "src" && !data(v));
            (src || has("srcset")) && !is(attrs, "loading", "lazy")
        }
        "link" => {
            let rels = ["stylesheet", "modulepreload", "preload"];
            has("href") && rels.iter().any(|rel| is(attrs, "rel", rel))
        }
        _ => false,
    }
}

/// The elements of `html`, a page with scripting, that name what it loads or say how, as children
/// of a `<head>`: the loaders read them as they read the real ones. Nothing is seen inside
/// `<template>`, `<noscript>`, `<svg>` and `<math>`. An image of a `<picture>` is left out: its
/// sources are more than the element.
fn read(html: &str) -> Document {
    let mut found = Document::new();
    let html_element = found.create_element("html", Vec::new());
    let head = found.create_element("head", Vec::new());
    let root = found.root();
    if found.append_child(root, html_element).is_err()
        || found.append_child(html_element, head).is_err()
    {
        return found;
    }
    let mut tokens = Tokenizer::new(html);
    let mut left = MAX_ELEMENTS;
    let mut images = MAX_IMAGES;
    let mut picture = false;
    // How deep the scan is in elements whose contents are not the page's.
    let (mut templates, mut foreign) = (0usize, 0usize);
    while left > 0 {
        match tokens.next_token() {
            Token::StartTag {
                name,
                attrs,
                self_closing,
            } => {
                match name.as_str() {
                    "template" => templates += 1,
                    "svg" | "math" if !self_closing => foreign += 1,
                    "plaintext" => break,
                    "picture" => picture = true,
                    _ => {}
                }
                if foreign > 0 {
                    continue;
                }
                tokens.set_state(match name.as_str() {
                    "title" | "textarea" => TextState::Rcdata,
                    "style" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" => {
                        TextState::Rawtext
                    }
                    "script" => TextState::Script,
                    _ => TextState::Data,
                });
                if templates == 0
                    && matters(&name, &attrs)
                    && (name != "img" || (!picture && images > 0))
                {
                    images -= usize::from(name == "img");
                    let attrs = attrs
                        .into_iter()
                        .map(|(name, value)| Attribute::new(&name, value))
                        .collect();
                    let element = found.create_element(&name, attrs);
                    if found.append_child(head, element).is_err() {
                        break;
                    }
                    left -= 1;
                }
            }
            Token::EndTag { name } => match name.as_str() {
                "template" => templates = templates.saturating_sub(1),
                "svg" | "math" => foreign = foreign.saturating_sub(1),
                "picture" => picture = false,
                _ => {}
            },
            Token::Eof => break,
            _ => {}
        }
    }
    found
}

/// What the beginning of a document asks for while the rest of it arrives. The requests are those
/// that the page makes for the whole source (see [`Scan`]), made earlier; it takes them over.
/// Dropping this gives them up.
pub(crate) struct Ahead {
    pub(crate) url: Url,
    pub(crate) encoding: Encoding,
    pub(crate) csp: Csp,
    pub(crate) referrer: ReferrerPolicy,
    /// The host of the page's scripts, which has its loaders and nothing else yet.
    pub(crate) host: script::ScriptHost,
    pub(crate) sheets: Option<ParseSheets>,
}

impl Ahead {
    /// Whether the requests are those of the document that this is the beginning of.
    pub(crate) fn is_for(
        &self,
        url: &Url,
        encoding: Encoding,
        csp: &Csp,
        referrer: ReferrerPolicy,
    ) -> bool {
        self.url == *url
            && self.encoding == encoding
            && self.csp == *csp
            && self.referrer == referrer
    }

    /// Takes in what has arrived, which makes room for the next requests.
    pub(crate) fn pump(&mut self) {
        if let Some(sheets) = &mut self.sheets {
            sheets.cache.receive_early();
        }
        if let Some(loader) = &mut self.host.loader {
            loader.receive_early();
        }
        if let Some(modules) = &mut self.host.modules {
            modules.receive();
        }
    }
}

/// The style sheets of a page that is being parsed.
pub(crate) struct ParseSheets {
    pub(crate) cache: SheetCache,
    /// The images that were requested ahead.
    pub(crate) images: Option<crate::images::PageImages>,
    /// The fonts that were requested ahead.
    pub(crate) fonts: crate::fonts::FontPreloads,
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

    /// Requests the fonts that the scan found, by way of `net`.
    pub(crate) fn preload_fonts(&mut self, scan: &Scan, mut net: crate::fonts::FontNet) {
        let base = base_url::document_base(&scan.document, &self.url);
        let policy = referrer::document_policy(&scan.document, self.header_referrer);
        net.policy = self.policy.clone();
        self.fonts.request(
            (&scan.document, &scan.links, &base),
            &net,
            &self.url,
            policy,
        );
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
            doc.style_sheet_text(node).hash(&mut hash);
        }
    }
    doc.adopted_styles().hash(&mut hash);
    doc.registered_properties().hash(&mut hash);
    doc.shadow_sheets_in_use().hash(&mut hash);
    hash.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(html: &str) -> Vec<String> {
        let doc = read(html);
        doc.descendants(doc.root())
            .filter_map(|n| doc.element(n))
            .filter(|e| e.name != "html" && e.name != "head")
            .map(|e| {
                let value = ["src", "href", "content"].iter().find_map(|a| e.attr(a));
                format!("{} {}", e.name, value.unwrap_or(""))
            })
            .collect()
    }

    #[test]
    fn it_finds_what_the_loaders_load() {
        let html = "<!doctype html><base href=/b/><meta name=referrer content=origin>\
            <link rel='preload stylesheet' href=a.css><link rel=icon href=i.png>\
            <link rel=modulepreload href=m.js><script>var s = '<script src=no.js>'</script>\
            <script src='x.js?a=1&amp;b=2' async></script><style>a{}</style><p>text<img src=p.png>\
            <img src=lazy.png loading=lazy><img src=' DATA:image/gif;base64,AA'><picture><source srcset=s.png><img src=q.png></picture>\
            <SCRIPT SRC=y.js type=module></SCRIPT>";
        assert_eq!(
            found(html),
            [
                "base /b/",
                "meta origin",
                "link a.css",
                "link m.js",
                "script x.js?a=1&b=2",
                "img p.png",
                "script y.js"
            ]
        );
    }

    #[test]
    fn it_skips_what_is_not_in_the_page() {
        let html = "<!-- <script src=1.js></script> --><noscript><link rel=stylesheet href=2.css>\
            </noscript><template><script src=3.js></script><template></template>\
            <script src=4.js></script></template><textarea><script src=5.js></script></textarea>\
            <svg><title><script src=6.js></script></title></svg><script src=7.js></script>\
            <iframe><script src=8.js></script></iframe><script src=9.js></script>";
        assert_eq!(found(html), ["script 7.js", "script 9.js"]);
    }

    #[test]
    fn a_policy_counts_from_its_place_on() {
        let html = "<script src=1.js></script>\
            <meta http-equiv=Content-Security-Policy content=\"script-src 'none'\">\
            <script src=2.js></script>";
        let scan = Scan::new(html, &Csp::default(), false).unwrap();
        let policies: Vec<_> = scan.scripts.iter().map(|(_, csp)| &**csp).collect();
        assert_eq!(policies, [&Csp::default(), &*scan.csp]);
        assert_ne!(*scan.csp, Csp::default());
    }

    #[test]
    fn it_has_a_limit() {
        let many = "<script src=1.js></script>".repeat(MAX_ELEMENTS + 5);
        assert_eq!(found(&many).len(), MAX_ELEMENTS);
    }
}
