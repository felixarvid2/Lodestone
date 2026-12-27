//! Declarative refresh: `<meta http-equiv=refresh>` and the `Refresh` response header (HTML
//! "shared declarative refresh steps"), plus the timer state the view keeps for it.
//!
//! `content` is parsed as the spec does: skip ASCII whitespace, a run of ASCII digits (the
//! seconds; a leading `.` with no digits counts as 0), then any further digits and dots (a
//! fraction, ignored). Then the end of the string, or a `;`, `,` or whitespace, an optional `;` or
//! `,`, whitespace, and the target: optionally `url` `=` (case-insensitive, whitespace allowed
//! around the `=`), then an optionally quoted URL (a quote ends the URL at its next occurrence).
//! Anything else is invalid and ignored: a negative or non-numeric delay, a delay over
//! [`MAX_DELAY`] (24 h, which also covers digit runs that overflow), a target that does not
//! resolve to a URL. An empty target means "this document again".
//!
//! Which refresh applies: the `Refresh` header, if it parses (it is processed when the document is
//! created, before any element exists), else the first `<meta http-equiv=refresh>` in tree order
//! (outside `<template>` contents) with a valid `content`. If none exists yet, a mutation
//! can provide the first valid directive. Later mutations cannot replace or cancel it. The target resolves against the document base URL for a meta and against the document
//! URL for the header, also at build time (a later `<base>` change does not move it).
//!
//! The timer starts at the first `pump(now)` after the page was committed (the engine has no clock
//! of its own), so the deadline is that `now` plus the delay, and `PumpStatus::next_wakeup` is the
//! deadline. A navigation request (any cause but the refresh itself), `stop()` and a new page cancel
//! it. A refresh with delay 0, or to the page's own URL, replaces the current history entry; any
//! other adds an entry. With no target the current entry is rebuilt as a reload does. The target
//! goes through the link click policy (`check_request`, so no `javascript:`, `file:` only from
//! `file:`) when the timer fires; a blocked target does nothing (no event, the page stays).
//! Loop guard: after [`MAX_INSTANT_REFRESHES`] delay-0 refreshes in a row with no other navigation
//! in between, the next one is dropped.
//!
//! A document in a frame has the same (see `FrameSet::take_refreshes`), but its clock starts when it
//! has loaded, it goes through the checks of a frame navigation, a sandbox without `allow-scripts`
//! forbids it, and it leaves no entry in the history.

use std::time::{Duration, Instant};

use lode_dom::{Document, Mutation, MutationBatch};
use url::Url;

pub(crate) fn affects(batch: &MutationBatch) -> bool {
    batch.overflowed
        || batch.records.iter().any(|m| match m {
            Mutation::Attribute { name, .. } => matches!(name.as_str(), "http-equiv" | "content"),
            Mutation::Children { added, .. } => !added.is_empty(),
            _ => false,
        })
}

/// Longest delay honoured; a longer one is ignored (and cannot overflow `Instant`).
pub(crate) const MAX_DELAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Consecutive delay-0 refreshes allowed before the next one is dropped.
pub(crate) const MAX_INSTANT_REFRESHES: u32 = 20;

/// A parsed `content` value: the delay and the unresolved target (`None`: this document).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub delay: Duration,
    pub target: Option<String>,
}

/// A refresh waiting for its deadline, kept on the page.
#[derive(Clone, Debug)]
pub(crate) struct Scheduled {
    pub delay: Duration,
    /// The resolved target, `None` for "reload this document".
    pub target: Option<Url>,
    /// Set by the first pump after the commit.
    pub deadline: Option<Instant>,
}

/// Parses a `content` value (or `Refresh` header value); `None` if invalid.
pub(crate) fn parse_content(input: &str) -> Option<Parsed> {
    let b = input.as_bytes();
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r');
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && ws(b[*i]) {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    let start = i;
    let mut secs: u64 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        secs = secs
            .saturating_mul(10)
            .saturating_add(u64::from(b[i] - b'0'));
        i += 1;
    }
    if i == start && b.get(i) != Some(&b'.') {
        return None;
    }
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    let delay = Duration::from_secs(secs);
    if delay > MAX_DELAY {
        return None;
    }
    if i >= b.len() {
        return Some(Parsed {
            delay,
            target: None,
        });
    }
    if !matches!(b[i], b';' | b',') && !ws(b[i]) {
        return None;
    }
    skip_ws(&mut i);
    if matches!(b.get(i), Some(b';' | b',')) {
        i += 1;
    }
    skip_ws(&mut i);
    // Optional `url` `=`; a prefix that is not followed by `=` leaves the text as the target.
    let mut quotes = true;
    let rest = &input[i..];
    let rb = rest.as_bytes();
    let mut j = 0;
    if rb.len() >= 3 && rb[..3].eq_ignore_ascii_case(b"url") {
        j = 3;
        while j < rb.len() && ws(rb[j]) {
            j += 1;
        }
        if rb.get(j) == Some(&b'=') {
            j += 1;
            while j < rb.len() && ws(rb[j]) {
                j += 1;
            }
        } else {
            j = 0;
            quotes = false;
        }
    }
    let mut target = &rest[j..];
    if quotes && let Some(q) = target.chars().next().filter(|c| matches!(c, '\'' | '"')) {
        target = &target[1..];
        if let Some(end) = target.find(q) {
            target = &target[..end];
        }
    }
    let target = target.trim_matches(|c: char| c.is_ascii() && ws(c as u8));
    Some(Parsed {
        delay,
        target: (!target.is_empty()).then(|| target.to_string()),
    })
}

/// Resolves a parsed refresh against `base` (`None` if the target does not parse).
pub(crate) fn schedule(parsed: &Parsed, base: &Url) -> Option<Scheduled> {
    let target = match &parsed.target {
        None => None,
        Some(t) => Some(lode_net::join_url(base, t)?),
    };
    Some(Scheduled {
        delay: parsed.delay,
        target,
        deadline: None,
    })
}

/// The refresh a freshly built page asks for: `header` (the `Refresh` response header) wins over
/// the first valid `<meta http-equiv=refresh>`.
pub(crate) fn discover(
    document: &Document,
    url: &Url,
    base: &Url,
    header: Option<&str>,
) -> Option<Scheduled> {
    if let Some(s) = header
        .and_then(parse_content)
        .and_then(|p| schedule(&p, url))
    {
        return Some(s);
    }
    for n in document.tree_descendants(document.root()) {
        if !document.is_element(n, "meta") || document.in_template_contents(n) {
            continue;
        }
        let Some(el) = document.element(n) else {
            continue;
        };
        if !el
            .attr("http-equiv")
            .is_some_and(|v| v.eq_ignore_ascii_case("refresh"))
        {
            continue;
        }
        if let Some(s) = el
            .attr("content")
            .and_then(parse_content)
            .and_then(|p| schedule(&p, base))
        {
            return Some(s);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<(u64, Option<String>)> {
        parse_content(s).map(|p| (p.delay.as_secs(), p.target))
    }

    #[test]
    fn spec_cases() {
        assert_eq!(p("5"), Some((5, None)));
        assert_eq!(p("0; url=foo"), Some((0, Some("foo".into()))));
        assert_eq!(p("0;URL='foo'"), Some((0, Some("foo".into()))));
        assert_eq!(p("  3 , url = bar"), Some((3, Some("bar".into()))));
        assert_eq!(p("-1"), None);
        assert_eq!(p("abc"), None);
        assert_eq!(p(""), None);
        assert_eq!(p("1.5; url=x"), Some((1, Some("x".into()))));
    }

    #[test]
    fn more_cases() {
        assert_eq!(p(".5"), Some((0, None)));
        assert_eq!(p("2.5.5;x"), Some((2, Some("x".into()))));
        assert_eq!(p("1 url=a"), Some((1, Some("a".into()))));
        assert_eq!(p("0;foo"), Some((0, Some("foo".into()))));
        assert_eq!(p("0;url"), Some((0, Some("url".into()))));
        assert_eq!(p("0; urlx"), Some((0, Some("urlx".into()))));
        assert_eq!(p("0;url="), Some((0, None)));
        assert_eq!(p("0; ;"), Some((0, Some(";".into()))));
        assert_eq!(p("0;url=\"a b\"junk"), Some((0, Some("a b".into()))));
        assert_eq!(p("0;url='a"), Some((0, Some("a".into()))));
        assert_eq!(p("0;'a'"), Some((0, Some("a".into()))));
        assert_eq!(p("1x"), None);
        assert_eq!(p("1;url=a "), Some((1, Some("a".into()))));
        assert_eq!(
            p("0;URL = \"/p?q=1;2\""),
            Some((0, Some("/p?q=1;2".into())))
        );
    }

    #[test]
    fn delay_cap() {
        assert_eq!(p("86400"), Some((86400, None)));
        assert_eq!(p("86401"), None);
        assert_eq!(p("99999999999999999999999999"), None);
    }

    #[test]
    fn schedule_resolves_and_rejects() {
        let base = Url::parse("http://a.test/dir/page").unwrap();
        let s = schedule(&parse_content("0;url=../x").unwrap(), &base).unwrap();
        assert_eq!(s.target.unwrap().as_str(), "http://a.test/x");
        let s = schedule(&parse_content("7").unwrap(), &base).unwrap();
        assert!(s.target.is_none() && s.delay == Duration::from_secs(7));
        assert!(schedule(&parse_content("0;url=http://[bad").unwrap(), &base).is_none());
    }
}
