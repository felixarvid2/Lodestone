//! What a page asked of its fonts: the families, weights and styles it selected and the
//! characters it shaped. From this follows which `@font-face` rules are needed (CSS Fonts 4
//! §4.6: a face is only loaded when a character inside its `unicode-range` is rendered with it).

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{FontContext, FontQuery, WebStyle, web};

/// Selections kept per context; later ones reuse nothing and ask for no further face.
const MAX_ASKED: usize = 4096;

/// A set of characters: 256 bits per block of 256 code points.
#[derive(Clone, Default)]
struct Chars(BTreeMap<u32, [u64; 4]>);

impl Chars {
    /// Whether `c` was new.
    fn insert(&mut self, c: u32) -> bool {
        let word = &mut self.0.entry(c >> 8).or_default()[(c >> 6 & 3) as usize];
        let bit = 1 << (c & 63);
        let new = *word & bit == 0;
        *word |= bit;
        new
    }

    fn remove(&mut self, c: u32) {
        if let Some(words) = self.0.get_mut(&(c >> 8)) {
            words[(c >> 6 & 3) as usize] &= !(1 << (c & 63));
            if *words == [0; 4] {
                self.0.remove(&(c >> 8));
            }
        }
    }

    /// The characters inside `ranges`, all of them when it is empty.
    fn within(&self, ranges: &[(u32, u32)]) -> Vec<u32> {
        let all = [(0, u32::MAX)];
        let ranges = if ranges.is_empty() { &all } else { ranges };
        let mut found = Vec::new();
        for &(low, high) in ranges.iter().filter(|r| r.0 <= r.1) {
            for (block, words) in self.0.range(low >> 8..=high >> 8) {
                for (i, word) in words.iter().enumerate() {
                    let mut left = *word;
                    while left != 0 {
                        let c = (block << 8) + (i as u32) * 64 + left.trailing_zeros();
                        left &= left - 1;
                        if (low..=high).contains(&c) {
                            found.push(c);
                        }
                    }
                }
            }
        }
        found
    }
}

struct Selection {
    names: Vec<String>,
    query: FontQuery,
    width: f32,
}

struct Seen {
    selections: HashMap<u64, Selection>,
    chars: Chars,
}

/// See the module's text. Only grows: a page that dropped a text keeps the fonts of it.
pub(crate) struct Asked {
    seen: Mutex<Seen>,
    revision: AtomicU64,
}

impl std::fmt::Debug for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Asked")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl Default for Asked {
    fn default() -> Asked {
        let mut chars = Chars::default();
        // Nearly every text has some of these, so they are not looked for.
        (0x20..0x7f).for_each(|c| {
            chars.insert(c);
        });
        Asked {
            seen: Mutex::new(Seen {
                selections: HashMap::new(),
                chars,
            }),
            revision: AtomicU64::new(0),
        }
    }
}

impl Asked {
    pub(crate) fn selection<S: AsRef<str>>(&self, query: &FontQuery, names: &[S], width: f32) {
        let mut hash = DefaultHasher::new();
        for name in names {
            name.as_ref().hash(&mut hash);
        }
        (query.weight, query.italic, width.to_bits()).hash(&mut hash);
        let Ok(mut seen) = self.seen.lock() else {
            return;
        };
        if seen.selections.len() >= MAX_ASKED {
            return;
        }
        if let std::collections::hash_map::Entry::Vacant(e) = seen.selections.entry(hash.finish()) {
            e.insert(Selection {
                names: names
                    .iter()
                    .map(|n| n.as_ref().to_ascii_lowercase())
                    .collect(),
                query: *query,
                width,
            });
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn text(&self, text: &str) {
        if text.is_ascii() {
            return;
        }
        let Ok(mut seen) = self.seen.lock() else {
            return;
        };
        let mut new = false;
        for c in text.chars().filter(|c| !c.is_ascii()) {
            new |= seen.chars.insert(c as u32);
        }
        if new {
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// An `@font-face` rule for [`FontContext::needed_faces`].
#[derive(Clone, Copy, Debug)]
pub struct FaceRule<'a> {
    pub family: &'a str,
    pub weight: (u16, u16),
    pub style: WebStyle,
    pub width: Option<(f32, f32)>,
    /// Empty: every character.
    pub unicode_ranges: &'a [(u32, u32)],
    /// [`crate::WebFaceDesc::order`] of the face when it is registered.
    pub loaded: Option<u32>,
}

impl FontContext {
    /// Changes when the page selected another font or shaped a new character.
    pub fn asked_revision(&self) -> u64 {
        self.asked.revision.load(Ordering::Relaxed)
    }

    /// Per rule whether the page has a character for which it is the face to use. `rules` are
    /// in declaration order, without those that failed to load. A loaded face that lacks the
    /// glyph of a character leaves it to the next family.
    pub fn needed_faces(&self, rules: &[FaceRule]) -> Vec<bool> {
        let mut needed = vec![false; rules.len()];
        let mut families: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, rule) in rules.iter().enumerate() {
            let family = rule.family.to_ascii_lowercase();
            families.entry(family).or_default().push(i);
        }
        let Ok(seen) = self.asked.seen.lock() else {
            return needed;
        };
        for asked in seen.selections.values() {
            if !asked.names.iter().any(|n| families.contains_key(n)) {
                continue;
            }
            let mut left = seen.chars.clone();
            for name in &asked.names {
                let Some(family) = families.get(name) else {
                    let names = [name.as_str()];
                    if let Some(id) = self.match_named(&asked.query, &names, false, asked.width)
                        && let Some(face) = self.face(id)
                    {
                        for c in left.within(&[]) {
                            if char::from_u32(c).is_some_and(|c| face.covers(c)) {
                                left.remove(c);
                            }
                        }
                    }
                    continue;
                };
                // The rules that match equally well are one face in parts (its subsets).
                let rank = |i: usize| {
                    let r = &rules[i];
                    web::rank(
                        (asked.query.weight, asked.query.italic, asked.width),
                        (r.weight, r.style, r.width),
                    )
                };
                let best = family.iter().map(|&i| rank(i)).min();
                for &i in family.iter().rev().filter(|&&i| Some(rank(i)) == best) {
                    for c in left.within(rules[i].unicode_ranges) {
                        let has = match rules[i].loaded {
                            Some(order) => self.web_face_covers(order, c),
                            None => {
                                needed[i] = true;
                                true
                            }
                        };
                        if has {
                            left.remove(c);
                        }
                    }
                }
                if left.0.is_empty() {
                    break;
                }
            }
        }
        needed
    }

    fn web_face_covers(&self, order: u32, c: u32) -> bool {
        let Ok(web) = self.web.read() else {
            return false;
        };
        char::from_u32(c).is_some_and(|c| {
            web.faces
                .iter()
                .any(|f| f.order == order && f.face.covers(c))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Family;

    fn rule<'a>(family: &'a str, weight: u16, ranges: &'a [(u32, u32)]) -> FaceRule<'a> {
        FaceRule {
            family,
            weight: (weight, weight),
            style: WebStyle::Normal,
            width: None,
            unicode_ranges: ranges,
            loaded: None,
        }
    }

    #[test]
    fn a_face_is_needed_for_a_character_that_no_earlier_one_draws() {
        let ctx = FontContext::with_bundled_fonts();
        let latin = [(0, 0xff)];
        let greek = [(0x370, 0x3ff)];
        let rules = [
            rule("One", 400, &latin),
            rule("One", 400, &greek),
            rule("One", 700, &latin),
            rule("Two", 400, &[]),
            rule("Three", 400, &[]),
        ];
        assert_eq!(ctx.needed_faces(&rules), [false; 5]);
        let select = |names: &[&str], weight| {
            let query = FontQuery {
                family: Family::SansSerif,
                weight,
                italic: false,
            };
            ctx.select_named(&query, names)
        };
        let id = select(&["one", "TWO"], 400);
        let revision = ctx.asked_revision();
        assert_eq!(
            ctx.needed_faces(&rules),
            [true, false, false, false, false],
            "ASCII text"
        );
        // Greek is in the second part of the first family, Cyrillic in the second family.
        ctx.shape(id, 16.0, "α");
        assert_eq!(ctx.needed_faces(&rules), [true, true, false, false, false]);
        ctx.shape(id, 16.0, "д");
        assert_eq!(ctx.needed_faces(&rules), [true, true, false, true, false]);
        assert_ne!(ctx.asked_revision(), revision);
        let revision = ctx.asked_revision();
        ctx.shape(id, 16.0, "дα");
        select(&["one", "TWO"], 400);
        assert_eq!(ctx.asked_revision(), revision);
        // Arial is there and has all of these characters.
        select(&["Arial", "Three"], 400);
        assert_eq!(ctx.needed_faces(&rules), [true, true, false, true, false]);
        // A bold request takes the bold face, and what that leaves out the next family.
        select(&["One"], 700);
        assert_eq!(ctx.needed_faces(&rules), [true, true, true, true, false]);
    }

    #[test]
    fn sets_of_characters() {
        let mut set = Chars::default();
        for c in [0x41, 0xff, 0x100, 0x1f600, 0x10ffff] {
            assert!(set.insert(c));
            assert!(!set.insert(c));
        }
        assert_eq!(
            set.within(&[(0x42, 0x100), (0x1f600, 0x1f600)]),
            [0xff, 0x100, 0x1f600]
        );
        assert_eq!(set.within(&[(9, 3)]), []);
        assert_eq!(set.within(&[]).len(), 5);
        set.remove(0x41);
        set.remove(0x42);
        assert_eq!(set.within(&[(0, 0xff)]), [0xff]);
    }
}
