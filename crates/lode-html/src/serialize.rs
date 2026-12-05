//! The html5lib-tests tree dump format.

use lode_dom::{Document, Namespace, NodeData, NodeId};
use std::fmt::Write;

/// Serializes `doc` the way the html5lib tree-construction tests expect:
/// one `| ` line per node, two spaces of indentation per depth, attributes
/// sorted by qualified name on their own lines. A foreign element is written
/// with its namespace (`<svg svg>`, `<math math>`); a namespaced attribute is
/// written as `prefix name` (`xlink href="..."`). There is no trailing
/// newline.
pub fn serialize_html5lib(doc: &Document) -> String {
    serialize_children(doc, doc.root())
}

/// Serializes a fragment as [`crate::parse_fragment`] returns it: the children
/// of the root `html` element at depth 0, in the same format as
/// [`serialize_html5lib`].
pub fn serialize_html5lib_fragment(doc: &Document) -> String {
    match doc.document_element() {
        Some(root) => serialize_children(doc, root),
        None => String::new(),
    }
}

fn serialize_children(doc: &Document, parent: NodeId) -> String {
    let mut out = String::new();
    // Explicit stack: no recursion, so a hand-built deep tree cannot overflow the call stack.
    let mut work: Vec<(NodeId, usize)> = doc
        .children(parent)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|c| (c, 0))
        .collect();
    while let Some((id, depth)) = work.pop() {
        if !out.is_empty() {
            out.push('\n');
        }
        let indent = "  ".repeat(depth);
        match doc.data(id) {
            NodeData::Document => {}
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } => {
                let _ = write!(out, "| {indent}<!DOCTYPE {name}");
                if !public_id.is_empty() || !system_id.is_empty() {
                    let _ = write!(out, " \"{public_id}\" \"{system_id}\"");
                }
                out.push('>');
            }
            NodeData::Comment(c) => {
                let _ = write!(out, "| {indent}<!-- {c} -->");
            }
            NodeData::ProcessingInstruction { target, data } => {
                let _ = write!(out, "| {indent}<?{target} {data}?>");
            }
            NodeData::TemplateContents => {
                let _ = write!(out, "| {indent}content");
            }
            NodeData::Text(t) => {
                let _ = write!(out, "| {indent}\"{t}\"");
            }
            NodeData::Element(e) => {
                let prefix = match e.namespace {
                    Namespace::Html => "",
                    Namespace::Svg => "svg ",
                    Namespace::MathMl => "math ",
                };
                let _ = write!(out, "| {indent}<{prefix}{}>", e.name);
                let mut attrs: Vec<_> = e.attrs.iter().collect();
                attrs.sort_by(|a, b| a.qualified_name().cmp(&b.qualified_name()));
                for a in attrs {
                    match &a.prefix {
                        Some(prefix) => {
                            let _ =
                                write!(out, "\n| {indent}  {prefix} {}=\"{}\"", a.name, a.value);
                        }
                        None => {
                            let _ = write!(out, "\n| {indent}  {}=\"{}\"", a.name, a.value);
                        }
                    }
                }
            }
        }
        let kids: Vec<NodeId> = doc.children(id).collect();
        for k in kids.into_iter().rev() {
            work.push((k, depth + 1));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_dom::Attribute;

    #[test]
    fn foreign_elements_print_their_namespace() {
        let mut d = Document::new();
        let html = d.create_element("html", vec![]);
        let body = d.create_element("body", vec![Attribute::new("xlink:href", "foo")]);
        let svg = d.create_element_in(Namespace::Svg, "svg", vec![]);
        let g = d.create_element_in(
            Namespace::Svg,
            "g",
            vec![
                Attribute::new_with_prefix("xml", "lang", "en"),
                Attribute::new_with_prefix("xlink", "href", "foo"),
            ],
        );
        let fo = d.create_element_in(Namespace::Svg, "foreignObject", vec![]);
        let math = d.create_element_in(Namespace::MathMl, "math", vec![]);
        let mi = d.create_element_in(Namespace::MathMl, "mi", vec![]);
        d.append_child(d.root(), html).unwrap();
        d.append_child(html, body).unwrap();
        d.append_child(body, svg).unwrap();
        d.append_child(svg, g).unwrap();
        d.append_child(g, fo).unwrap();
        d.append_child(body, math).unwrap();
        d.append_child(math, mi).unwrap();
        d.append_text(mi, "x");
        assert_eq!(
            serialize_html5lib(&d),
            "| <html>\n\
             |   <body>\n\
             |     xlink:href=\"foo\"\n\
             |     <svg svg>\n\
             |       <svg g>\n\
             |         xlink href=\"foo\"\n\
             |         xml lang=\"en\"\n\
             |         <svg foreignObject>\n\
             |     <math math>\n\
             |       <math mi>\n\
             |         \"x\""
        );
    }

    #[test]
    fn fragment_prints_a_foreign_element() {
        let mut d = Document::new();
        let root = d.create_element("html", vec![]);
        let svg = d.create_element_in(Namespace::Svg, "circle", vec![]);
        d.append_child(d.root(), root).unwrap();
        d.append_child(root, svg).unwrap();
        assert_eq!(serialize_html5lib_fragment(&d), "| <svg circle>");
    }
}
