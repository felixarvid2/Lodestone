//! Basic shapes and bounded text outlines in SVG user units.
use crate::{N, attr, path};
use tiny_skia::{Path, PathBuilder, Rect};

pub fn shape(n: N<'_>, (w, h): (f32, f32), left: &mut usize) -> Option<Path> {
    let x = |k| attr(n, k, w);
    let y = |k| attr(n, k, h);
    let mut b = PathBuilder::new();
    *left = left.checked_sub(1)?;
    match n.tag_name().name() {
        "rect" => {
            let (x0, y0, dx, dy) = (x("x"), y("y"), x("width"), y("height"));
            let r = Rect::from_xywh(x0, y0, dx, dy)?;
            let rx = if n.has_attribute("rx") {
                x("rx")
            } else {
                y("ry")
            }
            .min(dx / 2.);
            let ry = if n.has_attribute("ry") {
                y("ry")
            } else {
                x("rx")
            }
            .min(dy / 2.);
            if rx <= 0. || ry <= 0. {
                return Some(PathBuilder::from_rect(r));
            }
            let (x1, y1) = (r.right(), r.bottom());
            let (a, c) = (rx * 0.44771525, ry * 0.44771525);
            b.move_to(x0 + rx, y0);
            b.line_to(x1 - rx, y0);
            b.cubic_to(x1 - a, y0, x1, y0 + c, x1, y0 + ry);
            b.line_to(x1, y1 - ry);
            b.cubic_to(x1, y1 - c, x1 - a, y1, x1 - rx, y1);
            b.line_to(x0 + rx, y1);
            b.cubic_to(x0 + a, y1, x0, y1 - c, x0, y1 - ry);
            b.line_to(x0, y0 + ry);
            b.cubic_to(x0, y0 + c, x0 + a, y0, x0 + rx, y0);
            b.close();
        }
        "circle" => {
            return PathBuilder::from_circle(
                x("cx"),
                y("cy"),
                attr(n, "r", w.hypot(h) / std::f32::consts::SQRT_2),
            );
        }
        "ellipse" => {
            let (a, b) = (x("rx"), y("ry"));
            return PathBuilder::from_oval(Rect::from_xywh(
                x("cx") - a,
                y("cy") - b,
                2. * a,
                2. * b,
            )?);
        }
        "line" => {
            b.move_to(x("x1"), y("y1"));
            b.line_to(x("x2"), y("y2"))
        }
        "polyline" | "polygon" => {
            let pts = path::numbers(n.attribute("points")?, *left * 2)?;
            *left = left.checked_sub(pts.len() / 2)?;
            for (i, p) in pts.chunks_exact(2).enumerate() {
                if i == 0 {
                    b.move_to(p[0], p[1])
                } else {
                    b.line_to(p[0], p[1])
                }
            }
            if n.has_tag_name("polygon") {
                b.close()
            }
        }
        "path" => return path::parse(n.attribute("d")?, left),
        _ => return None,
    }
    b.finish()
}
