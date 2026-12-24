//! [`LayoutCache`]: shaping results that do not depend on the viewport width, kept between
//! layouts of one document (a resize shapes every text again otherwise).
//!
//! What is cached is the output of `shape_spaced` for one piece of text: the glyphs and the width
//! of a run slice (a word with its trailing space, between two line-break opportunities), shaped
//! with one font, size, `letter-spacing`, `word-spacing`, OpenType features and direction. Each
//! slice is already shaped on its own, without the text around it, so its shaping is a pure
//! function of exactly those inputs: a hit is the very value shaping would produce and a cached
//! layout is identical to an uncached one.
//!
//! **Entries are keyed by the text itself**, not by where it is: the same word in another node,
//! or again in the same node, with the same font and settings, is shaped once (in the first
//! layout too, not only after a resize). The key is the text with the other inputs, hashed with a
//! randomly keyed SipHash; an entry is used only if its stored text and inputs equal the ones
//! being shaped, so a hash collision (which a page cannot aim for, see [`HashedKey`]) is a miss,
//! never wrong glyphs. Nothing depends on invalidation: [`LayoutCache::clear`] only bounds the
//! memory (the page clears the cache when it rebuilds the document; see
//! `docs/design/INVALIDATION_AND_NODE_IDS.md`).
//!
//! The cache must be used with one `FontContext` for its whole life: it does not record which
//! fonts produced an entry. It holds glyphs only, never shaping plans (so it keeps nothing of a
//! web font's but glyph ids and advances).
//!
//! The glyphs of an entry are one shared slice: a hit hands it out without copying it, and line
//! layout keeps it as the glyphs of a text fragment made of that slice alone. A run whose glyphs
//! have offsets (marks, positioned glyphs) or a cluster beyond `u16::MAX`, or that is longer than
//! `u16::MAX` glyphs or bytes, is simply not cached.
//!
//! Shaping memory is bounded by [`MAX_CACHE_BYTES`]. Once the estimated size reaches
//! the limit, lookups keep working on what is there. [`LayoutCache::with_block_reuse`]
//! additionally enables the separately bounded cache of normal-flow text blocks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, BuildHasherDefault, Hash, Hasher};

use std::sync::Arc;

use lode_text::{FontId, ShapedGlyph, ShapedRun};

/// Most memory the cache may use (estimated: glyphs, text and a fixed cost per entry), bytes.
/// Past it the cache stops storing (see the module docs); documented in `docs/SECURITY_MODEL.md`.
pub const MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Estimated per-entry cost besides glyphs and text: key (with its stored hash), value, hash
/// table slack and the header of the shared glyph slice.
const ENTRY_OVERHEAD: usize = 96;

/// How a slice of text was shaped (the text itself is hashed with it, see
/// [`LayoutCache::hash_key`], and compared on every hit).
#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) struct ShapeKey {
    pub font: FontId,
    pub size_bits: u32,
    pub letter_spacing_bits: u32,
    pub word_spacing_bits: u32,
    pub rtl: bool,
    /// [`LayoutCache::features_key`] of the OpenType features the text was shaped with.
    pub features: u64,
    /// The `font-variant-emoji` value the text was shaped with (see `emoji_code`).
    pub emoji: u8,
}

/// A [`ShapeKey`] with the text it is for, as hashed: all fields packed into one buffer, then
/// the text. The buffer has a fixed length and the text comes last, so the input is injective:
/// keys or texts that differ still hash their differences. Fed to the hasher in two `write`s
/// (SipHash's per-call cost made one `write` per field about half as costly as shaping).
struct TextKey<'a> {
    key: &'a ShapeKey,
    text: &'a str,
}

impl Hash for TextKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let k = self.key;
        let mut bytes = [0u8; 24];
        bytes[0..4].copy_from_slice(&k.size_bits.to_le_bytes());
        bytes[4..8].copy_from_slice(&k.letter_spacing_bits.to_le_bytes());
        bytes[8..12].copy_from_slice(&k.word_spacing_bits.to_le_bytes());
        bytes[12..14].copy_from_slice(&k.font.0.to_le_bytes());
        bytes[14] = u8::from(k.rtl);
        bytes[15] = k.emoji;
        bytes[16..24].copy_from_slice(&k.features.to_le_bytes());
        state.write(&bytes);
        state.write(self.text.as_bytes());
    }
}

/// A [`ShapeKey`] with the hash of it and its text under the cache's randomly keyed SipHash
/// ([`LayoutCache::hash_key`]), computed once: a miss looks the key up, shapes and stores it with
/// the same hash, and a growing table moves its entries by their stored hashes instead of
/// hashing every key again. The map only passes the stored hash on ([`PassThrough`]), so its
/// buckets are still chosen by the keyed hash and page-controlled texts cannot be chosen to
/// collide; equality compares the hash and the whole key, and a hit also compares the text (two
/// texts with one 64-bit hash share a slot: the later replaces the earlier, neither is ever
/// returned for the other).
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

struct Entry {
    glyphs: Arc<[ShapedGlyph]>,
    text_at: u32,
    text_len: u16,
    width: f32,
}

/// A list of OpenType features (tag, value) and its hash.
type FeatureKey = (Vec<lode_css::FontFeatureSetting>, u64);

/// How many feature lists keep their hash.
const KNOWN_FEATURES: usize = 8;

#[derive(Default)]
struct Store {
    map: HashMap<HashedKey, Entry, BuildHasherDefault<PassThrough>>,
    /// Bytes of the glyphs of every entry stored since the last clear (a replaced entry's
    /// included, like its text in `text`).
    glyph_bytes: usize,
    text: String,
    full: bool,
}

impl Store {
    fn bytes(&self) -> usize {
        self.glyph_bytes + self.text.len() + self.map.len() * ENTRY_OVERHEAD
    }
}

/// Shaping and optional block reuse for one document. See the module docs.
#[derive(Default)]
pub struct LayoutCache {
    store: RefCell<Store>,
    /// The randomly keyed hasher of the shaping map's keys (see [`HashedKey`]). It outlives
    /// [`LayoutCache::clear`], so a key hashed before a clear still finds its entries after it.
    hasher: RandomState,
    /// The last [`KNOWN_FEATURES`] lists that [`LayoutCache::features_key`] hashed.
    feature_keys: RefCell<Vec<FeatureKey>>,
    pub(crate) blocks: Option<RefCell<crate::block_cache::Store>>,
    /// The plain block boxes of the last box tree (blocks of plain inline content and plain
    /// containers with their subtree), with block reuse (see [`crate::box_reuse`]).
    pub(crate) boxes: Option<RefCell<crate::box_reuse::Store>>,
    /// The laid-out subtrees of the last passes, with block reuse (see [`crate::subtree`]).
    pub(crate) subtrees: Option<RefCell<crate::subtree::Store>>,
    /// Blocks the last pass with this cache laid out itself (see [`LayoutCache::laid_out_blocks`]).
    pub(crate) laid_out_blocks: std::cell::Cell<usize>,
}

impl LayoutCache {
    pub fn new() -> LayoutCache {
        LayoutCache::default()
    }

    /// Also preserve bounded normal-flow text blocks across layouts, and the boxes of
    /// plain blocks across box generations (see `box_reuse`). Use
    /// one cache per document with a fixed font context. Shaping statistics
    /// keep their existing meaning. Block hits are counted separately.
    pub fn with_block_reuse() -> Self {
        Self {
            blocks: Some(RefCell::default()),
            boxes: Some(RefCell::default()),
            subtrees: Some(RefCell::default()),
            ..Self::default()
        }
    }

    /// Cumulative exact block hits since creation or the last clear.
    pub fn reused_blocks(&self) -> u64 {
        self.blocks
            .as_ref()
            .map_or(0, |blocks| blocks.borrow().hits)
    }

    /// Cumulative block containers reused as a whole (with their text blocks, which
    /// [`LayoutCache::reused_blocks`] counts too) since creation or the last clear.
    pub fn reused_containers(&self) -> u64 {
        self.blocks
            .as_ref()
            .map_or(0, |blocks| blocks.borrow().container_hits)
    }

    /// Cumulative subtrees of any kind reused as a whole since creation or the last clear (see
    /// [`crate::subtree`]).
    pub fn reused_subtrees(&self) -> u64 {
        self.subtrees.as_ref().map_or(0, |s| s.borrow().hits)
    }

    /// [`LayoutCache::with_block_reuse`] without the reuse of whole subtrees, which would leave
    /// the block cache little to do.
    #[cfg(test)]
    pub(crate) fn with_only_block_reuse() -> Self {
        Self {
            subtrees: None,
            ..Self::with_block_reuse()
        }
    }

    /// Cumulative kept block boxes box generation used instead of generating them again, since
    /// creation or the last clear (see [`LayoutCache::with_block_reuse`]).
    pub fn reused_boxes(&self) -> u64 {
        self.boxes.as_ref().map_or(0, |boxes| boxes.borrow().hits)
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
        if let Some(boxes) = &self.boxes {
            *boxes.borrow_mut() = Default::default();
        }
        if let Some(subtrees) = &self.subtrees {
            *subtrees.borrow_mut() = Default::default();
        }
    }

    /// Drops the reused blocks of the nodes whose arena index is in `nodes` (their text
    /// changed). Shaped text is keyed by the text, not by node, and may be shared with other
    /// nodes, so it is kept: an entry for the old text is simply no longer asked for, and the
    /// stored text and glyphs, which only grow until [`LayoutCache::clear`], stay bounded by
    /// the cap.
    pub fn forget_nodes(&self, nodes: &std::collections::HashSet<u32>) {
        if nodes.is_empty() {
            return;
        }
        if let Some(blocks) = &self.blocks {
            blocks.borrow_mut().forget(nodes);
        }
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

    /// A hash of an OpenType feature list (tag, value, optional Unicode range), for
    /// [`ShapeKey::features`]. Two lists
    /// that differ (including in order, which decides which of two values for one tag wins) get
    /// different keys except for a 64-bit hash collision; the empty list is 0. The lists come
    /// from page CSS and an entry is shared by every node showing the same text, so the hash is
    /// the cache's randomly keyed one: a page cannot pick two lists that collide.
    pub(crate) fn features_key(&self, features: &[lode_css::FontFeatureSetting]) -> u64 {
        if features.is_empty() {
            return 0;
        }
        // Each word of a text asks for the same list, and a page has a few.
        let mut known = self.feature_keys.borrow_mut();
        if let Some((_, key)) = known.iter().find(|(list, _)| list == features) {
            return *key;
        }
        let key = self.hasher.hash_one(features).max(1);
        if known.len() == KNOWN_FEATURES {
            known.remove(0);
        }
        known.push((features.to_vec(), key));
        key
    }

    /// `key` with the hash of it and `text`, for [`LayoutCache::get_hashed`] and
    /// [`LayoutCache::put_hashed`] of that same text.
    pub(crate) fn hash_key(&self, key: ShapeKey, text: &str) -> HashedKey {
        HashedKey {
            hash: self.hasher.hash_one(TextKey { key: &key, text }),
            key,
        }
    }

    /// The cached shaping of `text` for `key`, if there is one for exactly this text.
    #[cfg(test)]
    pub(crate) fn get(&self, key: &ShapeKey, text: &str) -> Option<ShapedRun> {
        let (glyphs, width) = self.get_hashed(&self.hash_key(*key, text), text)?;
        Some(ShapedRun {
            glyphs: glyphs.to_vec(),
            width,
        })
    }

    /// Stores the shaping of `text` for `key` (see [`LayoutCache::put_hashed`]).
    #[cfg(test)]
    pub(crate) fn put(&self, key: ShapeKey, text: &str, run: &ShapedRun) {
        self.put_hashed(self.hash_key(key, text), text, run);
    }

    /// The cached glyphs and width of `text` for `key`, if there is an entry for exactly this
    /// text. The glyphs are the stored slice itself, not a copy.
    pub(crate) fn get_hashed(
        &self,
        key: &HashedKey,
        text: &str,
    ) -> Option<(Arc<[ShapedGlyph]>, f32)> {
        let s = self.store.borrow();
        let e = s.map.get(key)?;
        let text_at = e.text_at as usize;
        let stored = s
            .text
            .get(text_at..text_at.checked_add(usize::from(e.text_len))?)?;
        (stored == text).then(|| (Arc::clone(&e.glyphs), e.width))
    }

    /// The width of the cached shaping of `text` for `key`, if there is one for exactly this
    /// text (what [`LayoutCache::get_hashed`] gives, without building its glyphs).
    pub(crate) fn width_hashed(&self, key: &HashedKey, text: &str) -> Option<f32> {
        let s = self.store.borrow();
        let e = s.map.get(key)?;
        let text_at = e.text_at as usize;
        let stored = s
            .text
            .get(text_at..text_at.checked_add(usize::from(e.text_len))?)?;
        (stored == text).then_some(e.width)
    }

    /// Stores the shaping of `text` for `key` (hashed with that text) unless the cap is reached
    /// or the run has glyph offsets, a cluster past `u16::MAX` or more than `u16::MAX` glyphs or
    /// bytes. A different text in the same slot (a hash collision) replaces the entry (its old
    /// text stays in the arena and its glyphs stay counted until [`LayoutCache::clear`], so
    /// repeated replacement is bounded by the cap too).
    pub(crate) fn put_hashed(&self, key: HashedKey, text: &str, run: &ShapedRun) {
        let compact = |g: &ShapedGlyph| {
            g.x_offset == 0.0 && g.y_offset == 0.0 && u16::try_from(g.cluster).is_ok()
        };
        let mut s = self.store.borrow_mut();
        if s.full {
            return;
        }
        let (Ok(_), Ok(text_len)) = (u16::try_from(run.glyphs.len()), u16::try_from(text.len()))
        else {
            return;
        };
        if !run.glyphs.iter().all(compact) {
            return;
        }
        let glyph_bytes = run.glyphs.len() * std::mem::size_of::<ShapedGlyph>();
        let extra = glyph_bytes + text.len() + ENTRY_OVERHEAD;
        let Ok(text_at) = u32::try_from(s.text.len()) else {
            s.full = true;
            return;
        };
        if s.bytes() + extra > MAX_CACHE_BYTES {
            s.full = true;
            return;
        }
        s.glyph_bytes += glyph_bytes;
        s.text.push_str(text);
        s.map.insert(
            key,
            Entry {
                glyphs: Arc::from(run.glyphs.as_slice()),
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

    fn key() -> ShapeKey {
        ShapeKey {
            font: FontId(0),
            size_bits: 16f32.to_bits(),
            letter_spacing_bits: 0,
            word_spacing_bits: 0,
            rtl: false,
            features: 0,
            emoji: 0,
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
        c.put(key(), "ab ", &run(3));
        assert_eq!(c.get(&key(), "ab "), Some(run(3)));
        assert_eq!(c.get(&key(), "ab"), None, "different text misses");
        assert_eq!(c.get(&key(), "ab  "), None, "longer text misses");
        let mut other = key();
        other.size_bits = 17f32.to_bits();
        assert_eq!(c.get(&other, "ab "), None, "different size misses");
        other = key();
        other.rtl = true;
        assert_eq!(c.get(&other, "ab "), None, "different direction misses");
    }

    #[test]
    fn every_key_field_tells_entries_apart() {
        let c = LayoutCache::new();
        let variants: [fn(&mut ShapeKey); 7] = [
            |k| k.font = FontId(1),
            |k| k.size_bits = 17f32.to_bits(),
            |k| k.letter_spacing_bits = 1f32.to_bits(),
            |k| k.word_spacing_bits = 1f32.to_bits(),
            |k| k.rtl = true,
            |k| k.features = 1,
            |k| k.emoji = 1,
        ];
        c.put(key(), "ab ", &run(3));
        for (i, change) in variants.iter().enumerate() {
            let mut k = key();
            change(&mut k);
            assert_eq!(c.get(&k, "ab "), None, "variant {i} misses");
            c.put(k, "ab ", &run(i + 1));
            assert_eq!(c.get(&k, "ab "), Some(run(i + 1)), "variant {i} hits");
        }
        assert_eq!(c.len(), 1 + variants.len());
        assert_eq!(
            c.get(&key(), "ab "),
            Some(run(3)),
            "the first entry is kept"
        );
    }

    #[test]
    fn a_hash_collision_misses_and_replaces() {
        // Two texts in one slot, as a 64-bit hash collision would put them: the stored text
        // decides, so neither is returned for the other.
        let c = LayoutCache::new();
        let slot = c.hash_key(key(), "ab ");
        c.put_hashed(slot, "ab ", &run(3));
        assert!(c.get_hashed(&slot, "cd ").is_none());
        c.put_hashed(slot, "cd ", &run(2));
        assert_eq!(
            c.get_hashed(&slot, "cd ").map(|(g, w)| (g.to_vec(), w)),
            Some((run(2).glyphs, run(2).width))
        );
        assert!(c.get_hashed(&slot, "ab ").is_none());
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn skips_runs_with_offsets_or_long_clusters() {
        let c = LayoutCache::new();
        let mut r = run(2);
        r.glyphs[1].y_offset = 1.0;
        c.put(key(), "ab", &r);
        let mut far = run(1);
        far.glyphs[0].cluster = 70_000;
        c.put(key(), "a", &far);
        c.put(key(), &"x".repeat(70_000), &run(1));
        assert!(c.is_empty());
        assert_eq!(c.bytes(), 0, "a skipped run leaves nothing stored");
    }

    #[test]
    fn forgetting_nodes_keeps_shared_text() {
        let c = LayoutCache::new();
        c.put(key(), "ab ", &run(3));
        c.forget_nodes(&std::collections::HashSet::from([1, 2]));
        assert_eq!(c.get(&key(), "ab "), Some(run(3)));
    }

    #[test]
    fn replaces_changed_text_and_clears() {
        let c = LayoutCache::new();
        c.put(key(), "ab ", &run(3));
        c.put(key(), "xyz", &run(2));
        assert_eq!(c.get(&key(), "ab "), Some(run(3)));
        assert_eq!(c.get(&key(), "xyz"), Some(run(2)));
        assert_eq!(c.len(), 2);
        c.clear();
        assert!(c.is_empty());
        assert_eq!(c.bytes(), 0);
    }

    #[test]
    fn stops_storing_at_the_cap() {
        let c = LayoutCache::new();
        // Each entry is 24 * 60_000 of glyphs: the cap is reached after ~46.
        for i in 0..300 {
            c.put(key(), &format!("t{i}"), &run(60_000));
        }
        assert!(c.is_full());
        assert!(c.bytes() <= MAX_CACHE_BYTES);
        assert!(c.len() < 300 && c.len() > 40);
        assert!(c.get(&key(), "t0").is_some(), "lookups still work");
        assert!(c.get(&key(), "t299").is_none());
    }
}
