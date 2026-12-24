//! Lodestone HTML parser: a WHATWG tokenizer and tree builder
//! producing a [`lode_dom::Document`].
//!
//! # Supported
//! * The full tokenizer state machine including the script-data escape states,
//!   CDATA sections (when the adjusted current node is not an HTML element;
//!   otherwise `<![CDATA[` is a bogus comment) and the NULL character token
//!   that foreign content turns into U+FFFD. Processing instructions (`<?target data?>`),
//!   including the `xml`/`xml-stylesheet` targets that the spec turns into
//!   bogus comments, produce a `ProcessingInstruction` DOM node.
//! * Character references: all numeric forms with the spec replacement rules
//!   and the C1 table; all 2231 named references (WHATWG
//!   table, longest match) with the legacy no-semicolon forms and the
//!   attribute-value exception.
//! * Tree construction per the current WHATWG spec for HTML content: all
//!   insertion modes (initial through after after frameset, including the
//!   table modes, "in template", in head noscript and the frameset modes with
//!   the frameset-ok flag), the stack of template insertion modes and a
//!   template contents fragment, the list of active formatting elements
//!   (markers, Noah's Ark clause, reconstruction), the adoption agency
//!   algorithm, foster parenting with text merging, quirks-mode detection
//!   from the DOCTYPE, ruby implied end tags and the current `select` parsing
//!   (in body, no "in select" modes). Foreign content (section 13.2.6.5) is
//!   parsed: `svg` and `math` create elements in the SVG and MathML
//!   namespaces, with the SVG tag-name and attribute adjustments, the MathML
//!   `definitionurl` adjustment, the adjusted foreign attributes (`xlink:`,
//!   `xml:` and `xmlns`), breakout start tags (and `br`/`p` end tags) and
//!   the MathML text and HTML integration points. The scripting flag is a
//!   [`ParserOptions`] field, off by default: when it is off, `noscript`
//!   contents are parsed as markup; when it is on, they are raw text.
//!   `selectedcontent` elements are filled with a copy of the selected option
//!   after parsing.
//! * Fragment parsing ([`parse_fragment`], section 13.4): the context element
//!   supplies its namespace, local name and attributes for the tokenizer state,
//!   the insertion mode, the form element pointer and the HTML integration
//!   point checks (a MathML `annotation-xml` with an `encoding` attribute).
//!   The result is the root `html` element's children.
//!
//! * A script hook ([`parse_document_with_script_hook`]): the tree builder hands every finished
//!   parser-inserted HTML `script` element to a host callback before it reads the next token (not
//!   at the end of the file, not for SVG or `template` scripts, not for fragments or XHTML).
//!   The hook may restructure the tree; the builder stays sound (it pins what it holds).
//!
//! * XHTML (XML syntax) documents: see [`parse_xhtml`] and [`decode_xml`].
//!
//! * Encoding sniffing, see [`encoding`]: BOM, HTTP charset, XML signatures and declarations
//!   and `<meta>` prescan for UTF-8, UTF-16, the WHATWG single-byte and multi-byte encodings
//!   (decoders only, no encoders); the late "change the encoding" algorithm is not supported.
//! * Template contents are a [`lode_dom::NodeData::TemplateContents`] node in
//!   the arena. The scripting layer supplies the inert owner document.
//!
//! # Robustness
//! Parsing never panics and does bounded work: the stack of open elements is
//! capped at [`MAX_OPEN_ELEMENTS`] (further elements are appended to the
//! current node without being pushed; table structure elements may exceed it
//! by a few entries), the stack of template insertion modes holds at most one
//! entry per open template, the list of active formatting elements holds at most
//! [`MAX_ACTIVE_FORMATTING`] elements (so reconstruction creates a bounded
//! number of elements per token), the adoption agency algorithm keeps the
//! spec's 8/3 loop limits, at most 512 attributes are kept per tag, and at
//! most 1000 parse errors are recorded. No algorithm recurses on input depth.

pub mod encoding;
mod entities;
mod entities_table;
mod input;
mod multi_byte;
mod multi_byte_tables;
mod selectedcontent;
mod serialize;
mod single_byte_tables;
mod tokenizer;
mod tree_builder;
mod xhtml;

pub use encoding::{Encoding, decode, decode_with_encoding_hint};
pub use lode_dom::Document;
pub use serialize::{serialize_html5lib, serialize_html5lib_fragment};
pub use tokenizer::{AttributeStart, TextState, Token, Tokenizer};
pub use tree_builder::{MAX_ACTIVE_FORMATTING, MAX_OPEN_ELEMENTS, Parser, Step};
pub use xhtml::{
    MAX_XML_DEPTH, MAX_XML_NODES, MarkedCdata, XmlError, decode_xml, decode_xml_with_encoding_hint,
    is_xhtml_document, mark_cdata, parse_xhtml,
};

use std::fmt;

/// A recoverable parse error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// Byte offset in the input near where the error was detected.
    pub offset: usize,
    /// Spec-style error code, e.g. `"missing-end-tag-name"`.
    pub message: &'static str,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

/// Where the text of a parser-inserted `script` element starts in the document's source: the
/// 1-based line (lines split at LF, CR LF and lone CR) and the 1-based column of its first
/// character, counted in characters (Unicode scalar values).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScriptStart {
    pub line: u32,
    pub column: u32,
}

/// Parser options (section 13.2.3).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ParserOptions {
    /// The scripting flag. The HTML spec sets it when the user agent is
    /// script-enabled. It only changes how `noscript` is parsed: when set,
    /// the contents of a `noscript` element are raw text; when not set, they
    /// are parsed as markup.
    pub scripting: bool,
    /// `<template shadowrootmode>` stays an ordinary template instead of giving its parent a
    /// shadow root: for markup that scripts parse with `innerHTML`, `DOMParser` and the like.
    pub keep_shadow_templates: bool,
    /// The document is that of an `<iframe srcdoc>`: without a doctype it is not in quirks mode,
    /// and whatever doctype it has does not put it there.
    pub srcdoc: bool,
}

/// The result of [`parse_document`].
#[derive(Debug)]
pub struct ParseOutput {
    pub document: Document,
    pub errors: Vec<ParseError>,
}

/// Parses a complete HTML document with the default options (scripting off).
pub fn parse_document(input: &str) -> ParseOutput {
    parse_document_with_options(input, ParserOptions::default())
}

/// Parses a complete HTML document with the given [`ParserOptions`].
pub fn parse_document_with_options(input: &str, options: ParserOptions) -> ParseOutput {
    tree_builder::TreeBuilder::new(input, options).run()
}

/// Parses a complete HTML document and calls `hook` for every script element the parser
/// finishes, so that a host can run it before the markup after it is parsed.
///
/// The hook is called right after the tree builder processed the end tag of an HTML `script`
/// element in the "text" insertion mode (section 13.2.6.4.8: the element was popped, the
/// insertion mode restored, and the spec now prepares and runs the script), with the document
/// built so far and the element. Markup after the end tag is not in the tree yet. The element is
/// always parser-inserted. The hook is **not** called
///
/// * when the file ends inside the script (the spec marks the element "already started" and does
///   not run it),
/// * for an SVG `script`,
/// * for a `script` in the contents of a `template` (it is not connected to the document),
/// * for fragment parsing ([`parse_fragment`]) and XHTML documents ([`parse_xhtml`]), which have
///   no hook at all.
///
/// The hook may mutate the tree in any way (including detaching or moving the open elements, the
/// `head` and `body`, or calling [`Document::collect`]); parsing goes on and never panics. The
/// builder keeps inserting into nodes the hook detached, as the spec says for a script that
/// removes the current node; for the duration of a call the builder pins every node it holds
/// (the stack of open elements, the active formatting elements, the head and form element
/// pointers), so a hook must not [`Document::unpin`] a node it did not pin itself. The hook
/// runs once per script element: a document with a million `<script>` elements calls it a
/// million times, so the host bounds its own work.
///
/// Unlike [`parse_document`], the document also keeps where the values of event handler content
/// attributes (`on*`) of the elements the parser creates from a start tag start in `input`
/// ([`Document::attribute_start`]).
pub fn parse_document_with_script_hook(
    input: &str,
    options: ParserOptions,
    hook: &mut dyn FnMut(&mut Document, lode_dom::NodeId),
) -> ParseOutput {
    tree_builder::TreeBuilder::new(input, options).run_with_hook(
        &mut |doc, node, _| {
            hook(doc, node);
            None
        },
        false,
    )
}

/// What [`parse_document_with_script_and_preload_hook`] calls: the document so far, the element and
/// where its text starts. The text it returns is parsed next.
pub type ScriptHook<'a> =
    dyn FnMut(&mut Document, lode_dom::NodeId, Option<ScriptStart>) -> Option<String> + 'a;

/// Like [`parse_document_with_script_hook`], also reporting HTML link elements whose
/// `rel` contains `modulepreload`, immediately after insertion. As for scripts, template
/// contents are inert. The host chooses whether to fetch a module. The hook also gets where a
/// script's text starts in `input` ([`ScriptStart`]; `None` for a link). What it returns is parsed
/// next, before the rest of `input`: the text the script gave to `document.write()`.
pub fn parse_document_with_script_and_preload_hook(
    input: &str,
    options: ParserOptions,
    hook: &mut ScriptHook<'_>,
) -> ParseOutput {
    tree_builder::TreeBuilder::new(input, options).run_with_hook(hook, true)
}

/// Parses a complete HTML document, discarding the parse errors. Scripting is
/// off.
pub fn parse(input: &str) -> Document {
    parse_document(input).document
}

/// Parses a complete HTML document with the given [`ParserOptions`],
/// discarding the parse errors.
pub fn parse_with_options(input: &str, options: ParserOptions) -> Document {
    parse_document_with_options(input, options).document
}

/// Parses a fragment (`innerHTML`-style, section 13.4) with the default
/// options (scripting off).
///
/// `context` names the context element: an optional namespace prefix (`svg`
/// or `math`), the local name and optionally attributes, e.g.
/// `"svg foreignObject"`, `"math mtext"` or
/// `"math annotation-xml encoding=\"text/html\""`. The attributes follow the
/// tokenizer's start-tag syntax (quoted or unquoted values, character
/// references, duplicates dropped, at most 512 kept). The context element
/// determines the tokenizer state, the insertion mode and the form element
/// pointer; its `encoding` attribute makes a MathML `annotation-xml` an HTML
/// integration point. The fragment's nodes are the children of the root
/// `html` element of the returned document; serialize them with
/// [`serialize_html5lib_fragment`].
pub fn parse_fragment(context: &str, input: &str) -> ParseOutput {
    parse_fragment_with_options(context, input, ParserOptions::default())
}

/// Parses a fragment with the given [`ParserOptions`]. See
/// [`parse_fragment`].
pub fn parse_fragment_with_options(
    context: &str,
    input: &str,
    options: ParserOptions,
) -> ParseOutput {
    tree_builder::TreeBuilder::new_fragment(input, context, options).run()
}

/// Parse an HTML fragment with a live element as its context (HTML §13.4).
/// The element supplies its namespace, local name, integration point and form
/// ancestry directly. Parsing uses a separate document and never calls a script
/// hook. Returns `None` if `context` is stale or does not name an element.
pub fn parse_fragment_in(
    doc: &Document,
    context: lode_dom::NodeId,
    input: &str,
    options: ParserOptions,
) -> Option<ParseOutput> {
    Some(tree_builder::TreeBuilder::fragment_in(input, doc, context, options)?.run())
}
