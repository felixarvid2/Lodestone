//! Property-style test of the display-list index: random display lists (rects, rounded rects,
//! shadows, text, clips, transforms, opacity layers, filter and blend groups, nested) are
//! rasterized at random viewport rectangles with and without the [`DisplayIndex`], and the
//! pixels must be byte-identical. The generator is a fixed-seed xorshift, so a failure
//! reproduces; the failing seed and scroll are in the message.

use super::*;
use lode_css::FilterFunction;
use lode_text::{Family, FontContext, FontQuery};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// Uniform in `[lo, hi)`.
    fn f(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (self.next() >> 40) as f32 / (1u64 << 24) as f32 * (hi - lo)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

const PAGE_H: f32 = 3000.0;

struct Gen<'a> {
    rng: Rng,
    fonts: &'a FontContext,
    items: Vec<DisplayItem>,
}

impl Gen<'_> {
    fn color(&mut self) -> Color {
        Color::rgb(
            self.rng.below(256) as u8,
            self.rng.below(256) as u8,
            self.rng.below(256) as u8,
        )
    }

    /// One leaf item whose vertical extent lies inside `[y0, y1]`.
    fn leaf(&mut self, x0: f32, x1: f32, y0: f32, y1: f32) {
        let span = (y1 - y0).max(1.0);
        let h = self.rng.f(1.0, span.min(120.0));
        let y = self.rng.f(y0, (y1 - h).max(y0 + 0.01));
        let w = self.rng.f(2.0, 160.0);
        let x = self.rng.f(x0, x1.max(x0 + 1.0));
        let r = rect(x, y, w, h);
        let color = self.color();
        let item = match self.rng.below(4) {
            0 => DisplayItem::SolidRect { rect: r, color },
            1 => {
                let rad = Radius {
                    x: h.min(w) / 3.0,
                    y: h.min(w) / 3.0,
                    ..Radius::default()
                };
                DisplayItem::RoundedRect {
                    rect: r,
                    color,
                    radii: CornerRadii {
                        top_left: rad,
                        top_right: rad,
                        bottom_right: rad,
                        bottom_left: rad,
                    },
                }
            }
            2 => {
                // The shadow reaches beyond the box; keep it inside the span by shrinking.
                let blur = self.rng.f(0.0, 8.0);
                let b = rect(x, y + 12.0, w.min(60.0), (h - 24.0).max(2.0));
                DisplayItem::BoxShadow {
                    rect: b,
                    widths: EdgeSizes::default(),
                    radii: CornerRadii::default(),
                    color,
                    offset: Point { x: 3.0, y: 3.0 },
                    blur,
                    spread: 0.0,
                    inset: false,
                }
            }
            _ => {
                let size = self.rng.f(8.0, 28.0);
                let font = self.fonts.select(&FontQuery {
                    family: Family::SansSerif,
                    weight: 400,
                    italic: false,
                });
                let oy = (y0 + 2.0 * size + self.rng.f(0.0, (span - 3.0 * size).max(0.0)))
                    .min(y1 - size);
                DisplayItem::Text {
                    origin: Point { x, y: oy },
                    font,
                    font_size: size,
                    color,
                    glyphs: self.fonts.shape(font, size, "Hxg ij").glyphs.into(),
                    font_palette: Default::default(),
                    skew: 0.0,
                    vertical: None,
                }
            }
        };
        self.items.push(item);
    }

    /// A sequence of items and nested groups inside the region.
    fn body(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, depth: u32) {
        let n = 1 + self.rng.below(if depth == 0 { 40 } else { 5 });
        for _ in 0..n {
            let nest = depth < 3 && self.rng.below(5) == 0 && y1 - y0 > 200.0;
            if !nest {
                self.leaf(x0, x1, y0, y1);
                continue;
            }
            // A child region well inside the parent's, leaving room for filter and shadow reach.
            let h = self.rng.f(150.0, ((y1 - y0) - 40.0).clamp(150.0, 900.0));
            let cy0 = self.rng.f(y0 + 20.0, (y1 - h - 20.0).max(y0 + 20.0));
            let cy1 = cy0 + h;
            let (cx0, cx1) = (x0, x1);
            // Group bounds: the region, grown for what the group can paint.
            let region = rect(cx0 - 40.0, cy0 - 40.0, (cx1 - cx0) + 280.0, h + 80.0);
            let kind = self.rng.below(6);
            let (open, close) = match kind {
                0 => (
                    DisplayItem::PushLayer {
                        bounds: region,
                        opacity: self.rng.f(0.1, 0.95),
                    },
                    DisplayItem::PopLayer,
                ),
                1 => {
                    let (s, a) = (self.rng.f(0.6, 1.4), self.rng.f(-0.4, 0.4));
                    let m = [
                        s * a.cos(),
                        s * a.sin(),
                        -s * a.sin(),
                        s * a.cos(),
                        self.rng.f(-50.0, 50.0),
                        self.rng.f(-300.0, 300.0),
                    ];
                    (
                        DisplayItem::PushTransform {
                            bounds: region,
                            matrix: m,
                        },
                        DisplayItem::PopTransform,
                    )
                }
                2 => {
                    let filters = vec![if self.rng.below(2) == 0 {
                        FilterFunction::Blur(self.rng.f(0.5, 6.0))
                    } else {
                        FilterFunction::Brightness(self.rng.f(0.3, 1.8))
                    }];
                    (
                        DisplayItem::PushFilter {
                            bounds: filter_bounds(region, &filters),
                            filters,
                        },
                        DisplayItem::PopFilter,
                    )
                }
                3 => (
                    DisplayItem::PushBlend {
                        bounds: region,
                        mode: lode_css::BlendMode::Multiply,
                    },
                    DisplayItem::PopBlend,
                ),
                _ => (
                    DisplayItem::PushClip {
                        rect: rect(cx0 + self.rng.f(0.0, 40.0), cy0, 200.0, h),
                    },
                    DisplayItem::PopClip,
                ),
            };
            self.items.push(open);
            self.body(cx0, cx1, cy0, cy1, depth + 1);
            self.items.push(close);
        }
    }
}

fn random_list(seed: u64, fonts: &FontContext) -> DisplayList {
    let mut g = Gen {
        rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
        fonts,
        items: Vec::new(),
    };
    // Several top-level regions so that the groups are spread over the page.
    for k in 0..6 {
        let y0 = k as f32 * (PAGE_H / 6.0);
        g.body(0.0, 220.0, y0, y0 + PAGE_H / 6.0, 0);
    }
    DisplayList {
        background: Color::WHITE,
        items: g.items,
    }
}

#[test]
fn random_lists_raster_identically_with_and_without_the_index() {
    let fonts = FontContext::with_bundled_fonts();
    let mut saw_skip = false;
    for seed in 1..=40u64 {
        let list = random_list(seed, &fonts);
        let index = DisplayIndex::build(&list);
        let mut rng = Rng(seed ^ 0xDEAD_BEEF_1234_5679);
        for _ in 0..6 {
            let (w, h) = (40 + rng.below(240) as u32, 30 + rng.below(300) as u32);
            let scale = [1.0, 1.0, 2.0, 1.5][rng.below(4) as usize];
            let at = Point {
                x: 0.0,
                y: rng.f(-100.0, PAGE_H + 100.0),
            };
            let (a, na) = rasterize_viewport_counted(&list, None, &fonts, w, h, scale, at);
            let (b, nb) = rasterize_viewport_counted(&list, Some(&index), &fonts, w, h, scale, at);
            assert!(
                a == b,
                "seed {seed}: pixels differ at scroll {} size {w}x{h} scale {scale}",
                at.y
            );
            assert_eq!(na, list.items.len());
            assert!(nb <= na);
            saw_skip |= nb < na;
        }
    }
    assert!(saw_skip, "the index never skipped an item");
}

/// Whether `item` opens or closes a group.
fn is_group_edge(item: &DisplayItem) -> bool {
    vertical_extent(item).is_none()
}

/// A random edit of `list`: an item replaced, removed or added, or a group's parameters changed.
fn random_edit(list: &DisplayList, rng: &mut Rng, fonts: &FontContext) -> DisplayList {
    let mut items = list.items.clone();
    let mut fresh = Gen {
        rng: Rng(rng.next() | 1),
        fonts,
        items: Vec::new(),
    };
    let y = rng.f(0.0, PAGE_H - 200.0);
    fresh.leaf(0.0, 220.0, y, y + 200.0);
    let leaf = fresh.items.pop().expect("a leaf");
    let leaves: Vec<usize> = (0..items.len())
        .filter(|&i| !is_group_edge(&items[i]))
        .collect();
    let groups: Vec<usize> = (0..items.len())
        .filter(|&i| {
            is_group_edge(&items[i])
                && !matches!(
                    items[i],
                    DisplayItem::PopLayer
                        | DisplayItem::PopTransform
                        | DisplayItem::PopFilter
                        | DisplayItem::PopBlend
                        | DisplayItem::PopClip
                )
        })
        .collect();
    let pick = |rng: &mut Rng, v: &[usize]| v[rng.below(v.len() as u64) as usize];
    match rng.below(4) {
        0 if !leaves.is_empty() => items[pick(rng, &leaves)] = leaf,
        1 if !leaves.is_empty() => {
            items.remove(pick(rng, &leaves));
        }
        3 if !groups.is_empty() => match &mut items[pick(rng, &groups)] {
            DisplayItem::PushLayer { opacity, .. } => *opacity = (*opacity * 0.5).max(0.05),
            DisplayItem::PushTransform { matrix, .. } => matrix[5] += rng.f(-80.0, 80.0),
            DisplayItem::PushFilter { filters, .. } => {
                *filters = vec![FilterFunction::Brightness(rng.f(0.3, 1.8))]
            }
            DisplayItem::PushClip { rect } => rect.width += 30.0,
            _ => {}
        },
        _ => {
            let at = rng.below(items.len() as u64 + 1) as usize;
            items.insert(at, leaf);
        }
    }
    DisplayList {
        background: list.background,
        items,
    }
}

#[test]
fn random_edits_change_pixels_only_inside_the_damage() {
    let fonts = FontContext::with_bundled_fonts();
    let (w, h) = (240u32, PAGE_H as u32 + 100);
    let (mut kept, mut partial) = (0usize, 0usize);
    for seed in 1..=5u64 {
        let list = random_list(seed, &fonts);
        let before = rasterize(&list, &fonts, w, h, 1.0);
        let mut rng = Rng(seed ^ 0x0005_EED0_FDA3_A6E5);
        for edit in 0..3 {
            let edited = random_edit(&list, &mut rng, &fonts);
            let after = rasterize(&edited, &fonts, w, h, 1.0);
            let rects = match damage(&list.items, &edited.items) {
                Damage::All => continue,
                Damage::Rects(r) => r,
            };
            partial += 1;
            for y in 0..h {
                for x in 0..w {
                    let (left, top) = (x as f32, y as f32);
                    // One pixel of slack for anti-aliasing at a rectangle's edge.
                    if rects.iter().any(|r| {
                        top < r.bottom + 1.0
                            && top + 1.0 > r.top - 1.0
                            && left < r.right + 1.0
                            && left + 1.0 > r.left - 1.0
                    }) {
                        continue;
                    }
                    kept += 1;
                    let at = ((y * w + x) * 4) as usize;
                    assert!(
                        before.rgba[at..at + 4] == after.rgba[at..at + 4],
                        "seed {seed} edit {edit}: pixel ({x}, {y}) changed outside the damage \
                         {rects:?}"
                    );
                }
            }
        }
    }
    eprintln!("damage: {partial} of 15 edits partial, {kept} pixels kept");
    assert!(
        partial >= 8 && kept > 0,
        "{partial} edits with partial damage"
    );
}
