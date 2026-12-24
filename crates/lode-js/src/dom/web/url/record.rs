//! URL API state overrides around `url`. This is a string API. Navigation,
//! origin checks, file access and fetch still use their own checked entry points.
use url::{ParseError, Url, quirks};

fn special(url: &Url) -> bool {
    matches!(
        url.scheme(),
        "http" | "https" | "ws" | "wss" | "ftp" | "file"
    )
}

/// Encode the final space in an opaque path while it still has a query
/// or fragment. Clearing the suffix later must not trim the path.
fn opaque_space(mut url: Url) -> Url {
    if url.cannot_be_a_base()
        && (url.query().is_some() || url.fragment().is_some())
        && let Some(prefix) = url.path().strip_suffix(' ')
    {
        url.set_path(&format!("{prefix}%20"));
    }
    url
}

fn clean(input: &str) -> std::borrow::Cow<'_, str> {
    let whitespace = ['\t', '\r', '\n'];
    if input.contains(whitespace) {
        input.replace(whitespace, "").into()
    } else {
        input.into()
    }
}

// Credentials require a host, even if the userinfo itself is empty.
// The parser can discard the empty userinfo, so also check the source.
fn finish(url: Url, input: &str) -> Result<Url, ParseError> {
    if !special(&url) && input.contains('@') {
        let rest = input
            .split_once(':')
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case(url.scheme()))
            .map_or(input, |(_, rest)| rest);
        if let Some(after) = rest.strip_prefix("//")
            && after
                .split(['/', '?', '#'])
                .next()
                .is_some_and(|s| s.ends_with('@'))
        {
            return Err(ParseError::EmptyHost);
        }
    }
    Ok(opaque_space(url))
}

pub(super) fn absolute(input: &str) -> Result<Url, ParseError> {
    let value = clean(input.trim_matches(|c| c <= ' '));
    finish(Url::parse(&value)?, &value)
}

pub(super) fn relative(base: &Url, input: &str) -> Result<Url, ParseError> {
    let normalized = clean(input.trim_matches(|c| c <= ' '));
    let value = normalized.as_ref();
    if !base.cannot_be_a_base() && base.scheme() != "file" {
        if special(base) {
            // In special authority ignore slashes state, skip the entire
            // slash/backslash run. Let the usual parser validate the host.
            let rest = value.trim_start_matches(['/', '\\']);
            if value.len() - rest.len() > 2 {
                return absolute(&format!("{}://{rest}", base.scheme()));
            }
        } else {
            // A backslash is data for non-special schemes. Force the
            // relative path branch without changing the path segments.
            if value.starts_with('\\') {
                return base.join(&format!("./{value}"));
            }
            if value.starts_with("/\\") {
                return base.join(&format!("/.{value}"));
            }
        }
    }
    finish(base.join(value)?, value)
}

/// The serializer inserts "/." before a hostless path starting with
/// "//". It is not part of pathname, and disappears on adding a host.
pub(super) fn host(url: &mut Url, value: &str, with_port: bool) {
    let set = if with_port {
        quirks::set_host
    } else {
        quirks::set_hostname
    };
    if !url.has_authority() && url.path().starts_with("//") {
        if let Ok(mut next) = Url::parse(&format!("{}:/", url.scheme()))
            && set(&mut next, value).is_ok()
        {
            next.set_path(url.path());
            next.set_query(url.query());
            next.set_fragment(url.fragment());
            *url = next;
        }
    } else {
        let _ = set(url, value);
    }
}

pub(super) fn pathname(url: &mut Url, value: &str) {
    if url.cannot_be_a_base() {
        return;
    }
    let normalized = clean(value);
    let value = normalized.as_ref();
    if special(url) || url.has_authority() {
        if !special(url) && value.is_empty() {
            url.set_path("");
        } else {
            quirks::set_pathname(url, value);
        }
        return;
    }
    // Parse in setter mode first, so '?' and '#' are encoded as path
    // data. Rebuild the hostless record with the correct "/." marker.
    let mut scratch = url.clone();
    quirks::set_pathname(&mut scratch, value);
    let path = scratch.path();
    let marker = if path.starts_with("//") { "/." } else { "" };
    if let Ok(mut next) = Url::parse(&format!("{}:{marker}{path}", url.scheme())) {
        next.set_query(url.query());
        next.set_fragment(url.fragment());
        *url = next;
    }
}
