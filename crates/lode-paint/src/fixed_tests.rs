//! Tests for fixed groups (`PushFixed` / `PopFixed`): rasterizing at scroll offsets, scales,
//! with and without a [`DisplayIndex`], the clips outside them, and `HitMap::hit_scrolled`.

use super::*;
use lode_text::FontContext;

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

fn solid(rect: Rect, color: Color) -> DisplayItem {
    DisplayItem::SolidRect { rect, color }
}

const RED: Color = Color {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};
const BLUE: Color = Color {
    r: 0,
    g: 0,
    b: 255,
    a: 255,
};
const WHITE_PX: [u8; 4] = [255, 255, 255, 255];
const RED_PX: [u8; 4] = [255, 0, 0, 255];
const BLUE_PX: [u8; 4] = [0, 0, 255, 255];

/// A red 400x2000 page with a blue 40x20 box at the viewport position (10, 5), fixed.
fn page(extra: Vec<DisplayItem>) -> DisplayList {
    let mut items = vec![
        solid(r(0.0, 0.0, 400.0, 2000.0), RED),
        DisplayItem::PushFixed,
    ];
    items.extend(extra);
    items.push(solid(r(10.0, 5.0, 40.0, 20.0), BLUE));
    items.push(DisplayItem::PopFixed);
    DisplayList {
        background: Color::WHITE,
        items,
    }
}

/// Both raster paths must agree; returns the (indexed) image.
fn raster(list: &DisplayList, w: u32, h: u32, scale: f32, scroll: Point) -> Image {
    let fonts = FontContext::with_bundled_fonts();
    let index = DisplayIndex::build(list);
    let plain = rasterize_viewport(list, &fonts, w, h, scale, scroll);
    let indexed = rasterize_viewport_indexed(list, &index, &fonts, w, h, scale, scroll);
    assert_eq!(
        plain, indexed,
        "indexed and plain agree at {scroll:?} x{scale}"
    );
    indexed
}

#[test]
fn a_fixed_group_stays_at_its_viewport_position_at_every_scroll() {
    let list = page(Vec::new());
    for (x, y) in [(0.0, 0.0), (0.0, 700.0), (60.0, 1500.0), (300.0, 1900.0)] {
        let img = raster(&list, 100, 100, 1.0, Point { x, y });
        assert_eq!(img.pixel(10, 5), BLUE_PX, "scroll ({x}, {y})");
        assert_eq!(img.pixel(49, 24), BLUE_PX, "scroll ({x}, {y})");
        assert_eq!(img.pixel(50, 24), RED_PX, "scroll ({x}, {y})");
        assert_eq!(img.pixel(49, 25), RED_PX, "scroll ({x}, {y})");
        assert_eq!(img.pixel(9, 5), RED_PX, "scroll ({x}, {y})");
    }
}

#[test]
fn a_fixed_group_follows_the_scale() {
    let list = page(Vec::new());
    // Scale 2, scrolled (30, 600): the box covers device (20, 10)..(100, 50).
    let img = raster(&list, 120, 100, 2.0, Point { x: 30.0, y: 600.0 });
    assert_eq!(img.pixel(20, 10), BLUE_PX);
    assert_eq!(img.pixel(99, 49), BLUE_PX);
    assert_eq!(img.pixel(100, 49), RED_PX);
    assert_eq!(img.pixel(19, 10), RED_PX);
    assert_eq!(img.pixel(50, 50), RED_PX);
}

#[test]
fn the_page_after_a_fixed_group_scrolls_again() {
    let mut list = page(Vec::new());
    list.items.push(solid(r(0.0, 800.0, 100.0, 50.0), BLUE));
    let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y: 780.0 });
    assert_eq!(img.pixel(50, 30), BLUE_PX, "800 - 780 = 20..70");
    assert_eq!(img.pixel(50, 80), RED_PX);
    let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y: 0.0 });
    assert_eq!(img.pixel(50, 30), RED_PX);
}

#[test]
fn clips_opened_outside_do_not_apply_to_the_group_and_come_back_after_it() {
    let list = DisplayList {
        background: Color::WHITE,
        items: vec![
            DisplayItem::PushClip {
                rect: r(0.0, 400.0, 30.0, 30.0),
            },
            DisplayItem::PushFixed,
            solid(r(0.0, 0.0, 60.0, 20.0), BLUE),
            DisplayItem::PopFixed,
            solid(r(0.0, 0.0, 100.0, 1000.0), RED),
            DisplayItem::PopClip,
        ],
    };
    let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y: 390.0 });
    // The fixed box is not cut by the clip (document 400..430 is viewport 10..40).
    assert_eq!(img.pixel(50, 5), BLUE_PX);
    // The page content after it is.
    assert_eq!(img.pixel(10, 30), RED_PX);
    assert_eq!(img.pixel(50, 30), WHITE_PX);
}

#[test]
fn clips_inside_the_group_are_in_viewport_coordinates() {
    let list = page(vec![
        DisplayItem::PushClip {
            rect: r(0.0, 0.0, 20.0, 100.0),
        },
        solid(r(0.0, 50.0, 100.0, 10.0), BLUE),
        DisplayItem::PopClip,
    ]);
    let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y: 500.0 });
    assert_eq!(img.pixel(10, 55), BLUE_PX);
    assert_eq!(img.pixel(30, 55), RED_PX);
}

#[test]
fn a_layer_around_a_fixed_group_composites_it_in_place() {
    let list = DisplayList {
        background: Color::WHITE,
        items: vec![
            DisplayItem::PushLayer {
                bounds: r(
                    -FIXED_REACH,
                    -FIXED_REACH,
                    2.0 * FIXED_REACH,
                    2.0 * FIXED_REACH,
                ),
                opacity: 0.5,
            },
            DisplayItem::PushFixed,
            solid(r(0.0, 0.0, 40.0, 20.0), BLUE),
            DisplayItem::PopFixed,
            DisplayItem::PopLayer,
        ],
    };
    for y in [0.0, 900.0] {
        let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y });
        let p = img.pixel(10, 10);
        assert_eq!(p[2], 255, "scroll {y}");
        assert!((120..136).contains(&p[0]), "half blue at scroll {y}: {p:?}");
        assert_eq!(img.pixel(60, 10), WHITE_PX);
    }
}

#[test]
fn a_transform_inside_a_fixed_group_moves_with_it() {
    let list = DisplayList {
        background: Color::WHITE,
        items: vec![
            DisplayItem::PushFixed,
            DisplayItem::PushTransform {
                bounds: r(0.0, 0.0, 20.0, 20.0),
                matrix: [1.0, 0.0, 0.0, 1.0, 30.0, 40.0],
            },
            solid(r(0.0, 0.0, 20.0, 20.0), BLUE),
            DisplayItem::PopTransform,
            DisplayItem::PopFixed,
        ],
    };
    for y in [0.0, 333.0] {
        let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y });
        assert_eq!(img.pixel(40, 50), BLUE_PX, "scroll {y}");
        assert_eq!(img.pixel(20, 50), WHITE_PX, "scroll {y}");
    }
}

#[test]
fn a_fixed_background_layer_inside_a_fixed_group_stays_relative_to_the_viewport() {
    // Inside the group the scroll is 0, so a `fixed` tile (viewport coordinates) is where it
    // says, not moved a second time.
    let tile = r(10.0, 10.0, 20.0, 20.0);
    let item = DisplayItem::Gradient {
        rect: r(0.0, 0.0, 60.0, 60.0),
        tile,
        tiling: Tiling {
            step_x: 20.0,
            step_y: 20.0,
            repeat_x: false,
            repeat_y: false,
        },
        radii: CornerRadii::ZERO,
        shape: GradientShape::Linear {
            start: Point { x: 10.0, y: 10.0 },
            end: Point { x: 30.0, y: 10.0 },
        },
        repeat: false,
        stops: vec![
            ColorStop {
                offset: 0.0,
                color: RED,
            },
            ColorStop {
                offset: 1.0,
                color: RED,
            },
        ],
        fixed: true,
    };
    let list = DisplayList {
        background: Color::WHITE,
        items: vec![DisplayItem::PushFixed, item, DisplayItem::PopFixed],
    };
    let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y: 400.0 });
    assert_eq!(img.pixel(15, 15), RED_PX);
    assert_eq!(img.pixel(35, 15), WHITE_PX);
}

#[test]
fn an_unmatched_pop_is_ignored_and_an_open_group_ends_with_the_list() {
    let list = DisplayList {
        background: Color::WHITE,
        items: vec![
            DisplayItem::PopFixed,
            solid(r(0.0, 300.0, 50.0, 50.0), BLUE),
            DisplayItem::PushFixed,
            solid(r(60.0, 0.0, 20.0, 20.0), RED),
        ],
    };
    let img = raster(&list, 100, 100, 1.0, Point { x: 0.0, y: 290.0 });
    assert_eq!(img.pixel(10, 20), BLUE_PX);
    assert_eq!(img.pixel(70, 10), RED_PX);
}

#[test]
fn the_index_always_visits_the_fixed_items() {
    let list = page(Vec::new());
    let index = DisplayIndex::build(&list);
    let q = index.query(1500.0, 1600.0);
    // The page rectangle (0..2000) and the fixed group's items (5, 3, 4: from the push to the
    // pop) are all returned, the box at document y 5..25 included.
    assert_eq!(q.items, vec![0, 1, 2, 3]);
    let q = index.query(10.0, 20.0);
    assert_eq!(q.items, vec![0, 1, 2, 3]);
}

// ---- hit testing and display list construction ---------------------------------------------

fn doc_ids() -> Vec<lode_dom::NodeId> {
    let mut doc = lode_dom::Document::new();
    (0..3)
        .map(|_| doc.create_element("div", Vec::new()))
        .collect()
}

#[test]
fn hit_scrolled_tests_fixed_targets_at_their_viewport_position() {
    let ids = doc_ids();
    let target = |rect: Rect| solid(rect, Color::TRANSPARENT);
    let items = vec![
        target(r(0.0, 0.0, 100.0, 2000.0)),
        DisplayItem::PushClip {
            rect: r(0.0, 0.0, 5.0, 5.0),
        },
        DisplayItem::PushFixed,
        target(r(0.0, 0.0, 50.0, 20.0)),
        DisplayItem::PopFixed,
        DisplayItem::PopClip,
    ];
    let owners = vec![Some(ids[0]), None, None, Some(ids[1]), None, None];
    let map = HitMap::new(items, owners);
    for sy in [0.0, 800.0] {
        let at = Point { x: 0.0, y: sy };
        let hit = map.hit_scrolled(10.0, 10.0 + sy, at).expect("a hit");
        // The clip outside the group does not apply to it.
        assert_eq!(hit.node, ids[1], "scroll {sy}");
        assert_eq!(hit.rect, r(0.0, 0.0, 50.0, 20.0));
        assert_eq!(hit.point, Point { x: 10.0, y: 10.0 });
        let hit = map.hit_scrolled(70.0, 10.0 + sy, at).expect("a hit");
        assert_eq!(hit.node, ids[0], "scroll {sy}");
        let hit = map.hit_scrolled(10.0, 30.0 + sy, at).expect("a hit");
        assert_eq!(hit.node, ids[0], "scroll {sy}");
    }
    // Horizontal scroll too.
    let at = Point { x: 30.0, y: 0.0 };
    assert_eq!(
        map.hit_scrolled(40.0, 10.0, at).map(|h| h.node),
        Some(ids[1])
    );
    // `hit` is the unscrolled query.
    assert_eq!(map.hit(10.0, 10.0).map(|h| h.node), Some(ids[1]));
    assert_eq!(map.hit(10.0, 810.0).map(|h| h.node), Some(ids[0]));
}

fn fixed_items(list: &DisplayList) -> (usize, usize) {
    let count = |f: fn(&DisplayItem) -> bool| list.items.iter().filter(|i| f(i)).count();
    (
        count(|i| matches!(i, DisplayItem::PushFixed)),
        count(|i| matches!(i, DisplayItem::PopFixed)),
    )
}

fn boxed(color: u8, rect: Rect) -> lode_layout::LayoutBox {
    lode_layout::LayoutBox {
        order: Default::default(),
        kind: lode_layout::BoxKind::Block,
        node: None,
        style: lode_css::SharedStyle::new(lode_css::ComputedStyle {
            background_color: Color::rgb(color, 0, 0),
            ..Default::default()
        }),
        dimensions: lode_layout::Dimensions {
            content: rect,
            ..Default::default()
        },
        children: Default::default(),
        lines: Default::default(),
        marker: None,
        replaced: None,
        tracks: None,
    }
}

fn fixed_box(color: u8, rect: Rect) -> lode_layout::LayoutBox {
    let mut b = boxed(color, rect);
    b.style.position = lode_css::Position::Fixed;
    b
}

fn build(root: lode_layout::LayoutBox) -> DisplayList {
    build_display_list(&lode_layout::LayoutTree {
        root: Some(root),
        viewport: lode_layout::Size {
            width: 100.0,
            height: 100.0,
        },
        document_height: 1000.0,
        document_width: 100.0,
        canvas_background: Color::WHITE,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    })
}

fn colors(list: &DisplayList) -> String {
    list.items
        .iter()
        .map(|i| match i {
            DisplayItem::SolidRect { color, .. } => color.r.to_string(),
            DisplayItem::PushFixed => "(".into(),
            DisplayItem::PopFixed => ")".into(),
            DisplayItem::PushTransform { .. } => "<".into(),
            DisplayItem::PopTransform => ">".into(),
            other => panic!("unexpected {other:?}"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn a_fixed_box_and_its_subtree_form_one_group() {
    let mut root = boxed(1, r(0.0, 0.0, 100.0, 1000.0));
    let mut f = fixed_box(2, r(0.0, 0.0, 50.0, 20.0));
    f.children = vec![boxed(3, r(0.0, 0.0, 10.0, 10.0))].into();
    root.children = vec![f, boxed(4, r(0.0, 500.0, 10.0, 10.0))].into();
    assert_eq!(colors(&build(root)), "1 4 ( 2 3 )");
}

#[test]
fn a_fixed_box_that_paints_nothing_leaves_no_group() {
    let mut root = boxed(1, r(0.0, 0.0, 100.0, 1000.0));
    root.children = vec![fixed_box(2, r(0.0, 0.0, 0.0, 0.0))].into();
    let list = build(root);
    assert_eq!(fixed_items(&list), (0, 0));
}

#[test]
fn a_fixed_box_in_a_transformed_ancestor_is_not_fixed() {
    let mut root = boxed(1, r(0.0, 0.0, 100.0, 1000.0));
    let mut t = boxed(2, r(0.0, 0.0, 50.0, 50.0));
    t.style.position = lode_css::Position::Relative;
    t.style.transform = vec![lode_css::TransformFunction::Translate(
        lode_css::LengthPercentage::Px(5.0),
        lode_css::LengthPercentage::Px(0.0),
    )];
    t.children = vec![fixed_box(3, r(0.0, 0.0, 10.0, 10.0))].into();
    root.children = vec![t].into();
    assert_eq!(colors(&build(root)), "1 < 2 3 >");
}

#[test]
fn a_fixed_box_inside_a_fixed_box_is_part_of_the_outer_group() {
    let mut root = boxed(1, r(0.0, 0.0, 100.0, 1000.0));
    let mut outer = fixed_box(2, r(0.0, 0.0, 50.0, 50.0));
    outer.children = vec![fixed_box(3, r(0.0, 0.0, 10.0, 10.0))].into();
    root.children = vec![outer].into();
    assert_eq!(colors(&build(root)), "1 ( 2 3 )");
}

#[test]
fn a_faded_root_extends_its_layer_over_the_fixed_group() {
    let mut root = boxed(1, r(0.0, 0.0, 100.0, 100.0));
    root.style.opacity = 0.5;
    root.children = vec![fixed_box(2, r(0.0, 0.0, 10.0, 10.0))].into();
    let list = build(root);
    let Some(DisplayItem::PushLayer { bounds, .. }) = list.items.first() else {
        panic!("a layer first: {:?}", list.items);
    };
    assert!(bounds.height >= 2.0 * FIXED_REACH);
    // Whatever the scroll, the box is painted.
    let fonts = FontContext::with_bundled_fonts();
    for y in [0.0, 900.0] {
        let img = rasterize_viewport(&list, &fonts, 100, 100, 1.0, Point { x: 0.0, y });
        assert_ne!(img.pixel(5, 5), WHITE_PX, "scroll {y}");
    }
}
