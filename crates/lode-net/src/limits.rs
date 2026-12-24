//! The limits table of `docs/design/PHASE6_NETWORK_INPUT.md` section 4, as constants.
//! Documented in `docs/SECURITY_MODEL.md`. Embedders may configure lower values later; these are
//! the defaults and upper bounds the engine is designed for.

use std::time::Duration;

/// Document body, bytes (the existing `EngineConfig::max_document_bytes` default).
pub const MAX_DOCUMENT_BYTES: u64 = 16 * 1024 * 1024;
/// One stylesheet body, bytes.
pub const MAX_STYLESHEET_BYTES: u64 = 4 * 1024 * 1024;
/// One web font (`@font-face`) body, bytes.
pub const MAX_FONT_BYTES: u64 = 16 * 1024 * 1024;
/// Encoded web font bytes one page loads in total.
pub const MAX_FONTS_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
/// One encoded image body, bytes.
pub const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
/// All subresource bodies of one document together, bytes.
pub const MAX_SUBRESOURCE_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
/// Subresource requests per document.
pub const MAX_SUBRESOURCE_REQUESTS: usize = 4096;
/// Concurrent image fetches, and concurrent font fetches, per view. The pool runs fewer at a time
/// from one host.
pub const MAX_CONCURRENT_FETCHES_PER_VIEW: usize = 16;
/// Decoded image side, pixels (checked from the header before allocating; used by M3.7).
pub const MAX_IMAGE_SIDE: u32 = 65535;
/// Decoded image area, pixels (2^25).
pub const MAX_IMAGE_PIXELS: u64 = 1 << 25;
/// Decoded images of one document together, bytes.
pub const MAX_DECODED_IMAGES_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
/// Most bytes of one request body: as much as a `Blob` or a fetch response holds, so that a
/// photo can be uploaded and a large JSON body sent. A larger body is refused before any
/// request is made.
pub const MAX_REQUEST_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Most bytes of the request bodies that one document holds at once, from the request until the
/// network has taken them. A request over it fails like one with a body that is too large.
pub const MAX_PENDING_BODY_BYTES: usize = 64 * 1024 * 1024;
/// Redirect hops before `TooManyRedirects` (used by the redirect driver, M3.3).
pub const MAX_REDIRECTS: u32 = 20;
/// The longest body of a redirect that is read, so that its connection can be used again, bytes.
pub const MAX_REDIRECT_BODY_BYTES: u64 = 16 * 1024;
/// Connect timeout for transports that can honour it.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Per-read timeout for transports that can honour it.
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// Total time for one fetch including body.
pub const TOTAL_TIMEOUT: Duration = Duration::from_secs(120);
/// Chunk size of [`crate::body::read_body`]: cancellation and the deadline are checked per chunk.
pub const BODY_CHUNK_BYTES: usize = 16 * 1024;
/// Decoded `data:` URL body, bytes (equal to the largest body any destination accepts).
pub const MAX_DATA_URL_BYTES: u64 = MAX_DOCUMENT_BYTES;
/// Longest `Referer` value, bytes; longer values are reduced to the origin (Referrer Policy).
pub const MAX_REFERRER_BYTES: usize = 4096;
/// One response body the HTTP memory cache ([`crate::CachingFetcher`]) stores, bytes. A larger
/// response is passed through unstored; at most this many bytes plus one read chunk are
/// buffered, never the rest.
pub const CACHE_MAX_ENTRY_BYTES: usize = 8 * 1024 * 1024;
/// All entries of one HTTP memory cache together (bodies, headers and keys), bytes. Least
/// recently used entries are evicted past it.
pub const CACHE_MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
/// Entries (URL and `Vary` variant) one HTTP memory cache holds.
pub const CACHE_MAX_ENTRIES: usize = 4096;
/// `Vary` variants kept per URL (the least recently used one is dropped for a new one).
pub const CACHE_MAX_VARIANTS: usize = 8;
/// How long a request waits for another one that is fetching the same resource.
pub const CACHE_JOIN_TIMEOUT: Duration = Duration::from_secs(5);
/// Response header bytes (names and values) of one stored response; more is not stored.
pub const CACHE_MAX_HEADER_BYTES: usize = 64 * 1024;
