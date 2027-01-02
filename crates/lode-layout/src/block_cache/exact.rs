//! Single-position entries for formatting contexts with observable side effects.
//! Use the input box tree, including atomic subtrees, rather than pairing its
//! children with output boxes. Float retries can change that pairing. The
//! ordinary two-position cache remains the fast path for simple content.

use super::*;
use crate::block::{FloatRect, Floats as FloatState};

#[derive(PartialEq)]
enum Token {
    Block(
        BoxKind,
        Option<NodeId>,
        crate::BoxOrder,
        SharedStyle,
        Option<ReplacedContent>,
    ),
    Marker(MarkerSpec, Option<SharedStyle>),
    Children(usize),
    Inline(usize),
    Text(NodeId, SharedStyle, Arc<str>, bool, bool, bool),
    /// With the index of the float it is the marker of.
    Open(NodeId, SharedStyle, u32, Option<usize>),
    /// The number of floats in the lines.
    Floats(usize),
    Close,
    Break(lode_css::Clear),
    Atomic(bool),
}

pub(super) struct Snapshot {
    tokens: Vec<Token>,
    incoming: FloatState,
    outgoing: FloatState,
    retries: usize,
}

impl Snapshot {
    pub(super) fn changed(&self, changed: &HashSet<u32>) -> bool {
        self.tokens
            .iter()
            .any(|k| matches!(k,Token::Text(n,..) if changed.contains(&(n.index() as u32))))
    }

    pub(super) fn matches<T: TextSystem>(
        &self,
        engine: &BlockLayout<'_, T>,
        root: &BoxNode,
    ) -> bool {
        engine.float_relayouts.get() > self.retries
            && self.incoming == *engine.floats.borrow()
            && inputs(engine.doc, root).is_some_and(|(tokens, _)| tokens == self.tokens)
    }

    pub(super) fn replay<T: TextSystem>(&self, engine: &BlockLayout<'_, T>) {
        engine
            .float_relayouts
            .set(engine.float_relayouts.get() - self.retries);
        engine.floats.replace(self.outgoing.clone());
    }

    pub(super) fn capture<T: TextSystem>(
        engine: &BlockLayout<'_, T>,
        root: &BoxNode,
        layout: &LayoutBox,
        incoming: FloatState,
        before: usize,
    ) -> Option<(Self, usize)> {
        let left = engine.float_relayouts.get();
        if left == 0 {
            return None;
        }
        let (tokens, mut bytes) = inputs(engine.doc, root)?;
        let outgoing = engine.floats.borrow().clone();
        bytes += size_of::<Self>()
            + size_of::<Container>()
            + size_of::<AtY>()
            + tokens.capacity() * size_of::<Token>()
            + (incoming.len() + outgoing.len()) * size_of::<FloatRect>();
        let mut stack = vec![layout];
        while let Some(l) = stack.pop() {
            bytes += size_of::<LayoutBox>();
            stack.extend(&l.children);
            for line in l.lines.iter() {
                bytes += size_of_val(line)
                    + size_of_val(&*line.inline_boxes)
                    + size_of_val(&*line.atomics);
                for a in &line.atomics {
                    stack.push(&a.layout);
                }
                for f in &line.fragments {
                    bytes += size_of_val(f)
                        + size_of_val(&*f.decorations)
                        + size_of_val(&*f.shadows)
                        + f.text.len()
                        + size_of_val(&*f.glyphs);
                    if let Some(e) = &f.emphasis {
                        bytes += size_of_val(e) + size_of_val(&*e.glyphs);
                    }
                    if bytes > MAX_BYTES {
                        return None;
                    }
                }
            }
        }
        Some((
            Self {
                tokens,
                incoming,
                outgoing,
                retries: before - left,
            },
            bytes,
        ))
    }
}

fn charge(s: &SharedStyle) -> Option<usize> {
    let mut bytes = 0;
    for style in std::iter::once(s).chain(s.origin()) {
        if !other_lists(style)
            || !matches!(*style.background_urls, [] | [None])
            || style.text_decorations.len() > lode_css::MAX_TEXT_DECORATIONS
        {
            return None;
        }
        bytes += INLINE_STYLE_BYTES
            + size_of_val(&*style.text_shadow)
            + style.list_style_image.as_ref().map_or(0, |url| url.len());
    }
    Some(bytes)
}

/// Child counts delimit every subtree. Inline atomic boxes follow the item
/// list in reverse order, one for each Atomic token. Tree order is part of
/// the key even when layout moved a box onto a different line.
fn inputs(doc: &lode_dom::Document, root: &BoxNode) -> Option<(Vec<Token>, usize)> {
    let mut keys = Vec::new();
    let mut stack = vec![root];
    let mut boxes = MAX_CONTAINER_BOXES;
    let mut remaining = MAX_CONTAINER_TEXTS;
    let mut bytes = 0usize;
    while let Some(b) = stack.pop() {
        boxes = boxes.checked_sub(1)?;
        let s = &b.style;
        // Out-of-flow boxes, but for the floats in the lines.
        if !b.abs.iter().all(|a| crate::block::is_float(&a.node))
            || b.first_line.is_some()
            || b.inline_relative.is_some()
            || s.size_keywords.any()
            || s.is_multicol()
            || s.writing_mode.is_vertical()
            || s.effective_line_clamp().is_some()
            || s.effective_line_clamp_auto()
            || s.column_span != ColumnSpan::None
        {
            return None;
        }
        match b.kind {
            BoxKind::Block
                if matches!(s.display, Display::Block | Display::FlowRoot)
                    || s.display.is_list_item() => {}
            BoxKind::AnonymousBlock if !s.display.is_table() => {}
            BoxKind::InlineBlock if s.display == Display::InlineBlock || b.replaced().is_some() => {
            }
            _ => return None,
        }
        bytes += charge(s)?;
        match b.extra.as_deref() {
            Some(BoxExtra::Marker(spec, style)) => {
                if let Some(ms) = style {
                    bytes += charge(ms)?;
                }
                if matches!(spec,MarkerSpec::Text(t) if t.len()>MAX_TEXT) {
                    return None;
                }
                bytes += marker_cost(spec, style);
                keys.push(Token::Marker(spec.clone(), style.clone()));
            }
            Some(BoxExtra::Replaced(r)) => {
                if r.canvas_size.is_some() {
                    return None;
                }
                if let Some(image) = &r.image {
                    bytes = bytes.checked_add(image_bytes(image))?;
                }
            }
            Some(BoxExtra::Decor(_)) | None => {}
            _ => return None,
        }
        if bytes > MAX_BYTES {
            return None;
        }
        keys.push(Token::Block(
            b.kind,
            b.node,
            b.order,
            s.clone(),
            b.paint_content(),
        ));
        if !b.abs.is_empty() {
            if b.abs.len() + stack.len() > boxes {
                return None;
            }
            keys.push(Token::Floats(b.abs.len()));
            stack.extend(b.abs.iter().map(|a| &a.node));
        }
        match &b.content {
            BoxContent::Blocks(children) => {
                if children.len() + stack.len() > boxes {
                    return None;
                }
                keys.push(Token::Children(children.len()));
                stack.extend(children.iter().rev());
            }
            BoxContent::Inline(items) => {
                remaining = remaining.checked_sub(items.len())?;
                keys.push(Token::Inline(items.len()));
                for item in items {
                    keys.push(match item {
                        InlineItem::Text {
                            node,
                            style,
                            generated,
                            option_selected,
                            first_line: None,
                            marker: _,
                        } => {
                            bytes += charge(style)?;
                            let text = if let Some(g) = generated {
                                g.as_ref()
                            } else {
                                let NodeData::Text(t) = doc.data(*node) else {
                                    return None;
                                };
                                t.as_str()
                            };
                            if text.len() > MAX_TEXT {
                                return None;
                            }
                            bytes += text.len();
                            Token::Text(
                                *node,
                                style.clone(),
                                Arc::from(text),
                                generated.is_some(),
                                *option_selected,
                                greek_uppercase(doc, *node, style),
                            )
                        }
                        InlineItem::Open(o) if o.first_line.is_none() => {
                            bytes += charge(&o.style)?;
                            Token::Open(o.node, o.style.clone(), o.alpha.to_bits(), o.abs)
                        }
                        InlineItem::Close => Token::Close,
                        InlineItem::LineBreak(c) => Token::Break(*c),
                        InlineItem::Atomic(a) if stack.len() < boxes => {
                            stack.push(&a.node);
                            Token::Atomic(a.wrap)
                        }
                        _ => return None,
                    });
                    if bytes > MAX_BYTES {
                        return None;
                    }
                }
            }
        }
    }
    Some((keys, bytes))
}
