//! Project DOM boundary points into the same shaped runs used by selection.
//! The CSS cascade resolves each name independently of the mutable registry.
use super::{Document, HashMap, LayoutBox, NodeData, NodeId, Page, boundaries, collect_runs};
use lode_css::{HighlightStyle, StyledDocument};
use lode_layout::HighlightSpan;
use std::sync::Arc;

type Point = (usize, usize);
struct Order {
    before: lode_dom::NodeMap<usize>,
    count: usize,
}
impl Order {
    fn new(d: &Document) -> Self {
        let mut before = lode_dom::NodeMap::default();
        let mut count = 0;
        for n in d.descendants(d.root()) {
            before.insert(n, count);
            if matches!(d.data(n), NodeData::Text(_)) {
                count += 1;
            }
        }
        Self { before, count }
    }
    fn boundary(
        &self,
        d: &Document,
        (n, offset): (NodeId, usize),
        work: &mut usize,
    ) -> Option<Point> {
        let index = *self.before.get(&n)?;
        if let NodeData::Text(text) = d.data(n) {
            let mut utf16 = 0;
            for (i, c) in text.chars().enumerate() {
                if utf16 >= offset {
                    return Some((index, i));
                }
                *work = work.checked_sub(1)?;
                utf16 += c.len_utf16();
            }
            return (utf16 == offset).then_some((index + 1, 0));
        }
        let mut child = d.first_dom_child(n);
        for _ in 0..offset {
            *work = work.checked_sub(1)?;
            child = d.node(child?).next_sibling();
        }
        if let Some(id) = child {
            return Some((*self.before.get(&id)?, 0));
        }
        let mut cur = Some(n);
        while let Some(id) = cur {
            if let Some(next) = d.node(id).next_sibling() {
                return Some((*self.before.get(&next)?, 0));
            }
            cur = d.node(id).parent();
        }
        Some((self.count, 0))
    }
}
fn inherited(
    d: &Document,
    styles: &StyledDocument,
    node: NodeId,
    name: &str,
    work: &mut usize,
) -> Option<Arc<HighlightStyle>> {
    let mut result = HighlightStyle {
        color: None,
        background: None,
        decoration: None,
        shadows: None,
    };
    let mut found = false;
    for ancestor in d.flat_ancestors(node) {
        *work = work.checked_sub(1)?;
        if let Some(s) = styles.highlight_style(ancestor, name) {
            found = true;
            result.color = result.color.or(s.color);
            result.background = result.background.or(s.background);
            result.decoration = result.decoration.or(s.decoration);
            if result.shadows.is_none() {
                result.shadows.clone_from(&s.shadows);
            }
        }
    }
    found.then(|| Arc::new(result))
}

type Marks = HashMap<usize, Vec<HighlightSpan>>;
fn marks(p: &Page) -> Marks {
    let doc = &p.document;
    let order = Order::new(doc);
    let mut work = 2_000_000usize;
    let intervals: Vec<_> = doc
        .highlights()
        .filter_map(|(name, [a, b])| {
            let lo = order.boundary(doc, a, &mut work)?;
            let hi = order.boundary(doc, b, &mut work)?;
            (lo < hi).then_some((name, lo, hi))
        })
        .collect();
    let mut result = Marks::new();
    if intervals.is_empty() {
        return result;
    }
    let mut spans = 0;
    for (i, r) in collect_runs(doc, &p.styles, &p.layout).iter().enumerate() {
        if r.len == 0 {
            continue;
        }
        let Some(&o) = order.before.get(&r.node) else {
            continue;
        };
        let mut stops = None;
        let mut last = None;
        for &(name, (start, a), (end, b)) in &intervals {
            if work == 0 || spans == 16384 {
                return result;
            }
            work -= 1;
            if o < start || o > end {
                continue;
            }
            let x = if o == start {
                a.saturating_sub(r.start)
            } else {
                0
            };
            let y = if o == end {
                b.saturating_sub(r.start).min(r.len)
            } else {
                r.len
            };
            if x >= y {
                continue;
            }
            let Some(style) = inherited(doc, &p.styles, r.node, name, &mut work) else {
                continue;
            };
            let bx = stops.get_or_insert_with(|| boundaries(r.frag));
            let (Some(&l), Some(&h)) = (bx.get(x), bx.get(y)) else {
                continue;
            };
            let (start, end) = (l.min(h), l.max(h));
            let row = result.entry(i).or_default();
            if last == Some(name)
                && let Some(prev) = row.last_mut()
                && start <= prev.end
                && end >= prev.start
            {
                prev.start = prev.start.min(start);
                prev.end = prev.end.max(end);
                continue;
            }
            if row.len() == 32 {
                break;
            }
            last = Some(name);
            row.push(HighlightSpan { start, end, style });
            spans += 1;
        }
    }
    result
}
/// Marks the text the URL names, above the page's own highlights.
fn mark_passages(p: &Page, marks: &mut Marks) {
    let mut wanted: HashMap<NodeId, Vec<(usize, usize)>> = HashMap::new();
    for piece in p.text_fragments.found().iter().flatten() {
        wanted.entry(piece.node()).or_default().push(piece.range());
    }
    let style = Arc::new(HighlightStyle {
        color: Some(crate::text_fragment::TEXT),
        background: Some(crate::text_fragment::BACKGROUND),
        decoration: None,
        shadows: None,
    });
    let runs = collect_runs(&p.document, &p.styles, &p.layout);
    for (i, r) in runs.iter().enumerate().filter(|(_, r)| r.len > 0) {
        let Some(ranges) = wanted.get(&r.node) else {
            continue;
        };
        let stops = boundaries(r.frag);
        for &(a, b) in ranges {
            let (a, b) = (
                a.saturating_sub(r.start),
                b.saturating_sub(r.start).min(r.len),
            );
            let (true, Some(&l), Some(&h)) = (a < b, stops.get(a), stops.get(b)) else {
                continue;
            };
            marks.entry(i).or_default().push(HighlightSpan {
                start: l.min(h),
                end: l.max(h),
                style: style.clone(),
            });
        }
    }
}
fn attach(b: &mut LayoutBox, marks: &mut Marks, i: &mut usize) {
    for line in &mut b.lines {
        for f in &mut line.fragments {
            f.custom = marks.remove(i).map(Arc::from);
            *i += 1;
        }
        for a in &mut line.atomics {
            attach(&mut a.layout, marks, i);
        }
    }
    for c in &mut b.children {
        attach(c, marks, i);
    }
}
impl Page {
    pub(crate) fn apply_custom_marks(&mut self) {
        let any = self.document.highlights().next().is_some();
        let passages = !self.text_fragments.found().is_empty();
        if !any && !passages && !self.custom_marked {
            return;
        }
        let mut spans = if any { marks(self) } else { Marks::new() };
        if passages {
            mark_passages(self, &mut spans);
        }
        self.custom_marked = !spans.is_empty();
        if let Some(root) = self.layout.root.as_mut() {
            attach(root, &mut spans, &mut 0);
        }
    }
}
