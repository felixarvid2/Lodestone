//! Premultiplied canvas backing stores. Origin cleanliness follows the pixels
//! and only a dimension reset can clear it.
use super::{Document, Mutation, NodeId};

#[derive(Clone, Debug)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub tainted: bool,
}

/// The rules for parsing non-negative integers (HTML): what follows the digits does not matter.
fn non_negative(text: &str) -> Option<u32> {
    let text = text.trim_start_matches([' ', '\t', '\n', '\x0c', '\r']);
    let digits = text.strip_prefix('+').unwrap_or(text);
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse().ok()
}

impl Document {
    pub fn canvas_size(&self, id: NodeId) -> (u32, u32) {
        let dim = |name: &str, default| {
            self.element(id)
                .and_then(|e| e.attr(name))
                .and_then(non_negative)
                .unwrap_or(default)
        };
        (dim("width", 300), dim("height", 150))
    }
    pub fn canvas_epoch(&self, id: NodeId) -> u32 {
        self.canvas_epochs.get(&id).copied().unwrap_or(0)
    }
    pub fn canvas(&self, id: NodeId) -> Option<&Canvas> {
        self.canvases.get(&id)
    }
    pub fn canvases(&self) -> impl Iterator<Item = (NodeId, &Canvas)> {
        self.canvases.iter().map(|(&id, c)| (id, c))
    }
    pub(super) fn reset_canvas(&mut self, id: NodeId, name: &str) {
        if matches!(name, "width" | "height") && self.is_element(id, "canvas") {
            self.canvases.remove(&id);
            let epoch = self.canvas_epochs.entry(id).or_default();
            *epoch = epoch.wrapping_add(1);
            self.record(Mutation::Canvas { node: id });
        }
    }
    pub fn draw_canvas(
        &mut self,
        id: NodeId,
        max_side: u32,
        max_pixels: u64,
    ) -> Option<&mut Canvas> {
        let (width, height) = self.canvas_size(id);
        if width == 0 || height == 0 || width > max_side || height > max_side {
            return None;
        }
        if !self.canvases.contains_key(&id) {
            let pixels = u64::from(width) * u64::from(height);
            let used = self
                .canvases
                .values()
                .map(|c| c.pixels.len() as u64 / 4)
                .sum::<u64>();
            if used + pixels > max_pixels {
                return None;
            }
            self.canvases.insert(
                id,
                Canvas {
                    width,
                    height,
                    pixels: vec![0; pixels as usize * 4],
                    tainted: false,
                },
            );
        }
        self.record(Mutation::Canvas { node: id });
        self.canvases.get_mut(&id)
    }
}
