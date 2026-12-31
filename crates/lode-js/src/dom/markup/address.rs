//! URL metadata for inert documents. A snapshot never becomes a navigation,
//! request URL, storage origin, browsing context or reference to another realm.
use crate::dom::{Shared, illegal, navigation, this_document, web};
use boa_engine::{JsResult, JsValue};
use lode_dom::Namespace;
use url::Url;

#[derive(Clone)]
pub(in crate::dom) struct Address {
    pub(in crate::dom) shown: Url,
    // about:blank and about:srcdoc can resolve against a different URL.
    fallback: Url,
    // A shallow copy has no <base> of its own. Preserve the computed
    // value separately so a later relative href resolves only once.
    copied: Option<Url>,
}

fn blank() -> Url {
    Url::parse("about:blank").expect("fixed URL")
}

impl Address {
    pub(in crate::dom) fn parsed(shown: Option<Url>) -> Self {
        let shown = shown.unwrap_or_else(blank);
        Self {
            fallback: shown.clone(),
            shown,
            copied: None,
        }
    }

    pub(in crate::dom) fn cloned(source: &Shared, deep: bool) -> Self {
        let mut address = source.address.get().map_or_else(
            || {
                let mut a = Self::parsed(navigation::shown_url(source));
                if a.shown.scheme() == "about"
                    && let Some(url) = navigation::document_url(source)
                {
                    a.fallback = url;
                }
                a
            },
            |a| (**a).clone(),
        );
        if !deep {
            address.copied = navigation::base_uri(source)
                .filter(|url| url.as_str().len() <= navigation::MAX_URL_BYTES);
        }
        address
    }

    pub(in crate::dom) fn attach(self, value: JsValue) -> JsResult<JsValue> {
        let (_, document) = this_document(&value)?;
        document
            .address
            .set(Box::new(self))
            .map_err(|_| illegal())?;
        Ok(value)
    }
}

/// Recompute against the local tree, including edits made after cloning.
/// The first HTML base with an href wins even if its URL is unusable.
pub(in crate::dom) fn base_uri(s: &Shared) -> Option<Url> {
    let address = s.address.get();
    let fallback = address.map_or_else(blank, |a| a.fallback.clone());
    let doc = s.doc().ok()?;
    if doc.may_have_base() {
        for id in doc.tree_descendants(doc.root()) {
            let Some(el) = doc.element(id) else { continue };
            if el.namespace != Namespace::Html || el.name != "base" || doc.in_template_contents(id)
            {
                continue;
            }
            let Some(href) = el.attr("href") else {
                continue;
            };
            let resolved = web::hyperlink(href, Some(fallback.clone()), s.charset.get())
                .filter(|u| u.len() <= navigation::MAX_URL_BYTES)
                .and_then(|u| Url::parse(&u).ok())
                .filter(|u| !matches!(u.scheme(), "data" | "javascript"));
            return Some(resolved.unwrap_or(fallback));
        }
    }
    Some(address.and_then(|a| a.copied.clone()).unwrap_or(fallback))
}
