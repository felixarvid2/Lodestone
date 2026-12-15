//! Basic shapes and bounded text outlines in SVG user units.
use crate::{N, Style, attr, length, path};
use lode_text::{Family, FontContext, FontQuery, PathCmd};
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

pub fn text(s: &str, st: &Style<'_>, pen: &mut (f32, f32), left: &mut usize) -> Option<Path> {
    static FONTS: std::sync::OnceLock<FontContext> = std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(FontContext::with_bundled_fonts);
    let size = length(st.get("font-size"), 16.)
        .unwrap_or(16.)
        .clamp(0.1, 512.);
    let family = st.get("font-family").trim_matches(['\'', '"']);
    let query = FontQuery {
        family: match family {
            "serif" => Family::Serif,
            "monospace" => Family::Monospace,
            _ => Family::SansSerif,
        },
        weight: match st.get("font-weight") {
            "bold" | "700" => 700,
            _ => 400,
        },
        italic: st.get("font-style") == "italic",
    };
    let font = fonts.select_named(&query, &[family]);
    let run = fonts.shape(font, size, s);
    let shift = match st.get("text-anchor") {
        "middle" => run.width * 0.5,
        "end" => run.width,
        _ => 0.,
    };
    let mut b = PathBuilder::new();
    for g in run.glyphs {
        if let Some(outline) = fonts.glyph_outline(g.font, g.glyph_id, size) {
            *left = left.checked_sub(outline.commands.len())?;
            let (x, y) = (pen.0 + g.x_offset - shift, pen.1 - g.y_offset);
            for c in outline.commands {
                match c {
                    PathCmd::MoveTo(a, c) => b.move_to(x + a, y + c),
                    PathCmd::LineTo(a, c) => b.line_to(x + a, y + c),
                    PathCmd::QuadTo(a, c, d, e) => b.quad_to(x + a, y + c, x + d, y + e),
                    PathCmd::CurveTo(a, c, d, e, f, g) => {
                        b.cubic_to(x + a, y + c, x + d, y + e, x + f, y + g)
                    }
                    PathCmd::Close => b.close(),
                }
            }
        }
        pen.0 += g.x_advance;
    }
    b.finish()
}
