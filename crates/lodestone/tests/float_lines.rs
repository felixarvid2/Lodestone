//! End to end: lines are shortened around floats (CSS 2.1 §9.5), checked on painted pixels:
//! text never overlaps a float's painted area, and returns to the full width below it.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 300,
            height: 260,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

/// Whether every pixel of the rectangle `x0..x1` x `y0..y1` is `colour`.
fn solid(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32), colour: [u8; 4]) -> bool {
    (y0..y1).all(|y| (x0..x1).all(|x| px(f, x, y) == colour))
}

/// Whether any pixel of the rectangle is not white (ink).
fn has_ink(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32)) -> bool {
    (y0..y1).any(|y| (x0..x1).any(|x| px(f, x, y) != WHITE))
}

const TEXT: &str = "HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
                    HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH";

fn page(float: &str, extra: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;font-size:16px;line-height:20px}}\
         .f{{float:{float};width:80px;height:80px;background:#0f0}}{extra}</style>\
         <div class=f></div><p>{TEXT}</p>"
    )
}

#[test]
fn text_does_not_paint_over_a_left_float() {
    let f = render(&page("left", ""));
    assert!(solid(&f, (0, 80), (0, 80), GREEN), "the float is untouched");
    // Text is beside it...
    assert!(has_ink(&f, (80, 300), (0, 80)), "text beside the float");
    // ... and returns to the left edge below it.
    assert!(has_ink(&f, (0, 80), (80, 140)), "text below the float");
}

#[test]
fn text_does_not_paint_over_a_right_float() {
    let f = render(&page("right", ""));
    assert!(
        solid(&f, (220, 300), (0, 80), GREEN),
        "the float is untouched"
    );
    assert!(has_ink(&f, (0, 220), (0, 80)), "text beside the float");
    assert!(has_ink(&f, (220, 300), (80, 140)), "text below the float");
}

#[test]
fn a_box_with_overflow_hidden_sits_beside_the_float() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         .f{float:left;width:80px;height:80px;background:#0f0}\
         .b{overflow:hidden;height:40px;background:red}</style>\
         <div class=f></div><div class=b></div>",
    );
    // The red box starts right of the float and does not run under it.
    assert!(solid(&f, (0, 80), (0, 80), GREEN));
    assert!(solid(&f, (80, 300), (0, 40), RED));
    assert_eq!(px(&f, 100, 50), WHITE);
}

#[test]
fn an_overflow_hidden_box_that_is_too_wide_moves_below_the_float() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         .f{float:left;width:80px;height:80px;background:#0f0}\
         .b{overflow:hidden;width:250px;height:40px;background:red}</style>\
         <div class=f></div><div class=b></div>",
    );
    assert!(solid(&f, (0, 80), (0, 80), GREEN));
    assert!(solid(&f, (0, 250), (80, 120), RED));
    assert!(solid(&f, (80, 300), (0, 80), WHITE));
}

#[test]
fn a_float_in_a_nested_block_shortens_the_text_after_it() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         p{margin:0;font-size:16px;line-height:20px}\
         .f{float:left;width:80px;height:80px;background:#0f0}</style>\
         <div><div><div class=f></div></div></div>\
         <p>HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH \
         HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH HH</p>",
    );
    assert!(solid(&f, (0, 80), (0, 80), GREEN));
    assert!(has_ink(&f, (80, 300), (0, 80)));
}

#[test]
fn layout_containment_keeps_floats_and_margins_and_anchors_positioned_children() {
    let draw = |css| {
        render(&format!(
            "<body style='margin:0'><div style='margin-left:20px;background:blue;{css}'><div style='margin-top:10px;height:5px'></div><div style='float:left;width:40px;height:30px;background:red'></div><div style='position:fixed;left:2px;top:2px;width:5px;height:5px;background:lime'></div></div>"
        ))
    };
    let contained = draw("contain:layout");
    assert_eq!(px(&contained, 24, 4), [0, 255, 0, 255]);
    assert_eq!(px(&contained, 80, 40), [0, 0, 255, 255]);
    assert_eq!(px(&contained, 80, 46), [255, 255, 255, 255]);
    let reference = draw("display:flow-root;transform:translate(0px)");
    assert!(contained.rgba == reference.rgba);
    let reset = draw("contain:layout;contain:none");
    assert_eq!(px(&reset, 4, 4), [0, 255, 0, 255]);
    assert_eq!(px(&reset, 80, 40), [255, 255, 255, 255]);
}

/// Where the box with the class `g` (green) starts and the page after it (red) begins.
fn green_and_red(body: &str) -> ((u32, u32), Option<u32>) {
    let f = render(&format!(
        "<!DOCTYPE html><body style='margin:0;font:16px/20px sans-serif'><style>\
         .l{{float:left;width:30px;height:60px}}.r{{float:right;width:30px;height:90px}}\
         .g{{display:inline-block;width:10px;height:10px;background:#0f0;vertical-align:top}}\
         .e{{height:5px;background:#f00}}</style>{body}<div class=e></div>"
    ));
    let find =
        |c| (0..f.height).find_map(|y| (0..f.width).find(|&x| px(&f, x, y) == c).map(|x| (x, y)));
    (find(GREEN).unwrap(), find(RED).map(|(_, y)| y))
}

#[test]
fn a_line_break_clears_floats() {
    let both = "<div class=l></div><div class=r></div>a";
    for (br, at) in [
        ("<br>", (30, 20)),
        ("<br clear=left>", (0, 60)),
        ("<br clear=RIGHT>", (0, 90)),
        ("<br clear=all>", (0, 90)),
        ("<br clear=both>", (0, 90)),
        ("<br clear=none>", (30, 20)),
        ("<br style='clear:left'>", (0, 60)),
        ("<br clear=all style='clear:none'>", (30, 20)),
        ("<br><br clear=left>", (0, 60)),
    ] {
        let (green, _) = green_and_red(&format!("<div>{both}{br}<i class=g></i></div>"));
        assert_eq!(green, at, "{br}");
    }
    // At the end of a block, the block and what follows it go below the floats too.
    let (_, red) = green_and_red("<div><i class=g></i><div class=l></div>a<br clear=all></div>");
    assert_eq!(red, Some(60));
    // The next block goes below them as well.
    let (green, _) = green_and_red(
        "<div class=l></div><p style='margin:0'>a</p><br clear=all><p style='margin:0'><i class=g></i></p>",
    );
    assert_eq!(green, (0, 60));
}

#[test]
fn a_br_is_a_line_break_whatever_its_box() {
    for style in [
        "",
        "display:block;margin:30px 0",
        "display:inline-block;height:50px",
        "content:'';display:block;margin-top:30px",
        "float:left;height:30px",
        "position:absolute;top:0",
    ] {
        let (green, red) = green_and_red(&format!(
            "<div>a<br style=\"{style}\"><i class=g></i></div>"
        ));
        assert_eq!((green, red), ((0, 20), Some(40)), "{style}");
    }
    // In a flex container it joins the text around it, and it makes an item alone.
    let flex = "<div style='display:flex'>a<br><i class=g style='position:relative'></i></div>";
    let (_, red) = green_and_red(flex);
    assert_eq!(red, Some(20));
    let (_, red) = green_and_red("<div style='display:grid'><br><i class=g></i></div>");
    assert_eq!(red, Some(30));
    // One that is not shown breaks nothing.
    let (green, _) = green_and_red("<div><br style='display:none'><i class=g></i></div>");
    assert_eq!(green, (0, 0));
}

/// Negative margins wider than the float leave nothing of its margin box, whose edge still goes to
/// the edge of the containing block: a right float hangs out by all of its margin.
#[test]
fn a_float_hangs_out_by_a_margin_wider_than_itself() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0}div{width:200px;height:60px}\
         i{width:50px;height:20px;background:#0f0}</style>\
         <div><i style='float:right;margin-right:-80px'></i></div>\
         <div><i style='float:right;margin-left:-80px'></i></div>",
    );
    assert!(solid(&f, (230, 280), (0, 20), GREEN));
    assert!(solid(&f, (0, 230), (0, 20), WHITE));
    assert!(solid(&f, (150, 200), (60, 80), GREEN));
}

/// It is no list item either: the next one has the number after the last, also in a list that
/// counts down, and also after the page has been laid out again.
#[test]
fn a_br_does_not_count_as_a_list_item() {
    let list = |tag: &str, class: &str| {
        format!(
            "<!DOCTYPE html><style>.i{{display:list-item}}li{{font:16px/20px sans-serif}}</style>\
             <{tag}><li>a</li><li>b<p>c<br class='{class}'>d</p></li><br class='{class}'>\
             <li>e</li></ol>"
        )
    };
    for tag in ["ol", "ol reversed"] {
        let mut frames = Vec::new();
        for class in ["", "i"] {
            let mut view = Engine::new(EngineConfig::default()).create_view(
                ViewConfig {
                    width: 300,
                    height: 260,
                    scale_factor: 1.0,
                },
                Box::new(AllowAll),
            );
            view.load_html(
                &list(tag, class),
                Url::parse("https://example.test/").unwrap(),
            );
            let first = view.render();
            view.resize(ViewConfig {
                width: 200,
                height: 260,
                scale_factor: 1.0,
            });
            frames.push((first, view.render()));
        }
        assert!(frames[0].0.rgba == frames[1].0.rgba, "{tag}");
        assert!(frames[0].1.rgba == frames[1].1.rgba, "{tag}, narrower");
    }
}
