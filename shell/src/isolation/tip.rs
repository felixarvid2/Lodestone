//! What is wrong with the first field that kept a form from being sent, in a box at the field.
//! The renderer paints it into its own frame: the browser's own surfaces never show it.
use lode_ipc::Size;
use lodestone::{AllowAll, Engine, NodeHandle, Url, View, ViewConfig};
use std::time::{Duration, Instant};

const SHOWN: Duration = Duration::from_secs(8);
const MAX_CHARS: usize = 300;
const HTML: &str = "<!doctype html><style>body{margin:0}#tip{display:inline-block;max-width:260px;\
    box-sizing:border-box;padding:8px 12px;border:1px solid #56606e;background:#fffdf3;\
    color:#17202c;font:14px/20px sans-serif;overflow-wrap:anywhere}</style><div id=tip></div>";
/// Room for the longest message at the widest letters.
const ROOM: (f32, f32) = (260., 800.);

pub(super) struct Tip {
    node: NodeHandle,
    pub text: String,
    pub until: Instant,
    /// The painted box and its size, for the scale it was made at.
    image: Vec<u8>,
    size: (usize, usize),
    scale: f32,
}

impl Tip {
    pub fn new(engine: &Engine, scale: f32, node: NodeHandle, message: &str) -> Self {
        let text: String = message
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_CHARS)
            .collect();
        let config = ViewConfig {
            width: (ROOM.0 * scale).ceil() as u32,
            height: (ROOM.1 * scale).ceil() as u32,
            scale_factor: scale,
        };
        let mut ui = engine.create_view(config, Box::new(AllowAll));
        ui.load_html(HTML, Url::parse("about:blank").unwrap());
        let tip = ui.mutate(|doc| {
            let tip = doc.element_by_id("tip")?;
            let words = doc.create_text(&text);
            doc.append_child(tip, words);
            Some(tip)
        });
        let frame = ui.render();
        let rect = tip
            .flatten()
            .and_then(|t| ui.viewport_rect(t))
            .unwrap_or_default();
        let size = (
            ((rect.width * scale).round() as usize).min(frame.width as usize),
            ((rect.height * scale).round() as usize).min(frame.height as usize),
        );
        let image = (frame
            .rgba
            .chunks_exact(frame.width as usize * 4)
            .take(size.1))
        .flat_map(|row| &row[..size.0 * 4])
        .copied()
        .collect();
        Self {
            node,
            text,
            until: Instant::now() + SHOWN,
            image,
            size,
            scale,
        }
    }

    /// Paints it below its field, or above when there is no room; not when the field is gone or
    /// out of view.
    pub fn paint(&self, view: &View, out: Size, rgba: &mut [u8]) {
        let (width, height) = (out.width as i64, out.height as i64);
        let (w, h) = (self.size.0 as i64, self.size.1 as i64);
        let Some(field) = view.viewport_rect(self.node) else {
            return;
        };
        // The zoom is in the effective scale.
        let k = view.effective_scale();
        let px = |v: f32| (v * k).round() as i64;
        let gap = (4. * self.scale).round() as i64;
        let (top, bottom) = (px(field.y), px(field.y + field.height));
        if bottom <= 0 || top >= height || w > width {
            return;
        }
        let x = px(field.x).clamp(0, width - w);
        let below = bottom + gap;
        let y = if below + h <= height {
            below
        } else {
            top - gap - h
        };
        for row in 0..h {
            let line = y + row;
            if (0..height).contains(&line) {
                let to = ((line * width + x) * 4) as usize;
                let from = (row * w * 4) as usize;
                let len = (w * 4) as usize;
                rgba[to..to + len].copy_from_slice(&self.image[from..from + len]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_is_painted_at_its_field_and_inside_the_frame() {
        let engine = Engine::new(Default::default());
        for (scale, zoom) in [(1., 1.), (2., 1.5)] {
            let (width, height) = ((300. * scale) as u32, (200. * scale) as u32);
            let config = ViewConfig {
                width,
                height,
                scale_factor: scale,
            };
            let mut view = engine.create_view(config, Box::new(AllowAll));
            view.set_zoom(zoom);
            let mut paint = |style: &str| {
                view.load_html(
                    &format!("<!doctype html><input id=i style='position:absolute;{style}'>"),
                    Url::parse("about:blank").unwrap(),
                );
                let field = view.mutate(|d| d.element_by_id("i")).unwrap().unwrap();
                let mut frame = view.render();
                let before = frame.rgba.clone();
                let tip = Tip::new(&engine, scale, field, "Fill in <b>this</b>\n field");
                assert_eq!(tip.text, "Fill in <b>this</b> field");
                assert!(tip.size.1 as f32 >= 36. * scale && tip.size.0 as f32 <= 261. * scale);
                let size = Size {
                    width,
                    height,
                    scale,
                };
                tip.paint(&view, size, &mut frame.rgba);
                // The rows it changed, in CSS px of the window.
                let row = width as usize * 4;
                let rows: Vec<usize> = (0..height as usize)
                    .filter(|y| frame.rgba[y * row..][..row] != before[y * row..][..row])
                    .collect();
                let at = |y: Option<&usize>| y.map(|&y| y as f32 / scale);
                (at(rows.first()), at(rows.last()))
            };
            let (top, bottom) = paint("left:0;top:10px;height:20px;border:0;padding:0");
            assert_eq!(top, Some(30. * zoom + 4.));
            assert!(bottom.unwrap() < 200.);
            // Above the field at the bottom, wherever the field is across.
            let (_, bottom) = paint("left:150px;bottom:0;height:20px;border:0;padding:0");
            assert!((bottom.unwrap() - (200. - 20. * zoom - 5.)).abs() <= 1.);
            // Nothing for a field that is out of view.
            assert_eq!(paint("left:0;top:900px"), (None, None));
            assert_eq!(paint("display:none"), (None, None));
        }
    }
}
