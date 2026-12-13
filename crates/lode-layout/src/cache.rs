//! [`LayoutCache`]: shaping results that do not depend on the viewport width, kept between
//! layouts of one document (a resize shapes every text again otherwise).
//!
//! What is cached is the output of `shape_spaced` for one piece of text: the glyphs and the width
//! of a run slice (a word with its trailing space, between two line-break opportunities) of one
//! text node, shaped with one font, size, `letter-spacing`, `word-spacing` and direction. It is a
//! pure function of exactly those inputs, so a hit is the very value shaping would produce and a
//! cached layout is identical to an uncached one.
//!
//! **Correctness does not rest on invalidation.** An entry is found by `(node, offset of the
//! slice in its paragraph, font, size, spacing, direction)` and is used only if its stored text
//! equals the text being shaped. A changed text, a restyle that changes the font, or a new
//! document reusing node indices therefore misses (and is shaped and stored again) rather than
//! returning stale glyphs. [`LayoutCache::clear`] and [`LayoutCache::forget_nodes`] only bound the
//! memory: the page clears the cache when it rebuilds the document, drops the entries of nodes
//! whose text a mutation changed, and keeps the rest across a resize or a mutation flush (see
//! `docs/design/INVALIDATION_AND_NODE_IDS.md`).
//!
//! The cache must be used with one `FontContext` for its whole life: it does not record which
//! fonts produced an entry.
//!
//! Glyphs are stored compactly (12 bytes instead of 24). A run whose glyphs have offsets (marks,
//! positioned glyphs) or a cluster beyond `u16::MAX`, or that is longer than `u16::MAX` glyphs
//! or bytes, is simply not cached.
//!
//! Shaping memory is bounded by [`MAX_CACHE_BYTES`]. Once the estimated size reaches
//! the limit, lookups keep working on what is there. [`LayoutCache::with_block_reuse`]
//! additionally enables the separately bounded cache of normal-flow text blocks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, BuildHasherDefault, Hash, Hasher};

use lode_text::{FontId, ShapedGlyph, ShapedRun};

/// Most memory the cache may use (estimated: glyphs, text and a fixed cost per entry), bytes.
/// Past it the cache stops storing (see the module docs); documented in `docs/SECURITY_MODEL.md`.
pub const MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Estimated per-entry cost besides glyphs and text: key (with its stored hash), value and hash
/// table slack.
const ENTRY_OVERHEAD: usize = 72;

/// Where a slice of text came from and how it was shaped.
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) struct ShapeKey {
    /// `NodeId::index()` of the text node (or of the element of generated content).
    pub node: u32,
    /// Byte offset of the slice in its paragraph's processed text.
    pub offset: u32,
    pub font: FontId,
    pub size_bits: u32,
    pub letter_spacing_bits: u32,
    pub word_spacing_bits: u32,
    pub rtl: bool,
    /// [`features_key`] of the OpenType features the text was shaped with.
    pub features: u64,
}

/// All fields, packed into one buffer and fed to the hasher in a single `write`: the derived
/// impl made one `write` per field, and SipHash's per-call cost made hashing the key (on every
/// lookup, insert and table growth) about half as costly as shaping the text. The packing is
/// injective, so keys that differ still hash their differences, and the key is still hashed with
/// the cache's randomly keyed hasher (page-controlled keys cannot be chosen to collide; see
/// [`HashedKey`]).
impl Hash for ShapeKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let mut bytes = [0u8; 32];
        bytes[0..4].copy_from_slice(&self.node.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.offset.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.size_bits.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.letter_spacing_bits.to_le_bytes());
        bytes[16..20].copy_from_slice(&self.word_spacing_bits.to_le_bytes());
        bytes[20..22].copy_from_slice(&self.font.0.to_le_bytes());
        bytes[22] = u8::from(self.rtl);
        bytes[24..32].copy_from_slice(&self.features.to_le_bytes());
        state.write(&bytes);
    }
}

/// A [`ShapeKey`] with its hash under the cache's randomly keyed SipHash
/// ([`LayoutCache::hash_key`]), computed once: a miss looks the key up, shapes and stores it with
/// the same hash, and a growing table moves its entries by their stored hashes instead of
/// hashing every key again. The map only passes the stored hash on ([`PassThrough`]), so its
/// buckets are still chosen by the keyed hash and page-controlled keys cannot be chosen to
/// collide; equality compares the whole key.
#[derive(Copy, Clone)]
pub(crate) struct HashedKey {
    hash: u64,
    key: ShapeKey,
}

impl PartialEq for HashedKey {
    fn eq(&self, other: &HashedKey) -> bool {
        self.hash == other.hash && self.key == other.key
    }
}

impl Eq for HashedKey {}

impl Hash for HashedKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.hash);
    }
}

/// The hasher of the map of [`HashedKey`]s: the key's stored (already keyed) hash, unchanged.
#[derive(Default)]
struct PassThrough(u64);

impl Hasher for PassThrough {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        // Not used by `HashedKey`, which writes one `u64`; kept total for any other input.
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }
}

/// A hash of an OpenType feature list (tag, value), for [`ShapeKey`]. Two lists that differ
/// (including in order, which decides which of two values for one tag wins) get different keys
/// except for a 64-bit hash collision; the empty list is 0.
pub(crate) fn features_key(features: &[([u8; 4], u32)]) -> u64 {
    if features.is_empty() {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    features.hash(&mut h);
    h.finish()
}

/// A glyph without offsets, `cluster` relative to the slice.
#[derive(Copy, Clone)]
struct CompactGlyph {
    font: FontId,
    glyph_id: u16,
    cluster: u16,
    x_advance: f32,
}

#[derive(Copy, Clone)]
struct Entry {
    glyphs_at: u32,
    glyphs_len: u16,
    text_at: u32,
    text_len: u16,
    width: f32,
}

#[derive(Default)]
struct Store {
    map: HashMap<HashedKey, Entry, BuildHasherDefault<PassThrough>>,
    glyphs: Vec<CompactGlyph>,
    text: String,
    full: bool,
}

impl Store {
    fn bytes(&self) -> usize {
        self.glyphs.len() * std::mem::size_of::<CompactGlyph>()
            + self.text.len()
            + self.map.len() * ENTRY_OVERHEAD
    }
}

/// Shaping and optional block reuse for one document. See the module docs.
#[derive(Default)]
pub struct LayoutCache {
    store: RefCell<Store>,
    /// The randomly keyed hasher of the shaping map's keys (see [`HashedKey`]). It outlives
    /// [`LayoutCache::clear`], so a key hashed before a clear still finds its entries after it.
    hasher: RandomState,
    pub(crate) blocks: Option<RefCell<crate::block_cache::Store>>,
    /// Blocks the last pass with this cache laid out itself (see [`LayoutCache::laid_out_blocks`]).
    pub(crate) laid_out_blocks: std::cell::Cell<usize>,
}

impl LayoutCache {
    pub fn new() -> LayoutCache {
        LayoutCache::default()
    }

    /// Also preserve bounded normal-flow text blocks across layouts. Use
    /// one cache per document with a fixed font context. Shaping statistics
    /// keep their existing meaning. Block hits are counted separately.
    pub fn with_block_reuse() -> Self {
        Self {
            blocks: Some(RefCell::default()),
            ..Self::default()
        }
    }

    /// Cumulative exact block hits since creation or the last clear.
    pub fn reused_blocks(&self) -> u64 {
        self.blocks
            .as_ref()
            .map_or(0, |blocks| blocks.borrow().hits)
    }

    /// How many block boxes the last layout pass with this cache laid out itself (a reused block
    /// is not counted, nor are its contents): what incremental layout tries to keep small.
    pub fn laid_out_blocks(&self) -> usize {
        self.laid_out_blocks.get()
    }

    /// Drops everything (call when the document is rebuilt).
    pub fn clear(&self) {
        *self.store.borrow_mut() = Store::default();
        if let Some(blocks) = &self.blocks {
            *blocks.borrow_mut() = Default::default();
        }
    }

    /// Drops the entries of the nodes whose arena index is in `nodes` (their text changed). Only
    /// memory hygiene, as with [`LayoutCache::clear`]: entries are verified by text, so a stale
    /// one could never be used. The glyph and text arenas keep the dropped bytes until `clear`
    /// (and still count against the cap), so repeated edits stay bounded by it.
    pub fn forget_nodes(&self, nodes: &std::collections::HashSet<u32>) {
        if nodes.is_empty() {
            return;
        }
        if let Some(blocks) = &self.blocks {
            blocks.borrow_mut().forget(nodes);
        }
        self.store
            .borrow_mut()
            .map
            .retain(|key, _| !nodes.contains(&key.key.node));
    }

    /// Number of cached shaped slices.
    pub fn len(&self) -> usize {
        self.store.borrow().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Estimated memory in use, bytes (at most [`MAX_CACHE_BYTES`] plus one entry).
    pub fn bytes(&self) -> usize {
        self.store.borrow().bytes()
    }

    /// Whether the cache reached [`MAX_CACHE_BYTES`] and stopped storing.
    pub fn is_full(&self) -> bool {
        self.store.borrow().full
    }

    /// `key` with its hash, for [`LayoutCache::get_hashed`] and [`LayoutCache::put_hashed`].
    pub(crate) fn hash_key(&self, key: ShapeKey) -> HashedKey {
        HashedKey {
            hash: self.hasher.hash_one(key),
            key,
        }
    }

    /// The cached shaping of `text` for `key`, if there is one for exactly this text.
    #[cfg(test)]
    pub(crate) fn get(&self, key: &ShapeKey, text: &str) -> Option<ShapedRun> {
        self.get_hashed(&self.hash_key(*key), text)
    }

    /// Stores the shaping of `text` for `key` (see [`LayoutCache::put_hashed`]).
    #[cfg(test)]
    pub(crate) fn put(&self, key: ShapeKey, text: &str, run: &ShapedRun) {
        self.put_hashed(self.hash_key(key), text, run);
    }

    /// The cached shaping of `text` for `key`, if there is one for exactly this text.
    pub(crate) fn get_hashed(&self, key: &HashedKey, text: &str) -> Option<ShapedRun> {
        let s = self.store.borrow();
        let e = s.map.get(key)?;
        let text_at = e.text_at as usize;
        let stored = s
            .text
            .get(text_at..text_at.checked_add(usize::from(e.text_len))?)?;
        if stored != text {
            return None;
        }
        let at = e.glyphs_at as usize;
        let glyphs = s
            .glyphs
            .get(at..at.checked_add(usize::from(e.glyphs_len))?)?;
        Some(ShapedRun {
            glyphs: glyphs
                .iter()
                .map(|g| ShapedGlyph {
                    font: g.font,
                    glyph_id: g.glyph_id,
                    cluster: u32::from(g.cluster),
                    x_advance: g.x_advance,
                    x_offset: 0.0,
                    y_offset: 0.0,
                })
                .collect(),
            width: e.width,
        })
    }

    /// Stores the shaping of `text` for `key` unless the cap is reached or the run cannot be
    /// stored compactly. A different text for the same key replaces the entry (its old text and
    /// glyphs stay in the arenas until [`LayoutCache::clear`], so repeated replacement is bounded
    /// by the cap too).
    pub(crate) fn put_hashed(&self, key: HashedKey, text: &str, run: &ShapedRun) {
        let compact = |g: &ShapedGlyph| {
            (g.x_offset == 0.0 && g.y_offset == 0.0)
                .then(|| u16::try_from(g.cluster).ok())
                .flatten()
                .map(|cluster| CompactGlyph {
                    font: g.font,
                    glyph_id: g.glyph_id,
                    cluster,
                    x_advance: g.x_advance,
                })
        };
        let mut s = self.store.borrow_mut();
        if s.full {
            return;
        }
        let (Ok(glyphs_len), Ok(text_len)) =
            (u16::try_from(run.glyphs.len()), u16::try_from(text.len()))
        else {
            return;
        };
        // Checked before anything is written, then converted straight into the arena (no
        // temporary vector per stored run).
        if !run.glyphs.iter().all(|g| compact(g).is_some()) {
            return;
        }
        let extra =
            run.glyphs.len() * std::mem::size_of::<CompactGlyph>() + text.len() + ENTRY_OVERHEAD;
        let (Ok(glyphs_at), Ok(text_at)) =
            (u32::try_from(s.glyphs.len()), u32::try_from(s.text.len()))
        else {
            s.full = true;
            return;
        };
        if s.bytes() + extra > MAX_CACHE_BYTES {
            s.full = true;
            return;
        }
        s.glyphs.extend(run.glyphs.iter().filter_map(compact));
        s.text.push_str(text);
        s.map.insert(
            key,
            Entry {
                glyphs_at,
                glyphs_len,
                text_at,
                text_len,
                width: run.width,
            },
        );
    }
}

impl std::fmt::Debug for LayoutCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutCache")
            .field("entries", &self.len())
            .field("bytes", &self.bytes())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(node: u32) -> ShapeKey {
        ShapeKey {
            node,
            offset: 0,
            font: FontId(0),
            size_bits: 16f32.to_bits(),
            letter_spacing_bits: 0,
            word_spacing_bits: 0,
            rtl: false,
            features: 0,
        }
    }

    fn run(n: usize) -> ShapedRun {
        ShapedRun {
            glyphs: vec![
                ShapedGlyph {
                    font: FontId(0),
                    glyph_id: 1,
                    cluster: 0,
                    x_advance: 2.5,
                    x_offset: 0.0,
                    y_offset: 0.0,
                };
                n
            ],
            width: 2.5 * n as f32,
        }
    }

    #[test]
    fn hit_needs_equal_text_and_key() {
        let c = LayoutCache::new();
        c.put(key(1), "ab ", &run(3));
        assert_eq!(c.get(&key(1), "ab "), Some(run(3)));
        assert_eq!(c.get(&key(1), "ab"), None, "different text misses");
        assert_eq!(c.get(&key(2), "ab "), None, "different node misses");
        let mut other = key(1);
        other.size_bits = 17f32.to_bits();
        assert_eq!(c.get(&other, "ab "), None, "different size misses");
        other = key(1);
        other.rtl = true;
        assert_eq!(c.get(&other, "ab "), None, "different direction misses");
    }

    #[test]
    fn every_key_field_tells_entries_apart() {
        let c = LayoutCache::new();
        let variants: [fn(&mut ShapeKey); 8] = [
            |k| k.node = 2,
            |k| k.offset = 1,
            |k| k.font = FontId(1),
            |k| k.size_bits = 17f32.to_bits(),
            |k| k.letter_spacing_bits = 1f32.to_bits(),
            |k| k.word_spacing_bits = 1f32.to_bits(),
            |k| k.rtl = true,
            |k| k.features = 1,
        ];
        c.put(key(1), "ab ", &run(3));
        for (i, change) in variants.iter().enumerate() {
            let mut k = key(1);
            change(&mut k);
            assert_eq!(c.get(&k, "ab "), None, "variant {i} misses");
            c.put(k, "ab ", &run(i + 1));
            assert_eq!(c.get(&k, "ab "), Some(run(i + 1)), "variant {i} hits");
        }
        assert_eq!(c.len(), 1 + variants.len());
        assert_eq!(
            c.get(&key(1), "ab "),
            Some(run(3)),
            "the first entry is kept"
        );
    }

    #[test]
    fn skips_runs_it_cannot_store_compactly() {
        let c = LayoutCache::new();
        let mut r = run(2);
        r.glyphs[1].y_offset = 1.0;
        c.put(key(1), "ab", &r);
        let mut far = run(1);
        far.glyphs[0].cluster = 70_000;
        c.put(key(2), "a", &far);
        c.put(key(3), &"x".repeat(70_000), &run(1));
        assert!(c.is_empty());
        assert_eq!(c.bytes(), 0, "a skipped run leaves nothing in the arenas");
    }

    #[test]
    fn forgets_only_the_given_nodes() {
        let c = LayoutCache::new();
        c.put(key(1), "ab ", &run(3));
        c.put(key(2), "cd ", &run(3));
        c.forget_nodes(&std::collections::HashSet::new());
        assert_eq!(c.len(), 2);
        c.forget_nodes(&std::collections::HashSet::from([key(1).node]));
        assert_eq!(c.get(&key(1), "ab "), None);
        assert!(c.get(&key(2), "cd ").is_some());
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn replaces_changed_text_and_clears() {
        let c = LayoutCache::new();
        c.put(key(1), "ab ", &run(3));
        c.put(key(1), "xyz", &run(3));
        assert_eq!(c.get(&key(1), "ab "), None);
        assert!(c.get(&key(1), "xyz").is_some());
        assert_eq!(c.len(), 1);
        c.clear();
        assert!(c.is_empty());
        assert_eq!(c.bytes(), 0);
    }

    #[test]
    fn stops_storing_at_the_cap() {
        let c = LayoutCache::new();
        // Each entry is 12 * 60_000 of glyphs: the cap is reached after ~93.
        for i in 0..300 {
            c.put(key(i), "t", &run(60_000));
        }
        assert!(c.is_full());
        assert!(c.bytes() <= MAX_CACHE_BYTES);
        assert!(c.len() < 300 && c.len() > 60);
        assert!(c.get(&key(0), "t").is_some(), "lookups still work");
        assert!(c.get(&key(299), "t").is_none());
    }
}
