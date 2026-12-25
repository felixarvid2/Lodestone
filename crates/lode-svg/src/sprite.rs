//! Elements of an SVG file that a `<use>` in a document shows (`<use href="icons.svg#menu">`).
//! They go into the snapshot of the inline `<svg>` (see [`crate::inline`]), so their ids get a
//! prefix there. As in browsers the sheets of the file apply to them, and those of the document do
//! not: the matching rules are written into their `style`.
use crate::inline::{COMPUTED, escape, name};
use crate::style::{Rule, Style, rules};
use crate::{MAX_DEPTH, MAX_INPUT, MAX_STYLE_WORK, MAX_XML_NODES, N, svg, without_doctype};
use roxmltree::{Document, ParsingOptions};
use std::collections::{HashMap, HashSet};

/// An element of a file with what it refers to there, as text for a snapshot.
#[derive(Debug, PartialEq)]
pub struct Part {
    /// The id that the element has in `xml`.
    pub id: String,
    pub xml: String,
}

/// The elements of the file `bytes` with these ids (for an empty one its root), each `None` when
/// the file does not have it. `prefix` goes before every id. What they have together is taken
/// from `budget`, in bytes; what does not fit is `None`.
pub fn parts(bytes: &[u8], prefix: &str, ids: &[&str], budget: &mut usize) -> Vec<Option<Part>> {
    taken(bytes, prefix, ids, budget).unwrap_or_else(|| ids.iter().map(|_| None).collect())
}

fn taken(
    bytes: &[u8],
    prefix: &str,
    ids: &[&str],
    budget: &mut usize,
) -> Option<Vec<Option<Part>>> {
    if bytes.len() as u64 > MAX_INPUT {
        return None;
    }
    let text = without_doctype(std::str::from_utf8(bytes).ok()?)?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
        ..Default::default()
    };
    let doc = Document::parse_with_options(&text, options).ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("svg") || !svg(root) {
        return None;
    }
    let mut by_id = HashMap::new();
    for n in root.descendants() {
        if let Some(id) = n.attribute("id").filter(|s| s.len() <= 1024) {
            by_id.entry(id).or_insert(n);
        }
    }
    let file = File {
        by_id,
        rules: rules(root, None)?,
        prefix,
    };
    let one = |id: &&str| {
        let target = match *id {
            "" => root,
            id => *file.by_id.get(id)?,
        };
        let mut writer = Writer {
            file: &file,
            xml: String::new(),
            left: *budget,
            work: MAX_STYLE_WORK,
            there: HashSet::new(),
            wanted: Vec::new(),
        };
        writer.part(target, id)?;
        *budget = writer.left;
        Some(Part {
            id: format!("{prefix}{id}"),
            xml: writer.xml,
        })
    };
    Some(ids.iter().map(one).collect())
}

struct File<'a> {
    by_id: HashMap<&'a str, N<'a>>,
    rules: Vec<Rule<'a>>,
    prefix: &'a str,
}

struct Writer<'f, 'a> {
    file: &'f File<'a>,
    xml: String,
    /// The bytes it can still get, and what matching rules can still take.
    left: usize,
    work: usize,
    /// The ids that are in it, and those that something in it refers to.
    there: HashSet<&'a str>,
    wanted: Vec<&'a str>,
}

impl<'a> Writer<'_, 'a> {
    /// The element, and after it what it refers to.
    fn part(&mut self, target: N<'a>, id: &str) -> Option<()> {
        self.element(target, Some(id), 0)?;
        while let Some(id) = self.wanted.pop() {
            if !self.there.contains(id)
                && let Some(n) = self.file.by_id.get(id)
            {
                self.element(*n, None, 0)?;
            }
        }
        Some(())
    }

    fn push(&mut self, s: &str) -> Option<()> {
        self.left = self.left.checked_sub(s.len())?;
        self.xml.push_str(s);
        Some(())
    }

    fn attribute(&mut self, name: &str, value: &str) -> Option<()> {
        self.push(" ")?;
        self.push(name)?;
        self.push("=\"")?;
        escape(&mut self.xml, &mut self.left, value)?;
        self.push("\"")
    }

    /// `id` is the one the target of the `<use>` gets.
    fn element(&mut self, n: N<'a>, id: Option<&str>, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let tag = n.tag_name().name();
        if !svg(n) || !name(tag) || matches!(tag, "script" | "foreignObject" | "style") {
            return Some(());
        }
        self.push("<")?;
        self.push(tag)?;
        let own = n.attribute("id").inspect(|id| {
            self.there.insert(id);
        });
        if let Some(id) = id.or(own) {
            self.attribute("id", &format!("{}{id}", self.file.prefix))?;
        }
        let css = Style::declared(n, &self.file.rules, &mut self.work)?;
        if !css.is_empty() {
            for id in links(&css) {
                self.want(id);
            }
            self.attribute("style", &prefixed(&css, self.file.prefix))?;
        }
        let mut linked = false;
        for a in n.attributes() {
            let key = a.name();
            if key == "href" && !linked {
                // To another file there is no way from here.
                if let Some(id) = a.value().trim().strip_prefix('#') {
                    linked = true;
                    self.want(id);
                    self.attribute("href", &format!("#{}{id}", self.file.prefix))?;
                }
            } else if a.namespace().is_none()
                && name(key)
                && !matches!(key, "id" | "style" | "class" | COMPUTED)
            {
                for id in links(a.value()) {
                    self.want(id);
                }
                self.attribute(key, &prefixed(a.value(), self.file.prefix))?;
            }
        }
        self.push(">")?;
        for c in n.children() {
            if c.is_element() {
                self.element(c, None, depth + 1)?;
            } else if let Some(text) = c.text().filter(|_| c.is_text()) {
                escape(&mut self.xml, &mut self.left, text)?;
            }
        }
        self.push("</")?;
        self.push(tag)?;
        self.push(">")
    }

    fn want(&mut self, id: &str) {
        if let Some((id, _)) = self.file.by_id.get_key_value(id)
            && !self.there.contains(id)
        {
            self.wanted.push(id);
        }
    }
}

/// Where in `v` the ids of `url(#id)` start and end.
fn spans(v: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let start = at + v[at..].find("url(")? + 4;
            let end = start + v[start..].find(')')?;
            at = end;
            let inner = v[start..end].trim().trim_matches(['\'', '"']);
            if let Some(id) = inner.strip_prefix('#').filter(|id| !id.is_empty()) {
                let from = id.as_ptr() as usize - v.as_ptr() as usize;
                return Some((from, from + id.len()));
            }
        }
    })
}

fn links(v: &str) -> impl Iterator<Item = &str> {
    spans(v).map(|(a, b)| &v[a..b])
}

/// `v` with `prefix` before the ids in it.
fn prefixed(v: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut from = 0;
    for (start, _) in spans(v) {
        out.push_str(&v[from..start]);
        out.push_str(prefix);
        from = start;
    }
    out.push_str(&v[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(file: &str, id: &str) -> Option<String> {
        let found = parts(file.as_bytes(), "p-", &[id], &mut 65536);
        found.into_iter().next().flatten().map(|p| p.xml)
    }

    #[test]
    fn an_element_comes_with_what_it_refers_to() {
        let file = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
            <style>.k{fill:url(#g)}</style><linearGradient id="g" xlink:href="#h"/>
            <linearGradient id="h"/><circle id="other"/>
            <symbol id="a" viewBox="0 0 1 1" lode-computed="x"><path class="k" style="stroke:red" mask="url('#m')"/>
            <script>1</script><use href="b.svg#z"/></symbol></svg>"##;
        let xml = part(file, "a").unwrap();
        assert!(
            xml.starts_with(r#"<symbol id="p-a" viewBox="0 0 1 1">"#),
            "{xml}"
        );
        assert!(
            xml.contains(r#"<path style="fill:url(#p-g);stroke:red" mask="url('#p-m')">"#),
            "{xml}"
        );
        assert!(
            xml.contains(r##"<linearGradient id="p-g" href="#p-h">"##),
            "{xml}"
        );
        assert!(xml.contains(r#"<linearGradient id="p-h">"#), "{xml}");
        for gone in ["script", "circle", "b.svg", "computed"] {
            assert!(!xml.contains(gone), "{gone}: {xml}");
        }
        assert_eq!(part(file, "nothing"), None);
        assert!(part(file, "").unwrap().starts_with(r#"<svg id="p-""#));
    }

    #[test]
    fn a_circle_of_references_ends_and_the_budget_holds() {
        let file = r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#b"/></g>
            <g id="b"><use href="#a"/></g></svg>"##;
        let xml = part(file, "a").unwrap();
        assert_eq!(xml.matches("<g ").count(), 2, "{xml}");
        let mut budget = 100;
        let both = parts(file.as_bytes(), "p-", &["a", "b"], &mut budget);
        assert!(both[0].is_some() && both[1].is_none(), "{both:?}");
        assert_eq!(parts(b"no svg", "p-", &["a"], &mut 100), [None]);
    }
}
