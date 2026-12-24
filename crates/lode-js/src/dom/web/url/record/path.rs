//! Path list operations. Only the first segment of a file URL can be
//! a protected drive. Empty segments, including leading ones, are data.
use super::{ParseError, Record, Url, parse_special};

fn drive(segment: &str) -> bool {
    matches!(segment.as_bytes(), [letter, b':' | b'|'] if letter.is_ascii_alphabetic())
}

fn first(path: &str) -> &str {
    path.split('/').next().unwrap_or_default()
}

/// Return the directory, excluding the slash used to join the next segment.
fn parent(path: &str, file: bool) -> &str {
    if file && path.strip_prefix('/').is_some_and(drive) {
        return path;
    }
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Normalize the list before percent encoding. A terminal dot segment
/// implies an empty final segment. Percent-encoded separators stay encoded.
fn normalize(path: &str, file: bool) -> String {
    let path = path.strip_prefix('/').unwrap_or(path);
    let mut parts: Vec<&str> = Vec::new();
    let mut trailing = false;
    for segment in path.split('/') {
        let single = segment == "." || segment.eq_ignore_ascii_case("%2e");
        let double = segment == ".."
            || segment.eq_ignore_ascii_case("%2e.")
            || segment.eq_ignore_ascii_case(".%2e")
            || segment.eq_ignore_ascii_case("%2e%2e");
        trailing = single || double;
        if double {
            if !(file && parts.len() == 1 && drive(parts[0])) {
                parts.pop();
            }
        } else if !single {
            parts.push(segment);
        }
    }
    if trailing {
        parts.push("");
    }
    let mut out = String::with_capacity(path.len() + 1);
    for (i, part) in parts.iter().enumerate() {
        out.push('/');
        if file && i == 0 && drive(part) {
            out.push(char::from(part.as_bytes()[0]));
            out.push(':');
        } else {
            out.push_str(part);
        }
    }
    out
}

pub(super) fn set_file_path(r: &mut Record, path: &str) {
    let normalized = normalize(&path.replace('\\', "/"), true);
    // The dependency collapses the initial slash run of file URLs. Keep
    // its width alongside the encoded path so query edits cannot erase it.
    r.extra_slashes = normalized
        .bytes()
        .take_while(|&b| b == b'/')
        .count()
        .saturating_sub(1);
    r.inner.set_path(&normalized);
}

/// `input` starts after the optional file scheme. Only an explicit
/// authority replaces the base host. A drive in that position is path data.
pub(super) fn file(base: Option<&Record>, input: &str) -> Result<Record, ParseError> {
    let (main, fragment) = input
        .split_once('#')
        .map_or((input, None), |(a, b)| (a, Some(b)));
    let (raw, query) = main
        .split_once('?')
        .map_or((main, None), |(a, b)| (a, Some(b)));
    if raw.is_empty()
        && let Some(base) = base
    {
        let mut r = base.clone();
        if query.is_some() {
            r.inner.set_query(query);
        }
        r.inner.set_fragment(fragment);
        return Ok(r);
    }
    let path = raw.replace('\\', "/");
    let (mut r, path) = if let Some(authority) = path.strip_prefix("//") {
        let host = first(authority);
        if drive(host) {
            (Record::new(Url::parse("file:///")?), authority.to_owned())
        } else {
            // Preserve trailing whitespace inside the authority. Parsing it
            // as an entire URL would discard the space before the slash.
            let r = parse_special("file", &format!("{host}/"))?;
            (r, authority[host.len()..].to_owned())
        }
    } else if let Some(base) = base {
        let old = base.pathname();
        let start = first(old.strip_prefix('/').unwrap_or(&old));
        let path = if let Some(rest) = path.strip_prefix('/') {
            if drive(start) && !drive(first(rest)) {
                format!("/{start}{path}")
            } else {
                path
            }
        } else if drive(first(&path)) {
            path
        } else {
            format!("{}/{path}", parent(&old, true))
        };
        (base.clone(), path)
    } else {
        (Record::new(Url::parse("file:///")?), path)
    };
    set_file_path(&mut r, &path);
    r.inner.set_query(query);
    r.inner.set_fragment(fragment);
    Ok(r)
}

/// The dependency also protects drive-like segments from ".." on
/// ordinary hierarchical URLs. Recompute just those paths as ordinary lists.
pub(super) fn ordinary(base: Option<&Url>, path: &str, special: bool) -> Option<String> {
    if !path.contains(['.', '%'])
        || (!path.contains([':', '|']) && !base.is_some_and(|b| b.path().contains([':', '|'])))
    {
        return None;
    }
    let path = if special {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    };
    let absolute = if !path.starts_with('/')
        && let Some(base) = base
    {
        format!("{}/{path}", parent(base.path(), false))
    } else {
        path
    };
    absolute
        .split('/')
        .any(drive)
        .then(|| normalize(&absolute, false))
}
