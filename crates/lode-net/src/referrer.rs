//! Referrer Policy: the eight policies, the parsers for the `Referrer-Policy` header and
//! `<meta name=referrer>`, and the "determine request's referrer" algorithm, computed by the
//! engine.
//!
//! The `Referer` of a request is never taken from the caller's headers (`HttpFetcher` drops a
//! caller-supplied `Referer`); it is only ever the value this module computes.

use url::Url;

use crate::limits::MAX_REFERRER_BYTES;
use crate::policy::is_potentially_trustworthy;

/// A Referrer Policy. [`ReferrerPolicy::Default`] is the empty state ("no policy was set"); it
/// behaves as [`ReferrerPolicy::StrictOriginWhenCrossOrigin`], the default of this engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReferrerPolicy {
    /// No policy was set (empty string); behaves as `strict-origin-when-cross-origin`.
    #[default]
    Default,
    NoReferrer,
    NoReferrerWhenDowngrade,
    SameOrigin,
    Origin,
    StrictOrigin,
    OriginWhenCrossOrigin,
    StrictOriginWhenCrossOrigin,
    UnsafeUrl,
}

impl ReferrerPolicy {
    /// The policy named by one token, ASCII case-insensitive, surrounding ASCII white space
    /// ignored. The empty string and unknown tokens (and the legacy meta values) give `None`.
    pub fn from_token(token: &str) -> Option<ReferrerPolicy> {
        let t = token.trim_matches(|c: char| c.is_ascii_whitespace());
        Some(match t.to_ascii_lowercase().as_str() {
            "no-referrer" => ReferrerPolicy::NoReferrer,
            "no-referrer-when-downgrade" => ReferrerPolicy::NoReferrerWhenDowngrade,
            "same-origin" => ReferrerPolicy::SameOrigin,
            "origin" => ReferrerPolicy::Origin,
            "strict-origin" => ReferrerPolicy::StrictOrigin,
            "origin-when-cross-origin" => ReferrerPolicy::OriginWhenCrossOrigin,
            "strict-origin-when-cross-origin" => ReferrerPolicy::StrictOriginWhenCrossOrigin,
            "unsafe-url" => ReferrerPolicy::UnsafeUrl,
            _ => return None,
        })
    }

    /// Parses a `Referrer-Policy` header value: a comma-separated list; the last recognised
    /// token wins and unknown tokens are ignored. No recognised token gives
    /// [`ReferrerPolicy::Default`].
    pub fn parse_header(value: &str) -> ReferrerPolicy {
        value
            .split(',')
            .filter_map(ReferrerPolicy::from_token)
            .next_back()
            .unwrap_or(ReferrerPolicy::Default)
    }

    /// The value of a `referrerpolicy` attribute: a single token; anything else is `None`
    /// (the attribute is then ignored and the document policy applies).
    pub fn parse_attribute(value: &str) -> Option<ReferrerPolicy> {
        ReferrerPolicy::from_token(value)
    }

    /// The `content` of `<meta name=referrer>`: one token, or one of the legacy values
    /// `never` (no-referrer), `default` (no policy: the engine default), `always`
    /// (unsafe-url) and `origin-when-crossorigin` (origin-when-cross-origin). `None` for
    /// anything else; such a meta element changes nothing.
    pub fn parse_meta(value: &str) -> Option<ReferrerPolicy> {
        let t = value
            .trim_matches(|c: char| c.is_ascii_whitespace())
            .to_ascii_lowercase();
        match t.as_str() {
            "never" => Some(ReferrerPolicy::NoReferrer),
            "default" => Some(ReferrerPolicy::Default),
            "always" => Some(ReferrerPolicy::UnsafeUrl),
            "origin-when-crossorigin" => Some(ReferrerPolicy::OriginWhenCrossOrigin),
            other => ReferrerPolicy::from_token(other),
        }
    }

    /// The header token (`""` for [`ReferrerPolicy::Default`]).
    pub fn as_str(self) -> &'static str {
        match self {
            ReferrerPolicy::Default => "",
            ReferrerPolicy::NoReferrer => "no-referrer",
            ReferrerPolicy::NoReferrerWhenDowngrade => "no-referrer-when-downgrade",
            ReferrerPolicy::SameOrigin => "same-origin",
            ReferrerPolicy::Origin => "origin",
            ReferrerPolicy::StrictOrigin => "strict-origin",
            ReferrerPolicy::OriginWhenCrossOrigin => "origin-when-cross-origin",
            ReferrerPolicy::StrictOriginWhenCrossOrigin => "strict-origin-when-cross-origin",
            ReferrerPolicy::UnsafeUrl => "unsafe-url",
        }
    }

    /// This policy, or `fallback` when this is the empty state: how a per-element policy
    /// falls back to the document policy.
    pub fn or(self, fallback: ReferrerPolicy) -> ReferrerPolicy {
        if self == ReferrerPolicy::Default {
            fallback
        } else {
            self
        }
    }

    /// The policy that is actually applied: the default resolves to
    /// `strict-origin-when-cross-origin`.
    pub fn effective(self) -> ReferrerPolicy {
        match self {
            ReferrerPolicy::Default => ReferrerPolicy::StrictOriginWhenCrossOrigin,
            other => other,
        }
    }
}

/// The `Referer` for a request from the document at `source` to `target` under the default
/// policy (`strict-origin-when-cross-origin`), or `None`. See [`referrer_for_policy`].
pub fn referrer_for(source: &Url, target: &Url) -> Option<Url> {
    referrer_for_policy(source, target, ReferrerPolicy::Default)
}

/// The `Referer` for a request from `source` (a document URL, or a stylesheet URL) to `target`
/// under `policy`: the Referrer Policy "determine request's referrer" algorithm.
///
/// - Only `http` and `https` sources send a referrer, and only to `http(s)` targets
///   (`about:`, `data:`, `blob:`, `file:` sources send none).
/// - Credentials and the fragment are removed from the sent URL.
/// - A value longer than [`MAX_REFERRER_BYTES`] is reduced to the origin (also under
///   `unsafe-url`).
/// - A downgrade is a potentially trustworthy source and a target that is not. On a downgrade
///   `strict-origin`, `strict-origin-when-cross-origin` and `no-referrer-when-downgrade` send
///   none; `unsafe-url`, `origin` and `origin-when-cross-origin` send what the policy says.
pub fn referrer_for_policy(source: &Url, target: &Url, policy: ReferrerPolicy) -> Option<Url> {
    if !matches!(source.scheme(), "http" | "https") || !matches!(target.scheme(), "http" | "https")
    {
        return None;
    }
    let mut full = source.clone();
    let _ = full.set_username("");
    let _ = full.set_password(None);
    full.set_fragment(None);
    let mut origin_only = full.clone();
    origin_only.set_path("/");
    origin_only.set_query(None);
    if full.as_str().len() > MAX_REFERRER_BYTES {
        full = origin_only.clone();
    }
    let same_origin = source.origin() == target.origin();
    let downgrade = is_potentially_trustworthy(source) && !is_potentially_trustworthy(target);
    match policy.effective() {
        ReferrerPolicy::NoReferrer => None,
        ReferrerPolicy::UnsafeUrl => Some(full),
        ReferrerPolicy::Origin => Some(origin_only),
        ReferrerPolicy::SameOrigin => same_origin.then_some(full),
        ReferrerPolicy::OriginWhenCrossOrigin => Some(if same_origin { full } else { origin_only }),
        ReferrerPolicy::NoReferrerWhenDowngrade => (!downgrade).then_some(full),
        ReferrerPolicy::StrictOrigin => (!downgrade).then_some(origin_only),
        // `strict-origin-when-cross-origin`; `Default` was resolved by `effective`.
        _ => {
            if same_origin {
                Some(full)
            } else if downgrade {
                None
            } else {
                Some(origin_only)
            }
        }
    }
}
