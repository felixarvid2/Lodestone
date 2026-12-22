//! Shared policy, applied independently by the broker and network service.
use lode_ipc::{Kind, MAX_URL, Message, Method};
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

/// The request headers a page may choose: tokens and values without controls, and none that the
/// service, the cookie jar or Fetch's forbidden list keeps for itself.
pub(super) fn header(name: &str, value: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        && value
            .bytes()
            .all(|b| b == b'\t' || (b >= b' ' && b != 0x7f))
        && !["proxy-", "sec-", "access-control-"]
            .iter()
            .any(|p| name.starts_with(p))
        && ![
            "accept-charset",
            "accept-encoding",
            "authorization",
            "connection",
            "content-length",
            "content-type",
            "cookie",
            "cookie2",
            "date",
            "dnt",
            "expect",
            "host",
            "keep-alive",
            "origin",
            "referer",
            "set-cookie",
            "te",
            "trailer",
            "transfer-encoding",
            "upgrade",
            "user-agent",
            "via",
        ]
        .contains(&name.as_str())
}

/// A request that may go to the origin of `root`: its URL. Only documents, frames and script
/// requests have another method than GET.
pub(super) fn request(root: &Url, message: &Message) -> Option<Url> {
    let Message::Fetch {
        url,
        kind,
        method,
        headers,
        content_type,
        ..
    } = message
    else {
        return None;
    };
    let method = match kind {
        Kind::Connect => true,
        Kind::Document | Kind::Frame => matches!(method, Method::Get | Method::Post),
        _ => *method == Method::Get,
    };
    (method
        && headers.iter().all(|(n, v)| header(n, v))
        && content_type
            .as_ref()
            .is_none_or(|t| t.bytes().all(|b| (b' '..0x7f).contains(&b))))
    .then(|| authorize(root, url, *kind))
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_page_chooses_only_its_own_headers_and_methods() {
        for (name, value, ok) in [
            ("X-CSRF-Token", "abc", true),
            ("Accept", "application/json", true),
            ("Cookie", "a=b", false),
            ("host", "b.test", false),
            ("Origin", "https://b.test", false),
            ("Sec-Fetch-Site", "none", false),
            ("Proxy-Authorization", "x", false),
            ("a b", "x", false),
            ("", "x", false),
            ("x-a", "1\r\nHost: b.test", false),
        ] {
            assert_eq!(header(name, value), ok, "{name}: {value}");
        }
        let root = Url::parse("https://a.example/").unwrap();
        let fetch = |url: &str, kind, method, content_type: Option<&str>| {
            request(
                &root,
                &Message::Fetch {
                    url: url.into(),
                    kind,
                    method,
                    headers: vec![],
                    content_type: content_type.map(str::to_owned),
                    credentials: true,
                    cookie: None,
                },
            )
            .is_some()
        };
        let own = "https://a.example/b";
        assert!(fetch(own, Kind::Document, Method::Post, Some("text/plain")));
        assert!(fetch(own, Kind::Connect, Method::Delete, None));
        assert!(!fetch(own, Kind::Document, Method::Delete, None));
        assert!(!fetch(own, Kind::Image, Method::Post, None));
        assert!(!fetch(own, Kind::Document, Method::Post, Some("a\r\nb: c")));
        assert!(!fetch(
            "https://b.example/",
            Kind::Document,
            Method::Post,
            None
        ));
    }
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
