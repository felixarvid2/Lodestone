//! `innerText` (HTML §3.2.7, "rendered text collection"): the text of an element as it is
//! rendered, from the computed styles alone. White space is collapsed as CSS Text says for each
//! run of text between line breaks, `text-transform` is applied to the case of letters, hidden
//! text is left out, and block boxes, `br`, table rows and cells give the breaks and tabs.

use lode_css::{
    ComputedStyle, Display, Position, StyledDocument, TextTransform, Visibility, WhiteSpaceCollapse,
};
use lode_dom::{Document, NodeData, NodeId};

#[derive(Default)]
struct Out {
    text: String,
    /// The most line breaks asked for since the last character (HTML's "required line break
    /// count"); written before the next character, and dropped at the start and the end.
    breaks: usize,
    /// A collapsible space waits for text after it on the same line.
    space: bool,
    /// Whether the last character starts a word for `text-transform: capitalize`.
    word: bool,
}

impl Out {
    fn required(&mut self, breaks: usize) {
        self.breaks = self.breaks.max(breaks);
        self.space = false;
        self.word = true;
    }

    fn flush(&mut self) {
        let breaks = std::mem::take(&mut self.breaks);
        if !self.text.is_empty() {
            for _ in 0..breaks {
                self.text.push('\n');
            }
        }
        if std::mem::take(&mut self.space) {
            self.text.push(' ');
        }
    }

    /// A character that always stays: a line break of a `br`, a tab between cells.
    fn hard(&mut self, c: char) {
        self.space = false;
        self.flush();
        self.text.push(c);
        self.word = true;
    }

    fn push(&mut self, c: char, case: TextTransform) {
        self.flush();
        match case {
            TextTransform::None => self.text.push(c),
            TextTransform::Lowercase => self.text.extend(c.to_lowercase()),
            TextTransform::Uppercase => self.text.extend(c.to_uppercase()),
            TextTransform::Capitalize if self.word && c.is_alphanumeric() => {
                self.text.extend(c.to_uppercase());
            }
            TextTransform::Capitalize => self.text.push(c),
        }
        self.word = c.is_whitespace() || self.word && !c.is_alphanumeric();
    }

    fn run(&mut self, text: &str, style: &ComputedStyle) {
        let mode = style.white_space_collapse;
        for c in text.chars() {
            match c {
                '\n' if mode.preserves_newlines() => self.hard('\n'),
                ' ' | '\t' | '\n' | '\r' | '\x0c' if mode.collapses_spaces() => {
                    let line_start = self.breaks > 0
                        || self.text.is_empty()
                        || self.text.ends_with(['\n', '\t', ' ']);
                    if !line_start {
                        self.space = true;
                    }
                    self.word = true;
                }
                '\n' if mode == WhiteSpaceCollapse::PreserveSpaces => {
                    self.push(' ', TextTransform::None);
                }
                c => self.push(c, style.text_transform),
            }
        }
    }
}

/// Whether `node` and everything around it generates boxes (or has children that do).
fn rendered(doc: &Document, styles: &StyledDocument, node: NodeId) -> bool {
    std::iter::once(node)
        .chain(doc.ancestors(node))
        .filter(|&n| doc.element(n).is_some())
        .all(|n| styles.get(n).is_some_and(|s| s.display != Display::None))
        && doc.ancestors(node).any(|n| n == doc.root())
}

/// The rendered text of `node`; `None` when it is not rendered (its `textContent` counts then).
pub(crate) fn inner_text(doc: &Document, styles: &StyledDocument, node: NodeId) -> Option<String> {
    if !rendered(doc, styles, node) {
        return None;
    }
    let mut out = Out {
        word: true,
        ..Out::default()
    };
    children(doc, styles, node, &mut out);
    Some(out.text)
}

/// The elements whose contents are not text of the page.
fn opaque(name: &str) -> bool {
    matches!(
        name,
        "audio"
            | "canvas"
            | "iframe"
            | "img"
            | "input"
            | "meter"
            | "object"
            | "progress"
            | "script"
            | "style"
            | "textarea"
            | "title"
            | "video"
    )
}

fn children(doc: &Document, styles: &StyledDocument, parent: NodeId, out: &mut Out) {
    for n in doc.children(parent) {
        match doc.data(n) {
            NodeData::Text(text) => {
                if let Some(style) = styles.get(parent)
                    && style.visibility == Visibility::Visible
                {
                    out.run(text, style);
                }
            }
            NodeData::Element(e) => {
                let Some(style) = styles.get(n) else {
                    continue;
                };
                let html = e.namespace == lode_dom::Namespace::Html;
                if style.display == Display::None || html && opaque(&e.name) {
                    continue;
                }
                if html && e.name == "br" {
                    out.hard('\n');
                    continue;
                }
                element(doc, styles, n, style, html && e.name == "p", out);
            }
            _ => {}
        }
    }
}

fn element(
    doc: &Document,
    styles: &StyledDocument,
    node: NodeId,
    style: &ComputedStyle,
    paragraph: bool,
    out: &mut Out,
) {
    let after = |same: fn(Display) -> bool| {
        std::iter::successors(doc.node(node).next_sibling(), |&n| {
            doc.node(n).next_sibling()
        })
        .any(|n| styles.get(n).is_some_and(|s| same(s.display)))
    };
    match style.display {
        Display::TableCell => {
            children(doc, styles, node, out);
            if after(|d| d == Display::TableCell) {
                out.hard('\t');
            }
        }
        // A row ends its line, also an empty one; the table ends the last.
        Display::TableRow => {
            children(doc, styles, node, out);
            out.required(1);
        }
        _ => {
            let block = matches!(style.position, Position::Absolute | Position::Fixed)
                || style.float != lode_css::Float::None
                || matches!(
                    style.display,
                    Display::Block
                        | Display::FlowRoot
                        | Display::Table
                        | Display::TableCaption
                        | Display::Flex
                        | Display::Grid
                        | Display::ListItem
                );
            let breaks = if paragraph { 2 } else { usize::from(block) };
            if breaks > 0 {
                out.required(breaks);
            }
            children(doc, styles, node, out);
            if breaks > 0 {
                out.required(breaks);
            }
        }
    }
}
