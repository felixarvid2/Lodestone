//! `::first-letter` (CSS Pseudo-Elements 4 §2.2): the first letter of the first formatted line of
//! a block container is wrapped in an inline box styled by the `::first-letter` rules.
//!
//! Done on the inline items of the finished box, in [`apply`]:
//!
//! - The first line starts at the first inline item of the container, or, when the container
//!   holds blocks, at the first one of its first in-flow block child, recursively. Only plain
//!   block children (`display: block` and `display: list-item`, plus the anonymous block around a
//!   run of text) are entered; a table, a flex or grid container, a `flow-root` or any other box
//!   ends the search without a first letter, as does an atomic inline (`inline-block`) or a forced
//!   line break reached before any text. A marker box (the inline text of an inside marker or the
//!   marker of a nested list item) is ignored, as if it were out-of-flow (CSS Pseudo-Elements 4
//!   §2.2.2). Empty children and children that hold only collapsible white space are skipped.
//!   Out-of-flow boxes are not in the item lists, and a float child is skipped (it is not on the
//!   block's first line). The text of `::before` is text like any other.
//! - In the first text item with something in it, preceding collapsible white space is skipped
//!   (under `white-space: normal | nowrap`; under `pre-line` only spaces and tabs, a line feed
//!   ends the search). Under the preserving values white space is kept, and a leading space
//!   separator joins the letter unit as preceding typographic space. The letter unit is: the
//!   preceding punctuation and typographic spaces, the letter (any character that is not white
//!   space, a control or punctuation: so a digit or a symbol counts), the combining marks after
//!   it, and the following punctuation with any typographic spaces between them (but not
//!   trailing spaces). Preceding punctuation is every character of the Unicode Punctuation
//!   general categories P*, any number of them, with space separators (Zs) other than U+3000
//!   IDEOGRAPHIC SPACE before or between them. Following punctuation is P* except open
//!   punctuation (Ps) and dash punctuation (Pd), with intervening space separators (Zs) other
//!   than U+3000 and the word separators U+0020 and U+00A0 before a following punctuation
//!   character (CSS Pseudo-Elements 4 §2.2). All of the letter unit must be in the one text
//!   item, except that preceding punctuation (and preceding spaces) alone at the end of an item
//!   (`::before { content: "\u{201C}" }`) continues into an item that follows directly.
//! - Punctuation is recognised from the full Unicode 16.0.0 Unicode Character Database table
//!   (see [`crate::unicode_category`]), not only Latin, General Punctuation, CJK and fullwidth
//!   forms.
//! - The letter unit becomes its own text item (the text item is split; the pieces are generated
//!   text with the same node), wrapped in an `Open` / `Close` pair when the `::first-letter` style
//!   has a box to paint (see `box_gen::has_inline_box`). When the rule floats the letter
//!   (`float: left | right | inline-start | inline-end`, CSS Pseudo-Elements 4 §2.2), it becomes
//!   a block-level float instead: the block holding the inline content gets a block child for the
//!   letter (a float box with the letter's text and the pseudo-element's padding, border,
//!   margins, background and font) followed by an anonymous block with the rest. The following
//!   lines wrap beside the float (CSS 2.1 §9.5) and a block formatting context grows to include
//!   it (§10.6.7); a plain block whose auto height ignores floats does not. Its style inherits
//!   from the innermost inline element around the letter (the style of the text item), with the
//!   declared properties of the rules on top (see `StyledDocument::first_letter_style`). On the
//!   first line of a block with `::first-line` rules the letter's first-line variant inherits
//!   from the text's first-line style instead (`StyledDocument::first_letter_style_in_first_line`).

use std::sync::Arc;

use lode_css::{Display, Float, SharedStyle, StyledDocument, WhiteSpaceCollapse};
use lode_dom::{Document, NodeData, NodeId};

use crate::BoxKind;
use crate::box_gen::{
    AbsChild, BoxContent, BoxNode, InlineItem, anonymous_block, blank_run, boxed_text_style,
    has_inline_box, open_item,
};
use crate::unicode_category::{Punctuation, is_space_separator, punctuation};

/// How the search for the first letter ended.
enum Outcome {
    /// The letter was wrapped.
    Done,
    /// There is no first letter.
    Stop,
    /// Nothing that could hold the letter was seen: look in the next sibling.
    Empty,
}

/// Wraps the first letter of `el`'s content (see the module docs), if `el` has a
/// `::first-letter` style. `block_style` is the style of the box holding `content`.
pub(crate) fn apply(
    doc: &Document,
    styles: &StyledDocument,
    el: NodeId,
    block_style: &SharedStyle,
    content: &mut BoxContent,
    abs: &mut Vec<AbsChild>,
) {
    if styles.has_first_letter(el) {
        search(doc, styles, el, block_style, content, abs);
    }
}

/// What happened when the first letter was looked for.
enum InItems {
    /// The letter was wrapped in place.
    Done,
    /// There is no first letter.
    Stop,
    /// Nothing that could hold the letter was seen: look in the next sibling.
    Empty,
    /// A floated letter box and the items after it.
    Float(BoxNode, Vec<InlineItem>),
}

fn search(
    doc: &Document,
    styles: &StyledDocument,
    el: NodeId,
    block_style: &SharedStyle,
    content: &mut BoxContent,
    abs: &mut Vec<AbsChild>,
) -> Outcome {
    let mut floated: Option<(BoxNode, Vec<InlineItem>)> = None;
    let out = match content {
        BoxContent::Inline(items) => match in_items(doc, styles, el, items) {
            InItems::Done => Outcome::Done,
            InItems::Stop => Outcome::Stop,
            InItems::Empty => Outcome::Empty,
            InItems::Float(b, rest) => {
                floated = Some((b, rest));
                Outcome::Done
            }
        },
        BoxContent::Blocks(blocks) => {
            for b in blocks {
                // A float is out of flow: it is not the block's first line.
                if b.style.float != Float::None {
                    continue;
                }
                let plain = b.kind == BoxKind::AnonymousBlock
                    || (b.kind == BoxKind::Block
                        && matches!(b.style.display, Display::Block | Display::ListItem));
                if !plain {
                    return Outcome::Stop;
                }
                match search(doc, styles, el, &b.style, &mut b.content, &mut b.abs) {
                    Outcome::Empty => {}
                    done => {
                        b.written();
                        return done;
                    }
                }
            }
            Outcome::Empty
        }
    };
    if let Some((float_box, rest)) = floated {
        let blocks = if blank_run(&rest, doc) {
            // Nothing is left on a line: no anonymous block. The out-of-flow boxes stay on
            // this box (their markers were in the blank items).
            vec![float_box]
        } else {
            // The markers in `rest` index this box's out-of-flow list: the anonymous block
            // that now holds them takes the list.
            let mut block = anonymous_block(block_style, rest);
            block.abs = std::mem::take(abs);
            vec![float_box, block]
        };
        *content = BoxContent::Blocks(blocks);
    }
    out
}

fn in_items(
    doc: &Document,
    styles: &StyledDocument,
    el: NodeId,
    items: &mut Vec<InlineItem>,
) -> InItems {
    for i in 0..items.len() {
        let (node, style, generated, line_style) = match &items[i] {
            InlineItem::Open(_) | InlineItem::Close => continue,
            InlineItem::LineBreak(_) | InlineItem::Atomic(_) => return InItems::Stop,
            InlineItem::Text {
                node,
                style,
                generated,
                first_line,
                marker,
                ..
            } => {
                if *marker {
                    continue;
                }
                (*node, style.clone(), generated.clone(), first_line.clone())
            }
        };
        let Some(text) = text_of(doc, node, &generated) else {
            continue;
        };
        let (start, end, only_prefix) = match split(text, style.white_space_collapse) {
            Split::Empty => continue,
            Split::None => return InItems::Stop,
            Split::At(a, b) => (a, b, false),
            Split::Punct(a, b) => (a, b, true),
        };
        let Some(fl) = styles.first_letter_style(el, &style) else {
            return InItems::Stop;
        };
        let alpha = style.opacity;
        // The pieces of the letter unit as (node, text), and the text after it with its style.
        let mut letter = vec![(node, text[start..end].to_string())];
        let mut rest = None;
        let mut consumed = 1;
        // On the first line of a block with `::first-line` rules the letter inherits from the
        // first-line style of the text it is in.
        let fl_in_line = line_style
            .as_deref()
            .and_then(|b| styles.first_letter_style_in_first_line(el, b));
        if only_prefix {
            // Only preceding punctuation and spaces in this item: the letter must start the
            // very next one.
            let Some(InlineItem::Text {
                node: n2,
                style: s2,
                generated: g2,
                first_line: f2,
                ..
            }) = items.get(i + 1)
            else {
                return InItems::Stop;
            };
            let (n2, s2, g2, f2) = (*n2, s2.clone(), g2.clone(), f2.clone());
            let Some(t2) = text_of(doc, n2, &g2) else {
                return InItems::Stop;
            };
            let Split::At(0, e) = split(t2, WhiteSpaceCollapse::Preserve) else {
                return InItems::Stop;
            };
            letter.push((n2, t2[..e].to_string()));
            if e < t2.len() {
                rest = Some((n2, s2, f2, t2[e..].to_string()));
            }
            consumed = 2;
        } else if end < text.len() {
            rest = Some((
                node,
                style.clone(),
                line_style.clone(),
                text[end..].to_string(),
            ));
        }
        let before = (start > 0).then(|| text[..start].to_string());
        if fl.float != Float::None {
            // The letter is a block-level float: its own box holds the letter's text, and
            // the rest of the content is an anonymous block beside it.
            let effective = fl_in_line.unwrap_or_else(|| fl.clone());
            let mut box_style = effective;
            box_style.opacity = alpha.clamp(0.0, 1.0);
            let shared = SharedStyle::new(box_style);
            let text_style = boxed_text_style(&shared, 1.0);
            let letter_items = letter
                .into_iter()
                .map(|(n, t)| InlineItem::Text {
                    node: n,
                    style: text_style.clone(),
                    generated: Some(t.into()),
                    first_line: None,
                    option_selected: false,
                    marker: false,
                })
                .collect();
            let float_box = BoxNode {
                kind: BoxKind::Block,
                node: None,
                order: Default::default(),
                style: shared,
                content: BoxContent::Inline(letter_items),
                extra: None,
                abs: Vec::new(),
                inline_relative: None,
                whole: Default::default(),
                mark: Default::default(),
                first_line: None,
            };
            let mut rest_items = std::mem::take(items);
            let tail = rest_items.split_off((i + consumed).min(rest_items.len()));
            rest_items.truncate(i.min(rest_items.len()));
            if let Some(t) = before {
                rest_items.push(InlineItem::Text {
                    node,
                    style: style.clone(),
                    generated: Some(t.into()),
                    first_line: line_style.clone(),
                    option_selected: false,
                    marker: false,
                });
            }
            if let Some((n, st, fls, t)) = rest {
                rest_items.push(InlineItem::Text {
                    node: n,
                    style: st,
                    generated: Some(t.into()),
                    first_line: fls,
                    option_selected: false,
                    marker: false,
                });
            }
            rest_items.extend(tail);
            return InItems::Float(float_box, rest_items);
        }
        let mut out: Vec<InlineItem> = Vec::with_capacity(6);
        if let Some(t) = before {
            out.push(InlineItem::Text {
                node,
                style: style.clone(),
                generated: Some(t.into()),
                first_line: line_style.clone(),
                option_selected: false,
                marker: false,
            });
        }
        let boxed = has_inline_box(&fl);
        if boxed {
            let shared = SharedStyle::new(fl.clone());
            out.push(open_item(el, &shared, alpha, fl_in_line.as_ref()));
        }
        for (n, t) in letter {
            out.push(InlineItem::Text {
                node: n,
                style: boxed_text_style(&fl, alpha),
                generated: Some(t.into()),
                first_line: fl_in_line.as_ref().map(|f| boxed_text_style(f, alpha)),
                option_selected: false,
                marker: false,
            });
        }
        if boxed {
            out.push(InlineItem::Close);
        }
        if let Some((n, st, fls, t)) = rest {
            out.push(InlineItem::Text {
                node: n,
                style: st,
                generated: Some(t.into()),
                first_line: fls,
                option_selected: false,
                marker: false,
            });
        }
        items.splice(i..i + consumed, out);
        return InItems::Done;
    }
    InItems::Empty
}

fn text_of<'a>(
    doc: &'a Document,
    node: NodeId,
    generated: &'a Option<Arc<str>>,
) -> Option<&'a str> {
    match (generated, doc.data(node)) {
        (Some(g), _) => Some(g),
        (None, NodeData::Text(t)) => Some(t),
        _ => None,
    }
}

enum Split {
    /// Nothing but skippable white space (or no text).
    Empty,
    /// Text with no first letter.
    None,
    /// The byte range of the letter unit starts at the first and ends at the second.
    At(usize, usize),
    /// Only preceding punctuation and spaces after the skipped white space, up to the end of
    /// the text: its byte range.
    Punct(usize, usize),
}

/// The letter unit of `text` (see the module docs).
fn split(text: &str, ws: WhiteSpaceCollapse) -> Split {
    let skippable = |c: char| match ws {
        WhiteSpaceCollapse::Collapse => crate::whitespace::is_collapsible_ws(c),
        WhiteSpaceCollapse::PreserveBreaks => c == ' ' || c == '\t',
        _ => false,
    };
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if skippable(c) {
            start = i + c.len_utf8();
        } else {
            break;
        }
    }
    if start == text.len() {
        return Split::Empty;
    }
    // Preceding punctuation (any P*) and typographic spaces (Zs other than U+3000).
    let mut at = start;
    while let Some(c) = text[at..].chars().next() {
        if is_preceding_punctuation(c) || is_preceding_space(c) {
            at += c.len_utf8();
        } else {
            break;
        }
    }
    let Some(c) = text[at..].chars().next() else {
        return Split::Punct(start, at);
    };
    if c.is_whitespace() || c.is_control() {
        return Split::None;
    }
    let mut end = consume_marks(text, at + c.len_utf8());
    // Following punctuation (P* except Ps and Pd) with intervening typographic spaces (Zs other
    // than U+3000 and word separators). A run of spaces is only part of the unit when a
    // following punctuation character comes after it; trailing spaces stay outside.
    loop {
        let mut probe = end;
        while let Some(c) = text[probe..].chars().next() {
            if is_combining_mark(c) || is_following_space(c) {
                probe += c.len_utf8();
            } else {
                break;
            }
        }
        let Some(c) = text[probe..].chars().next() else {
            break;
        };
        if !is_following_punctuation(c) {
            break;
        }
        end = consume_marks(text, probe + c.len_utf8());
    }
    Split::At(start, end)
}

/// Byte offset after the run of combining marks starting at `at`.
fn consume_marks(text: &str, mut at: usize) -> usize {
    while let Some(c) = text[at..].chars().next() {
        if is_combining_mark(c) {
            at += c.len_utf8();
        } else {
            break;
        }
    }
    at
}

fn is_combining_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x300..=0x36F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

/// Whether `c` is punctuation that may precede the first letter: every P* category.
fn is_preceding_punctuation(c: char) -> bool {
    punctuation(c).is_some()
}

/// Whether `c` is punctuation that may follow the first letter: P* except Ps and Pd.
fn is_following_punctuation(c: char) -> bool {
    punctuation(c).is_some_and(Punctuation::follows_first_letter)
}

/// Whether `c` is a space separator (Zs) that may precede the first letter: every Zs except
/// U+3000 IDEOGRAPHIC SPACE.
fn is_preceding_space(c: char) -> bool {
    is_space_separator(c) && c != '\u{3000}'
}

/// Whether `c` is a space separator (Zs) that may intervene between the first letter and a
/// following punctuation character: every Zs except U+3000 IDEOGRAPHIC SPACE and the word
/// separators U+0020 SPACE and U+00A0 NO-BREAK SPACE.
fn is_following_space(c: char) -> bool {
    is_space_separator(c) && !matches!(c, '\u{3000}' | '\u{20}' | '\u{a0}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_css::WhiteSpace;

    fn unit(t: &str, ws: WhiteSpace) -> Option<&str> {
        match split(t, ws.collapse()) {
            Split::At(a, b) => Some(&t[a..b]),
            _ => None,
        }
    }

    #[test]
    fn punctuation_belongs_to_the_letter() {
        let n = WhiteSpace::Normal;
        assert_eq!(unit("Hello", n), Some("H"));
        assert_eq!(unit("\"Hello\"", n), Some("\"H"));
        assert_eq!(unit("(\u{201C}Hi", n), Some("(\u{201C}H"));
        assert_eq!(unit("A.", n), Some("A."));
        assert_eq!(unit("A?!", n), Some("A?!"));
        assert_eq!(unit("1984", n), Some("1"));
        assert_eq!(unit("\u{BF}Que?", n), Some("\u{BF}Q"));
        assert_eq!(unit("e\u{301}x", n), Some("e\u{301}"));
        // Every P* class precedes the letter: dash (Pd) and connector (Pc) punctuation too.
        assert_eq!(unit("-x", n), Some("-x"));
        assert_eq!(unit("_x", n), Some("_x"));
        assert_eq!(unit("\u{203F}x", n), Some("\u{203F}x"));
        // Opening punctuation (Ps) and dashes (Pd) do not follow the letter.
        assert_eq!(unit("A-", n), Some("A"));
        assert_eq!(unit("A(", n), Some("A"));
        assert_eq!(unit("A_", n), Some("A_"));
        // Punctuation from scripts and planes the old table did not cover.
        assert_eq!(unit("\u{2986}T\u{2986}est", n), Some("\u{2986}T\u{2986}"));
        assert_eq!(unit("\u{29DB}T", n), Some("\u{29DB}T"));
        assert_eq!(unit("\u{FE3A}T\u{FE3A}est", n), Some("\u{FE3A}T\u{FE3A}"));
        assert_eq!(unit("\u{2E03}T\u{2E03}est", n), Some("\u{2E03}T\u{2E03}"));
        assert_eq!(unit("\u{2E02}T\u{2E02}est", n), Some("\u{2E02}T\u{2E02}"));
        assert_eq!(unit("\u{55A}T\u{55A}est", n), Some("\u{55A}T\u{55A}"));
        // Any number of preceding punctuation characters are taken along.
        assert_eq!(
            unit("\u{2986}\u{2988}\u{298A}T", n),
            Some("\u{2986}\u{2988}\u{298A}T")
        );
        // Supplementary-plane punctuation (Aegean word separator, Po).
        assert_eq!(
            unit("\u{10100}T\u{10100}est", n),
            Some("\u{10100}T\u{10100}")
        );
        assert_eq!(unit("\u{1DA87}T", n), Some("\u{1DA87}T"));
    }

    #[test]
    fn typographic_spaces_join_only_before_punctuation() {
        let n = WhiteSpace::Normal;
        // Preceding Zs (other than U+3000) joins the letter, with or without punctuation.
        assert_eq!(unit("\u{2003}Hi", n), Some("\u{2003}H"));
        assert_eq!(unit("\u{A0}Hi", n), Some("\u{A0}H"));
        assert_eq!(unit("\" Hi", n), Some("\" H"));
        assert_eq!(unit("\"\u{2003}\u{2004}Hi", n), Some("\"\u{2003}\u{2004}H"));
        // Intervening Zs after the letter is kept only when following punctuation comes next.
        assert_eq!(unit("T\u{2003}\"est", n), Some("T\u{2003}\""));
        assert_eq!(
            unit("T\u{2003}\u{2004}\"est", n),
            Some("T\u{2003}\u{2004}\"")
        );
        assert_eq!(unit("T\u{2003}est", n), Some("T"));
        assert_eq!(unit("T\u{2003}", n), Some("T"));
        // U+3000, space and no-break space are not intervening spaces after the letter.
        assert_eq!(unit("T\u{3000}\"est", n), Some("T"));
        assert_eq!(unit("T \"est", n), Some("T"));
        assert_eq!(unit("T\u{A0}\"est", n), Some("T"));
        // U+3000 does not precede the first letter either.
        assert!(matches!(
            split("\u{3000}Hi", WhiteSpaceCollapse::Collapse),
            Split::None
        ));
    }

    #[test]
    fn white_space_and_missing_letters() {
        assert_eq!(unit("  \n Hi", WhiteSpace::Normal), Some("H"));
        assert!(matches!(
            split("  \n ", WhiteSpace::Normal.collapse()),
            Split::Empty
        ));
        assert!(matches!(
            split("", WhiteSpace::Normal.collapse()),
            Split::Empty
        ));
        assert!(matches!(
            split("\"", WhiteSpace::Normal.collapse()),
            Split::Punct(0, 1)
        ));
        // Preserved white space before the letter is intervening typographic space.
        assert_eq!(unit("\" x", WhiteSpace::Normal), Some("\" x"));
        assert_eq!(unit("  Hi", WhiteSpace::Pre), Some("  H"));
        assert!(matches!(
            split("\nHi", WhiteSpace::PreLine.collapse()),
            Split::None
        ));
        assert_eq!(unit("  Hi", WhiteSpace::PreLine), Some("H"));
    }

    #[test]
    fn split_handles_every_code_point() {
        let mut text = String::new();
        for cp in 0..=0x10FFFF {
            let Some(c) = char::from_u32(cp) else {
                continue;
            };
            text.clear();
            text.push(c);
            text.push('T');
            text.push(c);
            for ws in [WhiteSpace::Normal, WhiteSpace::Pre] {
                let _ = split(&text, ws.collapse());
            }
        }
    }
}
