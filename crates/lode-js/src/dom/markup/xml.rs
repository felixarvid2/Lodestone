//! Inert XML documents. No DTDs or resolvers, no HTML parser fallback.
use crate::dom::{
    self, MAX_ATTR_NAME_BYTES, illegal, this_document, this_element, this_wrapper, tree, type_error,
};
use boa_engine::{Context, JsResult, JsString, JsValue};
use lode_dom::{Attribute, Document, Namespace, NodeData, NodeId};

fn build(s: &str) -> Option<Document> {
    let opt = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 4096,
        ..Default::default()
    };
    let xml = roxmltree::Document::parse_with_options(s, opt).ok()?;
    let mut doc = Document::new();
    let mut parents = vec![(xml.root(), doc.root())];
    for node in xml.descendants().skip(1) {
        let parent = node.parent()?;
        while parents.last()?.0 != parent {
            parents.pop();
        }
        let p = parents.last()?.1;
        let id = if node.is_element() {
            if parents.len() > 128 {
                return None;
            }
            let name = s
                .get(node.range().start + 1..)?
                .split([' ', '\n', '\t', '\r', '/', '>'])
                .next()?;
            let mut attrs = Vec::new();
            for ns in node.namespaces() {
                if node
                    .parent_element()
                    .and_then(|n| n.lookup_namespace_uri(ns.name()))
                    == Some(ns.uri())
                {
                    continue;
                }
                attrs.push(match ns.name() {
                    Some(prefix) => Attribute::adjusted(Some("xmlns"), prefix, ns.uri()),
                    None => Attribute::new("xmlns", ns.uri()),
                });
            }
            if attrs.len() + node.attributes().len() > 128 || name.len() > MAX_ATTR_NAME_BYTES {
                return None;
            }
            for a in node.attributes() {
                let q = s.get(a.range_qname())?;
                if q.len() > MAX_ATTR_NAME_BYTES {
                    return None;
                }
                attrs.push(Attribute::adjusted(
                    q.split_once(':').map(|x| x.0),
                    a.name(),
                    a.value(),
                ));
            }
            let id = doc.create_element_in(name, Namespace::Xml, attrs);
            parents.push((node, id));
            id
        } else if node.is_text() {
            doc.create_text(node.text()?)
        } else if node.is_comment() {
            doc.create_comment(node.text()?)
        } else if let Some(pi) = node.pi() {
            doc.create_processing_instruction(pi.target, pi.value.unwrap_or(""))
        } else {
            continue;
        };
        doc.append_child(p, id).ok()?;
    }
    Some(doc)
}
pub(super) fn parse(ctx: &mut Context, s: &str, mime: &str) -> JsResult<JsValue> {
    let mime = [
        "application/xml",
        "text/xml",
        "application/xhtml+xml",
        "image/svg+xml",
    ]
    .into_iter()
    .find(|&m| m == mime)
    .ok_or_else(|| type_error("Unsupported document type"))?;
    let doc = build(s).unwrap_or_else(|| {
        let mut d = Document::new();
        let n = d.create_element_in(
            "parsererror",
            Namespace::Xml,
            vec![Attribute::new(
                "xmlns",
                "http://www.mozilla.org/newlayout/xml/parsererror.xml",
            )],
        );
        let _ = d.append_child(d.root(), n);
        d.append_text(n, "Invalid XML or XML budget exceeded");
        d
    });
    super::parser::create_document(ctx, doc, Some(mime))
}
fn resolve(doc: &Document, id: NodeId, prefix: &str) -> Option<String> {
    if prefix == "xml" {
        return Some("http://www.w3.org/XML/1998/namespace".into());
    }
    if prefix == "xmlns" {
        return Some("http://www.w3.org/2000/xmlns/".into());
    }
    let key = if prefix.is_empty() {
        "xmlns".into()
    } else {
        format!("xmlns:{prefix}")
    };
    let mut n = Some(id);
    while let Some(node) = n {
        if let Some(v) = doc.element(node).and_then(|e| e.attr(&key)) {
            return (!v.is_empty()).then(|| v.into());
        }
        n = doc.node(node).parent();
    }
    None
}
fn op(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let text = |i: usize| {
        a.get(i)
            .and_then(JsValue::as_string)
            .map(|s| s.to_std_string_escaped())
            .unwrap_or_default()
    };
    let action = text(0);
    if action == "new" {
        return super::parser::create_document(ctx, Document::new(), Some("application/xml"));
    }
    let item = a.get(1).ok_or_else(illegal)?;
    if action == "create" {
        let (_, shared) = this_document(item)?;
        let ns = text(2);
        let name = text(3);
        let prefix = name.split_once(':').map(|v| v.0);
        if name.len() > MAX_ATTR_NAME_BYTES
            || ns.len() > 4096
            || name.split(':').count() > 2
            || name.split(':').any(|s| {
                s.is_empty()
                    || s.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-')
                    || !s.chars().all(|c| c.is_alphanumeric() || "_.-".contains(c))
            })
        {
            return Err(shared.exc("InvalidCharacterError", "Invalid XML name"));
        }
        if prefix.is_some() && ns.is_empty()
            || prefix == Some("xml") && ns != "http://www.w3.org/XML/1998/namespace"
            || (prefix == Some("xmlns") || name == "xmlns")
                != (ns == "http://www.w3.org/2000/xmlns/")
        {
            return Err(shared.exc("NamespaceError", "Invalid XML namespace"));
        }
        return tree::create(&shared, |doc| {
            if ns == "http://www.w3.org/2000/svg" && shared.xml.get().is_none() && prefix.is_none()
            {
                return doc.create_element_in(&name, Namespace::Svg, vec![]);
            }
            let attrs = if ns.is_empty() {
                vec![]
            } else {
                vec![match prefix {
                    Some(p) => Attribute::adjusted(Some("xmlns"), p, ns),
                    None => Attribute::new("xmlns", ns),
                }]
            };
            doc.create_element_in(&name, Namespace::Xml, attrs)
        });
    }
    let (id, shared) = this_wrapper(item)?;
    let doc = shared.doc()?;
    if doc.get(id).is_none() {
        return Err(shared.stale());
    }
    if action == "serialize" {
        let outer = !matches!(
            doc.data(id),
            NodeData::Document | NodeData::TemplateContents
        );
        let xml = shared.xml.get().is_some() || doc.namespace(id) == Namespace::Xml;
        let v = super::serialize::serialize(&doc, id, outer, shared.scripting())
            .map_err(|_| shared.exc("QuotaExceededError", "Serialization too large"))?;
        let v = if xml {
            v.replace("&nbsp;", "&#160;")
        } else {
            v
        };
        return Ok(JsString::from(v).into());
    }
    if action == "mime" {
        return Ok(JsString::from(shared.xml.get().unwrap_or("text/html")).into());
    }
    this_element(item)?;
    let e = doc.element(id).ok_or_else(illegal)?;
    let prefix = e.name.split_once(':').map(|p| p.0).unwrap_or("");
    let ns = if action == "lookup" {
        resolve(&doc, id, &text(2))
    } else {
        match e.namespace {
            Namespace::Html => Some("http://www.w3.org/1999/xhtml".into()),
            Namespace::Svg => Some("http://www.w3.org/2000/svg".into()),
            Namespace::MathMl => Some("http://www.w3.org/1998/Math/MathML".into()),
            Namespace::Xml => resolve(&doc, id, prefix),
        }
    };
    Ok(dom::string_or_null(ns))
}
pub(in crate::dom) fn install(ctx: &mut Context) -> JsResult<()> {
    dom::platform::factory(ctx, include_str!("xml.js"), &[op])?;
    Ok(())
}
