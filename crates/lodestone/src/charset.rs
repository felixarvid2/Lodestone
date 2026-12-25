//! Text that goes out in the encoding of its document: the queries of links and the data of forms
//! (URL "percent-encode after encoding", HTML §4.10.21.6). Everything else is UTF-8.

use lode_dom::{Document, NodeId};
use lode_net::form::Encode;
use url::Url;

/// What encodes text in `charset`; `None` for UTF-8 and what sends as that (UTF-16).
pub(crate) fn encoder(charset: &'static str) -> Option<Box<Encode>> {
    lode_js::dom::encodes(charset).then(|| {
        Box::new(move |text: &str| lode_js::dom::encode_text(text, charset)) as Box<Encode>
    })
}

/// Resolves the reference `input` of `doc`.
pub(crate) fn join(base: &Url, input: &str, doc: &Document) -> Option<Url> {
    if input.is_ascii() {
        return lode_net::join_url(base, input);
    }
    lode_net::join_url_in(base, input, encoder(doc.charset()).as_deref())
}

/// The encoding of the data of `form`: the first that its `accept-charset` names, else that of
/// the document.
pub(crate) fn of_form(doc: &Document, form: NodeId) -> &'static str {
    doc.element(form)
        .and_then(|e| e.attr("accept-charset"))
        .and_then(|names| {
            names
                .split_ascii_whitespace()
                .take(32)
                .find_map(lode_html::Encoding::from_label)
        })
        .map_or_else(|| doc.charset(), lode_html::Encoding::name)
}
