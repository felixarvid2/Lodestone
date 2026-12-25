//! URL API state overrides around `url`. This is a string API. Navigation,
//! origin checks, file access and fetch still use their own checked entry points.
use std::borrow::Cow;
use url::{ParseError, Position, Url, quirks};

mod domain;
mod link;
mod path;
pub(in crate::dom) use link::hyperlink;

/// Structural URL plus the two pieces the dependency cannot represent.
/// Only the script API serializes this record. No fetch accepts a Record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub(super) inner: Url,
    domain: Option<String>,
    extra_slashes: usize,
}

impl Record {
    fn new(url: Url) -> Self {
        Self {
            inner: url,
            domain: None,
            extra_slashes: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        // The ASCII substitution is byte-for-byte. The leading file
        // slashes are the only bytes missing from the stored serialization.
        self.inner.as_str().len() + self.extra_slashes
    }

    pub(super) fn hostname(&self) -> &str {
        self.domain
            .as_deref()
            .unwrap_or_else(|| quirks::hostname(&self.inner))
    }

    pub(super) fn pathname(&self) -> Cow<'_, str> {
        if self.extra_slashes == 0 {
            self.inner.path().into()
        } else {
            format!("{}{}", "/".repeat(self.extra_slashes), self.inner.path()).into()
        }
    }

    pub(super) fn host(&self) -> Cow<'_, str> {
        if self.domain.is_none() {
            return quirks::host(&self.inner).into();
        }
        format!(
            "{}{}",
            self.hostname(),
            &self.inner[Position::AfterHost..Position::AfterPort]
        )
        .into()
    }

    pub(super) fn href(&self) -> Cow<'_, str> {
        if self.domain.is_none() && self.extra_slashes == 0 {
            return self.inner.as_str().into();
        }
        let mut out = String::with_capacity(self.len());
        out.push_str(&self.inner[..Position::BeforeHost]);
        out.push_str(self.hostname());
        out.push_str(&self.inner[Position::AfterHost..Position::BeforePath]);
        out.extend(std::iter::repeat_n('/', self.extra_slashes));
        out.push_str(&self.inner[Position::BeforePath..]);
        out.into()
    }

    pub(super) fn origin(&self) -> String {
        if self.domain.is_some() && self.inner.scheme() != "file" {
            return format!("{}://{}", self.inner.scheme(), self.host());
        }
        quirks::origin(&self.inner)
    }
}

fn special(scheme: &str) -> bool {
    matches!(scheme, "http" | "https" | "ws" | "wss" | "ftp" | "file")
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

fn clean(input: &str) -> Cow<'_, str> {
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
    if !special(url.scheme()) && input.contains('@') {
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

fn split_scheme(input: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = input.split_once(':')?;
    let mut bytes = scheme.bytes();
    (bytes.next()?.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')))
    .then_some((scheme, rest))
}

/// Parse a fresh authority. The caller has already consumed the special
/// scheme and its slash run, or isolated the host of a file URL.
fn parse_special(scheme: &str, rest: &str) -> Result<Record, ParseError> {
    let input = format!("{scheme}://{rest}");
    let mut record = match Url::parse(&input) {
        Ok(url) => Record::new(url),
        Err(ParseError::IdnaError) => {
            let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();
            let start = authority.rfind('@').map_or(0, |i| i + 1);
            let (encoded, domain) =
                domain::ascii_labels(&rest[start..]).ok_or(ParseError::IdnaError)?;
            let url = Url::parse(&format!("{scheme}://{}{encoded}", &rest[..start]))?;
            if quirks::hostname(&url).len() != domain.len() {
                return Err(ParseError::IdnaError);
            }
            Record {
                inner: url,
                domain: Some(domain),
                extra_slashes: 0,
            }
        }
        Err(e) => return Err(e),
    };
    if scheme != "file" {
        let path = rest.split(['?', '#']).next().unwrap_or_default();
        if let Some(i) = path.find(['/', '\\'])
            && let Some(normalized) = path::ordinary(None, &path[i..], true)
        {
            record.inner.set_path(&normalized);
        }
    }
    Ok(record)
}

pub(super) fn absolute(input: &str) -> Result<Record, ParseError> {
    parse(None, input)
}

pub(super) fn relative(base: &Record, input: &str) -> Result<Record, ParseError> {
    parse(Some(base), input)
}

fn parse(base: Option<&Record>, input: &str) -> Result<Record, ParseError> {
    let normalized = clean(input.trim_matches(|c| c <= ' '));
    let value = normalized.as_ref();
    let explicit = split_scheme(value);
    let scheme = explicit.map(|(s, _)| s.to_ascii_lowercase());
    let scheme = scheme
        .as_deref()
        .or_else(|| base.map(|r| r.inner.scheme()))
        .ok_or(ParseError::RelativeUrlWithoutBase)?;
    let rest = explicit.map_or(value, |(_, rest)| rest);
    let inherited = base.filter(|r| r.inner.scheme() == scheme);
    if scheme == "file" {
        return path::file(inherited, rest);
    }
    if special(scheme) {
        let authority = rest.trim_start_matches(['/', '\\']);
        if inherited.is_none() || rest.len() - authority.len() >= 2 {
            return parse_special(scheme, authority);
        }
    }

    let mut record = if let Some(base) = inherited.filter(|_| explicit.is_none() || special(scheme))
    {
        let url = &base.inner;
        let parsed = if !special(scheme) && rest.starts_with('\\') {
            url.join(&format!("./{rest}"))?
        } else if !special(scheme) && rest.starts_with("/\\") {
            url.join(&format!("/.{rest}"))?
        } else {
            // Keep a same-scheme prefix. Dropping it would reinterpret a
            // colon in the first relative segment as a second scheme.
            url.join(value)?
        };
        let mut r = Record::new(finish(parsed, rest)?);
        r.domain.clone_from(&base.domain);
        r
    } else {
        Record::new(finish(Url::parse(value)?, value)?)
    };
    if !record.inner.cannot_be_a_base() {
        let raw = rest.split(['?', '#']).next().unwrap_or_default();
        let path = if let Some(authority) = raw.strip_prefix("//") {
            authority.find('/').map_or("", |i| &authority[i..])
        } else {
            raw
        };
        if let Some(path) = path::ordinary(inherited.map(|r| &r.inner), path, special(scheme)) {
            pathname(&mut record, &path);
        }
    }
    Ok(record)
}

pub(super) fn host(record: &mut Record, value: &str, with_port: bool) {
    let url = &mut record.inner;
    let set = if with_port {
        quirks::set_host
    } else {
        quirks::set_hostname
    };
    if special(url.scheme()) {
        let value = clean(value);
        if set(url, &value).is_ok() {
            record.domain = None;
        } else if let Some((encoded, domain)) = domain::ascii_labels(&value)
            && set(url, &encoded).is_ok()
        {
            record.domain = Some(domain);
        }
        return;
    }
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

pub(super) fn pathname(record: &mut Record, value: &str) {
    let normalized = clean(value);
    if record.inner.scheme() == "file" {
        path::set_file_path(record, &normalized);
        return;
    }
    record.extra_slashes = 0;
    let url = &mut record.inner;
    if url.cannot_be_a_base() {
        return;
    }
    let ordinary = path::ordinary(None, &normalized, special(url.scheme()));
    let value = ordinary.as_deref().unwrap_or(&normalized);
    if special(url.scheme()) || url.has_authority() {
        if !special(url.scheme()) && value.is_empty() {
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
