//! Inert XML documents. No DTDs or resolvers, no HTML parser fallback.
use crate::dom::{
    self, MAX_ATTR_NAME_BYTES, illegal, this_document, this_element, this_wrapper, tree, type_error,
};
use boa_engine::{Context, JsResult, JsString, JsValue};
use lode_dom::{Attribute, Document, ElementData, Namespace, NodeData, NodeId};

const XHTML: &str = "http://www.w3.org/1999/xhtml";
const SVG: &str = "http://www.w3.org/2000/svg";
const MATHML: &str = "http://www.w3.org/1998/Math/MathML";

/// The namespace that the element `name` of `ns` has of its own. The elements of other namespaces,
/// those with a prefix and those in capitals that HTML names cannot have are [`Namespace::Xml`]
/// with their declarations.
fn own_namespace(ns: &str, name: &str) -> Option<Namespace> {
    if name.contains(':') {
        return None;
    }
    match ns {
        XHTML if name.contains(|c: char| c.is_ascii_uppercase()) => None,
        XHTML => Some(Namespace::Html),
        SVG => Some(Namespace::Svg),
        MATHML => Some(Namespace::MathMl),
        _ => None,
    }
}

fn build(s: &str) -> Option<Document> {
    let marked = lode_html::mark_cdata(s);
    let marker = marked.as_ref().map(|m| m.target.as_str());
    let (s, sections) = marked
        .as_ref()
        .map_or((s, 0), |m| (m.text.as_str(), m.sections));
    // Inside a CDATA section: whether its text has been met.
    let mut cdata = None;
    let opt = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: u32::try_from(2 * sections).map_or(4096, |n| n.saturating_add(4096)),
        ..Default::default()
    };
    let xml = roxmltree::Document::parse_with_options(s, opt).ok()?;
    let mut doc = Document::new();
    // One inherited URI can occur in many expanded names. Charge every
    // stored copy before allocating it, even for prefixed attributes.
    let mut namespace_bytes = dom::MAX_NAMESPACE_BYTES;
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
                if ns.uri().len() > 4096 || ns.name().is_some_and(|p| p.len() > MAX_ATTR_NAME_BYTES)
                {
                    return None;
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
                let mut attr =
                    Attribute::adjusted(q.split_once(':').map(|x| x.0), a.name(), a.value());
                if let Some(ns) = a.namespace() {
                    namespace_bytes = namespace_bytes.checked_sub(ns.len())?;
                    attr.namespace = Some(ns.into());
                }
                attrs.push(attr);
            }
            let uri = node.tag_name().namespace().unwrap_or_default();
            namespace_bytes = namespace_bytes.checked_sub(uri.len())?;
            let id = match own_namespace(uri, name) {
                Some(namespace) => doc.create_element_in(name, namespace, attrs),
                None => doc.create_xml_element(name, uri, attrs),
            };
            parents.push((node, id));
            id
        } else if node.is_text() {
            match &mut cdata {
                Some(met) => {
                    *met = true;
                    doc.create_cdata_section(node.text()?)
                }
                None => doc.create_text(node.text()?),
            }
        } else if node.is_comment() {
            doc.create_comment(node.text()?)
        } else if let Some(pi) = node.pi()
            && Some(pi.target) == marker
        {
            match cdata.take() {
                None => {
                    cdata = Some(false);
                    continue;
                }
                // An empty section has no text node of its own.
                Some(false) => doc.create_cdata_section(""),
                Some(true) => continue,
            }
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
        let n = d.create_xml_element(
            "parsererror",
            "http://www.mozilla.org/newlayout/xml/parsererror.xml",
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

/// [`parse`] for a response: `null` when the text is not well-formed. An unlisted `+xml` type
/// is a document of type `application/xml`.
pub(super) fn parse_response(ctx: &mut Context, s: &str, mime: &str) -> JsResult<JsValue> {
    if build(s).is_none() {
        return Ok(JsValue::null());
    }
    let mime = match mime {
        "text/xml" | "application/xhtml+xml" | "image/svg+xml" => mime,
        _ => "application/xml",
    };
    parse(ctx, s, mime)
}

fn resolve<'a>(doc: &'a Document, id: NodeId, prefix: &str) -> Option<&'a str> {
    if prefix == "xml" {
        return Some("http://www.w3.org/XML/1998/namespace");
    }
    if prefix == "xmlns" {
        return Some("http://www.w3.org/2000/xmlns/");
    }
    // Namespace declarations use case-sensitive prefix names. Do not go
    // through the HTML attribute lookup, which folds ASCII case.
    let mut n = Some(id);
    while let Some(node) = n {
        if let Some(e) = doc.element(node) {
            if let Some(uri) = doc.xml_namespace(node)
                && !uri.is_empty()
                && prefix == e.name.split_once(':').map_or("", |p| p.0)
            {
                return Some(uri);
            }
            if prefix.is_empty() {
                match e.namespace {
                    Namespace::Html => return Some(XHTML),
                    Namespace::Svg => return Some(SVG),
                    Namespace::MathMl => return Some(MATHML),
                    Namespace::Xml => {}
                }
            }
            if let Some(decl) = e.attrs.iter().find(|a| match &a.prefix {
                None => prefix.is_empty() && a.name == "xmlns",
                Some(p) => p == "xmlns" && a.name == prefix,
            }) {
                return (!decl.value.is_empty()).then_some(decl.value.as_str());
            }
        }
        n = doc.node(node).parent();
    }
    None
}

/// DOM namespace methods start at the document element, the receiver
/// element or the parent element of character data. A fragment and a
/// doctype have no namespace context.
fn context_element(doc: &Document, id: NodeId) -> Option<NodeId> {
    match doc.data(id) {
        NodeData::Document => doc.children(id).find(|&c| doc.element(c).is_some()),
        NodeData::Doctype { .. } | NodeData::TemplateContents | NodeData::ShadowRoot(_) => None,
        NodeData::Element(_) => Some(id),
        _ => doc.node(id).parent().filter(|&p| doc.element(p).is_some()),
    }
}

fn lookup_prefix<'a>(doc: &'a Document, id: NodeId, uri: &str) -> Option<&'a str> {
    if uri.is_empty() {
        return None;
    }
    // A qualified element may use a declaration several ancestors away.
    // Track unresolved prefixes in one walk instead of rescanning the
    // ancestry for each element. At equal depth the element wins.
    let mut pending = std::collections::HashMap::new();
    let mut best = None;
    for (depth, node) in std::iter::once(id).chain(doc.ancestors(id)).enumerate() {
        let Some(e) = doc.element(node) else { break };
        if best.is_none()
            && let Some((prefix, _)) = e.name.split_once(':')
        {
            if let Some(ns) = doc.xml_namespace(node) {
                if ns == uri {
                    best = Some((depth, prefix));
                }
            } else if matches!(prefix, "xml" | "xmlns") {
                if resolve(doc, node, prefix) == Some(uri) {
                    best = Some((depth, prefix));
                }
            } else {
                pending.entry(prefix).or_insert(depth);
            }
        }
        for a in &e.attrs {
            if a.prefix.as_deref() != Some("xmlns") {
                continue;
            }
            let prefix = a.name.as_str();
            let owner = pending.remove(prefix);
            if a.value == uri {
                let rank = owner.unwrap_or(depth);
                if best.is_none_or(|(d, _)| rank < d || (rank == d && owner.is_some())) {
                    best = Some((rank, prefix));
                }
            }
        }
        if best.is_some() && pending.is_empty() {
            break;
        }
    }
    best.map(|(_, prefix)| prefix)
}

pub(in crate::dom) fn element_namespace<'a>(
    doc: &'a Document,
    id: NodeId,
    e: &ElementData,
) -> Option<&'a str> {
    match e.namespace {
        Namespace::Html => Some(XHTML),
        Namespace::Svg => Some(SVG),
        Namespace::MathMl => Some(MATHML),
        Namespace::Xml => match doc.xml_namespace(id) {
            Some(uri) => (!uri.is_empty()).then_some(uri),
            None => resolve(doc, id, e.name.split_once(':').map_or("", |p| p.0)),
        },
    }
}

pub(in crate::dom) fn attribute_namespace<'a>(
    doc: &'a Document,
    id: NodeId,
    e: &ElementData,
    a: &'a Attribute,
) -> Option<&'a str> {
    if a.namespace.is_some() {
        return a.namespace.as_deref();
    }
    match a.prefix.as_deref() {
        None if a.name == "xmlns" && e.namespace != Namespace::Html => {
            Some("http://www.w3.org/2000/xmlns/")
        }
        None => None,
        Some("xlink") if e.namespace != Namespace::Xml => Some(XLINK),
        Some(p) => resolve(doc, id, p),
    }
}

pub(in crate::dom) const XLINK: &str = "http://www.w3.org/1999/xlink";
pub(in crate::dom) const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// The namespace rules of the DOM's "validate and extract" for a qualified name.
pub(in crate::dom) fn matching_namespace(ns: &str, prefix: Option<&str>, name: &str) -> bool {
    !(prefix.is_some() && ns.is_empty()
        || prefix == Some("xml") && ns != XML
        || (prefix == Some("xmlns") || name == "xmlns") != (ns == "http://www.w3.org/2000/xmlns/"))
}

pub(in crate::dom) fn find_attribute<'a>(
    doc: &Document,
    id: NodeId,
    e: &'a ElementData,
    ns: &str,
    local: &str,
) -> Option<&'a Attribute> {
    // Default element namespaces do not qualify unprefixed attributes.
    // Match a local name before doing any ancestor walks.
    e.attrs.iter().find(|a| {
        if a.name != local {
            return false;
        }
        match attribute_namespace(doc, id, e, a) {
            Some(uri) => uri == ns,
            None => a.is_plain() && ns.is_empty(),
        }
    })
}

pub(in crate::dom) fn construct(
    target: &JsValue,
    _: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    if target.is_undefined() {
        return Err(illegal());
    }
    super::parser::create_document(ctx, Document::new(), Some("application/xml"))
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
        // DOMImplementation.createDocument chooses the MIME type even without a root.
        let mime = match text(2).as_str() {
            XHTML => "application/xhtml+xml",
            SVG => "image/svg+xml",
            _ => "application/xml",
        };
        return super::parser::create_document(ctx, Document::new(), Some(mime));
    }
    let item = a.get(1).ok_or_else(illegal)?;
    if action == "document" {
        this_document(item)?;
        return Ok(JsValue::undefined());
    }
    if action == "element" {
        this_element(item)?;
        return Ok(JsValue::undefined());
    }
    if action == "doctype" {
        let (_, s) = this_document(item)?;
        let name = text(2);
        let public = text(3);
        let system = text(4);
        if name.is_empty()
            || name.len() > MAX_ATTR_NAME_BYTES
            || name.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-')
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || ":_.-".contains(c))
        {
            return Err(s.exc("InvalidCharacterError", "Invalid doctype name"));
        }
        if public.len() + system.len() > 16384 {
            return Err(s.exc("QuotaExceededError", "Doctype is too long"));
        }
        return tree::create(&s, |d| d.create_doctype(&name, &public, &system));
    }
    if action == "open" || action == "close" {
        let (id, s) = this_document(item)?;
        if s.xml.get().is_some() {
            return Err(s.exc("InvalidStateError", "Expected HTML document"));
        }
        if s.frame.get().is_some() {
            if action == "close" {
                s.insertion.borrow_mut().finish();
                return Ok(JsValue::undefined());
            }
            s.insertion.borrow_mut().start();
        }
        if action == "close" {
            if s.opened.replace(false) {
                s.ready.set(dom::ReadyState::Complete)
            }
            return Ok(JsValue::undefined());
        }
        let mut doc = s.doc_mut()?;
        if !(s.ready.get() == dom::ReadyState::Loading && s.scripts.borrow().current.is_some())
            && s.events.clear_for_open(&doc)
        {
            while let Some(n) = doc.node(id).first_child() {
                doc.detach(n)
            }
            s.ready.set(dom::ReadyState::Loading);
            s.opened.set(true);
        }
        return Ok(item.clone());
    }
    if action == "html" {
        let (_, shared) = this_document(item)?;
        let name = text(3);
        // The name `xmlns` is an error in this namespace.
        let html = name != "xmlns" && own_namespace(&text(2), &name) == Some(Namespace::Html);
        return Ok((html && shared.xml.get().is_none()).into());
    }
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
        if !matching_namespace(&ns, prefix, &name) {
            return Err(shared.exc("NamespaceError", "Invalid XML namespace"));
        }
        return tree::create(&shared, |doc| {
            if let Some(namespace) = own_namespace(&ns, &name) {
                return doc.create_element_in(&name, namespace, vec![]);
            }
            doc.create_xml_element(&name, &ns, vec![])
        });
    }
    let (id, shared) = this_wrapper(item)?;
    let doc = shared.doc()?;
    if doc.get(id).is_none() {
        return Err(shared.stale());
    }
    if action == "doctypeOf" {
        this_document(item)?;
        let n = doc
            .children(id)
            .find(|n| matches!(doc.data(*n), NodeData::Doctype { .. }));
        drop(doc);
        return dom::wrap_opt(&shared, n);
    }
    if let NodeData::Doctype {
        name,
        public_id,
        system_id,
    } = doc.data(id)
    {
        match action.as_str() {
            "name" => return Ok(JsString::from(name.as_str()).into()),
            "publicId" => return Ok(JsString::from(public_id.as_str()).into()),
            "systemId" => return Ok(JsString::from(system_id.as_str()).into()),
            _ => {}
        }
    }
    if action == "serialize" {
        let outer = !matches!(
            doc.data(id),
            NodeData::Document | NodeData::TemplateContents | NodeData::ShadowRoot(_)
        );
        let v = super::serialize::write_tree(&doc, id, outer, shared.scripting(), true, &|_| false)
            .map_err(|_| shared.exc("QuotaExceededError", "Serialization too large"))?;
        return Ok(JsString::from(v).into());
    }
    if action == "mime" {
        this_document(item)?;
        return Ok(JsString::from(shared.xml.get().unwrap_or("text/html")).into());
    }
    if matches!(
        action.as_str(),
        "lookup" | "lookupPrefix" | "defaultNamespace"
    ) {
        let value = text(2);
        let element = context_element(&doc, id);
        if action == "defaultNamespace" {
            let ns = element.and_then(|el| resolve(&doc, el, ""));
            return Ok((ns.unwrap_or_default() == value).into());
        }
        let result = element.and_then(|el| {
            if action == "lookupPrefix" {
                lookup_prefix(&doc, el, &value)
            } else {
                resolve(&doc, el, &value)
            }
        });
        return Ok(result.map_or(JsValue::null(), |s| JsString::from(s).into()));
    }
    this_element(item)?;
    let e = doc.element(id).ok_or_else(illegal)?;
    let prefix = e.name.split_once(':').map(|p| p.0).unwrap_or("");
    if action == "prefix" {
        return Ok(dom::string_or_null(
            (e.namespace == Namespace::Xml && !prefix.is_empty()).then(|| prefix.to_owned()),
        ));
    }
    if matches!(
        action.as_str(),
        "attribute" | "hasAttribute" | "removeAttribute"
    ) {
        let attr = find_attribute(&doc, id, e, &text(2), &text(3));
        if action == "removeAttribute" {
            if let Some(name) = attr.map(Attribute::qualified_name) {
                drop(doc);
                dom::node::remove_named_attribute(&shared, id, &name)?;
            }
            return Ok(JsValue::undefined());
        }
        if action == "hasAttribute" {
            return Ok(attr.is_some().into());
        }
        return Ok(dom::string_or_null(attr.map(|a| a.value.clone())));
    }
    let ns = element_namespace(&doc, id, e);
    Ok(ns.map_or(JsValue::null(), |s| JsString::from(s).into()))
}
pub(in crate::dom) static BINDING: dom::lazy::Binding = dom::lazy::Binding {
    source: include_str!("xml.js"),
    hooks: &[op, super::parser::parse_document],
};

pub(in crate::dom) fn install(
    ctx: &mut Context,
    lazy: &dom::lazy::Lazy,
    p: &dom::Protos,
) -> JsResult<()> {
    use dom::lazy::{self, ENUMERABLE, HIDDEN, METHOD, PERMANENT, READ_ONLY};
    let global = ctx.global_object();
    let constructor = global
        .get(boa_engine::js_string!("Document"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    let doc = &p.document;
    let element = &p.element;
    let ops = lazy::capture(ctx, include_str!("xml_capture.js"))?;
    lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&constructor, "parseHTMLUnsafe", METHOD),
            (&global, "XMLSerializer", HIDDEN),
            (doc, "charset", ENUMERABLE | READ_ONLY),
            (doc, "inputEncoding", ENUMERABLE | READ_ONLY),
            (doc, "documentURI", ENUMERABLE | READ_ONLY),
            (doc, "dir", ENUMERABLE),
            (&p.doctype, "name", READ_ONLY),
            (&p.doctype, "publicId", READ_ONLY),
            (&p.doctype, "systemId", READ_ONLY),
            (doc, "doctype", READ_ONLY),
            (doc, "open", METHOD),
            (doc, "close", METHOD),
            (&global, "DOMImplementation", HIDDEN),
            (doc, "implementation", PERMANENT),
            (doc, "contentType", PERMANENT),
            (doc, "createElementNS", METHOD),
            (element, "namespaceURI", PERMANENT),
            (element, "prefix", PERMANENT),
            (&p.node, "lookupNamespaceURI", METHOD),
            (&p.node, "lookupPrefix", METHOD),
            (&p.node, "isDefaultNamespace", METHOD),
            (element, "hasAttributeNS", METHOD),
            (element, "getAttributeNS", METHOD),
            (element, "removeAttributeNS", METHOD),
        ],
        Some(ops),
    )?;
    Ok(())
}
