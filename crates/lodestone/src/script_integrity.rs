//! SHA-2 script source hashes and Subresource Integrity. Check bytes before
//! decoding external source. Inline CSP covers the UTF-8 bytes of the text.

use base64::{Engine as _, prelude::BASE64_STANDARD_NO_PAD};
use lode_net::Csp;
use ring::digest::{self, Algorithm};

const MAX_METADATA: usize = 16 * 1024;
const MAX_TOKENS: usize = 64;

fn algorithm(name: &str) -> Option<&'static Algorithm> {
    match name {
        "sha256" => Some(&digest::SHA256),
        "sha384" => Some(&digest::SHA384),
        "sha512" => Some(&digest::SHA512),
        _ => None,
    }
}

fn hash(name: &str, algorithm: &'static Algorithm, bytes: &[u8]) -> String {
    let value = BASE64_STANDARD_NO_PAD.encode(digest::digest(algorithm, bytes).as_ref());
    format!("{name}-{value}")
}

/// The digests of a `<style>` element's text that a policy's hash sources can name.
pub(crate) fn style_hashes(text: &str) -> Vec<String> {
    ["sha256", "sha384", "sha512"]
        .into_iter()
        .filter_map(|name| Some(hash(name, algorithm(name)?, text.as_bytes())))
        .collect()
}

pub(crate) fn inline_refusal<'a>(
    csp: &'a Csp,
    nonce: Option<&str>,
    inserted: bool,
    source: &str,
) -> Option<&'a lode_net::csp::Refusal> {
    let mut computed: Vec<String> = Vec::new();
    csp.refused_inline_script_with(nonce, inserted, |token| {
        let Some((name, _)) = token.split_once('-') else {
            return false;
        };
        if let Some(value) = computed.iter().find(|v| v.starts_with(name)) {
            return value == token;
        }
        let Some(algorithm) = algorithm(name) else {
            return false;
        };
        let value = hash(name, algorithm, source.as_bytes());
        let matches = value == token;
        computed.push(value);
        matches
    })
}

/// Empty metadata means no SRI requirement. Non-empty metadata with no
/// supported digest fails closed. Limit both the text and the token count.
pub(crate) fn parse(text: &str) -> Option<Vec<String>> {
    if text.len() > MAX_METADATA {
        return None;
    }
    let mut hashes = Vec::new();
    for (i, token) in text.split_ascii_whitespace().enumerate() {
        if i >= MAX_TOKENS {
            return None;
        }
        let token = token.split('?').next()?;
        let Some((name, value)) = token.split_once('-') else {
            continue;
        };
        let Some(alg) = algorithm(name) else { continue };
        let value = value
            .trim_end_matches('=')
            .replace('-', "+")
            .replace('_', "/");
        if BASE64_STANDARD_NO_PAD.decode(&value).ok()?.len() != alg.output_len() {
            return None;
        }
        hashes.push(format!("{name}-{value}"));
    }
    (text.trim().is_empty() || !hashes.is_empty()).then_some(hashes)
}

pub(crate) fn matches(hashes: &[String], bytes: &[u8]) -> bool {
    if hashes.is_empty() {
        return true;
    }
    let strongest = hashes
        .iter()
        .filter_map(|s| s.split_once('-'))
        .filter_map(|(name, _)| algorithm(name).map(|a| (name, a)))
        .max_by_key(|(_, a)| a.output_len());
    let Some((name, alg)) = strongest else {
        return false;
    };
    hashes.contains(&hash(name, alg, bytes))
}
