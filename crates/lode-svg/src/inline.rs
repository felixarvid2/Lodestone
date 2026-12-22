//! Snapshot foreign content using the image renderer's grammar. No URLs are resolved.
use super::{MAX_DEPTH, MAX_ELEMENTS, MAX_INPUT};
use lode_dom::{Document, Namespace, NodeData, NodeId};

struct Writer<'a> {
    css: &'a str,
    xml: String,
    nodes: usize,
    bytes: usize,
}

impl Writer<'_> {
    fn push(&mut self, s: &str) -> Option<()> {
        self.bytes = self.bytes.checked_sub(s.len())?;
        self.xml.push_str(s);
        Some(())
    }
    fn escape(&mut self, s: &str) -> Option<()> {
        if s.len() > self.bytes {
            return None;
        }
        let mut start = 0;
        for (i, c) in s.char_indices() {
            let entity = match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                _ => continue,
            };
            self.push(&s[start..i])?;
            self.push(entity)?;
            start = i + 1;
        }
        self.push(&s[start..])
    }
    fn visit(&mut self, d: &Document, id: NodeId, depth: usize, shape: bool) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.nodes = self.nodes.checked_sub(1)?;
        match d.data(id) {
            NodeData::Text(t) => self.escape(t),
            NodeData::Element(e) if e.namespace == Namespace::Svg => {
                if matches!(e.name.as_str(), "script" | "foreignObject" | "style") {
                    return Some(());
                }
                if !name(&e.name) || e.attrs.len() > 128 {
                    return None;
                }
                self.push("<")?;
                self.push(&e.name)?;
                for a in &e.attrs {
                    if a.name == "xmlns"
                        || a.namespace.is_some()
                        || !name(&a.name)
                        || (a.name == "style" && d.inline_styles_blocked())
                    {
                        continue;
                    }
                    if let Some(prefix) = a.prefix.as_deref()
                        && (prefix != "xlink" || a.name != "href" || e.attr("href").is_some())
                    {
                        continue;
                    }
                    self.push(" ")?;
                    self.push(&a.name)?;
                    self.push("=\"")?;
                    self.escape(&a.value)?;
                    self.push("\"")?;
                }
                self.push(">")?;
                if depth == 0 && !self.css.is_empty() {
                    self.push("<style>")?;
                    self.escape(self.css)?;
                    self.push("</style>")?;
                }
                if !shape {
                    for c in d.children(id) {
                        self.visit(d, c, depth + 1, false)?;
                    }
                }
                self.push("</")?;
                self.push(&e.name)?;
                self.push(">")
            }
            _ => Some(()),
        }
    }
}

fn name(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
}

/// The page budget includes failed serialization attempts.
pub fn source(d: &Document, id: NodeId, shape: bool, budget: &mut usize) -> Option<String> {
    styled_source(d, id, shape, budget, "")
}

/// Author rules have already gone through the embedding document's sheet loader.
pub fn styled_source(
    d: &Document,
    id: NodeId,
    shape: bool,
    budget: &mut usize,
    css: &str,
) -> Option<String> {
    let bytes = (*budget).min(MAX_INPUT as usize);
    let mut w = Writer {
        css,
        xml: String::new(),
        nodes: MAX_ELEMENTS,
        bytes,
    };
    let ok = w.visit(d, id, 0, shape);
    *budget -= bytes - w.bytes;
    ok.map(|()| w.xml)
}
