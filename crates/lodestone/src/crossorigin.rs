//! The `crossorigin` content attribute (HTML §2.5.4, "CORS settings attributes") and how it
//! sets up a request (Fetch Standard, `cors` mode).
//!
//! `<img crossorigin>` and `<link rel=stylesheet crossorigin>` switch the load from `no-cors`
//! to `cors` mode ([`lode_net::RequestMode::Cors`]): a cross-origin response must pass the CORS
//! check ([`lode_net::cors`]), else the load fails like any failed load (a broken image, a
//! sheet that is not applied). Without the attribute nothing changes. `anonymous` (also the
//! empty attribute, and any invalid value) uses credentials mode `same-origin`;
//! `use-credentials` uses `include`, so the server must also send
//! `Access-Control-Allow-Credentials: true` and name the origin (no `*`).
//!
//! There is no canvas and no script, so the other effect of CORS-enabled images (a canvas stays
//! untainted) cannot be observed: a failed CORS check, which makes the load fail, is the whole
//! visible effect. A `data:` URL passes (it is same-origin for Fetch); a `file:` URL does not
//! (a `file:` response has no CORS headers), and the `crossorigin` attribute on it fails the
//! load, as in other browsers.

use lode_net::{CredentialsMode, FetchRequest};

/// The state of a `crossorigin` attribute.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub(crate) enum CrossOrigin {
    /// No attribute: `no-cors`.
    #[default]
    None,
    /// `anonymous`, empty or invalid: `cors` with credentials `same-origin`.
    Anonymous,
    /// `use-credentials`: `cors` with credentials `include`.
    UseCredentials,
}

impl CrossOrigin {
    /// The state for an attribute value (`None` when the attribute is absent). Keywords are
    /// ASCII case-insensitive; anything else is [`CrossOrigin::Anonymous`].
    pub(crate) fn from_attr(value: Option<&str>) -> CrossOrigin {
        match value {
            None => CrossOrigin::None,
            Some(v) if v.eq_ignore_ascii_case("use-credentials") => CrossOrigin::UseCredentials,
            Some(_) => CrossOrigin::Anonymous,
        }
    }

    /// Sets the request mode and credentials mode of `request` (the initiator must be set).
    pub(crate) fn apply(self, request: FetchRequest) -> FetchRequest {
        match self {
            CrossOrigin::None => request,
            CrossOrigin::Anonymous => request.with_cors(CredentialsMode::SameOrigin),
            CrossOrigin::UseCredentials => request.with_cors(CredentialsMode::Include),
        }
    }

    /// The request mode this state gives a request ([`ResourceRequest::mode`](crate::ResourceRequest)).
    pub(crate) fn request_mode(self) -> lode_net::RequestMode {
        if self.is_cors() {
            lode_net::RequestMode::Cors
        } else {
            lode_net::RequestMode::NoCors
        }
    }

    pub(crate) fn is_cors(self) -> bool {
        self != CrossOrigin::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_states() {
        assert_eq!(CrossOrigin::from_attr(None), CrossOrigin::None);
        for v in [
            "",
            "anonymous",
            "ANONYMOUS",
            "bogus",
            " use-credentials",
            "true",
        ] {
            assert_eq!(
                CrossOrigin::from_attr(Some(v)),
                CrossOrigin::Anonymous,
                "{v:?}"
            );
        }
        for v in ["use-credentials", "Use-Credentials"] {
            assert_eq!(CrossOrigin::from_attr(Some(v)), CrossOrigin::UseCredentials);
        }
    }
}
