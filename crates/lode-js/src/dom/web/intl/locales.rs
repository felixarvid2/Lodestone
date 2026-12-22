//! The locale data: `locales.bin`, written by `tools/intl_locales.py` from CLDR. A page unpacks
//! only the languages it names.
use std::{collections::HashMap, rc::Rc, sync::OnceLock};

const DATA: &[u8] = include_bytes!("locales.bin");

struct Group {
    start: usize,
    len: usize,
    tags: Vec<&'static str>,
}

struct Index {
    groups: HashMap<&'static str, Group>,
    /// Where the packed groups start.
    base: usize,
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let end = DATA.windows(2).position(|w| w == b"\n\n").unwrap_or(0);
        let text = std::str::from_utf8(&DATA[..end]).unwrap_or_default();
        let groups = text.lines().filter_map(|line| {
            let mut fields = line.split(' ');
            let language = fields.next()?;
            let start = fields.next()?.parse().ok()?;
            let len = fields.next()?.parse().ok()?;
            let tags = fields.collect();
            Some((language, Group { start, len, tags }))
        });
        Index {
            groups: groups.collect(),
            base: end + 2,
        }
    })
}

/// The longest prefix of `tag` (in canonical case) that has data, by dropping subtags from the
/// end: ECMA-402's lookup matcher.
pub fn available(tag: &str) -> Option<&'static str> {
    let language = tag.split('-').next()?;
    let tags = &index().groups.get(language)?.tags;
    let mut candidate = tag;
    loop {
        if let Some(found) = tags.iter().find(|t| **t == candidate) {
            return Some(found);
        }
        candidate = &candidate[..candidate.rfind('-')?];
    }
}

fn unpack(language: &str) -> Option<String> {
    let index = index();
    let group = index.groups.get(language)?;
    let start = index.base + group.start;
    let mut text = String::new();
    let packed = DATA.get(start..start + group.len)?;
    std::io::Read::read_to_string(&mut flate2::read::DeflateDecoder::new(packed), &mut text)
        .ok()?;
    Some(text)
}

/// One locale's entries, its parents' included.
#[derive(Default)]
pub struct Locale {
    map: HashMap<String, String>,
}

impl Locale {
    /// `tag` is one that [`available`] returned, or `und` for what belongs to no language.
    fn load(tag: &str, texts: &mut Texts) -> Self {
        let mut locale = Self::default();
        locale.fill(tag, 0, texts);
        locale
    }

    fn fill(&mut self, tag: &str, depth: u8, texts: &mut Texts) {
        let Some(text) = tag.split('-').next().and_then(|l| texts.get(l)) else {
            return;
        };
        // Parents come first in a group, but a parent can also be in another one.
        let Some((parent, entries)) = section(&text, tag) else {
            return;
        };
        if parent != "-" && depth < 8 {
            self.fill(parent, depth + 1, texts);
        }
        for line in entries.lines() {
            match line.split_once('\t') {
                Some((key, value)) => {
                    self.map.insert(key.into(), value.into());
                }
                None => {
                    self.map.remove(line);
                }
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.map.get(key).map(String::as_str)
    }

    /// The entry, or nothing.
    pub fn text(&self, key: &str) -> &str {
        self.get(key).unwrap_or_default()
    }

    /// Item `i` of a list entry.
    pub fn item(&self, key: &str, i: usize) -> &str {
        self.text(key).split('\u{1f}').nth(i).unwrap_or_default()
    }

    /// The entries whose key starts with `prefix`, without it, sorted.
    pub fn under<'a>(&'a self, prefix: &str) -> Vec<(&'a str, &'a str)> {
        let mut found: Vec<_> = self
            .map
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(prefix)?, v.as_str())))
            .collect();
        found.sort_unstable();
        found
    }
}

/// The parent and the entries of `tag` in its group's text.
fn section<'a>(text: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    let head = format!("@{tag} ");
    let start = if text.starts_with(&head) {
        0
    } else {
        text.find(&format!("\n{head}"))? + 1
    };
    let (parent, rest) = text[start + head.len()..].split_once('\n')?;
    let end = rest.find("\n@").map_or(rest.len(), |i| i + 1);
    Some((
        parent,
        if rest.starts_with('@') {
            ""
        } else {
            &rest[..end]
        },
    ))
}

/// The groups unpacked last: the regions of a language share one, and so do most parents.
#[derive(Default)]
struct Texts(Vec<(String, Rc<str>)>);

impl Texts {
    fn get(&mut self, language: &str) -> Option<Rc<str>> {
        if let Some((_, text)) = self.0.iter().find(|(l, _)| l == language) {
            return Some(text.clone());
        }
        let text: Rc<str> = unpack(language)?.into();
        if self.0.len() >= 2 {
            self.0.remove(0);
        }
        self.0.push((language.into(), text.clone()));
        Some(text)
    }
}

/// The locales a context has used, most recent last.
#[derive(Default)]
pub struct Cache(Vec<(String, Rc<Locale>)>, Texts);

impl Cache {
    const MAX: usize = 6;

    pub fn get(&mut self, tag: &str) -> Rc<Locale> {
        if let Some(i) = self.0.iter().position(|(t, _)| t == tag) {
            let hit = self.0.remove(i);
            let locale = hit.1.clone();
            self.0.push(hit);
            return locale;
        }
        if self.0.len() >= Self::MAX {
            self.0.remove(0);
        }
        let locale = Rc::new(Locale::load(tag, &mut self.1));
        self.0.push((tag.into(), locale.clone()));
        locale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(tag: &str) -> Locale {
        Locale::load(tag, &mut Texts::default())
    }

    #[test]
    fn every_group_unpacks_and_every_tag_has_a_section() {
        for (language, group) in &index().groups {
            let text = unpack(language).unwrap();
            assert!(section(&text, language).is_some() || !group.tags.contains(language));
            for tag in &group.tags {
                assert!(section(&text, tag).is_some(), "{tag}");
            }
        }
    }

    #[test]
    fn a_region_takes_what_it_does_not_say_from_its_parent() {
        assert_eq!(available("sv-SE"), Some("sv-SE"));
        assert_eq!(available("sv-XX"), Some("sv"));
        assert_eq!(available("en-GB-oxendict"), Some("en-GB"));
        assert_eq!(available("zh-TW"), Some("zh-TW"));
        assert_eq!(available("tlh"), None);
        assert_eq!(available("und"), None);
        let gb = load("en-GB");
        assert_eq!(gb.text("df.short"), "dd/MM/y");
        assert_eq!(gb.item("dM.f.w", 0), "January");
        // A list in English from outside the United States has no comma before "and".
        assert_eq!(gb.item("l.c.l", 2), "{0} and {1}");
        // Taiwan names the parts of the day; Hong Kong, below the same parent, has a.m. and p.m.
        assert_eq!(load("zh-TW").text("dt.short"), "Bh:mm");
        assert_eq!(load("zh-HK").text("dt.short"), "ah:mm");
        assert_eq!(load("und").text("f.JPY"), "0");
    }
}
