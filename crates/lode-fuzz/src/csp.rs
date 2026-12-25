//! Fuzz target for Content Security Policy (`lode_net::csp`): the header and `<meta>` parsers and
//! the matcher, with the invariants of `docs/SECURITY_MODEL.md` (Trusted Types included).

use lode_net::csp::{Csp, InlineStyle, MAX_POLICIES};
use lode_net::{Destination, Origin, Url};

use crate::net::DESTINATIONS;
use crate::wire::Reader;

fn url_or(text: &str, fallback: &str) -> Url {
    Url::parse(text).unwrap_or_else(|_| Url::parse(fallback).unwrap())
}

/// Input: a header value, a meta value, the document URL, the target URL, a nonce and a
/// destination.
///
/// Invariants: parsing and matching never panic; at most `MAX_POLICIES + 1` policies are kept;
/// an empty policy allows everything and a `Document` is never restricted; and `'none'` never
/// allows: a policy that starts with `img-src 'none'` (likewise `font-src`, `style-src-elem`,
/// `style-src-attr`) blocks every URL of that destination (or every inline style of that kind,
/// whatever nonce the element has), whatever follows it (a later duplicate directive is ignored
/// and every further policy only restricts more), for every document URL and target URL and
/// whether or not the load is a redirect hop.
pub fn fuzz_csp(data: &[u8]) {
    let mut r = Reader::new(data);
    let header = r.string();
    let meta = r.string();
    let doc = url_or(&r.string(), "https://a.test/");
    let target = url_or(&r.string(), "https://b.test/x");
    let nonce = r.string();
    let destination = DESTINATIONS[r.below(DESTINATIONS.len())];

    let mut csp = Csp::parse_headers([header.as_str()]);
    csp.extend(Csp::parse_meta(&meta));
    assert!(csp.len() <= MAX_POLICIES + 1);
    for redirected in [false, true] {
        let _ = csp.allows_url(destination, &target, &doc, redirected);
    }
    let _ = csp.allows_inline(InlineStyle::Attribute);
    let _ = csp.allows_inline(InlineStyle::Element {
        nonce: Some(&nonce),
        hashes: std::slice::from_ref(&nonce),
    });
    let _ = csp.allows_inline_script_with(Some(&nonce), true, |_| false);
    let _ = csp.allows_script_url(&target, &doc, false, Some(&nonce), &[], false);
    let _ = csp.upgrade_insecure_requests();
    assert!(csp.allows_url(Destination::Document, &target, &doc, false));

    let required = |first: &str| {
        let mut c = Csp::parse_headers([format!("{first}; {header}").as_str()]);
        c.extend(Csp::parse_meta(&meta));
        c
    };

    // An opaque outer document matches no frame-ancestors source, even
    // with an intervening parent whose origin matches the framed document.
    let chain = [Origin::opaque(), Origin::of(&doc)];
    assert_eq!(
        csp.allows_ancestors(&doc, &chain),
        !csp.has_frame_ancestors()
    );
    assert!(!required("frame-ancestors *").allows_ancestors(&doc, &chain));

    // Trusted Types: decisions never panic; a leading requirement or `'none'` list holds
    // whatever follows, and report-only policies never add a requirement.
    let _ = csp.trusted_types_sink_violations();
    let _ = csp.trusted_types_policy_violations(&nonce, false);
    assert!(required("require-trusted-types-for 'script'").requires_trusted_types());
    for created in [false, true] {
        assert!(
            required("trusted-types 'none'")
                .trusted_types_policy_violations(&nonce, created)
                .iter()
                .any(|v| !v.report_only)
        );
    }
    let mut report_only = Csp::default();
    report_only.add_report_only_headers([header.as_str(), meta.as_str()]);
    assert!(!report_only.requires_trusted_types());
    assert!(
        report_only
            .trusted_types_policy_violations(&nonce, true)
            .iter()
            .all(|v| v.report_only)
    );

    let empty = Csp::default();
    assert!(empty.allows_url(destination, &target, &doc, false));
    assert!(empty.allows_inline(InlineStyle::Attribute));

    let strict = |directive: &str| {
        let mut c = Csp::parse_headers([format!("{directive} 'none'; {header}").as_str()]);
        c.extend(Csp::parse_meta(&meta));
        c
    };
    let denied = strict("script-src-elem");
    assert!(!denied.allows_inline_script_with(Some(&nonce), true, |_| true));
    assert!(!denied.allows_script_url(&target, &doc, true, Some(&nonce), &[], true));
    assert!(!strict("script-src-attr").allows_inline_handler());
    assert!(!strict("script-src").allows_eval());
    for (directive, dest) in [
        ("img-src", Destination::Image),
        ("font-src", Destination::Font),
        ("script-src-elem", Destination::Script),
        ("style-src-elem", Destination::Style),
    ] {
        let c = strict(directive);
        for redirected in [false, true] {
            assert!(
                !c.allows_url(dest, &target, &doc, redirected),
                "{directive} 'none' allowed {target} for {doc}"
            );
        }
    }
    assert!(
        !strict("style-src-elem").allows_inline(InlineStyle::Element {
            nonce: Some(&nonce),
            hashes: std::slice::from_ref(&nonce),
        })
    );
    assert!(!strict("style-src-attr").allows_inline(InlineStyle::Attribute));
}
