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

/// HTML §2.4.4.4 "rules for parsing non-negative integers": skip ASCII white space, an
/// optional `+`, then one or more ASCII digits; the rest of the string is ignored. `None`
/// when there is no digit (a leading `-` is an error). Values past `u32::MAX` saturate,
/// since canvas dimensions are unsigned; the loop stops as soon as it passes that bound.
fn non_negative_integer(text: &str) -> Option<u32> {
    let text = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let text = text.strip_prefix('+').unwrap_or(text);
    let mut any = false;
    let mut value: u64 = 0;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        any = true;
        value = value * 10 + u64::from(byte - b'0');
        if value > u64::from(u32::MAX) {
            return Some(u32::MAX);
        }
    }
    any.then_some(value as u32)
}

impl Document {
    /// The intrinsic size of the canvas element `id` (HTML §4.12.5) or the placeholder size
    /// of a `<video>` element: the `width` and `height` attributes parsed as non-negative
    /// integers, defaulting to 300 x 150 when missing or invalid.
    pub fn canvas_size(&self, id: NodeId) -> (u32, u32) {
        let dim = |name: &str, default| {
            self.element(id)
                .and_then(|e| e.attr(name))
                .and_then(non_negative_integer)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_dimensions_follow_html_integer_parsing() {
        assert_eq!(non_negative_integer("300"), Some(300));
        assert_eq!(non_negative_integer("  \t+40px"), Some(40));
        assert_eq!(non_negative_integer("50%"), Some(50));
        assert_eq!(non_negative_integer("0"), Some(0));
        assert_eq!(non_negative_integer("007"), Some(7));
        assert_eq!(non_negative_integer("-5"), None);
        assert_eq!(non_negative_integer(""), None);
        assert_eq!(non_negative_integer("+ 5"), None);
        assert_eq!(non_negative_integer("abc"), None);
        // Out of range values saturate, and a hostile string takes bounded work.
        assert_eq!(non_negative_integer("99999999999999999999"), Some(u32::MAX));
        assert_eq!(
            non_negative_integer(&"0".repeat(10_000)),
            Some(0),
            "leading zeros are skipped without overflowing"
        );
        assert_eq!(
            non_negative_integer(&format!("{}9", "0".repeat(100_000))),
            Some(9)
        );
    }

    #[test]
    fn canvas_size_uses_defaults_for_missing_and_invalid_attributes() {
        let mut d = Document::new();
        let c = d.create_element("canvas", vec![]);
        assert_eq!(d.canvas_size(c), (300, 150));
        d.set_attribute(c, "width", " 80px ");
        d.set_attribute(c, "height", "+25");
        assert_eq!(d.canvas_size(c), (80, 25));
        d.set_attribute(c, "width", "-1");
        d.set_attribute(c, "height", "abc");
        assert_eq!(d.canvas_size(c), (300, 150));
        d.set_attribute(c, "width", "0");
        d.set_attribute(c, "height", "0");
        assert_eq!(d.canvas_size(c), (0, 0));
    }
}
