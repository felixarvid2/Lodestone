//! XHTML documents: parsing as XML (`application/xhtml+xml`, `.xht`, `.xhtml`).
//!
//! The XML syntax is parsed by `roxmltree` (MIT/Apache-2.0, `forbid(unsafe_code)`; no entity
//! resolver is installed, so no external DTD or entity is ever fetched), and the result is
//! converted into the same [`Document`] shape the HTML parser builds: elements in the XHTML
//! namespace are HTML-namespace elements (so `style`, `link`, `img`, forms, tables and the rest
//! behave as in HTML), SVG and MathML elements get their namespaces, and an element in any other
//! namespace (or none) is an unknown element: an HTML-namespace element whose name is
//! `{namespace-uri}local-name`, which no selector and no HTML behaviour matches. XML names are
//! case-sensitive, so an XHTML element with an upper-case letter in its name is unknown too.
//!
//! # Supported
//! * CDATA sections (text nodes marked as such, see [`mark_cdata`]), the five predefined entities, numeric character references,
//!   internal DTD entities (with `roxmltree`'s loop and expansion limits), attributes with
//!   prefixes (`xml:lang`, `xlink:href`), `template` contents, a DOCTYPE node.
//! * Comments and processing instructions are kept as DOM nodes (a processing instruction keeps
//!   its target and the data after the target). An `xml-stylesheet` instruction before the root
//!   element is applied as a style sheet by the loader (`lodestone`); see [`parse_xhtml`].
//! * The named references of the HTML entity table (`&nbsp;`, `&copy;` ...) when the document has
//!   an XHTML DOCTYPE or none, standing in for the XHTML DTD's entity files (which are never
//!   fetched). In any other document an undeclared reference is a well-formedness error.
//! * Encoding: a BOM (or a leading `<` in 16-bit form), the HTTP charset of the transport
//!   ([`decode_xml_with_encoding_hint`]), the `encoding` pseudo-attribute of the XML
//!   declaration, UTF-8 by default ([`decode_xml`]); a `<meta charset>` is not consulted.
//! * Well-formedness errors are returned as [`XmlError`] (message, line, column); the caller
//!   shows an error page, never a partially built document.
//!
//! # Not supported
//! * Processing instructions have no effect in this crate: `xml-stylesheet` is read by the
//!   loader (`lodestone`), only before the root element; the old `xml:stylesheet` target and any
//!   other target do nothing, and no XSLT is applied.
//! * The tree is not corrected as the HTML tree builder does (no implied `head`, `body` or
//!   `tbody`), as in browsers.
//! * After a named reference was rewritten, the column of a later error on the same line is
//!   counted in the rewritten text, so it can be off by the length difference.
//!
//! # Limits
//! At most [`MAX_XML_NODES`] nodes and [`MAX_XML_DEPTH`] levels of element nesting (an error
//! beyond); entity expansion is limited by `roxmltree` (depth 10, 255 references per reference);
//! the rewrite of named references grows the text at most four-fold. The conversion is
//! iterative, so depth never costs stack.

use crate::encoding::{self, Encoding};
use crate::{ParseOutput, entities};
use lode_dom::{Attribute, Document, Namespace, NodeId};
use std::fmt;

/// The most nodes (elements, text, comments) an XML document may have.
pub const MAX_XML_NODES: u32 = 1_000_000;
/// The deepest element nesting accepted (the HTML parser's open-element cap).
pub const MAX_XML_DEPTH: usize = crate::MAX_OPEN_ELEMENTS;

const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const MATHML_NS: &str = "http://www.w3.org/1998/Math/MathML";

/// A well-formedness (or limit) error, with the 1-based position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlError {
    pub message: String,
    pub line: u32,
    pub column: u32,
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (line {}, column {})",
            self.message, self.line, self.column
        )
    }
}

impl std::error::Error for XmlError {}

impl XmlError {
    fn of(e: &roxmltree::Error) -> Self {
        let pos = e.pos();
        let message = e.to_string().replace(&format!(" at {pos}"), "");
        XmlError {
            message: message.trim().to_string(),
            line: pos.row,
            column: pos.col,
        }
    }
}

/// Decodes the bytes of an XML document: a BOM (UTF-8, UTF-16), else UTF-16 detected from a
/// leading `<` in 16-bit form, else the `encoding` pseudo-attribute of the XML declaration (a
/// label of a supported encoding; an unknown label is ignored), else UTF-8. Never fails:
/// malformed input becomes U+FFFD.
pub fn decode_xml(bytes: &[u8]) -> (String, Encoding) {
    decode_xml_with_encoding_hint(bytes, None)
}

/// Like [`decode_xml`], with the encoding the transport names (the `charset` parameter of an
/// HTTP `Content-Type`): a BOM or a leading `<` in 16-bit form, then `hint`, then the XML
/// declaration, then UTF-8.
pub fn decode_xml_with_encoding_hint(bytes: &[u8], hint: Option<Encoding>) -> (String, Encoding) {
    let (bom, len) = match bytes {
        [0xEF, 0xBB, 0xBF, ..] => (Some(Encoding::Utf8), 3),
        [0xFF, 0xFE, ..] => (Some(Encoding::Utf16Le), 2),
        [0xFE, 0xFF, ..] => (Some(Encoding::Utf16Be), 2),
        [b'<', 0, ..] => (Some(Encoding::Utf16Le), 0),
        [0, b'<', ..] => (Some(Encoding::Utf16Be), 0),
        _ => (None, 0),
    };
    let encoding = bom
        .or(hint)
        .unwrap_or_else(|| declared_encoding(bytes).unwrap_or(Encoding::Utf8));
    (encoding::decode_as(&bytes[len..], encoding), encoding)
}

/// The `encoding` of a leading XML declaration.
pub(super) fn declared_encoding(bytes: &[u8]) -> Option<Encoding> {
    let head = &bytes[..bytes.len().min(1024)];
    let rest = head.strip_prefix(b"<?xml")?;
    let end = rest.windows(2).position(|w| w == b"?>")?;
    let mut decl = &rest[..end];
    // Walk complete pseudo-attributes. A stylesheet PI, a suffix in an
    // unrelated name or the inside of a quoted value is not a declaration.
    while !decl.is_empty() {
        if !decl[0].is_ascii_whitespace() {
            return None;
        }
        decl = decl.trim_ascii_start();
        let eq = decl.iter().position(|&b| b == b'=')?;
        let key = decl[..eq].trim_ascii_end();
        let value = decl[eq + 1..].trim_ascii_start();
        let (&quote, tail) = value.split_first()?;
        if !matches!(quote, b'"' | b'\'') {
            return None;
        }
        let close = tail.iter().position(|&b| b == quote)?;
        if key == b"encoding" {
            let enc = Encoding::from_label(std::str::from_utf8(&tail[..close]).ok()?)?;
            // This branch is reached only for ASCII-compatible input.
            return Some(match enc {
                Encoding::Utf16Le | Encoding::Utf16Be => Encoding::Utf8,
                e => e,
            });
        }
        decl = &tail[close + 1..];
    }
    None
}

/// Whether `text` is a well-formed XML document whose root element is `html` in the XHTML
/// namespace (the test for rendering `application/xml` and `text/xml` as XHTML).
pub fn is_xhtml_document(text: &str) -> bool {
    with_tree(text, |tree| {
        let root = tree.root_element();
        Ok(root.tag_name().namespace() == Some(XHTML_NS) && root.tag_name().name() == "html")
    })
    .unwrap_or(false)
}

/// Parses an XHTML document. See the module docs. On a well-formedness error nothing is built.
pub fn parse_xhtml(input: &str) -> Result<ParseOutput, XmlError> {
    let doctype = doctype_of(input);
    let parse = |text: &str, marker: Option<&str>| {
        with_tree(text, |tree| build(tree, doctype.as_ref(), marker))
    };
    // Should the marked text not parse, the document as written gives the error (or, at the
    // node limit, the tree without its CDATA sections apart).
    mark_cdata(input)
        .and_then(|m| parse(&m.text, Some(&m.target)).ok())
        .map_or_else(|| parse(input, None), Ok)
        .map(|document| ParseOutput {
            document,
            errors: Vec::new(),
        })
}

/// A document's text with a processing instruction before and after every CDATA section.
#[derive(Debug)]
pub struct MarkedCdata {
    pub text: String,
    /// The target of those instructions, which the document itself does not use.
    pub target: String,
    /// How many sections there are.
    pub sections: usize,
}

/// `roxmltree` gives a CDATA section and the text around it as one text node, while the DOM keeps
/// them apart. An instruction at each end of a section separates them; the converter of the tree
/// reads the instructions of [`MarkedCdata::target`] as those ends. `None` without a section.
pub fn mark_cdata(input: &str) -> Option<MarkedCdata> {
    const OPEN: &str = "<![CDATA[";
    if !input.contains(OPEN) {
        return None;
    }
    // One of a few names: a document that uses them all keeps its sections as plain text.
    let target = (0..16)
        .map(|n| format!("lode-cdata-{n}-"))
        .find(|name| !input.contains(name))?;
    let marker = format!("<?{target}?>");
    let b = input.as_bytes();
    // The position after the next `end` at or after `from`.
    let after = |from: usize, end: &str| input[from..].find(end).map(|at| from + at + end.len());
    let mut text = String::new();
    let (mut i, mut copied, mut sections) = (0, 0, 0);
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
        } else if b[i..].starts_with(OPEN.as_bytes()) {
            let end = after(i + OPEN.len(), "]]>")?;
            text.push_str(&input[copied..i]);
            text.push_str(&marker);
            text.push_str(&input[i..end]);
            text.push_str(&marker);
            (i, copied) = (end, end);
            sections += 1;
        } else if b[i..].starts_with(b"<!--") {
            i = after(i + 4, "-->")?;
        } else if b[i..].starts_with(b"<?") {
            i = after(i + 2, "?>")?;
        } else {
            // A tag or the DOCTYPE: to the `>` outside brackets and quotes.
            let (mut brackets, mut quote) = (0usize, None::<u8>);
            i += 1;
            while i < b.len() {
                match (quote, b[i]) {
                    (Some(q), c) if c == q => quote = None,
                    (Some(_), _) => {}
                    (None, c @ (b'"' | b'\'')) => quote = Some(c),
                    (None, b'[') => brackets += 1,
                    (None, b']') => brackets = brackets.saturating_sub(1),
                    (None, b'>') if brackets == 0 => break,
                    _ => {}
                }
                i += 1;
            }
        }
    }
    text.push_str(&input[copied..]);
    (sections > 0).then_some(MarkedCdata {
        text,
        target,
        sections,
    })
}

fn options<'a>() -> roxmltree::ParsingOptions<'a> {
    roxmltree::ParsingOptions {
        // Internal subsets are parsed (internal entities); external ones are never read: no
        // resolver is installed.
        allow_dtd: true,
        nodes_limit: MAX_XML_NODES,
        entity_resolver: None,
    }
}

/// Parses `input` and runs `f` on the tree. A reference to an undeclared name is retried once
/// with the HTML named references rewritten to numeric ones, when the DOCTYPE allows them.
fn with_tree<T>(
    input: &str,
    f: impl FnOnce(&roxmltree::Document<'_>) -> Result<T, XmlError>,
) -> Result<T, XmlError> {
    let first = match roxmltree::Document::parse_with_options(input, options()) {
        Ok(tree) => return f(&tree),
        Err(e) => e,
    };
    let retry = matches!(&first, roxmltree::Error::UnknownEntityReference(name, _)
        if entities::lookup(&format!("{name};")).is_some());
    let doctype = if retry { doctype_of(input) } else { None };
    if !retry || !doctype.as_ref().is_none_or(Doctype::is_xhtml) {
        return Err(XmlError::of(&first));
    }
    let declared = doctype.as_ref().map(Doctype::declared_entities);
    let rewritten = rewrite_named_references(input, declared.as_deref().unwrap_or(&[]));
    match roxmltree::Document::parse_with_options(&rewritten, options()) {
        Ok(tree) => f(&tree),
        Err(e) => Err(XmlError::of(&e)),
    }
}

fn build(
    tree: &roxmltree::Document<'_>,
    doctype: Option<&Doctype>,
    marker: Option<&str>,
) -> Result<Document, XmlError> {
    // Inside a CDATA section: whether its text has been met.
    let mut cdata = None;
    let mut doc = Document::new();
    let root = doc.root();
    if let Some(dt) = doctype {
        let node = doc.create_doctype(&dt.name, &dt.public_id, &dt.system_id);
        let _ = doc.append_child(root, node);
    }
    let count = tree.descendants().count();
    // Per roxmltree node: where its children are appended, and its element depth.
    let mut target: Vec<Option<NodeId>> = vec![None; count];
    let mut depth: Vec<usize> = vec![0; count];
    target[tree.root().id().get_usize()] = Some(root);
    for node in tree.descendants().skip(1) {
        let Some(parent) = node.parent() else {
            continue;
        };
        let idx = node.id().get_usize();
        let pidx = parent.id().get_usize();
        let Some(parent_target) = target[pidx] else {
            continue;
        };
        match node.node_type() {
            roxmltree::NodeType::Element => {
                depth[idx] = depth[pidx] + 1;
                if depth[idx] > MAX_XML_DEPTH {
                    let pos = tree.text_pos_at(node.range().start);
                    return Err(XmlError {
                        message: format!("elements are nested deeper than {MAX_XML_DEPTH} levels"),
                        line: pos.row,
                        column: pos.col,
                    });
                }
                let (namespace, name) = element_name(&node);
                let attrs = node
                    .attributes()
                    .map(|a| {
                        let prefix = a.namespace().and_then(|ns| match ns {
                            // The prefixes the HTML parser gives foreign attributes, whatever
                            // the document called them.
                            XLINK_NS => Some("xlink"),
                            XML_NS => Some("xml"),
                            _ => node.lookup_prefix(ns),
                        });
                        Attribute::adjusted(prefix, a.name(), a.value())
                    })
                    .collect();
                let el = doc.create_element_in(&name, namespace, attrs);
                let _ = doc.append_child(parent_target, el);
                let is_template = namespace == Namespace::Html && name == "template";
                target[idx] = Some(if is_template {
                    let contents = doc.create_template_contents();
                    let _ = doc.append_child(el, contents);
                    contents
                } else {
                    el
                });
            }
            roxmltree::NodeType::Text => {
                let Some(text) = node.text() else {
                    continue;
                };
                if let Some(met) = &mut cdata {
                    let section = doc.create_cdata_section(text);
                    let _ = doc.append_child(parent_target, section);
                    *met = true;
                } else {
                    doc.append_text(parent_target, text);
                }
            }
            roxmltree::NodeType::Comment => {
                let c = doc.create_comment(node.text().unwrap_or(""));
                let _ = doc.append_child(parent_target, c);
            }
            roxmltree::NodeType::PI => {
                if let Some(pi) = node.pi()
                    && Some(pi.target) == marker
                {
                    match cdata.take() {
                        None => cdata = Some(false),
                        // An empty section has no text node of its own.
                        Some(false) => {
                            let section = doc.create_cdata_section("");
                            let _ = doc.append_child(parent_target, section);
                        }
                        Some(true) => {}
                    }
                } else if let Some(pi) = node.pi() {
                    let p = doc.create_processing_instruction(pi.target, pi.value.unwrap_or(""));
                    let _ = doc.append_child(parent_target, p);
                }
            }
            // The root is the document itself.
            _ => {}
        }
    }
    Ok(doc)
}

/// The namespace and name of an element in the HTML parser's terms.
fn element_name(node: &roxmltree::Node<'_, '_>) -> (Namespace, String) {
    let tag = node.tag_name();
    let local = tag.name();
    match tag.namespace() {
        Some(XHTML_NS) if !local.bytes().any(|b| b.is_ascii_uppercase()) => {
            (Namespace::Html, local.to_string())
        }
        Some(SVG_NS) => (Namespace::Svg, local.to_string()),
        Some(MATHML_NS) => (Namespace::MathMl, local.to_string()),
        other => (
            Namespace::Html,
            format!("{{{}}}{local}", other.unwrap_or("")),
        ),
    }
}

/// What the prolog's DOCTYPE says.
#[derive(Debug)]
struct Doctype {
    name: String,
    public_id: String,
    system_id: String,
    /// The internal subset, between `[` and `]`.
    subset: String,
}

impl Doctype {
    /// A public or system identifier that names an XHTML DTD (which declares the HTML entities).
    fn is_xhtml(&self) -> bool {
        let has = |s: &str| s.to_ascii_lowercase().contains("xhtml");
        has(&self.public_id) || has(&self.system_id)
    }

    /// The names of the general entities the internal subset declares.
    fn declared_entities(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = self.subset.as_str();
        while let Some(at) = rest.find("<!ENTITY") {
            rest = &rest[at + "<!ENTITY".len()..];
            let name: String = rest
                .trim_start()
                .chars()
                .take_while(|c| !c.is_whitespace())
                .collect();
            if !name.is_empty() && !name.starts_with('%') {
                out.push(name);
            }
        }
        out
    }
}

/// Finds the DOCTYPE in the prolog (after the declaration, comments and processing instructions).
fn doctype_of(input: &str) -> Option<Doctype> {
    let mut rest = input.trim_start_matches('\u{feff}');
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("<?") {
            rest = &r[r.find("?>")? + 2..];
        } else if let Some(r) = rest.strip_prefix("<!--") {
            rest = &r[r.find("-->")? + 3..];
        } else {
            break;
        }
    }
    let rest = rest.strip_prefix("<!DOCTYPE")?;
    let mut p = Scan(rest);
    p.skip_ws();
    let name = p.take_while(|c| !c.is_whitespace() && c != '>' && c != '[');
    p.skip_ws();
    let (mut public_id, mut system_id) = (String::new(), String::new());
    if p.eat("PUBLIC") {
        p.skip_ws();
        public_id = p.quoted();
        p.skip_ws();
        system_id = p.quoted();
    } else if p.eat("SYSTEM") {
        p.skip_ws();
        system_id = p.quoted();
    }
    p.skip_ws();
    let mut subset = String::new();
    if p.eat("[") {
        // Up to the closing `]`, skipping quoted strings (which may hold a `]`).
        let mut quote = None;
        let mut end = p.0.len();
        for (i, c) in p.0.char_indices() {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (None, '"' | '\'') => quote = Some(c),
                (None, ']') => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        subset = p.0[..end].to_string();
    }
    Some(Doctype {
        name,
        public_id,
        system_id,
        subset,
    })
}

struct Scan<'a>(&'a str);

impl<'a> Scan<'a> {
    fn skip_ws(&mut self) {
        self.0 = self.0.trim_start();
    }

    fn eat(&mut self, s: &str) -> bool {
        match self.0.strip_prefix(s) {
            Some(r) => {
                self.0 = r;
                true
            }
            None => false,
        }
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> String {
        let end = self.0.find(|c| !f(c)).unwrap_or(self.0.len());
        let (a, b) = self.0.split_at(end);
        self.0 = b;
        a.to_string()
    }

    fn quoted(&mut self) -> String {
        let Some(q) = self.0.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            return String::new();
        };
        let body = &self.0[1..];
        match body.find(q) {
            Some(end) => {
                self.0 = &body[end + 1..];
                body[..end].to_string()
            }
            None => {
                self.0 = "";
                String::new()
            }
        }
    }
}

/// The replacement of the named reference at `input[i..]` (which starts with `&`): numeric
/// references for the characters of the HTML entity table, and the end of the reference.
/// `None` for numeric references, the five predefined ones, declared ones and unknown names.
fn named_reference(input: &str, i: usize, declared: &[String]) -> Option<(String, usize)> {
    let rest = &input[i + 1..];
    let len = rest
        .bytes()
        .take(entities::MAX_NAME_LEN + 1)
        .position(|b| !b.is_ascii_alphanumeric())?;
    if len == 0 || rest.as_bytes()[len] != b';' {
        return None;
    }
    let name = &rest[..len];
    if matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") || declared.iter().any(|d| d == name) {
        return None;
    }
    let text = entities::lookup(&rest[..=len])?;
    let mut out = String::new();
    for c in text.chars() {
        out.push_str(&format!("&#x{:X};", c as u32));
    }
    Some((out, i + 1 + len + 1))
}

/// Rewrites the named references in text and attribute values (not in comments, CDATA sections,
/// processing instructions or the DOCTYPE) to numeric ones.
fn rewrite_named_references(input: &str, declared: &[String]) -> String {
    let b = input.as_bytes();
    let mut out = String::with_capacity(input.len() + input.len() / 8);
    let (mut i, mut last) = (0, 0);
    let (mut in_tag, mut quote) = (false, None::<u8>);
    // Skips to just past `end` (or the end of the input) from `i + from`.
    let skip = |i: usize, from: usize, end: &str| {
        input[i + from..]
            .find(end)
            .map_or(input.len(), |p| i + from + p + end.len())
    };
    while i < b.len() {
        let c = b[i];
        if !in_tag {
            if b[i..].starts_with(b"<!--") {
                i = skip(i, 4, "-->");
            } else if b[i..].starts_with(b"<![CDATA[") {
                i = skip(i, 9, "]]>");
            } else if b[i..].starts_with(b"<?") {
                i = skip(i, 2, "?>");
            } else if b[i..].starts_with(b"<!") {
                // The DOCTYPE: to the `>` outside brackets and quotes.
                let (mut brackets, mut q) = (0usize, None::<u8>);
                i += 2;
                while i < b.len() {
                    match (q, b[i]) {
                        (Some(x), y) if x == y => q = None,
                        (None, x @ (b'"' | b'\'')) => q = Some(x),
                        (None, b'[') => brackets += 1,
                        (None, b']') => brackets = brackets.saturating_sub(1),
                        (None, b'>') if brackets == 0 => {
                            i += 1;
                            break;
                        }
                        _ => {}
                    }
                    i += 1;
                }
            } else if c == b'<' {
                in_tag = true;
                i += 1;
            } else if c == b'&' {
                i = replace_at(input, i, declared, &mut out, &mut last);
            } else {
                i += 1;
            }
        } else {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (None, b'"' | b'\'') => quote = Some(c),
                (None, b'>') => in_tag = false,
                (_, b'&') => {
                    i = replace_at(input, i, declared, &mut out, &mut last);
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }
    out.push_str(&input[last.min(input.len())..]);
    out
}

/// Replaces the reference at `i` if it is a rewritable one; returns the next position.
fn replace_at(
    input: &str,
    i: usize,
    declared: &[String],
    out: &mut String,
    last: &mut usize,
) -> usize {
    match named_reference(input, i, declared) {
        Some((rep, end)) => {
            out.push_str(&input[*last..i]);
            out.push_str(&rep);
            *last = end;
            end
        }
        None => i + 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_dom::NodeData;

    const NS: &str = "xmlns=\"http://www.w3.org/1999/xhtml\"";

    fn parse(s: &str) -> Document {
        parse_xhtml(s).expect("well-formed").document
    }

    fn html(body: &str) -> String {
        format!("<html {NS}><head><title>t</title></head><body>{body}</body></html>")
    }

    fn el(doc: &Document, name: &str) -> NodeId {
        doc.descendants(doc.root())
            .find(|&n| doc.element(n).is_some_and(|e| e.name == name))
            .unwrap_or_else(|| panic!("no <{name}>"))
    }

    #[test]
    fn builds_the_html_shape() {
        let doc = parse(&html("<p class=\"a\">x<br/>y</p>"));
        let p = el(&doc, "p");
        let e = doc.element(p).unwrap();
        assert_eq!(e.namespace, Namespace::Html);
        assert_eq!(e.attr("class"), Some("a"));
        assert_eq!(doc.text_content(p), "xy");
        assert!(doc.body().is_some());
        assert_eq!(doc.title().as_deref(), Some("t"));
    }

    #[test]
    fn cdata_sections_are_text_nodes_of_their_own() {
        let doc = parse(&html("<style>a<![CDATA[ p > b { color: red } ]]>c</style>"));
        let style = el(&doc, "style");
        assert_eq!(doc.text_content(style), "a p > b { color: red } c");
        let kinds: Vec<bool> = doc
            .children(style)
            .map(|c| doc.is_cdata_section(c))
            .collect();
        assert_eq!(kinds, [false, true, false]);
    }

    #[test]
    fn namespaces() {
        let doc = parse(&format!(
            "<html {NS} xmlns:s=\"http://www.w3.org/2000/svg\" xmlns:xl=\"http://www.w3.org/1999/xlink\">\
             <body><s:svg viewBox=\"0 0 1 1\"><s:use xl:href=\"#a\" xml:lang=\"en\"/></s:svg>\
             <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi></math>\
             <foo xmlns=\"urn:x\"><div/></foo><DIV/></body></html>"
        ));
        let svg = el(&doc, "svg");
        assert_eq!(doc.element(svg).unwrap().namespace, Namespace::Svg);
        assert_eq!(doc.element(svg).unwrap().attr("viewBox"), Some("0 0 1 1"));
        let u = doc.element(el(&doc, "use")).unwrap();
        assert_eq!(u.attr("xlink:href"), Some("#a"));
        assert_eq!(u.attr("xml:lang"), Some("en"));
        assert_eq!(
            doc.element(el(&doc, "mi")).unwrap().namespace,
            Namespace::MathMl
        );
        // Unknown namespaces and upper-case XHTML names are not HTML elements.
        assert!(
            doc.descendants(doc.root())
                .any(|n| doc.element(n).is_some_and(|e| e.name == "{urn:x}foo"))
        );
        assert!(
            doc.descendants(doc.root())
                .any(|n| doc.element(n).is_some_and(|e| e.name == "{urn:x}div"))
        );
        assert!(doc.descendants(doc.root()).any(|n| {
            doc.element(n)
                .is_some_and(|e| e.name == "{http://www.w3.org/1999/xhtml}div")
        }));
        // A root without a namespace is unknown too.
        let doc = parse("<html><p/></html>");
        assert!(
            doc.element(doc.document_element().unwrap())
                .unwrap()
                .name
                .starts_with('{')
        );
    }

    #[test]
    fn entities() {
        let doc = parse(&html(
            "<p title=\"&lt;&#65;&#x42;&amp;\">&amp;&lt;&gt;&quot;&apos;&#169;</p>",
        ));
        let p = el(&doc, "p");
        assert_eq!(doc.element(p).unwrap().attr("title"), Some("<AB&"));
        assert_eq!(doc.text_content(p), "&<>\"'\u{a9}");
    }

    #[test]
    fn xhtml_named_entities_without_doctype_and_with_xhtml_doctype() {
        let doc = parse(&html("<p a=\"&copy;\">a&nbsp;b&hellip;&NotEqualTilde;</p>"));
        let p = el(&doc, "p");
        assert_eq!(doc.text_content(p), "a\u{a0}b\u{2026}\u{2242}\u{338}");
        assert_eq!(doc.element(p).unwrap().attr("a"), Some("\u{a9}"));
        let src = format!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \
             \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">\n{}",
            html("<p>&nbsp;</p><!-- &nbsp; --><![CDATA[&nbsp;]]>")
        );
        let doc = parse(&src);
        assert_eq!(doc.text_content(el(&doc, "p")), "\u{a0}");
        let dt = doc.children(doc.root()).next().unwrap();
        assert!(
            matches!(doc.data(dt), NodeData::Doctype { name, public_id, system_id }
            if name == "html" && public_id.contains("XHTML 1.0 Strict") && system_id.ends_with(".dtd"))
        );
    }

    #[test]
    fn named_entities_are_errors_under_other_doctypes() {
        let src = format!("<!DOCTYPE html>\n{}", html("<p>&nbsp;</p>"));
        let e = parse_xhtml(&src).unwrap_err();
        assert!(e.message.contains("nbsp"), "{e}");
        assert_eq!(e.line, 2);
        let e = parse_xhtml(&html("<p>&bogus;</p>")).unwrap_err();
        assert!(e.message.contains("bogus"));
    }

    #[test]
    fn declared_entities_win_over_the_html_table() {
        let src = format!(
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\" \"x.dtd\" [<!ENTITY copy \"(c)\">]>{}",
            html("<p>&copy;&nbsp;</p>")
        );
        assert_eq!(parse(&src).text_content(el(&parse(&src), "p")), "(c)\u{a0}");
    }

    #[test]
    fn external_entities_are_never_read() {
        let src = format!(
            "<!DOCTYPE html [<!ENTITY x SYSTEM \"file:///etc/passwd\">]>{}",
            html("<p>&x;</p>")
        );
        assert!(parse_xhtml(&src).is_err());
    }

    #[test]
    fn entity_expansion_is_limited() {
        let mut dtd = String::from("<!ENTITY a0 \"lol\">");
        for i in 1..12 {
            let prev = format!("&a{};", i - 1).repeat(10);
            dtd.push_str(&format!("<!ENTITY a{i} \"{prev}\">"));
        }
        let src = format!("<!DOCTYPE html [{dtd}]>{}", html("<p>&a11;</p>"));
        assert!(parse_xhtml(&src).is_err());
    }

    #[test]
    fn errors_have_positions_and_build_nothing() {
        let e = parse_xhtml("<html xmlns=\"http://www.w3.org/1999/xhtml\">\n  <p>\n</html>")
            .unwrap_err();
        assert_eq!(e.line, 3, "{e}");
        assert!(!e.message.is_empty());
        for bad in [
            "",
            "text",
            "<a><b></a></b>",
            "<a/><b/>",
            "<a b=1/>",
            "<a b=\"1\" b=\"2\"/>",
            "<p:a/>",
            "<a>&#0;</a>",
            "<a><br></a>",
            "<a>\u{1}</a>",
        ] {
            assert!(parse_xhtml(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn nesting_and_node_caps() {
        let n = MAX_XML_DEPTH + 1;
        let deep = format!("{}{}", "<a>".repeat(n), "</a>".repeat(n));
        let e = parse_xhtml(&deep).unwrap_err();
        assert!(e.message.contains("nested"), "{e}");
        let ok = MAX_XML_DEPTH;
        let fine = format!("{}{}", "<a>".repeat(ok), "</a>".repeat(ok));
        assert!(parse_xhtml(&fine).is_ok());
        let many = format!("<a>{}</a>", "<b/>".repeat(MAX_XML_NODES as usize));
        assert!(parse_xhtml(&many).is_err());
    }

    #[test]
    fn comments_and_processing_instructions_are_kept_as_nodes() {
        let doc = parse(&format!(
            "<?xml version=\"1.0\"?><?xml-stylesheet href=\"a.css\"?><!--c--><html {NS}><?pi x?><!--d--></html><?after?>"
        ));
        let html = doc.document_element().unwrap();
        let inside: Vec<String> = doc
            .children(html)
            .map(|c| match doc.data(c) {
                NodeData::Comment(t) => format!("comment:{t}"),
                NodeData::ProcessingInstruction { target, data } => {
                    format!("pi:{target}:{data}")
                }
                _ => "other".to_string(),
            })
            .collect();
        assert_eq!(inside, ["pi:pi:x", "comment:d"]);
        let prolog: Vec<String> = doc
            .children(doc.root())
            .filter_map(|c| match doc.data(c) {
                NodeData::ProcessingInstruction { target, data } => {
                    Some(format!("pi:{target}:{data}"))
                }
                NodeData::Comment(t) => Some(format!("comment:{t}")),
                NodeData::Element(_) => Some("element".to_string()),
                _ => None,
            })
            .collect();
        // The XML declaration is consumed by the parser, not a node; PIs before and after the
        // root element keep their place and names.
        assert_eq!(
            prolog,
            [
                "pi:xml-stylesheet:href=\"a.css\"",
                "comment:c",
                "element",
                "pi:after:"
            ]
        );
    }

    #[test]
    fn processing_instructions_in_robustness_inputs() {
        for s in [
            "<?xml-stylesheet?>",
            "<?xml-stylesheet href=\"a.css\"",
            "<?xml-stylesheet href=\"a.css\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"/>",
            "<?pi?><a/><?pi x?>",
            "<a><?pi <?pi x?></a>",
        ] {
            let _ = parse_xhtml(s);
        }
    }

    #[test]
    fn template_children_go_into_the_contents() {
        let doc = parse(&html("<template><p>x</p></template>"));
        let t = el(&doc, "template");
        let contents = doc.template_contents(t).expect("contents");
        assert!(doc.children(contents).any(|c| doc.is_element(c, "p")));
        assert_eq!(doc.children(t).count(), 1);
    }

    #[test]
    fn decoding() {
        assert_eq!(
            decode_xml(b"<a>\xc3\xa9</a>"),
            ("<a>\u{e9}</a>".into(), Encoding::Utf8)
        );
        assert_eq!(decode_xml(b"\xef\xbb\xbf<a/>").0, "<a/>");
        let (t, e) = decode_xml(b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>\xe9</a>");
        assert_eq!(
            t,
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>\u{e9}</a>"
        );
        assert_eq!(e, Encoding::from_label("latin1").unwrap());
        let (t, _) = decode_xml(b"<?xml version='1.0' encoding = 'bogus'?><a>\xc3\xa9</a>");
        assert!(t.ends_with("<a>\u{e9}</a>"));
        let mut u16 = vec![0xFF, 0xFE];
        for c in "<a>\u{e9}</a>".encode_utf16() {
            u16.extend_from_slice(&c.to_le_bytes());
        }
        assert_eq!(
            decode_xml(&u16),
            ("<a>\u{e9}</a>".into(), Encoding::Utf16Le)
        );
        // A latin-1 document parses with its declaration.
        let doc =
            parse(&decode_xml(b"<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><a>\xe9</a>").0);
        assert_eq!(doc.text_content(doc.document_element().unwrap()), "\u{e9}");
    }

    #[test]
    fn xhtml_root_detection() {
        assert!(is_xhtml_document(&html("")));
        assert!(!is_xhtml_document("<html/>"));
        assert!(!is_xhtml_document(
            "<feed xmlns=\"http://www.w3.org/2005/Atom\"/>"
        ));
        assert!(!is_xhtml_document(
            "<html xmlns=\"http://www.w3.org/1999/xhtml\">"
        ));
    }

    #[test]
    fn hostile_inputs_do_not_panic() {
        for s in [
            "&",
            "<a>&",
            "<a>&;</a>",
            "<a>&#;</a>",
            "<!DOCTYPE",
            "<!DOCTYPE html [",
            "<a>&nbsp",
            "<a b=\"&nbsp;",
            "<!DOCTYPE html PUBLIC \"xhtml\" [<!ENTITY",
            "<a><![CDATA[",
            "<?",
            "<!--",
            "\u{feff}<a>&nbsp;</a>",
            "<a>&\u{e9};</a>",
            "<!DOCTYPE html PUBLIC \"-//XHTML\"><a>&nbsp;&#1114112;</a>",
        ] {
            let _ = parse_xhtml(s);
            let _ = is_xhtml_document(s);
        }
    }
}

#[test]
fn only_the_declaration_sets_the_encoding() {
    for input in [
        "<?xml-stylesheet encoding='latin1'?>",
        "<?xml otherencoding='latin1'?>",
        "<?xml version=\"encoding='latin1'\"?>",
        "<?xml encoding='latin1'",
    ] {
        assert_eq!(decode_xml(input.as_bytes()).1, Encoding::Utf8);
    }
    let input = format!(
        "<?xml version='1.0'{} encoding = 'windows-1252'?>",
        " ".repeat(300)
    );
    assert_eq!(decode_xml(input.as_bytes()).1, Encoding::Windows1252);
    assert_eq!(
        decode_xml_with_encoding_hint(input.as_bytes(), Some(Encoding::Utf8)).1,
        Encoding::Utf8
    );
}
