//! The `blob:` URL store (File API, "blob URL store"), one per document.
//!
//! `URL.createObjectURL(blob)` copies the blob's bytes and type into the store of the calling
//! document and returns `blob:<origin>/<uuid>` (a random version 4 UUID from the OS source).
//! The store belongs to one document, created with it and dropped with it (a navigation, or the
//! teardown of the view or frame); same-origin documents (other frames) do not share it.
//!
//! Rules:
//! * A document with an opaque origin (sandboxed frames, `data:` and `about:` documents, HTML
//!   loaded with an opaque origin) cannot create blob URLs ([`BlobError::OpaqueOrigin`]).
//! * [`BlobStore::resolve`] answers only for a requester whose origin is the store's (non-opaque)
//!   origin, and only for URLs created in this store and not revoked. The origin is the one
//!   recorded at creation, never the one parsed out of the URL string, so a forged
//!   `blob:https://victim/...` URL finds nothing.
//! * [`BlobStore::revoke`] removes the entry; every later resolution fails, including a fetch
//!   that was queued but has not been delivered yet (the loaders resolve at delivery).
//! * At most [`MAX_BLOB_URLS`] entries and [`MAX_BLOB_URL_BYTES`] bytes in all (a blob registered
//!   twice counts twice): over a cap, creation fails ([`BlobError::TooMany`],
//!   [`BlobError::TooLarge`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use url::Url;

use crate::Origin;

/// Most live `blob:` URLs of one document.
pub const MAX_BLOB_URLS: usize = 256;
/// Most bytes held by the live `blob:` URLs of one document together.
pub const MAX_BLOB_URL_BYTES: usize = 64 << 20;
/// Longest content type kept for an entry; a longer one is dropped (empty type).
const MAX_TYPE_BYTES: usize = 256;

/// A store shared by the loaders and the script bindings of one document.
pub type SharedBlobStore = Arc<Mutex<BlobStore>>;

/// The bytes and type behind one `blob:` URL.
#[derive(Clone, Debug)]
pub struct BlobEntry {
    pub bytes: Arc<[u8]>,
    /// The blob's `type` (lower case ASCII, possibly empty).
    pub content_type: String,
}

/// Why a `blob:` URL could not be created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlobError {
    /// The document's origin is opaque.
    OpaqueOrigin,
    /// [`MAX_BLOB_URLS`] entries are live.
    TooMany,
    /// The entry would take the store over [`MAX_BLOB_URL_BYTES`].
    TooLarge,
    /// The OS random source failed.
    Random,
}

/// The `blob:` URLs of one document; see the module documentation.
#[derive(Debug)]
pub struct BlobStore {
    origin: Origin,
    entries: HashMap<String, BlobEntry>,
    bytes: usize,
}

impl BlobStore {
    /// An empty store for a document of origin `origin`.
    pub fn new(origin: Origin) -> BlobStore {
        BlobStore {
            origin,
            entries: HashMap::new(),
            bytes: 0,
        }
    }

    /// A new shared store.
    pub fn shared(origin: Origin) -> SharedBlobStore {
        Arc::new(Mutex::new(BlobStore::new(origin)))
    }

    /// Live entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Bytes held by the live entries.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Registers `bytes` of type `content_type` and returns the new URL.
    pub fn create(&mut self, bytes: Arc<[u8]>, content_type: &str) -> Result<Url, BlobError> {
        if self.origin.is_opaque() {
            return Err(BlobError::OpaqueOrigin);
        }
        if self.entries.len() >= MAX_BLOB_URLS {
            return Err(BlobError::TooMany);
        }
        let total = self.bytes.saturating_add(bytes.len());
        if total > MAX_BLOB_URL_BYTES {
            return Err(BlobError::TooLarge);
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| BlobError::Random)?;
        random[6] = (random[6] & 0x0f) | 0x40;
        random[8] = (random[8] & 0x3f) | 0x80;
        let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let uuid = format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        );
        let url = Url::parse(&format!(
            "blob:{}/{uuid}",
            self.origin.ascii_serialization()
        ))
        .map_err(|_| BlobError::OpaqueOrigin)?;
        if self.entries.contains_key(url.as_str()) {
            // 122 random bits: practically never; refuse rather than overwrite.
            return Err(BlobError::Random);
        }
        let content_type = if content_type.len() <= MAX_TYPE_BYTES
            && content_type.bytes().all(|b| (0x20..0x7f).contains(&b))
        {
            content_type.to_ascii_lowercase()
        } else {
            String::new()
        };
        self.entries.insert(
            url.as_str().to_owned(),
            BlobEntry {
                bytes,
                content_type,
            },
        );
        self.bytes = total;
        Ok(url)
    }

    /// Revokes `url` (fragment ignored). Unknown and foreign URLs are ignored. Returns whether
    /// an entry was removed.
    pub fn revoke(&mut self, url: &Url) -> bool {
        let Some(key) = key(url) else {
            return false;
        };
        match self.entries.remove(&key) {
            Some(entry) => {
                self.bytes = self.bytes.saturating_sub(entry.bytes.len());
                true
            }
            None => false,
        }
    }

    /// The entry of `url` (fragment ignored) for a fetch by a document of origin `requester`:
    /// `None` unless `requester` is this store's (non-opaque) origin and `url` is live here.
    pub fn resolve(&self, url: &Url, requester: &Origin) -> Option<BlobEntry> {
        if self.origin.is_opaque() || *requester != self.origin {
            return None;
        }
        self.entries.get(&key(url)?).cloned()
    }

    /// Drops every entry (teardown of the document).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

/// The lookup key: a `blob:` URL without its fragment.
fn key(url: &Url) -> Option<String> {
    if url.scheme() != "blob" {
        return None;
    }
    let mut url = url.clone();
    url.set_fragment(None);
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(s: &str) -> Origin {
        Origin::of(&Url::parse(s).unwrap())
    }

    fn bytes(b: &[u8]) -> Arc<[u8]> {
        Arc::from(b)
    }

    #[test]
    fn create_resolve_and_revoke() {
        let a = origin("https://a.test/page");
        let mut store = BlobStore::new(a.clone());
        let url = store.create(bytes(b"hello"), "Text/Plain").unwrap();
        let s = url.as_str();
        assert!(s.starts_with("blob:https://a.test/"), "{s}");
        assert_eq!(s.len(), "blob:https://a.test/".len() + 36);
        let e = store.resolve(&url, &a).unwrap();
        assert_eq!(&*e.bytes, b"hello");
        assert_eq!(e.content_type, "text/plain");
        // The fragment is ignored.
        let mut with_fragment = url.clone();
        with_fragment.set_fragment(Some("x"));
        assert!(store.resolve(&with_fragment, &a).is_some());
        assert_eq!(store.bytes(), 5);
        assert!(store.revoke(&with_fragment));
        assert!(store.resolve(&url, &a).is_none());
        assert!(!store.revoke(&url));
        assert_eq!((store.len(), store.bytes()), (0, 0));
        // Two URLs for the same bytes are distinct.
        let one = store.create(bytes(b"x"), "").unwrap();
        let two = store.create(bytes(b"x"), "").unwrap();
        assert_ne!(one, two);
    }

    #[test]
    fn foreign_and_opaque_origins_fail() {
        let a = origin("https://a.test/");
        let mut store = BlobStore::new(a.clone());
        let url = store.create(bytes(b"secret"), "").unwrap();
        // Another origin, even one that parses the URL to the store's origin, finds nothing.
        assert!(store.resolve(&url, &origin("https://b.test/")).is_none());
        assert!(store.resolve(&url, &Origin::opaque()).is_none());
        // A forged URL naming the store's origin is not an entry.
        let forged =
            Url::parse("blob:https://a.test/00000000-0000-4000-8000-000000000000").unwrap();
        assert!(store.resolve(&forged, &a).is_none());
        // Another document's store (a frame of the same origin) does not know the URL.
        assert!(BlobStore::new(a.clone()).resolve(&url, &a).is_none());
        // An opaque document creates nothing and resolves nothing.
        let mut opaque = BlobStore::new(Origin::opaque());
        assert_eq!(
            opaque.create(bytes(b"x"), "").unwrap_err(),
            BlobError::OpaqueOrigin
        );
        // Other schemes are never entries.
        assert!(
            store
                .resolve(&Url::parse("https://a.test/").unwrap(), &a)
                .is_none()
        );
    }

    #[test]
    fn caps_and_teardown() {
        let a = origin("https://a.test/");
        let mut store = BlobStore::new(a.clone());
        for _ in 0..MAX_BLOB_URLS {
            store.create(bytes(b""), "").unwrap();
        }
        assert_eq!(
            store.create(bytes(b""), "").unwrap_err(),
            BlobError::TooMany
        );
        store.clear();
        assert!(store.is_empty());
        let big: Arc<[u8]> = Arc::from(vec![0u8; MAX_BLOB_URL_BYTES - 1]);
        let url = store.create(big.clone(), "").unwrap();
        assert_eq!(
            store.create(bytes(b"ab"), "").unwrap_err(),
            BlobError::TooLarge
        );
        store.create(bytes(b"a"), "").unwrap();
        // Revoking frees the bytes.
        assert!(store.revoke(&url));
        store.create(big, "").unwrap();
        // A type with control or non-ASCII characters is dropped.
        let u = store.create(bytes(b""), "text/\u{e9}").unwrap();
        assert_eq!(store.resolve(&u, &a).unwrap().content_type, "");
    }
}
