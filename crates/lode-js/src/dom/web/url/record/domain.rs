//! Non-strict domain-to-ASCII leaves ASCII labels in ASCII, even when
//! a label starting with xn-- would fail a Unicode round trip. This is
//! confined to the URL string API. The loader still parses its own input.
use url::Host;

/// Decode percent escapes exactly once. Non-ASCII names always go through
/// the usual IDNA implementation, as do IP literals and ordinary hosts.
fn ascii_domain(host: &str) -> Option<String> {
    let mut bytes = host.bytes();
    let mut domain = String::with_capacity(host.len());
    while let Some(mut b) = bytes.next() {
        if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            b = (hi * 16 + lo) as u8;
        }
        if !b.is_ascii() || b == b'%' || b.is_ascii_control() {
            return None;
        }
        domain.push(char::from(b.to_ascii_lowercase()));
    }
    Some(domain)
}

/// Give the structural parser an equal-length ASCII label without an
/// ACE prefix. Host::parse still rejects forbidden domain code points and
/// invalid numeric hosts. Never turn an escaped delimiter into URL syntax.
pub(super) fn ascii_labels(input: &str) -> Option<(String, String)> {
    let host = input.split([':', '/', '\\', '?', '#']).next()?;
    let domain = ascii_domain(host)?;
    let mut encoded = domain.clone();
    let mut offset = 0;
    for label in domain.split('.') {
        if label.starts_with("xn--") {
            encoded.replace_range(offset + 1..offset + 2, "x");
        }
        offset += label.len() + 1;
    }
    if encoded == domain
        || !matches!(Host::parse(&encoded),Ok(Host::Domain(ref h)) if *h == encoded)
    {
        return None;
    }
    encoded.push_str(&input[host.len()..]);
    Some((encoded, domain))
}
