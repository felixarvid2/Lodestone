//! Shared policy, applied independently by the broker and network service.
use lode_ipc::{Kind, MAX_URL, Message, Method, Sender};
use lode_net::referrer::{ReferrerPolicy, referrer_for_policy};
use lode_net::websocket::request_url;
use lode_net::{
    AddressSpace, Destination, Initiator, Origin, Site, Url, Verdict, policy::check_request,
};
use std::time::Duration;

/// For one request to the page's own origin, with its body.
pub(super) const OWN_TIMEOUT: Duration = lode_net::limits::TOTAL_TIMEOUT;
/// For one request to another origin, with its body. A blocking script of a host that never
/// answers must not use up the time of the broker's command.
pub(super) const FOREIGN_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) fn can_navigate(from: &Url, target: &Url) -> bool {
    allowed(target)
        && matches!(
            check_request(target, Destination::Document, Initiator::Document(from)),
            Verdict::Allow
        )
}

/// What a redirect or a frame of `page` reaches. Neither needs a click, so a public page must not
/// send the tab to a router or a service on this machine, or frame one. `within` is the same of
/// the pages that led to it.
pub(super) fn reach(page: &Url, within: Option<AddressSpace>) -> AddressSpace {
    let own = AddressSpace::of_page(page);
    within.map_or(own, |w| w.min(own))
}

pub(super) fn can_frame(owner: &Url, target: &Url) -> bool {
    owner.origin() != target.origin() && can_enter(owner, target)
}

/// Whether a frame of `owner` that has a process of its own may go on to `target`, which can be
/// of the owner's origin.
pub(super) fn can_enter(owner: &Url, target: &Url) -> bool {
    allowed(owner)
        && allowed(target)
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

/// How a page of `root`'s origin is named to `target` of another: its origin, whatever its Referrer
/// Policy says, and nothing where an `https` page asks for something over `http`.
pub(super) fn introduce(root: &Url, target: &Url) -> Option<String> {
    (root.origin() != target.origin())
        .then(|| referrer_for_policy(root, target, ReferrerPolicy::StrictOrigin))
        .flatten()
        .map(String::from)
}

/// The same for the next address after a redirect with `headers`, when `from` was named before it.
/// The server that redirects can ask for silence, but not for more.
pub(super) fn pass_on(from: &str, next: &Url, headers: &[(String, String)]) -> Option<String> {
    let from = Url::parse(from).ok()?;
    let policy = (headers.iter())
        .filter(|(n, _)| n.eq_ignore_ascii_case("referrer-policy"))
        .fold(ReferrerPolicy::Default, |p, (_, v)| {
            ReferrerPolicy::parse_header(v).or(p)
        });
    referrer_for_policy(&from, next, policy)?;
    referrer_for_policy(&from, next, ReferrerPolicy::StrictOrigin).map(String::from)
}

/// The headers that every request to another origin may have. They need no preflight.
pub(super) fn simple_header(name: &str, value: &str) -> bool {
    ["accept", "accept-language"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| (b' '..0x7f).contains(&b) && !b"\"():<>?@[\\]{}".contains(&b))
}

/// Whether two pages are of one site: the same scheme under one registered domain, as
/// `www.shop.example` and `api.shop.example`.
pub(super) fn same_site(a: &Url, b: &Url) -> bool {
    !Site::of(a).is_opaque() && Site::of(a) == Site::of(b)
}

/// Whether `target` is of another origin but of the same site as `root`.
pub(super) fn related(root: &Url, target: &Url) -> bool {
    root.origin() != target.origin() && same_site(root, target)
}

/// A request that may take the user's cookies to another origin of the site of `root`, the page's:
/// its URL. The page's script asks for it by name, so the server sees who asks and says whether
/// the page may read the answer. Nothing else of another origin has cookies.
pub(super) fn kin(root: &Url, message: &Message) -> Option<Url> {
    matches!(
        message,
        Message::Foreign {
            kind: Kind::Connect,
            credentials: true,
            sender: Sender::Own,
            ..
        }
    )
    .then(|| foreign(root, message))
    .flatten()
    .filter(|target| related(root, target))
}

/// A subresource that a page of `root`'s origin takes from another origin: its URL. The page itself
/// and its frames never come this way. A script request that names its origin may be of any kind:
/// the service asks the server before it sends one with a body, another method or a header that
/// needs its leave.
pub(super) fn foreign(root: &Url, message: &Message) -> Option<Url> {
    let Message::Foreign {
        url,
        kind,
        method,
        headers,
        content_type,
        sender,
        referrer,
        ..
    } = message
    else {
        return None;
    };
    let target = Url::parse(url).ok()?;
    let fits = if *kind == Kind::Connect && *sender != Sender::Unnamed {
        headers.iter().all(|(n, v)| header(n, v)) && content_type.as_deref().is_none_or(printable)
    } else {
        matches!(method, Method::Get | Method::Head)
            && headers.iter().all(|(n, v)| simple_header(n, v))
            && content_type.is_none()
    };
    (fits
        && (referrer.is_none() || *referrer == introduce(root, &target))
        && !matches!(kind, Kind::Document | Kind::Frame)
        && (can_borrow(root, &target, destination(*kind))
            // A sandboxed document of this origin is a stranger to it.
            || (*sender != Sender::Own
                && root.origin() == target.origin()
                && allowed(&target))))
    .then_some(target)
}

/// Whether `content_type` can be a header value.
fn printable(content_type: &str) -> bool {
    content_type.bytes().all(|b| (b' '..0x7f).contains(&b))
}

/// Whether the URL policy lets a page of `root`'s origin use `target` from another origin.
pub(super) fn can_borrow(root: &Url, target: &Url, destination: Destination) -> bool {
    allowed(root)
        && allowed(target)
        && root.origin() != target.origin()
        && matches!(
            check_request(target, destination, Initiator::Document(root)),
            Verdict::Allow
        )
}

/// Where the handshake of a WebSocket of a page of `root`'s origin goes: the `http(s)` form of
/// its URL, which has the policy of any other request that a script makes.
pub(super) fn socket(root: &Url, url: &Url) -> Option<Url> {
    let target = request_url(url)?;
    (allowed(root)
        && allowed(&target)
        && matches!(
            check_request(&target, Destination::Connect, Initiator::Document(root)),
            Verdict::Allow
        ))
    .then_some(target)
}

/// Where a redirect of the page itself leads, when that is another origin the page may
/// navigate to. A body never goes along.
pub(super) fn leaves(
    root: &Url,
    from: &Url,
    method: Method,
    status: u16,
    headers: &[(String, String)],
) -> Option<Url> {
    match status {
        301..=303 => {}
        307 | 308 if matches!(method, Method::Get | Method::Head) => {}
        _ => return None,
    }
    let (_, location) = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("location"))?;
    let mut to = from.join(location.trim()).ok()?;
    if to.fragment().is_none() {
        to.set_fragment(from.fragment());
    }
    (to.origin() != root.origin() && can_navigate(root, &to)).then_some(to)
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

/// Whether `referrer` is what a document of the origin of `root` may send as the `Referer` of a
/// request to that origin: an address there, without credentials and fragment.
fn sent_from(root: &Url, referrer: &str) -> bool {
    Url::parse(referrer).is_ok_and(|r| {
        r.as_str() == referrer
            && r.origin() == root.origin()
            && r.username().is_empty()
            && r.password().is_none()
            && r.fragment().is_none()
    })
}

/// Whether `from` is what the broker may say of who led to a page or frame of `root`'s origin, or
/// embeds it: another origin and nothing more of an address.
fn led_from(root: &Url, kind: Kind, method: Method, from: &str) -> bool {
    matches!(kind, Kind::Document | Kind::Frame) && method == Method::Get && names(root, from)
}

/// Whether `from` is another origin and nothing more of an address.
fn names(root: &Url, from: &str) -> bool {
    Url::parse(from).is_ok_and(|f| allowed(&f) && introduce(&f, root).as_deref() == Some(from))
}

/// Whether a form can send a body of this type. Any other needs the server's leave first.
pub(super) fn form_type(content_type: &str) -> bool {
    let (essence, parameter) = content_type.split_once(';').unwrap_or((content_type, ""));
    printable(content_type)
        && match essence {
            "application/x-www-form-urlencoded" | "text/plain" => parameter.is_empty(),
            "multipart/form-data" => parameter.trim_start().starts_with("boundary="),
            _ => false,
        }
}

/// The `Origin` header of a form that a page in another process sent here, from what the broker says
/// of it. A renderer that says it itself is ended.
pub(super) fn sender(root: &Url, posted: &str) -> Option<Origin> {
    if posted == "null" {
        return Some(Origin::opaque());
    }
    // A frame of the page's own origin in a process of its own.
    if posted.strip_suffix('/') == Some(&root.origin().ascii_serialization()) {
        return Some(Origin::of(root));
    }
    names(root, posted).then(|| Url::parse(posted).ok().map(|u| Origin::of(&u)))?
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
        referrer,
        from,
        posted,
        ..
    } = message
    else {
        return None;
    };
    let from = match posted {
        // A form of another origin: the first request of the page or frame, and the same sender
        // twice.
        Some(posted) => {
            matches!(kind, Kind::Document | Kind::Frame)
                && *method == Method::Post
                && referrer.is_none()
                && sender(root, posted).is_some()
                && from.as_ref().is_none_or(|f| f == posted)
        }
        None => (from.as_ref()).is_none_or(|f| led_from(root, *kind, *method, f)),
    };
    let method = match kind {
        Kind::Connect => true,
        Kind::Document | Kind::Frame => matches!(method, Method::Get | Method::Post),
        _ => *method == Method::Get,
    };
    (method
        && from
        && referrer.as_ref().is_none_or(|r| sent_from(root, r))
        && headers.iter().all(|(n, v)| header(n, v))
        && content_type.as_deref().is_none_or(printable))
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
            ("Authorization", "Bearer abc", true),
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
                    id: 1,
                    url: url.into(),
                    kind,
                    method,
                    headers: vec![],
                    content_type: content_type.map(str::to_owned),
                    referrer: None,
                    credentials: true,
                    discreet: false,
                    cookie: None,
                    from: None,
                    posted: None,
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
    fn a_referrer_is_an_address_of_the_own_origin() {
        let root = Url::parse("https://a.example/x").unwrap();
        for (referrer, ok) in [
            ("https://a.example/", true),
            ("https://a.example/shop?q=1", true),
            ("https://a.example/#part", false),
            ("https://me:pw@a.example/", false),
            ("https://me@a.example/", false),
            ("http://a.example/", false),
            ("https://a.example:8443/", false),
            ("https://b.example/", false),
            ("https://a.example/\r\nCookie: a=b", false),
            ("about:blank", false),
            ("", false),
        ] {
            assert_eq!(sent_from(&root, referrer), ok, "{referrer}");
        }
    }
    #[test]
    fn another_origin_learns_the_origin_of_a_page_and_no_more() {
        let url = |s: &str| Url::parse(s).unwrap();
        let root = url("https://a.example/shop?q=secret#x");
        let named = Some("https://a.example/".to_owned());
        assert_eq!(introduce(&root, &url("https://b.example/x")), named);
        for target in ["http://b.example/", "https://a.example/y"] {
            assert_eq!(introduce(&root, &url(target)), None, "{target}");
        }
        assert_eq!(
            introduce(&url("file:///a"), &url("https://b.example/")),
            None
        );

        let foreign = |referrer: &str| {
            let message = Message::Foreign {
                id: 1,
                url: "https://b.example/a.png".into(),
                kind: Kind::Image,
                method: Method::Get,
                headers: vec![],
                content_type: None,
                credentials: false,
                cookie: None,
                sender: Sender::Unnamed,
                referrer: Some(referrer.into()),
            };
            foreign(&root, &message).is_some()
        };
        assert!(foreign("https://a.example/"));
        for referrer in [
            "https://a.example/shop?q=secret",
            "https://a.example",
            "https://b.example/",
            "https://a.example/\r\nCookie: a=b",
            "",
        ] {
            assert!(!foreign(referrer), "{referrer}");
        }

        let led = |from, kind, method| led_from(&url("https://b.example/"), kind, method, from);
        assert!(led("https://a.example/", Kind::Document, Method::Get));
        assert!(led("https://a.example/", Kind::Frame, Method::Get));
        assert!(!led("https://a.example/", Kind::Document, Method::Post));
        assert!(!led("https://a.example/", Kind::Image, Method::Get));
        for from in ["https://a.example/x", "https://b.example/", "file:///a", ""] {
            assert!(!led(from, Kind::Document, Method::Get), "{from}");
        }

        for (content_type, ok) in [
            ("application/x-www-form-urlencoded", true),
            ("multipart/form-data; boundary=x", true),
            ("text/plain", true),
            ("application/json", false),
            ("text/plain; a=application/json", false),
            ("text/plain\r\nCookie: a=b", false),
            ("", false),
        ] {
            assert_eq!(form_type(content_type), ok, "{content_type}");
        }
        let posted = |url: &str, kind, method, posted: &str, from: Option<&str>| {
            let message = Message::Fetch {
                id: 1,
                url: url.into(),
                kind,
                method,
                headers: vec![],
                content_type: Some("text/plain".into()),
                referrer: None,
                credentials: true,
                discreet: false,
                cookie: None,
                from: from.map(str::to_owned),
                posted: Some(posted.into()),
            };
            request(&root, &message).is_some()
        };
        let (own, page, post) = ("https://a.example/x", Kind::Document, Method::Post);
        let other = "https://b.example/";
        assert!(posted(own, page, post, other, Some(other)));
        assert!(posted(own, page, post, "null", None));
        assert!(posted(own, Kind::Frame, post, other, None));
        assert!(!posted(own, Kind::Image, post, other, None));
        // A frame of this origin in another process: the broker knows it for one.
        assert!(posted(own, page, post, "https://a.example/", None));
        assert!(!posted(own, page, post, "https://a.example/x", None));
        assert!(!posted(own, page, post, "https://a.example", None));
        assert!(!posted(own, page, post, "https://a.example/", Some(other)));
        assert!(!posted(own, page, post, "https://b.example/x", None));
        assert!(!posted(own, page, post, other, Some("https://c.example/")));
        assert!(!posted(own, page, Method::Get, other, None));
        assert!(!posted(own, Kind::Connect, post, other, None));
        assert!(!posted(other, page, post, other, None));

        let next = |to: &str, policy: &[&str]| {
            let headers: Vec<_> = (policy.iter())
                .map(|p| ("Referrer-Policy".to_owned(), (*p).to_owned()))
                .collect();
            pass_on("https://a.example/", &url(to), &headers)
        };
        assert_eq!(next("https://c.example/x", &[]), named);
        assert_eq!(next("https://c.example/x", &["unsafe-url"]), named);
        for (to, policy) in [
            ("https://c.example/", &["no-referrer"][..]),
            ("https://c.example/", &["no-referrer", "unknown"]),
            ("https://c.example/", &["same-origin"]),
            ("http://c.example/", &["unsafe-url"]),
        ] {
            assert_eq!(next(to, policy), None, "{to} {policy:?}");
        }
    }
    #[test]
    fn sockets_have_the_policy_of_requests() {
        let to = |root: &str, url: &str| {
            let (root, url) = (Url::parse(root).unwrap(), Url::parse(url).unwrap());
            socket(&root, &url).map(String::from)
        };
        let page = "https://a.example/";
        for (url, target) in [
            ("wss://a.example/live", Some("https://a.example/live")),
            ("wss://b.example/", Some("https://b.example/")),
            ("ws://a.example/", None), // Mixed content.
            ("https://a.example/", None),
            ("wss://u:p@a.example/", None),
            ("wss://a.example:25/", None),
        ] {
            assert_eq!(to(page, url).as_deref(), target, "{url}");
        }
        assert!(to("http://a.example/", "ws://b.example/").is_some());
        assert!(to("data:,x", "wss://b.example/").is_none());
    }
    #[test]
    fn only_named_script_requests_to_other_origins_have_a_body_or_headers() {
        let root = Url::parse("https://a.example/").unwrap();
        let ask =
            |kind, method, sender, header: Option<(&str, &str)>, content_type: Option<&str>| {
                let message = Message::Foreign {
                    id: 1,
                    url: "https://b.example/x".into(),
                    kind,
                    method,
                    headers: (header.map(|(n, v)| (n.into(), v.into())))
                        .into_iter()
                        .collect(),
                    content_type: content_type.map(str::to_owned),
                    credentials: false,
                    cookie: None,
                    sender,
                    referrer: None,
                };
                foreign(&root, &message).is_some()
            };
        let (connect, own) = (Kind::Connect, Sender::Own);
        let json = Some("application/json");
        assert!(ask(connect, Method::Get, own, None, None));
        for (method, header, content_type) in [
            (Method::Head, None, None),
            (Method::Post, None, None),
            (Method::Delete, None, None),
            (Method::Get, Some(("x-a", "1")), None),
            (Method::Get, None, json),
        ] {
            let ask = |kind, sender| ask(kind, method, sender, header, content_type);
            assert!(ask(connect, own));
            assert!(ask(connect, Sender::Null));
            // The server cannot agree to what does not say who asks.
            let get = method == Method::Head;
            assert_eq!(ask(connect, Sender::Unnamed), get);
            assert_eq!(ask(Kind::Image, own), get);
            assert_eq!(ask(Kind::Script, Sender::Unnamed), get);
        }
        for header in [
            ("cookie", "a=b"),
            ("origin", "https://c.example"),
            ("x-a", "1\r\nb: c"),
        ] {
            assert!(!ask(connect, Method::Post, own, Some(header), None));
        }
        assert!(!ask(connect, Method::Post, own, None, Some("a\r\nb: c")));
    }
    #[test]
    fn other_origins_give_subresources_but_no_page_frame_or_mixed_content() {
        let root = Url::parse("https://a.example/").unwrap();
        let ask = |url: &str, kind, header: Option<(&str, &str)>| {
            foreign(
                &root,
                &Message::Foreign {
                    id: 1,
                    url: url.into(),
                    kind,
                    method: Method::Get,
                    headers: header
                        .map(|(n, v)| (n.into(), v.into()))
                        .into_iter()
                        .collect(),
                    content_type: None,
                    credentials: false,
                    cookie: None,
                    sender: Sender::Own,
                    referrer: None,
                },
            )
            .is_some()
        };
        for kind in [
            Kind::Image,
            Kind::Style,
            Kind::Font,
            Kind::Script,
            Kind::Connect,
        ] {
            assert!(ask("https://b.example/x", kind, None));
            for url in [
                "https://a.example/own",
                "http://b.example/mixed",
                "https://user@b.example/",
                "https://b.example:25/",
                "file:///etc/hosts",
                "data:,x",
            ] {
                assert!(!ask(url, kind, None), "{url}");
            }
        }
        assert!(!ask("https://b.example/", Kind::Document, None));
        assert!(!ask("https://b.example/", Kind::Frame, None));
        let image = |header| ask("https://b.example/x", Kind::Image, Some(header));
        assert!(image(("Accept", "image/webp,*/*;q=0.8")));
        for header in [
            ("X-A", "1"),
            ("Range", "bytes=0-"),
            ("Cookie", "a=b"),
            ("Accept", "a\r\nHost: c"),
            ("Accept", "{x}"),
        ] {
            assert!(!image(header), "{header:?}");
        }
    }

    #[test]
    fn a_page_redirect_leaves_only_for_a_web_origin_and_without_a_body() {
        let root = Url::parse("https://a.example/").unwrap();
        let from = Url::parse("https://a.example/go#part").unwrap();
        let to = |method, status, location: &str| {
            leaves(
                &root,
                &from,
                method,
                status,
                &[("Location".into(), location.into())],
            )
            .map(String::from)
        };
        let other = "https://b.example/x";
        assert_eq!(to(Method::Get, 302, other), Some(format!("{other}#part")));
        assert_eq!(
            to(Method::Get, 308, "//b.example/x#y"),
            Some(format!("{other}#y"))
        );
        assert_eq!(to(Method::Post, 303, other), Some(format!("{other}#part")));
        assert_eq!(to(Method::Post, 307, other), None);
        assert_eq!(to(Method::Get, 200, other), None);
        for location in [
            "/own",
            "https://a.example/own",
            "https://user:a@b.example/",
            "https://b.example:25/",
            "file:///etc/hosts",
            "data:text/html,x",
            "javascript:void(0)",
        ] {
            assert_eq!(to(Method::Get, 302, location), None, "{location}");
        }
        assert_eq!(leaves(&root, &from, Method::Get, 302, &[]), None);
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
