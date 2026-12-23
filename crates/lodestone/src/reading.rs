//! Optional reading reflow. Use the author's responsive layout and ordinary
//! page zoom. Never remove an overlay, change hit testing or rewrite a page.
use crate::{Page, View, selection};
use lode_css::Position;
use lode_dom::{NodeData, NodeId};
use lode_layout::Point;

#[derive(Default)]
struct ReadingSample {
    blocked: Option<NodeId>,
    target_visible: bool,
}

impl Page {
    // At most 16 large runs and 4 hit stacks per run in the first viewport.
    // Confirm the text *actually* hits, including transforms and clips. Avoid
    // treating ancestor backgrounds as obstructions or zooming past controls.
    fn reading_sample(&self, target: Option<NodeId>) -> ReadingSample {
        let doc = &self.document;
        let size = self.layout.viewport;
        let mut sample = ReadingSample::default();
        let runs = selection::collect_runs(doc, &self.styles, &self.layout);
        // A rendered text run belonging to an img is its fallback, even
        // when src was present but undecodable. Bound the join with hits.
        let labels: Vec<_> = runs
            .iter()
            .filter(|r| {
                r.frag.visible
                    && doc.is_element(r.node, "img")
                    && r.line.y < size.height
                    && r.line.y + r.line.height > 0.
            })
            .take(32)
            .collect();
        for run in runs
            .iter()
            .filter(|r| {
                r.frag.visible
                    && r.frag.font_size >= 24.0
                    && r.frag.width >= 12.0
                    && r.line.y < size.height
                    && r.line.y + r.line.height > 0.
                    && r.origin_x < size.width
                    && r.origin_x + r.frag.width > 0.
                    && matches!(doc.data(r.node), NodeData::Text(_))
                    && !r.frag.text.trim().is_empty()
            })
            .take(16)
        {
            for (dx, dy) in [(0.1, 0.25), (0.3, 0.5), (0.7, 0.5), (0.9, 0.25)] {
                let x = run.origin_x + dx * run.frag.width;
                let y = run.line.y + dy * run.line.height;
                if x < 0. || y < 0. || x >= size.width || y >= size.height {
                    continue;
                }
                let stack = self.hit_map.hit_stack_scrolled(x, y, Point::default());
                let Some(index) = stack.iter().position(|&n| n == run.node) else {
                    continue;
                };
                if index == 0 && Some(run.node) == target {
                    sample.target_visible = true;
                }
                // A missing image's alternative text may extend across the
                // next heading. It can paint underneath the heading as well.
                let label = labels.iter().any(|r| {
                    r.origin_x <= x
                        && x < r.origin_x + r.frag.width
                        && r.line.y <= y
                        && y < r.line.y + r.line.height
                        && stack.contains(&r.node)
                });
                let decoration = stack[..index].iter().any(|&n| {
                    doc.get(n).is_some_and(|node| node.first_child().is_none())
                        && doc.element(n).is_some_and(|e| {
                            matches!(e.name.as_str(), "div" | "span")
                                && ["role", "tabindex", "contenteditable", "onclick"]
                                    .iter()
                                    .all(|k| e.attr(k).is_none())
                        })
                        && self
                            .styles
                            .get(n)
                            .is_some_and(|s| s.position == Position::Absolute && s.has_transform())
                });
                if label || decoration {
                    sample.blocked = Some(run.node);
                    return sample;
                }
            }
        }
        sample
    }
}

impl View {
    /// Try responsive reflow for large text obscured by transformed decoration
    /// or missing-image labels at the top of a page. Returns true if zoom was
    /// changed. Use once after loading. Never overrides existing page zoom.
    /// Like manual zoom, trials can fire resize events and reselect assets.
    pub fn fit_reading(&mut self) -> bool {
        if self.zoom() != 1.0 || self.scroll_y != 0.0 {
            return false;
        }
        let Some(node) = self
            .page
            .as_ref()
            .and_then(|p| p.reading_sample(None).blocked)
        else {
            return false;
        };
        for zoom in [1.1, 1.5] {
            self.set_zoom(zoom);
            if let Some(page) = &self.page {
                let result = page.reading_sample(Some(node));
                if result.target_visible && result.blocked.is_none() {
                    return true;
                }
            }
        }
        self.set_zoom(1.0);
        false
    }
}
