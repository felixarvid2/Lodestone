//! Referrer Policy: the policy matrix, parsers and stripping, and the per-hop policy of the
//! redirect driver.

use lode_net::ReferrerPolicy as P;
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::referrer::referrer_for_policy;
use lode_net::{CancelToken, Destination, FetchRequest, Initiator, MockFetcher, Url};

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

const SRC: &str = "https://user:pw@a.test/p/q?x=1#frag";
const FULL: &str = "https://a.test/p/q?x=1";
const ORIGIN: &str = "https://a.test/";

fn run(policy: P, target: &str) -> Option<String> {
    referrer_for_policy(&u(SRC), &u(target), policy).map(|r| r.to_string())
}

/// (policy, same origin, cross origin, https to http downgrade).
#[test]
fn the_full_matrix() {
    let full = Some(FULL);
    let origin = Some(ORIGIN);
    let rows = [
        (P::NoReferrer, None, None, None),
        (P::NoReferrerWhenDowngrade, full, full, None),
        (P::SameOrigin, full, None, None),
        (P::Origin, origin, origin, origin),
        (P::StrictOrigin, origin, origin, None),
        (P::OriginWhenCrossOrigin, full, origin, origin),
        (P::StrictOriginWhenCrossOrigin, full, origin, None),
        (P::UnsafeUrl, full, full, full),
        // The empty state behaves as strict-origin-when-cross-origin.
        (P::Default, full, origin, None),
    ];
    for (policy, same, cross, down) in rows {
        let name = policy.as_str();
        assert_eq!(
            run(policy, "https://a.test/o").as_deref(),
            same,
            "{name} same"
        );
        assert_eq!(
            run(policy, "https://b.test/").as_deref(),
            cross,
            "{name} cross"
        );
        assert_eq!(
            run(policy, "http://b.test/").as_deref(),
            down,
            "{name} downgrade"
        );
    }
}

#[test]
fn unsafe_url_downgrade_keeps_the_full_url_but_strict_policies_strip_it() {
    assert_eq!(run(P::UnsafeUrl, "http://b.test/x").as_deref(), Some(FULL));
    for strict in [P::StrictOrigin, P::StrictOriginWhenCrossOrigin, P::Default] {
        assert_eq!(run(strict, "http://b.test/x"), None, "{}", strict.as_str());
    }
    // Loopback http is potentially trustworthy: https to it is not a downgrade.
    assert_eq!(
        run(P::StrictOrigin, "http://localhost/x").as_deref(),
        Some(ORIGIN)
    );
}

#[test]
fn credentials_and_fragment_never_survive() {
    for p in [
        P::UnsafeUrl,
        P::Origin,
        P::SameOrigin,
        P::NoReferrerWhenDowngrade,
    ] {
        let r = run(p, "https://a.test/o").unwrap();
        assert!(
            !r.contains("user") && !r.contains("pw") && !r.contains('#'),
            "{r}"
        );
    }
}

#[test]
fn the_length_cap_applies_to_every_policy_that_sends_the_url() {
    let long = format!("https://a.test/{}", "a".repeat(5000));
    for p in [
        P::UnsafeUrl,
        P::NoReferrerWhenDowngrade,
        P::SameOrigin,
        P::Default,
    ] {
        let r = referrer_for_policy(&u(&long), &u("https://a.test/x"), p).unwrap();
        assert_eq!(r.as_str(), ORIGIN, "{}", p.as_str());
    }
    let edge = format!(
        "https://a.test/{}",
        "a".repeat(4096 - "https://a.test/".len())
    );
    assert_eq!(edge.len(), 4096);
    let r = referrer_for_policy(&u(&edge), &u("https://a.test/x"), P::UnsafeUrl).unwrap();
    assert_eq!(r.as_str(), edge);
}

#[test]
fn non_http_sources_and_targets_send_nothing() {
    for src in [
        "about:blank",
        "data:text/html,x",
        "file:///a/b",
        "blob:https://a.test/1",
    ] {
        assert_eq!(
            referrer_for_policy(&u(src), &u("https://a.test/"), P::UnsafeUrl),
            None,
            "{src}"
        );
    }
    assert_eq!(
        referrer_for_policy(&u(SRC), &u("data:text/plain,x"), P::UnsafeUrl),
        None
    );
}

#[test]
fn header_parsing() {
    assert_eq!(P::parse_header("no-referrer"), P::NoReferrer);
    assert_eq!(P::parse_header("  Origin "), P::Origin);
    assert_eq!(P::parse_header("STRICT-ORIGIN"), P::StrictOrigin);
    // The last recognised token wins; unknown tokens are ignored.
    assert_eq!(P::parse_header("no-referrer, unsafe-url"), P::UnsafeUrl);
    assert_eq!(P::parse_header("unsafe-url, bogus"), P::UnsafeUrl);
    assert_eq!(P::parse_header("origin,same-origin,"), P::SameOrigin);
    assert_eq!(P::parse_header("bogus"), P::Default);
    assert_eq!(P::parse_header(""), P::Default);
    assert_eq!(P::parse_header(" , ,"), P::Default);
    // Legacy meta keywords are not header values.
    assert_eq!(P::parse_header("never"), P::Default);
    for p in [
        P::NoReferrer,
        P::NoReferrerWhenDowngrade,
        P::SameOrigin,
        P::Origin,
        P::StrictOrigin,
        P::OriginWhenCrossOrigin,
        P::StrictOriginWhenCrossOrigin,
        P::UnsafeUrl,
    ] {
        assert_eq!(P::parse_header(p.as_str()), p);
        assert_eq!(P::parse_attribute(p.as_str()), Some(p));
    }
}

#[test]
fn attribute_and_meta_parsing() {
    assert_eq!(P::parse_attribute("no-referrer, origin"), None);
    assert_eq!(P::parse_attribute(""), None);
    assert_eq!(P::parse_attribute("Same-Origin"), Some(P::SameOrigin));
    assert_eq!(P::parse_meta("never"), Some(P::NoReferrer));
    assert_eq!(P::parse_meta("Always"), Some(P::UnsafeUrl));
    assert_eq!(P::parse_meta("default"), Some(P::Default));
    assert_eq!(
        P::parse_meta("origin-when-crossorigin"),
        Some(P::OriginWhenCrossOrigin)
    );
    assert_eq!(P::parse_meta(" strict-origin "), Some(P::StrictOrigin));
    assert_eq!(P::parse_meta("bogus"), None);
    assert_eq!(P::parse_meta("origin, unsafe-url"), None);
    assert_eq!(P::parse_meta(""), None);
}

#[test]
fn or_falls_back_only_from_the_empty_state() {
    assert_eq!(P::Default.or(P::Origin), P::Origin);
    assert_eq!(P::NoReferrer.or(P::Origin), P::NoReferrer);
}

fn fetch(m: &MockFetcher, first: &str, policy: P) {
    let source = u("https://a.test/secret?q=1");
    let ctx = PolicyContext {
        initiator: Initiator::Document(&source),
        referrer_source: Some(&source),
    };
    let mut req = FetchRequest::new(u(first), Destination::Image);
    req.referrer_policy = policy;
    let limits = FetchLimits::new(1 << 20, CancelToken::new());
    fetch_with_redirects(m, req, ctx, &mut |_| HopDecision::Follow, &limits).unwrap();
}

fn referrers(m: &MockFetcher) -> Vec<Option<String>> {
    m.calls()
        .iter()
        .map(|c| c.referrer.as_ref().map(Url::to_string))
        .collect()
}

#[test]
fn the_request_policy_applies_per_hop() {
    let m = MockFetcher::new();
    m.respond(
        "https://a.test/1",
        302,
        &[("Location", "https://b.test/2")],
        b"",
    )
    .respond("https://b.test/2", 200, &[], b"");
    fetch(&m, "https://a.test/1", P::UnsafeUrl);
    let full = Some("https://a.test/secret?q=1".to_string());
    assert_eq!(referrers(&m), vec![full.clone(), full]);

    let m = MockFetcher::new();
    m.respond(
        "https://a.test/1",
        302,
        &[("Location", "https://b.test/2")],
        b"",
    )
    .respond("https://b.test/2", 200, &[], b"");
    fetch(&m, "https://a.test/1", P::SameOrigin);
    assert_eq!(
        referrers(&m),
        vec![Some("https://a.test/secret?q=1".to_string()), None]
    );
}

#[test]
fn what_one_hop_did_not_get_the_next_does_not_get() {
    for (policy, sent) in [(P::Default, Some("https://a.test/")), (P::SameOrigin, None)] {
        let m = MockFetcher::new();
        m.respond(
            "https://b.test/1",
            302,
            &[("Location", "https://a.test/2")],
            b"",
        )
        .respond("https://a.test/2", 200, &[], b"");
        fetch(&m, "https://b.test/1", policy);
        assert_eq!(referrers(&m), vec![sent.map(str::to_string); 2]);
    }
}

#[test]
fn a_redirect_response_policy_tightens_but_never_widens() {
    let m = MockFetcher::new();
    m.respond(
        "https://a.test/1",
        302,
        &[
            ("Location", "https://a.test/2"),
            ("Referrer-Policy", "origin"),
        ],
        b"",
    )
    .respond(
        "https://a.test/2",
        302,
        &[
            ("Location", "https://a.test/3"),
            ("Referrer-Policy", "unsafe-url"),
        ],
        b"",
    )
    .respond("https://a.test/3", 200, &[], b"");
    fetch(&m, "https://a.test/1", P::Default);
    // The default sends the full URL to the first hop; `origin` then reduces it, and the later
    // `unsafe-url` cannot bring the path back.
    assert_eq!(
        referrers(&m),
        vec![
            Some("https://a.test/secret?q=1".to_string()),
            Some("https://a.test/".to_string()),
            Some("https://a.test/".to_string()),
        ]
    );
}
