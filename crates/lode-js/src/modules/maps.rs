//! Import maps are merged in registration order. Never let a later map
//! change a successful resolution (including an unmapped relative URL).
use super::{ImportMap, MAX_IMPORT_MAP_BYTES, MAX_IMPORT_MAP_ENTRIES, SpecifierMap, url_like};
use std::collections::HashSet;
use url::Url;

#[derive(Default, Debug)]
pub struct PageMap {
    map: ImportMap,
    bytes: usize,
    resolved: HashSet<(String, String)>,
    recorded: usize,
    frozen: bool,
}

impl PageMap {
    /// Record the normalized specifier and referring URL used by the loader.
    pub fn resolve(&mut self, specifier: &str, base: &Url) -> Result<Url, String> {
        let url = self.map.resolve(specifier, base)?;
        if !self.frozen {
            let name = url_like(specifier, base).map_or_else(|| specifier.to_owned(), String::from);
            let pair = (base.to_string(), name);
            if !self.resolved.contains(&pair) {
                self.recorded += pair.0.len() + pair.1.len();
                if self.resolved.len() >= MAX_IMPORT_MAP_ENTRIES || self.recorded > 1 << 20 {
                    // Fail closed rather than evicting earlier resolutions.
                    self.frozen = true;
                    self.resolved.clear();
                } else {
                    self.resolved.insert(pair);
                }
            }
        }
        Ok(url)
    }

    /// Parse each map relative to its own base. Commit atomically, sharing
    /// the original per-page byte and entry budgets across registrations.
    pub fn register(&mut self, text: &str, base: &Url) -> Result<Vec<String>, String> {
        if self.frozen || text.len() > MAX_IMPORT_MAP_BYTES - self.bytes {
            return Err("document import map limit exceeded".into());
        }
        self.bytes += text.len();
        let (incoming, mut warnings) = ImportMap::parse(text, base)?;
        let mut map = self.map.clone();
        let mut merge = |dest: &mut SpecifierMap, new: SpecifierMap, scope: Option<&str>| {
            for (key, value) in new {
                if dest.iter().any(|(old, _)| old == &key)
                    || self.resolved.iter().any(|(base, name)| {
                        scope.is_none_or(|s| s == base || (s.ends_with('/') && base.starts_with(s)))
                            && (name == &key || (key.ends_with('/') && name.starts_with(&key)))
                    })
                {
                    warnings.push(format!("ignored conflicting import map rule {key:?}"));
                } else {
                    dest.push((key, value));
                }
            }
            dest.sort_by(|a, b| b.0.cmp(&a.0));
        };
        merge(&mut map.imports, incoming.imports, None);
        for (prefix, entries) in incoming.scopes {
            if let Some((_, dest)) = map.scopes.iter_mut().find(|(k, _)| k == &prefix) {
                merge(dest, entries, Some(&prefix));
            } else {
                let mut dest = Vec::new();
                merge(&mut dest, entries, Some(&prefix));
                map.scopes.push((prefix, dest));
            }
        }
        map.scopes.sort_by(|a, b| b.0.cmp(&a.0));
        let total = map.imports.len() + map.scopes.iter().map(|(_, m)| 1 + m.len()).sum::<usize>();
        if total > MAX_IMPORT_MAP_ENTRIES {
            return Err("too many document import map entries".into());
        }
        self.map = map;
        Ok(warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_uses_each_base_and_preserves_resolved_prefixes_and_null_blocks() {
        let a = Url::parse("https://a.test/path/").unwrap();
        let b = a.join("/else/").unwrap();
        let mut m = PageMap::default();
        m.register(r#"{"imports":{"blocked":null,"a":"./a"}}"#, &a)
            .unwrap();
        assert_eq!(
            m.resolve("./dir/file", &a).unwrap().path(),
            "/path/dir/file"
        );
        m.register(
            r#"{"imports":{"blocked":"./x","a":"./x","b":"./b","/path/dir/":"./"},
            "scopes":{"/path/":{"./x":"./y","/path/dir/file":"./x"}}}"#,
            &b,
        )
        .unwrap();
        assert!(m.resolve("blocked", &a).is_err());
        assert_eq!(m.resolve("a", &a).unwrap().path(), "/path/a");
        assert_eq!(m.resolve("b", &a).unwrap().path(), "/else/b");
        assert_eq!(
            m.resolve("./dir/file", &a).unwrap().path(),
            "/path/dir/file"
        );
        assert_eq!(m.resolve("/else/x", &a).unwrap().path(), "/else/y");
    }

    #[test]
    fn caps_apply_across_maps_and_never_partially_commit() {
        let base = Url::parse("https://a.test/").unwrap();
        let mut map = PageMap::default();
        map.register(r#"{"imports":{"ok":"./ok"}}"#, &base).unwrap();
        assert!(
            map.register(&" ".repeat(MAX_IMPORT_MAP_BYTES), &base)
                .is_err()
        );
        let keys = (0..MAX_IMPORT_MAP_ENTRIES)
            .map(|i| format!(r#""{i}":"./x""#))
            .collect::<Vec<_>>()
            .join(",");
        assert!(
            map.register(&format!(r#"{{"imports":{{{keys}}}}}"#), &base)
                .is_err()
        );
        assert!(map.resolve("1", &base).is_err());
        assert_eq!(map.resolve("ok", &base).unwrap().path(), "/ok");
    }
}
