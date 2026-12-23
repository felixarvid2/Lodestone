//! HTML §13.3, serializing HTML fragments. Only the HTML namespace has void
//! and raw-text elements. DOMParser documents have scripting off.

use std::fmt::{self, Write};

use lode_dom::{Document, ElementData, Namespace, NodeData, NodeId};

use super::MAX_FRAGMENT_BYTES;

struct Output(String, bool);

impl Write for Output {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if s.len() > MAX_FRAGMENT_BYTES - self.0.len() {
            return Err(fmt::Error);
        }
        self.0.push_str(s);
        Ok(())
    }
}

impl Output {
    fn escape(&mut self, s: &str, attribute: bool) -> fmt::Result {
        // Reject oversized text before scanning or constructing any expanded copy.
        if s.len() > MAX_FRAGMENT_BYTES - self.0.len() {
            return Err(fmt::Error);
        }
        let mut start = 0;
        for (i, c) in s.char_indices() {
            let entity = match c {
                '&' => "&amp;",
                '\u{a0}' if self.1 => "&#160;",
                '\u{a0}' => "&nbsp;",
                '"' if attribute => "&quot;",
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

    fn start_tag(&mut self, element: &ElementData, declare: bool) -> fmt::Result {
        write!(self, "<{}", element.name)?;
        if declare && element.attr("xmlns").is_none() {
            let ns = match element.namespace {
                Namespace::Html => "http://www.w3.org/1999/xhtml",
                Namespace::Svg => "http://www.w3.org/2000/svg",
                Namespace::MathMl => "http://www.w3.org/1998/Math/MathML",
                _ => "",
            };
            if !ns.is_empty() {
                write!(self, " xmlns=\"{ns}\"")?
            }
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
        if self.1 && void(element) {
            self.write_str(" /")?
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
/// documents built by the host with many siblings or very deep trees.
pub(super) fn serialize(
    doc: &Document,
    id: NodeId,
    outer: bool,
    scripting: bool,
) -> Result<String, fmt::Error> {
    write_tree(doc, id, outer, scripting, false, &|_| false)
}

pub(super) fn write_tree(
    doc: &Document,
    id: NodeId,
    outer: bool,
    scripting: bool,
    xml: bool,
    shadow: &dyn Fn(NodeId) -> bool,
) -> Result<String, fmt::Error> {
    enum Step<'a> {
        Node(NodeId),
        Siblings(NodeId),
        Shadow(NodeId),
        Close(&'a str),
    }
    let mut out = Output(String::new(), xml);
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
            Step::Close(name) => {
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
                stack.push(Step::Close("template"));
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
                let declare = xml
                    && doc
                        .node(n)
                        .parent()
                        .is_none_or(|p| doc.element(p).is_none_or(|a| a.namespace != e.namespace));
                out.start_tag(e, declare)?;
                if void(e) {
                    continue;
                }
                stack.push(Step::Close(&e.name));
                if let Some(child) = first(doc, n) {
                    stack.push(Step::Siblings(child));
                }
                if let Some(root) = doc.shadow_root(n).filter(|&r| shadow(r)) {
                    stack.push(Step::Shadow(root));
                }
            }
            NodeData::Text(s) if !xml && raw_text(doc, n, scripting) => out.write_str(s)?,
            NodeData::Text(s) => out.escape(s, false)?,
            NodeData::Comment(s) => write!(out, "<!--{s}-->")?,
            NodeData::ProcessingInstruction { target, data } => {
                write!(out, "<?{target}")?;
                if !data.is_empty() {
                    write!(out, " {data}")?;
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
    Ok(out.0)
}
