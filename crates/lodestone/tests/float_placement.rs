//! End to end: float placement and avoidance corner cases (CSS 2.1 §9.5, §9.5.1), checked on
//! painted pixels: a line with a tall atomic inline, zero-height and empty floats, floats wider than their containing block and block formatting
//! contexts beside floats that start below their top edge.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 300,
            height: 300,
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
const GREEN: [u8; 4] = [0, 128, 0, 255];

fn solid(f: &Frame, (x0, x1): (u32, u32), (y0, y1): (u32, u32), colour: [u8; 4]) -> bool {
    (y0..y1).all(|y| (x0..x1).all(|x| px(f, x, y) == colour))
}

const BODY: &str = "<style>body{margin:0}</style>";

#[test]
fn tall_atomic_inline_moves_below_floats_that_start_lower() {
    // The second 60px-wide box does not fit beside the left float, and the right float (which
    // sits below the left one) overlaps the extent of a 50px-tall line: it goes below both.
    let f = render(&format!(
        "{BODY}<div style='width:200px'><div style='float:left;width:100px;height:75px'></div>\
         <div style='float:right;width:150px;height:75px'></div>\
         <span style='display:inline-block;vertical-align:top;width:100px;height:50px;background:green'></span>\
         <span style='display:inline-block;vertical-align:top;width:100px;height:50px;background:green'></span></div>"
    ));
    assert!(solid(&f, (100, 200), (0, 50), GREEN));
    assert!(solid(&f, (100, 200), (50, 150), WHITE));
    assert!(solid(&f, (0, 100), (150, 200), GREEN));
}

#[test]
fn zero_height_float_shortens_a_line_that_straddles_it() {
    let f = render(&format!(
        "{BODY}<div style='width:300px'><div style='float:left;width:10px;height:30px'></div>\
         <div style='float:left;clear:left;width:100px;height:0'></div>\
         <span style='display:inline-block;vertical-align:bottom;width:250px;height:20px;background:green'></span>\
         <span style='display:inline-block;vertical-align:bottom;width:150px;height:20px;background:green'></span></div>"
    ));
    // First line (0..20) beside the 10px float; the second (20..40) straddles the zero-height
    // float at y=30 and starts after its 100px.
    assert!(solid(&f, (10, 260), (0, 20), GREEN));
    assert!(solid(&f, (0, 100), (20, 40), WHITE));
    assert!(solid(&f, (100, 250), (20, 40), GREEN));
}

#[test]
fn float_wider_than_its_block_sticks_out_beside_a_float() {
    let f = render(&format!(
        "{BODY}<div style='float:left;width:300px;height:100px'>\
         <div style='float:left;width:50px;height:80px'></div>\
         <div style='margin-left:100px'><div style='float:right;width:225px;height:10px;background:green'></div></div></div>"
    ));
    assert!(solid(&f, (75, 300), (0, 10), GREEN));
    assert!(solid(&f, (0, 75), (0, 10), WHITE));
}

#[test]
fn bfc_beside_floats_ignores_empty_margin_boxes_and_margin_reaches_under_floats() {
    let f = render(&format!(
        "{BODY}<div style='width:100px'><div style='float:left;width:20px;height:20px'></div>\
         <div style='float:right;width:20px;height:20px'></div>\
         <div style='display:flow-root;width:30px;height:20px;margin-left:40px;background:green'></div></div>"
    ));
    assert!(solid(&f, (40, 70), (0, 20), GREEN));
    // A zero-width float does not push a box that avoids floats.
    let f = render(&format!(
        "{BODY}<div style='width:200px'><div style='float:left;width:50px;height:10px'></div>\
         <div style='float:left;width:0;height:40px'></div><div style='height:20px'></div>\
         <div style='overflow:hidden;width:100px;height:10px;background:green'></div></div>"
    ));
    assert!(solid(&f, (0, 100), (20, 30), GREEN));
}

#[test]
fn bfc_avoids_a_float_that_starts_below_its_top_edge() {
    let f = render(&format!(
        "{BODY}<div style='width:280px'><div style='float:left;width:105px;height:75px'></div>\
         <div style='float:right;width:210px;height:75px'></div>\
         <div style='overflow:hidden;width:140px;height:50px;background:green'></div>\
         <div style='overflow:hidden;width:140px;height:50px;background:green'></div></div>"
    ));
    assert!(solid(&f, (105, 245), (0, 50), GREEN));
    assert!(solid(&f, (0, 280), (50, 150), WHITE));
    assert!(solid(&f, (0, 140), (150, 200), GREEN));
}

#[test]
fn zero_height_float_goes_below_floats_covering_its_top() {
    let f = render(&format!(
        "{BODY}<div style='width:100px'><div style='float:left;width:100px;height:60px;background:red'></div>\
         <div style='width:100px;height:80px'>\
         <div style='float:left;width:100px;height:60px;background:blue;margin-top:-20px'></div>\
         <div style='float:left;width:100px;height:80px;background:green;margin-top:-100px'></div></div></div>"
    ));
    assert!(solid(&f, (0, 100), (0, 80), GREEN));
    assert!(solid(&f, (0, 100), (80, 88), [0, 0, 255, 255]));
}

/// The top edges of the boxes of each `.p`, from its own top edge, after its height: `h15 f0 m0`.
fn tops(css: &str, body: &str) -> Vec<String> {
    let doc = lode_html::parse(&format!("<!DOCTYPE html><body>{body}"));
    let author = lode_css::parse_stylesheet(css, lode_css::Origin::Author);
    let styles = lode_css::compute_styles(&doc, &[lode_css::user_agent_stylesheet(), &author]);
    let fonts = lode_text::FontContext::with_bundled_fonts();
    let size = lode_layout::Size {
        width: 600.0,
        height: 800.0,
    };
    let tree = lode_layout::layout(&doc, &styles, &fonts, size);
    let mut out: Vec<String> = Vec::new();
    // A box is placed in its parent's: the stack keeps where that is.
    let (mut top, mut stack) = (0.0, vec![(tree.root.as_ref().unwrap(), 0.0)]);
    while let Some((b, parent)) = stack.pop() {
        let edge = b.dimensions.border_box();
        let y = parent + edge.y;
        match b.node.and_then(|n| doc.element(n)?.attr("class")) {
            Some("p") => {
                top = y;
                out.push(format!("h{}", edge.height));
            }
            Some(c) => *out.last_mut().unwrap() += &format!(" {c}{}", y - top),
            None => {}
        }
        let content = parent + b.dimensions.content.y;
        stack.extend(b.children.iter().rev().map(|c| (c, content)));
    }
    out
}

#[test]
fn floats_and_empty_boxes_before_the_content_move_with_the_margins_after_them() {
    // `f`: a float, `m`: a box with a margin above it, `q`: a box of its own size, `g`: a box with a
    // height. What Chromium gives for each.
    let rows = [
        (
            "<div class=p><div class=f></div><div class=m></div></div>",
            "h15 f0 m0",
        ),
        (
            "<div class=p><div class=q><div class=f></div><div class=m></div></div></div>",
            "h15 q0 f0 m0",
        ),
        (
            "<div class=p><div class=q><div class=q><div class=f></div></div><div class=m></div></div></div>",
            "h15 q0 q0 f0 m0",
        ),
        (
            "<div class=p style='margin-top:8px'><div class=f></div><div class=q><div class=m></div></div></div>",
            "h15 f0 q0 m0",
        ),
        (
            "<div class=p><div class=g style='height:5px'></div><div class=f></div><div class=m></div></div>",
            "h40 g0 f5 m25",
        ),
        (
            "<div class=p><div class=q style='margin-bottom:7px'></div><div class=f></div><div class=m></div></div>",
            "h15 q0 f0 m0",
        ),
        (
            "<div class=p><div class=g style='height:5px;margin-bottom:12px'></div><div class=f></div><div class=m></div></div>",
            "h40 g0 f17 m25",
        ),
        (
            "<div class=p><div class=f></div><div class=f style='float:right'></div><div class=m style='margin-top:-6px'></div></div>",
            "h15 f0 f0 m0",
        ),
        (
            "<div class=p><div class=f></div><div class=m style='clear:left'></div></div>",
            "h25 f0 m10",
        ),
        (
            "<div class=p><div class=f></div><div class=m style='overflow:hidden'></div></div>",
            "h15 f0 m0",
        ),
        (
            "<div class=p style='margin:9px 0'><div class=f></div></div>",
            "h0 f0",
        ),
        (
            "<div class=p><div class=q style='margin:4px 0 11px'><div class=f></div></div><div class=m></div></div>",
            "h15 q0 f0 m0",
        ),
        (
            "<div class=p><div class=f></div><div class=m style='clear:both;margin-top:5px'></div></div>",
            "h25 f0 m10",
        ),
        (
            "<div class=p><div class=f></div><div class=m style='clear:right'></div></div>",
            "h15 f0 m0",
        ),
        (
            "<div class=p><div class=f></div><div class=q style='clear:both'></div><div class=m></div></div>",
            "h45 f0 q10 m30",
        ),
        (
            "<div class=p><div class=f></div><div class=q style='clear:both;margin:20px 0 6px'></div><div class=m></div></div>",
            "h25 f0 q10 m10",
        ),
        (
            "<div class=p><div class=q><div class=f></div></div><div class=m style='clear:both'></div></div>",
            "h25 q0 f0 m10",
        ),
        (
            "<div class=p><div class=f></div><div class=q><div class=m style='clear:both'></div></div></div>",
            "h25 f0 q0 m10",
        ),
        (
            "<div class=p><div class=f></div><div class=m style='clear:both;overflow:hidden'></div></div>",
            "h25 f0 m10",
        ),
        (
            "<div class=p style='margin-top:12px'><div class=f></div><div class=m style='clear:both;margin-top:-4px'></div></div>",
            "h25 f0 m10",
        ),
        (
            "<div class=p><div class=f></div><div class=m style='clear:left'><div class=m></div></div></div>",
            "h25 f0 m10 m10",
        ),
        (
            "<div class=p><div class=f></div><div class=f style='float:right;height:30px'></div><div class=m style='clear:left'></div><div class=m style='clear:right'></div></div>",
            "h60 f0 f0 m10 m45",
        ),
        (
            "<div class=p><div class=f></div><div class=q style='clear:both;margin:20px 0 6px'></div></div>",
            "h10 f0 q10",
        ),
        (
            "<div class=p><div class=f></div><div class=q style='clear:both;margin:3px 0 26px'></div></div>",
            "h33 f0 q10",
        ),
        (
            "<div class=p><div class=m></div><div class=f></div><div class=q style='clear:both;margin:4px 0 26px'></div><div class=m></div></div>",
            "h62 m0 f15 q25 m47",
        ),
        (
            "<div class=p><div class=m></div><div class=f style='height:60px'></div><div class=q style='clear:both;margin:4px 0 6px'></div><div class=m></div></div>",
            "h106 m0 f15 q75 m91",
        ),
        (
            "<div class=p style='border:1px solid'><div class=m></div><div class=f style='height:60px'></div><div class=q style='clear:both;margin:4px 0 6px'></div></div>",
            "h99 m21 f36 q96",
        ),
        (
            "<div class=p style='border:1px solid'><div class=f style='height:60px'></div><div class=q style='clear:both;margin:4px 0 6px'></div><div class=q style='margin:9px'></div></div>",
            "h67 f1 q61 q66",
        ),
        (
            "<div class=p><div class=f></div><div class=q style='clear:both;margin:3px 0 26px'></div><div class=q style='margin:30px 0'></div></div>",
            "h37 f0 q10 q37",
        ),
        (
            "<div class=p><div class=f></div><div class=q style='clear:both;margin:3px 0 26px'></div><div class=m></div></div>",
            "h48 f0 q10 m33",
        ),
        (
            "<div class=p style='margin-bottom:14px'><div class=f></div><div class=q style='clear:both'></div></div>",
            "h10 f0 q10",
        ),
    ];
    let css = "body{margin:0}.f{float:left;width:30px;height:10px}.m{margin-top:20px;height:15px}";
    let body: String = rows.iter().map(|r| r.0).collect();
    let got = tops(css, &body);
    assert_eq!(got.len(), rows.len());
    for ((html, want), got) in rows.iter().zip(&got) {
        assert_eq!(got, want, "{html}");
    }
}

#[test]
fn a_float_before_a_list_goes_to_the_top_of_its_first_paragraph() {
    let css = "body,ul{margin:0}.f{float:left;width:30px;height:10px}.m{margin:20px 0;height:15px}";
    let list = "<div class=p><div class=f></div><ul style='margin:5px 0'><li><div class=m></div></ul></div>";
    // The item is as tall as the line of its marker.
    assert_eq!(tops(css, list), ["h18 f0 m0"]);
    // An empty box that floats nothing moves too, and what is positioned in it.
    let empty = "<div class=p><div class=q><div class=f style='float:none;position:absolute'></div>\
                 </div><div class=m></div></div>";
    assert_eq!(tops(css, empty), ["h15 q0 m0 f0"]);
}

#[test]
fn floats_before_the_content_are_placed_the_same_with_a_cache() {
    // Changing the margin after a float moves the float, though nothing in its own box changed.
    let engine = Engine::new(EngineConfig::default());
    let page = |margin: u32| {
        format!(
            "{BODY}<div style='height:9px'></div><div><div><div style='float:left;width:50px;\
             height:20px;background:green'></div></div><p id=p style='margin:{margin}px 0'>a</p></div>"
        )
    };
    let config = ViewConfig {
        width: 300,
        height: 300,
        scale_factor: 1.0,
    };
    let mut view = engine.create_view(config, Box::new(AllowAll));
    view.load_html(&page(10), Url::parse("https://example.test/").unwrap());
    assert!(solid(&view.render(), (0, 50), (19, 39), GREEN));
    view.mutate(|d| {
        let p = d.element_by_id("p").unwrap();
        assert!(d.set_attribute(p, "style", "margin:40px 0"));
    });
    let f = view.render();
    assert!(solid(&f, (0, 50), (49, 69), GREEN));
    assert!(solid(&f, (0, 50), (9, 49), WHITE));
}
