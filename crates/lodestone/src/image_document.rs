//! Image documents: a navigation whose response is an image renders as a synthetic document with
//! the image centred on a dark page, as in browsers (HTML Standard, "navigate: an image
//! document").
//!
//! [`build`] decides (`image/png`, `jpeg`, `gif`, `webp`, `bmp`, by declared type or by signature when
//! the type is missing or generic; `image/svg+xml` is unsupported and stays
//! [`crate::LoadError::NotRenderable`]) and builds the document as an escaped HTML string that
//! goes through the normal parser, like the plain-text document: the name and the URL are
//! escaped as text and attribute values, so a hostile URL cannot inject markup. The document has
//! no script, no `<link>` and no URL other than the one `<img src>`.
//!
//! The image is the response body itself. It is decoded once here (under the same side, pixel and
//! encoded-size caps as an `<img>`, see [`crate::images::decode_limits`]) and handed to the page's
//! image map as a seed ([`crate::images::PageImages::seed`]), so the `<img>` never goes to the
//! network again: a decode failure is seeded too (a broken image, `alt` shown) and is not retried.
//!
//! Fit to window: the image is scaled down to the viewport and never up (`max-width: 100%`,
//! `max-height: 100vh`, `object-fit: contain`). A primary click on it toggles the `actual` class
//! (natural size, the document scrolls) through the DOM mutation API, see
//! [`crate::View::image_document_click`]. The cursor is `zoom-in` (fit) or `zoom-out` (actual
//! size) only when the image is larger than the viewport, which a media query on the intrinsic
//! size decides (so it follows resizes without script).

use std::sync::Arc;

use lode_dom::NodeId;
use lode_image::DecodedImage;
use lode_net::sniff::DocumentType;
use url::Url;

use crate::View;
use crate::images;
use crate::net::{FetchedDocument, escape_html_into};

/// A built image document and the image it shows.
pub(crate) struct ImageDocument {
    pub html: String,
    /// The URL of the `<img>`: the response URL without fragment.
    pub url: Url,
    /// The decoded body, or `None` when it did not decode.
    pub image: Option<Arc<DecodedImage>>,
}

/// The image types `lode-image` decodes.
pub(crate) fn decodable_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png"
            | "image/jpeg"
            | "image/jpg"
            | "image/gif"
            | "image/webp"
            | "image/avif"
            | "image/bmp"
    )
}

/// The image document of `doc`, if its type is a decodable image type.
pub(crate) fn build(doc: &FetchedDocument) -> Option<ImageDocument> {
    let DocumentType::Other(mime) = &doc.kind else {
        return None;
    };
    if !decodable_mime(mime) {
        return None;
    }
    let image = lode_image::decode(&doc.body, &images::decode_limits(0))
        .ok()
        .map(Arc::new);
    let mut url = doc.url.clone();
    url.set_fragment(None);
    let name = display_name(&doc.url);
    let size = image.as_ref().map(|i| (i.width(), i.height()));
    let html = document_html(&name, url.as_str(), size);
    Some(ImageDocument { html, url, image })
}

/// The last path segment, percent-decoded, or the URL when there is none.
fn display_name(url: &Url) -> String {
    let segment = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .filter(|s| !s.is_empty());
    match segment {
        Some(s) => percent_decode(s),
        None => url.as_str().to_string(),
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// The document source: every dynamic value is escaped.
fn document_html(name: &str, src: &str, size: Option<(u32, u32)>) -> String {
    let mut html = String::from(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>",
    );
    escape_html_into(name, &mut html);
    if let Some((w, h)) = size {
        html.push_str(&format!(" ({w}\u{d7}{h})"));
    }
    html.push_str(
        "</title><style>\
         body{margin:0;background:#0e0e0e;color:#ddd;display:flex;min-height:100vh}\
         img{display:block;margin:auto;max-width:100%;max-height:100vh;object-fit:contain}\
         img.actual{max-width:none;max-height:none}",
    );
    if let Some((w, h)) = size {
        // Larger than the viewport in either direction: a click zooms.
        html.push_str(&format!(
            "@media (max-width:{}px),(max-height:{}px){{img{{cursor:zoom-in}}img.actual{{cursor:zoom-out}}}}",
            w.saturating_sub(1),
            h.saturating_sub(1)
        ));
    }
    html.push_str("</style></head><body><img src=\"");
    escape_html_into(src, &mut html);
    html.push_str("\" alt=\"");
    escape_html_into(name, &mut html);
    html.push_str("\"></body></html>");
    html
}

impl View {
    /// A primary click released on the image of an image document: toggles between fit and actual
    /// size (the `actual` class), laid out again. `pressed` and `released` are the elements the
    /// press and the release hit.
    pub(crate) fn image_document_click(&mut self, pressed: Option<NodeId>, released: NodeId) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let Some(img) = page.image_doc else {
            return;
        };
        if pressed != Some(img) || released != img {
            return;
        }
        let doc = &mut page.document;
        let actual = doc
            .element(img)
            .and_then(|e| e.attr("class"))
            .is_some_and(|c| c.split_ascii_whitespace().any(|c| c == "actual"));
        if actual {
            doc.remove_attribute(img, "class");
        } else {
            doc.set_attribute(img, "class", "actual");
        }
        self.state_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_is_the_decoded_last_segment() {
        let u = Url::parse("https://e.test/a/b/My%20Pic%C3%A9.png?x=1#f").unwrap();
        assert_eq!(display_name(&u), "My Pic\u{e9}.png");
        let u = Url::parse("https://e.test/dir/").unwrap();
        assert_eq!(display_name(&u), "https://e.test/dir/");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
    }

    #[test]
    fn values_are_escaped() {
        let html = document_html("<script>\"x\"&", "http://e.test/\"><b>", Some((2, 3)));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("\"><b>"));
        assert!(html.contains("&lt;script&gt;&quot;x&quot;&amp; (2\u{d7}3)"));
        assert!(html.contains("max-width:1px),(max-height:2px)"));
    }
}
