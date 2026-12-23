//! Where the text of a `<text>` element goes (SVG 2 §11.5), for the drawing and for
//! [`crate::bounds`].
//!
//! White space is collapsed over the whole element unless it is preserved, each character can
//! have a position of its own (`x`, `y`, `dx`, `dy`), and `text-anchor` moves a whole chunk: the
//! text from one absolute position to the next. Not supported: `rotate`, `textLength`,
//! `<textPath>`, vertical and right-to-left text.
use crate::style::Style;
use crate::{MAX_DEPTH, N, Scene, length, svg};
use lode_text::{Family, FontContext, FontId, FontQuery, PathCmd, ShapedRun};
use std::collections::BTreeMap;
use std::rc::Rc;
use tiny_skia::{Path, PathBuilder};

fn fonts() -> &'static FontContext {
    static FONTS: std::sync::OnceLock<FontContext> = std::sync::OnceLock::new();
    FONTS.get_or_init(FontContext::with_bundled_fonts)
}

/// A `<text>` element or one in it.
pub(crate) struct Element<'a> {
    pub node: N<'a>,
    /// The element around it; the first one is the `<text>` itself.
    pub parent: usize,
    style: Rc<Style<'a>>,
    /// Its characters after white space is collapsed.
    chars: (usize, usize),
}

/// Text that is drawn at once: of one element, from one position on.
pub(crate) struct Piece<'a> {
    pub element: usize,
    pub style: Rc<Style<'a>>,
    font: FontId,
    size: f32,
    run: ShapedRun,
    /// Extra space after every character.
    spacing: f32,
    /// Where it starts: the alphabetic baseline.
    x: f32,
    y: f32,
}

/// A position given with the attributes of an element.
#[derive(Clone, Copy, Default)]
struct Position {
    x: Option<f32>,
    y: Option<f32>,
    dx: Option<f32>,
    dy: Option<f32>,
}

fn font_size(s: &Style<'_>) -> f32 {
    length(s.get("font-size"), 16.)
        .unwrap_or(16.)
        .clamp(0.1, 512.)
}

/// The list of lengths in the attribute `key` of `n`, in a viewport that is `base` that way.
fn list(n: N<'_>, key: &str, base: f32, font_size: f32) -> Vec<f32> {
    let value = n.attribute(key).unwrap_or("");
    value
        .split([' ', ',', '\t', '\n', '\r'])
        .filter(|v| !v.is_empty())
        .map_while(|v| {
            let em = v.strip_suffix("em").and_then(|v| v.parse::<f32>().ok());
            em.map(|v| v * font_size).or_else(|| length(v, base))
        })
        .filter(|v| v.is_finite())
        .collect()
}

/// The text before white space is collapsed, by element.
#[derive(Default)]
struct Source<'a> {
    elements: Vec<Element<'a>>,
    chars: Vec<(char, usize)>,
    /// White space that waits for what comes after it: the element it is of.
    space: Option<usize>,
}

impl<'a> Scene<'a> {
    fn text_of(
        &mut self,
        n: N<'a>,
        style: Rc<Style<'a>>,
        (parent, depth): (usize, usize),
        out: &mut Source<'a>,
    ) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let at = out.elements.len();
        let start = out.chars.len();
        out.elements.push(Element {
            node: n,
            parent,
            style: style.clone(),
            chars: (start, start),
        });
        let preserve = style.get("white-space") == "pre";
        for child in n.children() {
            self.visit(child)?;
            if child.is_text() {
                let text = child.text().unwrap_or("");
                self.text_bytes = self.text_bytes.checked_sub(text.len())?;
                for c in text.chars() {
                    if !matches!(c, ' ' | '\t' | '\n' | '\r') {
                        if let Some(of) = out.space.take() {
                            out.chars.push((' ', of));
                        }
                        out.chars.push((c, at));
                    } else if preserve {
                        out.chars.push((' ', at));
                    } else if out.chars.last().is_some_and(|c| c.0 != ' ') && out.space.is_none() {
                        out.space = Some(at);
                    }
                }
            } else if svg(child) && matches!(child.tag_name().name(), "tspan" | "a") {
                let own = style.cascade(child, &self.rules, &mut self.bytes_left)?;
                if own.get("display") != "none" {
                    self.text_of(child, Rc::new(own), (at, depth + 1), out)?;
                }
            }
        }
        if let Some(e) = out.elements.get_mut(at) {
            e.chars.1 = out.chars.len();
        }
        Some(())
    }

    /// The elements of the `<text>` element `n` and its text, where it is drawn in a viewport
    /// of `size`.
    pub(crate) fn lay_out_text(
        &mut self,
        n: N<'a>,
        style: &Style<'a>,
        size: (f32, f32),
    ) -> Option<(Vec<Element<'a>>, Vec<Piece<'a>>)> {
        let mut source = Source::default();
        self.text_of(n, Rc::new(style.clone()), (0, 0), &mut source)?;
        let Source {
            elements, chars, ..
        } = source;
        // Elements are in document order: one in another one comes after it and wins.
        let mut positions: BTreeMap<usize, Position> = BTreeMap::new();
        for e in &elements {
            let contents = e.style.get("display") == "contents";
            let em = font_size(&e.style);
            let mut set = |key, base, put: fn(&mut Position, f32)| {
                let (start, end) = e.chars;
                for (at, v) in (start..end).zip(list(e.node, key, base, em)) {
                    put(positions.entry(at).or_default(), v);
                }
            };
            if !contents {
                set("x", size.0, |p, v| p.x = Some(v));
                set("dx", size.0, |p, v| p.dx = Some(v));
            }
            set("y", size.1, |p, v| p.y = Some(v));
            set("dy", size.1, |p, v| p.dy = Some(v));
        }
        let mut pieces: Vec<Piece<'a>> = Vec::new();
        let (mut x, mut y) = (0.0f32, 0.0f32);
        // The first piece of the chunk, and where the chunk starts.
        let mut chunk = (0, 0.0f32);
        let mut at = 0;
        while let Some(&(_, element)) = chars.get(at) {
            let position = positions.get(&at).copied().unwrap_or_default();
            if position.x.is_some() || position.y.is_some() {
                anchor(pieces.get_mut(chunk.0..)?, chunk.1, x);
                x = position.x.unwrap_or(x);
                y = position.y.unwrap_or(y);
                chunk = (pieces.len(), x);
            }
            x += position.dx.unwrap_or(0.);
            y += position.dy.unwrap_or(0.);
            let next = positions
                .range(at + 1..)
                .next()
                .map_or(chars.len(), |p| *p.0);
            let text: String = chars
                .get(at..next)?
                .iter()
                .take_while(|c| c.1 == element)
                .map(|c| c.0)
                .collect();
            at += text.chars().count();
            let style = elements.get(element)?.style.clone();
            let piece = Piece::new(element, style, &text, x, y);
            x += piece.width();
            pieces.push(piece);
        }
        anchor(pieces.get_mut(chunk.0..)?, chunk.1, x);
        Some((elements, pieces))
    }
}

/// The most names of a `font-family` that are looked at.
const MAX_NAMES: usize = 16;

/// Moves the pieces of a chunk that reaches from `start` to `end` as its `text-anchor` says.
fn anchor(pieces: &mut [Piece<'_>], start: f32, end: f32) {
    let part = match pieces.first().map(|p| p.style.get("text-anchor")) {
        Some("middle") => 0.5,
        Some("end") => 1.,
        _ => return,
    };
    for p in pieces {
        p.x -= (end - start) * part;
    }
}

impl<'a> Piece<'a> {
    fn new(element: usize, style: Rc<Style<'a>>, text: &str, x: f32, y: f32) -> Self {
        let fonts = fonts();
        let size = font_size(&style);
        // The names before the first generic family. The initial font is a serif one.
        let mut names = Vec::new();
        let mut generic = Family::Serif;
        for name in style.get("font-family").split(',').take(MAX_NAMES) {
            generic = match name.trim() {
                "serif" => Family::Serif,
                "sans-serif" => Family::SansSerif,
                "monospace" => Family::Monospace,
                name => {
                    names.push(name.trim_matches(['\'', '"']));
                    continue;
                }
            };
            break;
        }
        let query = FontQuery {
            family: generic,
            weight: match style.get("font-weight") {
                "bold" | "700" => 700,
                _ => 400,
            },
            italic: style.get("font-style") == "italic",
        };
        let font = fonts.select_named(&query, &names);
        let m = fonts.metrics(font, size);
        let below = match style.get("dominant-baseline") {
            "middle" => fonts.x_height(font, size) / 2.,
            "central" => (m.ascent - m.descent) / 2.,
            "hanging" => m.ascent * 0.8,
            "mathematical" => m.ascent / 2.,
            "text-before-edge" | "text-top" => m.ascent,
            "text-after-edge" | "text-bottom" | "ideographic" => -m.descent,
            _ => 0.,
        };
        let spacing = length(style.get("letter-spacing"), 0.).unwrap_or(0.);
        Piece {
            element,
            font,
            size,
            run: fonts.shape(font, size, text),
            spacing,
            style,
            x,
            y: y + below,
        }
    }

    fn width(&self) -> f32 {
        self.run.width + self.spacing * self.run.glyphs.len() as f32
    }

    /// Left, top, right and bottom: as wide as its advance and as tall as its font, whose
    /// ascent and descent are whole pixels at `scale` pixels to the unit.
    pub fn cell(&self, scale: f32) -> [f32; 4] {
        let m = fonts().metrics(self.font, self.size);
        let whole = |v: f32| {
            if scale > 0. {
                (v * scale).round() / scale
            } else {
                0.
            }
        };
        [
            self.x,
            self.y - whole(m.ascent),
            self.x + self.width(),
            self.y + whole(m.descent),
        ]
    }

    /// The outlines of its glyphs, of which `left` more commands may come.
    pub fn path(&self, left: &mut usize) -> Option<Path> {
        let mut b = PathBuilder::new();
        let mut pen = self.x;
        for g in &self.run.glyphs {
            if let Some(outline) = fonts().glyph_outline(g.font, g.glyph_id, self.size) {
                *left = left.checked_sub(outline.commands.len())?;
                let (x, y) = (pen + g.x_offset, self.y - g.y_offset);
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
            pen += g.x_advance + self.spacing;
        }
        b.finish()
    }
}
