//! [`join_url`]: `Url::join` that never reaches a failing assertion inside the `url` crate.
//!
//! `url` 2.5.9 has a `debug_assert!` in its path parser that fails for a `file:` base with at
//! least two path segments whose last segment is a normalized Windows drive letter (`file:///a/M:`,
//! or `file::/s:`, which serialises as `file:///:/s:`) when the reference starts with a `..`
//! segment (found by the `url_policy` fuzz target). Release builds compile the assertion out and
//! produce the right URL; builds with debug assertions (tests, fuzzing, debug builds of an
//! embedder) panic, and libFuzzer aborts on any panic, even one that is caught. So [`join_url`]
//! avoids the path: for such a base and a reference that uses the base path (anything but an
//! empty reference, a query or a fragment) it resolves against the same base with the last
//! segment removed (`file:///a/`). That is the URL Standard's result, because resolving such a
//! reference drops the base's last segment first ("shorten a path"; its drive-letter exception
//! applies only to a one-segment path). The url crate's own answers for these bases keep the
//! drive letter (`file:///a/M:` and `x` give `file:///a/M:x`), so this also fixes those. A panic
//! that still happens is caught and becomes a failed join. Every place that resolves a reference
//! from page content goes through this function (`lode-css` has a copy of the base rewrite).

use std::panic::{AssertUnwindSafe, catch_unwind};

use url::Url;

/// Resolves `input` against `base` like [`Url::join`]. `None` when the reference does not parse,
/// or when the `url` crate panics on it (see the module documentation).
pub fn join_url(base: &Url, input: &str) -> Option<Url> {
    join_url_in(base, input, None)
}

/// [`join_url`] for a reference in a document that is not UTF-8: the query of an `http(s)` or
/// `file` URL is in its encoding.
pub fn join_url_in(base: &Url, input: &str, encode: Option<&crate::form::Encode>) -> Option<Url> {
    let rebased = drive_letter_safe_base(base, input);
    let base = rebased.as_ref().unwrap_or(base);
    catch_unwind(AssertUnwindSafe(|| match encode {
        Some(encode) if !input.is_ascii() => Url::options()
            .base_url(Some(base))
            .encoding_override(Some(&|s: &str| std::borrow::Cow::Owned(encode(s))))
            .parse(input),
        _ => base.join(input),
    }))
    .ok()?
    .ok()
}

/// The base to resolve `input` against instead of `base`, when `base` is a `file:` URL whose
/// last path segment (of two or more) is a normalized Windows drive letter and `input` uses only
/// the base's path without its last segment (anything but an empty reference, a query or a
/// fragment, also after a `file:` prefix): the same URL with that segment removed.
fn drive_letter_safe_base(base: &Url, input: &str) -> Option<Url> {
    if base.scheme() != "file" || base.cannot_be_a_base() {
        return None;
    }
    let (parent, last) = base.path().rsplit_once('/')?;
    let drive = matches!(last.as_bytes(), [a, b':'] if a.is_ascii_alphabetic());
    if parent.is_empty() || !drive {
        return None;
    }
    // The URL parser strips leading and trailing C0 controls and spaces and ignores tabs and
    // newlines anywhere.
    let cleaned: String = input
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let rest = match cleaned.get(..5) {
        Some(p) if p.eq_ignore_ascii_case("file:") => &cleaned[5..],
        _ => cleaned.as_str(),
    };
    if rest.is_empty() || rest.starts_with(['?', '#']) {
        return None;
    }
    let mut rebased = base.clone();
    rebased.set_path(&format!("{parent}/"));
    Some(rebased)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_like_url_join() {
        let base = Url::parse("https://example.com/a/b").unwrap();
        assert_eq!(
            join_url(&base, "../c?d").unwrap().as_str(),
            "https://example.com/c?d"
        );
        assert_eq!(join_url(&base, "http://[::1").map(String::from), None);
    }

    #[test]
    fn a_drive_letter_last_segment_resolves_without_the_url_crate_assertion() {
        // `Url::join` fails a `debug_assert!` on these (url 2.5.9); the results are what release
        // builds of the url crate and the URL Standard give.
        for (base, input, want) in [
            ("file::/s:", "..", "file:///"),
            ("file:$/M:", "..", "file:///"),
            ("file:///a/M:", "..", "file:///"),
            ("file:///a/M:", "../x", "file:///x"),
            ("file:///a/M:", "..?q", "file:///?q"),
            ("file:///a/M:", " ..", "file:///"),
            ("file:///a/M:", ".\t.", "file:///"),
            ("file:///a/M:", "..\\x", "file:///x"),
            ("file:///a/M:", "%2e%2e", "file:///"),
            ("file:///a/b/M:", "..", "file:///a/"),
            ("file:///a/b/M:", "FILE:../x", "file:///a/x"),
        ] {
            let base = Url::parse(base).unwrap();
            assert_eq!(
                join_url(&base, input).map(String::from).as_deref(),
                Some(want),
                "{base} + {input:?}"
            );
        }
    }

    #[test]
    fn path_relative_references_follow_the_url_standard() {
        // The url crate's own answers for this base keep the drive-letter segment (`x` gives
        // `file:///a/M:x`, `./x` gives `file:///a/M:/x`); the URL Standard drops the last
        // segment of a base path of two or more segments before resolving.
        let base = Url::parse("file:///a/M:").unwrap();
        for (input, want) in [
            ("x", "file:///a/x"),
            ("./x", "file:///a/x"),
            (" x ", "file:///a/x"),
            ("x?q#f", "file:///a/x?q#f"),
            ("x/../y", "file:///a/y"),
            ("./..", "file:///"),
            ("file:x", "file:///a/x"),
            ("/abs", "file:///abs"),
            ("\\y", "file:///y"),
            ("http://h/", "http://h/"),
            ("M:/x", "m:/x"),
        ] {
            assert_eq!(
                join_url(&base, input).map(String::from).as_deref(),
                Some(want),
                "{input:?}"
            );
        }
        // An empty reference, a query or a fragment keeps the whole base path: not rewritten.
        for input in ["", "?q", "#f", "file:", "file:?q", "file:#f", " ?q"] {
            assert_eq!(join_url(&base, input), base.join(input).ok(), "{input:?}");
            assert!(drive_letter_safe_base(&base, input).is_none(), "{input:?}");
        }
    }

    #[test]
    fn other_bases_are_not_rewritten() {
        for base in [
            "file:///M:",
            "file:///a/M|",
            "file:///a/Mx:",
            "https://h/a/M:",
            "file:///a/M:/",
        ] {
            let base = Url::parse(base).unwrap();
            assert!(drive_letter_safe_base(&base, "..").is_none(), "{base}");
        }
    }
}
