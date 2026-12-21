//! Shared policy, applied independently by the broker and network service.
use lode_ipc::{Kind, MAX_URL};
use lode_net::{Destination, Initiator, Url, Verdict, policy::check_request};

pub(super) fn can_navigate(from: &Url, target: &Url) -> bool {
    allowed(target)
        && matches!(
            check_request(target, Destination::Document, Initiator::Document(from)),
            Verdict::Allow
        )
}

pub(super) fn can_frame(owner: &Url, target: &Url) -> bool {
    allowed(owner)
        && allowed(target)
        && owner.origin() != target.origin()
        && matches!(
            check_request(target, Destination::Frame, Initiator::Document(owner)),
            Verdict::Allow
        )
}

pub(super) fn allowed(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= MAX_URL
        && matches!(
            check_request(url, Destination::Document, Initiator::Embedder),
            Verdict::Allow
        )
}

pub(super) fn destination(k: Kind) -> Destination {
    match k {
        Kind::Document => Destination::Document,
        Kind::Frame => Destination::Frame,
        Kind::Image => Destination::Image,
        Kind::Style => Destination::Style,
        Kind::Font => Destination::Font,
        Kind::Script => Destination::Script,
        Kind::Connect => Destination::Connect,
    }
}

/// Validate every hop independently, even requests tagged as a document.
pub(super) fn authorize(root: &Url, url: &str, kind: Kind) -> Option<Url> {
    let target = Url::parse(url).ok()?;
    if !allowed(root) || !allowed(&target) || root.origin() != target.origin() {
        return None;
    }
    matches!(
        check_request(&target, destination(kind), Initiator::Document(root)),
        Verdict::Allow
    )
    .then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broker_checks_tuple_credentials_and_redirects_even_for_documents() {
        let root = Url::parse("https://a.example:443/a").unwrap();
        for kind in [Kind::Document, Kind::Connect, Kind::Frame, Kind::Image] {
            assert!(authorize(&root, "https://a.example/b", kind).is_some());
            for other in [
                "http://a.example",
                "https://a.example:81",
                "https://a.example.b.test",
                "https://b.example",
                "https://user@a.example",
                "https://a.example@b.example",
                "file:///tmp/x",
                "data:,hi",
                "about:blank",
                "javascript:void(0)",
            ] {
                assert!(authorize(&root, other, kind).is_none(), "{other}");
            }
        }
        assert!(!allowed(&Url::parse("http://a.test:25/").unwrap()));
    }
}
