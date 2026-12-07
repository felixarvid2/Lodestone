//! [`join_url`]: `Url::join` that turns a panic inside the `url` crate into a failed join.
//!
//! `url` 2.5.9 has a `debug_assert!` in its path parser that fails for some `file:` bases whose
//! last path segment looks like a Windows drive letter, joined with `..` (for example the base
//! `file::/s:`, which serialises as `file:///:/s:`, and the reference `..`; found by the
//! `url_policy` fuzz target). Release builds compile the assertion out and produce a URL; builds
//! with debug assertions (tests, fuzzing, debug builds of an embedder) panic. Every place that
//! resolves a reference from page content goes through this function, so hostile markup cannot
//! panic the engine in those builds: the reference is treated as unparsable.

use std::panic::catch_unwind;

use url::Url;

/// Resolves `input` against `base` like [`Url::join`]. `None` when the reference does not parse,
/// or when the `url` crate panics on it (see the module documentation).
pub fn join_url(base: &Url, input: &str) -> Option<Url> {
    catch_unwind(|| base.join(input)).ok()?.ok()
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
    fn a_panic_in_the_url_crate_is_a_failed_join() {
        // Panics inside `Url::join` when debug assertions are on (url 2.5.9).
        let base = Url::parse("file::/s:").unwrap();
        let joined = join_url(&base, "..");
        if cfg!(debug_assertions) {
            assert_eq!(joined, None);
        }
    }
}
