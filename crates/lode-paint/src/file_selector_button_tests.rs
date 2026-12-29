//! Paint of an author-styled `::file-selector-button` box (CSS Pseudo-Elements 4 §3.5): layout
//! puts the pseudo-element's style on the button's box, so its background, border and radius
//! paint as those of any other box.

use super::*;
use lode_css::{BorderStyle, Color, ComputedStyle, Edges, LengthPercentage};
use lode_layout::{BoxKind, Dimensions, LayoutBox, LayoutTree, Size};
use lode_text::FontContext;

fn r(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn lbox(rect: Rect, bg: Color) -> LayoutBox {
    let style = ComputedStyle {
        background_color: bg,
        ..Default::default()
    };
    LayoutBox {
        order: Default::default(),
        kind: BoxKind::Block,
        node: None,
        style: lode_css::SharedStyle::new(style),
        dimensions: Dimensions {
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

fn tree(root: LayoutBox) -> LayoutTree {
    LayoutTree {
        root: Some(root),
        viewport: Size {
            width: 100.0,
            height: 100.0,
        },
        document_height: 100.0,
        document_width: 100.0,
        canvas_background: Color::WHITE,
        scroll_offsets: Default::default(),
        tree_order: Default::default(),
    }
}

#[test]
fn an_author_styled_file_selector_button_paints_its_box() {
    let mut root = lbox(r(0.0, 0.0, 100.0, 100.0), Color::WHITE);
    // The button box layout makes from the pseudo-element style: blue background, 3 px red
    // border and a 6 px radius around its 56 x 34 content box.
    let mut button = lbox(r(13.0, 13.0, 56.0, 34.0), Color::rgb(0, 0, 255));
    button.dimensions.border = EdgeSizes {
        top: 3.0,
        right: 3.0,
        bottom: 3.0,
        left: 3.0,
    };
    button.style.border_width = Edges::all(3.0);
    button.style.border_style = Edges::all(BorderStyle::Solid);
    button.style.border_color = Edges::all(Color::rgb(255, 0, 0));
    let radius = lode_css::CornerRadius {
        horizontal: LengthPercentage::Px(6.0),
        vertical: LengthPercentage::Px(6.0),
    };
    button.style.border_radius = lode_css::BorderRadius {
        top_left: radius.clone(),
        top_right: radius.clone(),
        bottom_right: radius.clone(),
        bottom_left: radius,
    };
    root.children = vec![button].into();
    let list = build_display_list(&tree(root));
    let img = rasterize(&list, &FontContext::with_bundled_fonts(), 100, 100, 1.0);
    // The face is blue, the border red, and the rounded corner leaves the outside white.
    assert_eq!(img.pixel(40, 30), [0, 0, 255, 255]);
    assert_eq!(img.pixel(11, 30), [255, 0, 0, 255]);
    assert_eq!(img.pixel(10, 10), [255, 255, 255, 255]);
}
