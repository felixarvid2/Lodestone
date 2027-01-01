//! HTML §13.3, serializing HTML fragments. Only the HTML namespace has void
//! and raw-text elements. DOMParser documents have scripting off.

use std::fmt::{self, Write};

use boa_engine::JsString;
use lode_dom::{Document, ElementData, Namespace, NodeData, NodeId};

use crate::dom::MAX_SERIALIZED_BYTES;

mod namespaces;

/// The result as UTF-16 code units, so unpaired surrogates in character data survive
/// serialization; `bytes` counts the UTF-8 bytes of ordinary inserted strings and two bytes
/// per UTF-16 unit for side-table text, keeping the output bounded.
struct Output {
    units: Vec<u16>,
    bytes: usize,
    xml: bool,
}

impl Write for Output {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if s.len() > MAX_SERIALIZED_BYTES.saturating_sub(self.bytes) {
            return Err(fmt::Error);
        }
        self.bytes += s.len();
        self.units.extend(s.encode_utf16());
        Ok(())
    }
}

impl Output {
    fn push_unit(&mut self, unit: u16) -> fmt::Result {
        if self.bytes >= MAX_SERIALIZED_BYTES {
            return Err(fmt::Error);
        }
        self.bytes += 1;
        self.units.push(unit);
        Ok(())
    }

    /// Writes exact UTF-16 units (from the side table) without escaping.
    fn raw_units(&mut self, units: &[u16]) -> fmt::Result {
        let add = units.len().saturating_mul(2);
        if add > MAX_SERIALIZED_BYTES.saturating_sub(self.bytes) {
            return Err(fmt::Error);
        }
        self.bytes += add;
        self.units.extend_from_slice(units);
        Ok(())
    }

    /// [`Output::escape`] over UTF-16 units, preserving unpaired surrogates.
    fn escape_units(&mut self, units: &[u16], attribute: bool) -> fmt::Result {
        for &unit in units {
            let entity = match unit {
                0x26 => "&amp;",
                0xA0 if self.xml => "&#160;",
                0xA0 => "&nbsp;",
                0x22 if attribute => "&quot;",
                0x09 if self.xml && attribute => "&#x9;",
                0x0A if self.xml && attribute => "&#xA;",
                0x0D if self.xml && attribute => "&#xD;",
                0x3C => "&lt;",
                0x3E => "&gt;",
                _ => {
                    self.push_unit(unit)?;
                    continue;
                }
            };
            self.write_str(entity)?;
        }
        Ok(())
    }

    fn escape(&mut self, s: &str, attribute: bool) -> fmt::Result {
        // Reject oversized text before scanning or constructing any expanded copy.
        if s.len() > MAX_SERIALIZED_BYTES.saturating_sub(self.bytes) {
            return Err(fmt::Error);
        }
        let mut start = 0;
        for (i, c) in s.char_indices() {
            let entity = match c {
                '&' => "&amp;",
                '\u{a0}' if self.xml => "&#160;",
                '\u{a0}' => "&nbsp;",
                '"' if attribute => "&quot;",
                '\t' if self.xml && attribute => "&#x9;",
                '\n' if self.xml && attribute => "&#xA;",
                '\r' if self.xml && attribute => "&#xD;",
                '<' => "&lt;",
                '>' => "&gt;",
                _ => continue,
            };
            self.write_str(&s[start..i])?;
            self.write_str(entity)?;
            start = i + c.len_utf8();
        }
        self.write_str(&s[start..])
    }

    fn start_tag(&mut self, element: &ElementData) -> fmt::Result {
        write!(self, "<{}", element.name)?;
        if !self.xml
            && let Some(is) = &element.is
            && !element.attrs.iter().any(|a| {
                a.prefix.is_none() && a.namespace.is_none() && a.name.eq_ignore_ascii_case("is")
            })
        {
            write!(self, " is=\"")?;
            self.escape(is, true)?;
            self.write_char('"')?;
        }
        for attr in &element.attrs {
            self.write_char(' ')?;
            if let Some(prefix) = &attr.prefix {
                write!(self, "{prefix}:")?;
            }
            write!(self, "{}=\"", attr.name)?;
            self.escape(&attr.value, true)?;
            self.write_char('"')?;
        }
        self.write_char('>')
    }
}

fn void(element: &ElementData) -> bool {
    element.namespace == Namespace::Html
        && matches!(
            element.name.as_str(),
            "area"
                | "base"
                | "basefont"
                | "bgsound"
                | "br"
                | "col"
                | "embed"
                | "frame"
                | "hr"
                | "img"
                | "input"
                | "keygen"
                | "link"
                | "meta"
                | "param"
                | "source"
                | "track"
                | "wbr"
        )
}

fn raw_text(doc: &Document, id: NodeId, scripting: bool) -> bool {
    doc.node(id)
        .parent()
        .and_then(|p| doc.element(p))
        .is_some_and(|p| {
            p.namespace == Namespace::Html
                && ((scripting && p.name == "noscript")
                    || matches!(
                        p.name.as_str(),
                        "style"
                            | "script"
                            | "xmp"
                            | "iframe"
                            | "noembed"
                            | "noframes"
                            | "plaintext"
                    ))
        })
}

fn first(doc: &Document, id: NodeId) -> Option<NodeId> {
    if doc.is_html_element(id) && doc.is_element(id, "template") {
        return doc.node(doc.template_contents(id)?).first_child();
    }
    doc.first_dom_child(id)
}

/// Keep only the next sibling and pending end tags on the stack, even for
/// documents built by the host with many siblings or very deep trees. With `xml` the text is XML:
/// namespaces are declared and empty elements closed. The shadow roots `shadow` accepts are written.
pub(super) fn write_tree(
    doc: &Document,
    id: NodeId,
    outer: bool,
    scripting: bool,
    xml: bool,
    shadow: &dyn Fn(NodeId) -> bool,
) -> Result<JsString, fmt::Error> {
    enum Step<'a> {
        Node(NodeId),
        Siblings(NodeId),
        Shadow(NodeId),
        Close(&'a str, usize),
    }
    let mut out = Output {
        units: Vec::new(),
        bytes: 0,
        xml,
    };
    let mut scope = namespaces::Scope::default();
    let mut stack = Vec::new();
    if outer {
        stack.push(Step::Node(id));
    } else if !doc.element(id).is_some_and(void) {
        if let Some(child) = first(doc, id) {
            stack.push(Step::Siblings(child));
        }
        if let Some(root) = doc.shadow_root(id).filter(|&r| shadow(r)) {
            stack.push(Step::Shadow(root));
        }
    }
    while let Some(step) = stack.pop() {
        let n = match step {
            Step::Close(name, mark) => {
                scope.restore(mark);
                write!(out, "</{name}>")?;
                continue;
            }
            Step::Shadow(root) => {
                let init = doc.shadow_init(root).unwrap_or_default();
                let mode = if init.open { "open" } else { "closed" };
                write!(out, "<template shadowrootmode=\"{mode}\"")?;
                for (on, name) in [
                    (init.delegates_focus, "delegatesfocus"),
                    (init.serializable, "serializable"),
                    (init.clonable, "clonable"),
                ] {
                    if on {
                        write!(out, " shadowroot{name}=\"\"")?;
                    }
                }
                out.write_str(">")?;
                stack.push(Step::Close("template", scope.mark()));
                if let Some(child) = doc.node(root).first_child() {
                    stack.push(Step::Siblings(child));
                }
                continue;
            }
            Step::Siblings(n) => {
                if let Some(next) = doc.node(n).next_sibling() {
                    stack.push(Step::Siblings(next));
                }
                n
            }
            Step::Node(n) => n,
        };
        match doc.data(n) {
            NodeData::Element(e) => {
                let mark = scope.mark();
                if xml {
                    scope.start_tag(&mut out, doc, n, e)?
                } else {
                    out.start_tag(e)?
                }
                if void(e) {
                    scope.restore(mark);
                    continue;
                }
                stack.push(Step::Close(&e.name, mark));
                if let Some(child) = first(doc, n) {
                    stack.push(Step::Siblings(child));
                }
                if let Some(root) = doc.shadow_root(n).filter(|&r| shadow(r)) {
                    stack.push(Step::Shadow(root));
                }
            }
            NodeData::Text(s) if xml && doc.is_cdata_section(n) => {
                out.write_str("<![CDATA[")?;
                match doc.data_utf16(n) {
                    Some(units) => out.raw_units(units)?,
                    None => out.write_str(s)?,
                }
                out.write_str("]]>")?;
            }
            NodeData::Text(s) if !xml && raw_text(doc, n, scripting) => match doc.data_utf16(n) {
                Some(units) => out.raw_units(units)?,
                None => out.write_str(s)?,
            },
            NodeData::Text(s) => match doc.data_utf16(n) {
                Some(units) => out.escape_units(units, false)?,
                None => out.escape(s, false)?,
            },
            NodeData::Comment(s) => {
                out.write_str("<!--")?;
                match doc.data_utf16(n) {
                    Some(units) => out.raw_units(units)?,
                    None => out.write_str(s)?,
                }
                out.write_str("-->")?;
            }
            NodeData::ProcessingInstruction { target, data } => {
                out.write_str("<?")?;
                out.write_str(target)?;
                let units = doc.data_utf16(n);
                if xml || !data.is_empty() {
                    out.write_str(" ")?;
                    match units {
                        Some(units) => out.raw_units(units)?,
                        None => out.write_str(data)?,
                    }
                }
                out.write_str("?>")?;
            }
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } => {
                write!(out, "<!DOCTYPE {name}")?;
                if xml {
                    if !public_id.is_empty() {
                        write!(out, r#" PUBLIC "{public_id}""#)?;
                    } else if !system_id.is_empty() {
                        out.write_str(" SYSTEM")?;
                    }
                    if !system_id.is_empty() {
                        write!(out, r#" "{system_id}""#)?;
                    }
                }
                out.write_char('>')?;
            }
            NodeData::TemplateContents | NodeData::ShadowRoot(_) | NodeData::Document => {}
        }
    }
    Ok(JsString::from(out.units))
}
