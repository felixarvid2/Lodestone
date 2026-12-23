//! XMLSerializer's namespace context is the emitted subtree. Its root
//! may have inherited bindings from ancestors that aren't being written.
use super::{Document, ElementData, Namespace, NodeId, Output, Write, fmt, void};
use crate::dom::markup::xml;
use lode_dom::Attribute;
use std::collections::HashMap;

fn declaration(attr: &Attribute) -> Option<&str> {
    match attr.prefix.as_deref() {
        Some("xmlns") => Some(&attr.name),
        None if attr.name == "xmlns" => Some(""),
        _ => None,
    }
}

type Binding<'a> = (&'a str, usize);

/// Keep only live bindings and changes needed to restore them on exit.
/// A binding's index tells us whether this tag already uses the prefix.
#[derive(Default)]
pub(super) struct Scope<'a> {
    bindings: HashMap<String, Binding<'a>>,
    changes: Vec<(String, Option<Binding<'a>>)>,
    next: usize,
}

impl<'a> Scope<'a> {
    pub(super) fn mark(&self) -> usize {
        self.changes.len()
    }

    pub(super) fn restore(&mut self, mark: usize) {
        while self.changes.len() > mark {
            let (prefix, old) = self.changes.pop().unwrap();
            if let Some(binding) = old {
                self.bindings.insert(prefix, binding);
            } else {
                self.bindings.remove(&prefix);
            }
        }
    }

    fn bind(&mut self, prefix: &str, uri: &'a str) {
        let old = self.bindings.insert(prefix.to_owned(), (uri, self.mark()));
        self.changes.push((prefix.to_owned(), old));
    }

    fn uri(&self, prefix: &str) -> &str {
        match prefix {
            "xml" => xml::XML,
            _ => self.bindings.get(prefix).map_or("", |v| v.0),
        }
    }

    fn declare(&mut self, out: &mut Output, prefix: &str, uri: &'a str) -> fmt::Result {
        out.write_str(" xmlns")?;
        if !prefix.is_empty() {
            write!(out, ":{prefix}")?;
        }
        out.write_str("=\"")?;
        out.escape(uri, true)?;
        out.write_char('"')?;
        self.bind(prefix, uri);
        Ok(())
    }

    pub(super) fn start_tag(
        &mut self,
        out: &mut Output,
        doc: &'a Document,
        id: NodeId,
        e: &'a ElementData,
    ) -> fmt::Result {
        let mark = self.mark();
        write!(out, "<{}", e.name)?;
        let prefix = if e.namespace == Namespace::Xml {
            e.name.split_once(':').map_or("", |p| p.0)
        } else {
            ""
        };
        let ns = xml::element_namespace(doc, id, e).unwrap_or_default();
        let conflicts = |key: &str, value: &str| key == prefix && value != ns;
        for a in &e.attrs {
            if let Some(key) = declaration(a)
                && !conflicts(key, &a.value)
            {
                self.bind(key, &a.value);
            }
        }
        // Keep the existing HTML fragment convention for an attached root.
        let html_fragment = e.namespace == Namespace::Html
            && mark == 0
            && doc
                .node(id)
                .parent()
                .is_some_and(|p| doc.is_html_element(p));
        if !html_fragment && self.uri(prefix) != ns {
            self.declare(out, prefix, ns)?;
        } else {
            // Reserve even an inherited prefix against conflicting attributes.
            self.bind(prefix, ns);
        }
        for a in &e.attrs {
            let mut generated;
            let mut p = a.prefix.as_deref();
            if let Some(key) = declaration(a) {
                if conflicts(key, &a.value) {
                    continue;
                }
            } else if let Some(uri) = xml::attribute_namespace(doc, id, e, a) {
                if uri == xml::XML {
                    p = Some("xml");
                } else {
                    // A default namespace never qualifies an attribute. Nor
                    // can we rebind a prefix already used on this element.
                    if p.is_none_or(|key| {
                        self.bindings
                            .get(key)
                            .is_some_and(|&(v, slot)| slot >= mark && v != uri)
                    }) {
                        loop {
                            self.next += 1;
                            generated = format!("ns{}", self.next);
                            if !self.bindings.contains_key(&generated) {
                                break;
                            }
                        }
                        p = Some(&generated);
                    }
                    if let Some(key) = p {
                        if self.uri(key) != uri {
                            self.declare(out, key, uri)?;
                        } else if self.bindings.get(key).is_none_or(|&(_, slot)| slot < mark) {
                            self.bind(key, uri);
                        }
                    }
                }
            }
            out.write_char(' ')?;
            if let Some(key) = p {
                write!(out, "{key}:")?
            }
            write!(out, "{}=\"", a.name)?;
            out.escape(&a.value, true)?;
            out.write_char('"')?;
        }
        out.write_str(if void(e) { " />" } else { ">" })
    }
}
