//! End to end: vertical writing modes (`writing-mode: vertical-rl | vertical-lr`) through
//! parse, cascade, layout and paint.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str, width: u32, height: u32) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width,
            height,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn is_ink(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i] < 128
}

/// Bounding box `(left, top, right, bottom)` of the dark ink pixels.
fn ink_box(f: &Frame) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if is_ink(f, x, y) {
                b = Some(match b {
                    None => (x, y, x, y),
                    Some((l, t, r, bo)) => (l.min(x), t.min(y), r.max(x), bo.max(y)),
                });
            }
        }
    }
    b
}

#[test]
fn vertical_paragraph_paints_rotated_text_down_a_column() {
    let html = |extra: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             p{{margin:0;font:20px/20px monospace;{extra}}}</style>\
             <p>abc</p>"
        )
    };
    let vertical = render(&html("writing-mode:vertical-rl"), 100, 100);
    let (l, t, r, b) = ink_box(&vertical).expect("vertical text ink");
    // Sideways text advances down: three 12 px characters reach 36 px tall in a 20 px column.
    assert!(b - t > r - l, "vertical ink box {:?}", (l, t, r, b));
    assert!(t < 8, "starts at the top: {t}");
    assert!(b >= 24, "advances down: {b}");
    assert!(r - l <= 22, "stays in the line column: {l}..{r}");
    // It differs from the same text laid out horizontally.
    let horizontal = render(&html(""), 100, 100);
    assert_ne!(vertical.rgba, horizontal.rgba);
}

#[test]
fn mixed_orients_vertical_scripts_upright() {
    let html = |orientation: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             p{{margin:0;font:20px/20px monospace;writing-mode:vertical-rl;\
             text-orientation:{orientation}}}</style><p>\u{4E00}</p>"
        )
    };
    let mixed = render(&html("mixed"), 100, 100);
    let upright = render(&html("upright"), 100, 100);
    let sideways = render(&html("sideways"), 100, 100);
    assert!(ink_box(&mixed).is_some(), "the vertical script has ink");
    // The vertical script is upright in `mixed`, like `upright`, not rotated like `sideways`.
    assert_eq!(mixed.rgba, upright.rgba);
    assert_ne!(mixed.rgba, sideways.rgba);
}

#[test]
fn orthogonal_box_uses_the_parent_block_size_for_its_auto_inline_size() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
                .parent{height:100px}.child{writing-mode:vertical-rl;width:30px;\
                background:#008000}</style>\
                <div class=parent><div class=child></div></div>";
    let f = render(html, 100, 100);
    let green = |x: u32, y: u32| {
        let i = ((y * f.width + x) * 4) as usize;
        f.rgba[i] == 0 && f.rgba[i + 1] == 128 && f.rgba[i + 2] == 0
    };
    // The parent's 100 px block size (height) is the child's inline size: 30 x 100.
    assert!(green(15, 50), "inside the orthogonal child");
    assert!(green(15, 99) || green(15, 98), "reaches the bottom");
    assert!(!green(40, 50), "the child is 30 px wide");
}

#[test]
fn vertical_blocks_stack_right_to_left_in_vertical_rl() {
    let html = "<!DOCTYPE html><style>body{margin:0;background:#fff}\
                .box{writing-mode:vertical-rl;width:100px;height:50px}\
                .a,.b{width:20px;height:50px}\
                .a{background:#ff0000}.b{background:#0000ff}</style>\
                <div class=box><div class=a></div><div class=b></div></div>";
    let f = render(html, 100, 50);
    let at = |x: u32, y: u32| {
        let i = ((y * f.width + x) * 4) as usize;
        (f.rgba[i], f.rgba[i + 1], f.rgba[i + 2])
    };
    // First block at the right (x 80..100), second to its left (x 60..80).
    assert_eq!(at(90, 25), (255, 0, 0), "first at the right");
    assert_eq!(at(70, 25), (0, 0, 255), "second to its left");
    assert_eq!(at(10, 25), (255, 255, 255), "the rest is white");
}
