//! End to end: `clip-path` with basic shapes and reference boxes clips a box and everything
//! inside it at paint time and in hit testing, makes a stacking context, and is not inherited.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A 100 x 100 red box at (50, 50) with the given extra style, and a blue child that overflows it.
fn page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         #b{{position:absolute;left:50px;top:50px;width:100px;height:100px;background:red;\
         padding:10px;border:5px solid red;box-sizing:content-box;{style}}}\
         #k{{width:300px;height:20px;background:blue}}\
         </style><div id=b><div id=k></div></div>"
    )
}

fn frame(style: &str) -> Frame {
    view(&page(style)).render()
}

#[test]
fn circle_clips_the_box_and_its_overflowing_child() {
    // The border box is 130 x 130 at (50, 50): the centre is (115, 115), the radius 65.
    let f = frame("clip-path:circle(50%)");
    assert_eq!(px(&f, 115, 150), RED);
    assert_eq!(px(&f, 55, 55), WHITE, "the corner is outside the circle");
    assert_eq!(px(&f, 170, 60), WHITE);
    // The blue child (at y 65..85, wider than the box) is cut to the circle.
    assert_eq!(px(&f, 115, 75), BLUE);
    assert_eq!(px(&f, 190, 75), WHITE);
}

#[test]
fn no_clip_path_paints_the_whole_box() {
    let f = frame("clip-path:none");
    assert_eq!(px(&f, 55, 55), RED);
    assert_eq!(px(&f, 190, 75), BLUE);
}

#[test]
fn inset_and_polygon() {
    let f = frame("clip-path:inset(20px 30px round 10px)");
    assert_eq!(px(&f, 115, 115), RED);
    assert_eq!(px(&f, 60, 115), WHITE, "left of the inset");
    assert_eq!(px(&f, 72, 72), WHITE, "the rounded corner");
    assert_eq!(px(&f, 100, 75), BLUE);
    let f = frame("clip-path:polygon(50% 0, 100% 100%, 0 100%)");
    assert_eq!(px(&f, 115, 160), RED);
    assert_eq!(px(&f, 60, 60), WHITE);
    assert_eq!(px(&f, 170, 60), WHITE);
}

#[test]
fn reference_boxes() {
    // Content box: 100 x 100 at (65, 65); the padding and border are clipped away.
    let f = frame("clip-path:content-box");
    assert_eq!(px(&f, 70, 100), RED);
    assert_eq!(px(&f, 58, 100), WHITE);
    assert_eq!(px(&f, 170, 100), WHITE);
    // `inset(0)` against the padding box.
    let f = frame("clip-path:inset(0) padding-box");
    assert_eq!(px(&f, 58, 100), RED);
    assert_eq!(px(&f, 52, 100), WHITE);
    let f = frame("clip-path:padding-box inset(10px)");
    assert_eq!(px(&f, 58, 100), WHITE);
    assert_eq!(px(&f, 66, 100), RED);
}

#[test]
fn invalid_values_leave_the_box_unclipped() {
    for v in [
        "url(#c)",
        "path('M0 0 L10')",
        "circle(-5px)",
        "polygon()",
        "inset(1px round)",
    ] {
        let f = frame(&format!("clip-path:{v}"));
        assert_eq!(px(&f, 55, 55), RED, "{v}");
    }
}

#[test]
fn clip_path_is_not_inherited_and_does_not_make_a_containing_block() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #p{position:absolute;left:0;top:0;width:100px;height:100px;clip-path:inset(0)}\
         #c{width:50px;height:50px;background:red}\
         #a{position:absolute;left:0;top:0;width:20px;height:20px;background:blue}\
         #p2{margin-left:120px;width:60px;height:60px;clip-path:circle(10px)}\
         #q{width:50px;height:50px;background:red;margin-top:100px}\
         #p3{margin:10px 120px;height:10px;clip-path:inset(-500px)}\
         #b{position:absolute;left:20px;top:0;width:20px;height:20px;background:blue}\
         </style><div id=p><div id=c></div></div><div id=p2><div id=a></div></div>\
         <div id=p3><div id=b></div></div><div id=q></div>",
    );
    let f = v.render();
    // The child is not clipped by its own (inherited) clip-path: it fills its 50 x 50 box.
    assert_eq!(px(&f, 40, 40), RED);
    // `#a` and `#b` are absolutely positioned with no positioned ancestor: clip-path is no
    // containing block, so they sit at the page origin.
    assert_eq!(px(&f, 25, 5), BLUE);
    // It is a stacking context, and clips all that is in it (CSS Masking 1 §3.5): `#p2`'s circle
    // leaves nothing of `#a`.
    assert_eq!(px(&f, 5, 5), RED);
}

#[test]
fn hit_testing_follows_the_shape() {
    let v = view(&page("clip-path:circle(50%)"));
    let hit = |x, y| v.hit_test(x, y).map(|h| h.id.unwrap_or(h.tag));
    assert_eq!(hit(115.0, 150.0).as_deref(), Some("b"));
    // The overflowing child is hit inside the shape and not outside it.
    assert_eq!(hit(115.0, 75.0).as_deref(), Some("k"));
    assert_eq!(hit(190.0, 75.0).as_deref(), Some("html"));
    // The box's corner is not part of the clipped box.
    assert_eq!(hit(55.0, 55.0).as_deref(), Some("html"));
}

#[test]
fn supports_reports_the_supported_forms() {
    let mut v = view(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #a{width:20px;height:20px;background:red}\
         @supports (clip-path: circle(5px)) { #a { background:blue } }\
         #b{width:20px;height:20px;background:red}\
         @supports (clip-path: url(#x)) { #b { background:blue } }\
         </style><div id=a></div><div id=b></div>",
    );
    let f = v.render();
    assert_eq!(px(&f, 5, 5), BLUE);
    assert_eq!(px(&f, 5, 25), RED);
}

#[test]
fn hostile_values_render() {
    let points: Vec<String> = (0..1000)
        .map(|i| format!("{}px {}px", (i * 37) % 130, (i * 91) % 130))
        .collect();
    for v in [
        format!("polygon(evenodd, {})", points.join(",")),
        "circle(1e30px at -1e30px 1e30px)".to_string(),
        "ellipse(1e999% 1e-999px)".to_string(),
        "inset(-1e30px round 1e30px)".to_string(),
        "path('M0 0 L1e30 1e30 L-1e30 0 Z')".to_string(),
        "path('M0 0 A1e30 1e30 1e30 1 1 -1e30 -1e30 Z')".to_string(),
        "path('M0 0 A0 0 0 0 0 1 1')".to_string(),
        format!("path('M0 0{}')", " Q10 10 20 0".repeat(2000)),
        format!("path('M0 0{}')", " z".repeat(2000)),
    ] {
        let _ = frame(&format!("clip-path:{v}"));
    }
    // More than 1024 points: invalid, so the box is not clipped.
    let many: Vec<String> = (0..1025).map(|i| format!("{}px 0", i % 100)).collect();
    let f = frame(&format!("clip-path:polygon({})", many.join(",")));
    assert_eq!(px(&f, 55, 55), RED);
    // More than 1024 path commands: invalid, so the box is not clipped either.
    let many: Vec<String> = (0..1025).map(|i| format!("L{} 0", i % 100)).collect();
    let f = frame(&format!("clip-path:path('M0 0 {}')", many.join(" ")));
    assert_eq!(px(&f, 55, 55), RED);
}

#[test]
fn shape_triangle_and_arc_clip_the_box_and_its_child() {
    // Triangle with vertices at the top-left, top-right and bottom-centre of the 130 x 130
    // border box at (50, 50).
    let f = frame("clip-path:shape(from 0 0, line to 100% 0, line to 50% 100%, close)");
    assert_eq!(px(&f, 115, 100), RED, "inside the triangle");
    assert_eq!(
        px(&f, 115, 75),
        BLUE,
        "the child is clipped to the triangle"
    );
    assert_eq!(px(&f, 60, 150), WHITE, "outside the bottom-left corner");
    assert_eq!(px(&f, 170, 150), WHITE, "outside the bottom-right corner");
    assert_eq!(px(&f, 60, 100), WHITE);
    // A full circle built from two arcs of radius 50%: centre (115, 115), radius 65.
    let f = frame(
        "clip-path:shape(from 50% 0, arc to 50% 100% of 50% 50% cw, \
         arc to 50% 0 of 50% 50% cw, close)",
    );
    assert_eq!(px(&f, 115, 115), RED);
    assert_eq!(px(&f, 115, 75), BLUE);
    assert_eq!(px(&f, 55, 55), WHITE, "the corner is outside the circle");
    assert_eq!(px(&f, 175, 175), WHITE);
    // An invalid shape leaves the box unclipped.
    let f = frame("clip-path:shape(from 0 0, line 1px 1px)");
    assert_eq!(px(&f, 55, 55), RED);
    assert_eq!(px(&f, 115, 115), RED);
}

#[test]
fn shape_edge_offsets_follow_the_reference_box() {
    let a = frame(
        "clip-path:shape(from left 10px top 5px, line to top 5px right 10px, line to bottom 5px center, close)",
    );
    let b = frame("clip-path:shape(from 10px 5px, line to 120px 5px, line to 65px 125px, close)");
    assert!(a.rgba == b.rgba);
    assert_eq!(px(&a, 60, 150), WHITE);
    assert_eq!(px(&a, 115, 100), RED);
}

#[test]
fn path_clips_paints_and_hit_tests() {
    // The same triangle as the `shape()` test, written as SVG path data in the border box.
    let style = "clip-path:path('M0 0 L130 0 L65 130 Z')";
    let f = frame(style);
    assert_eq!(px(&f, 115, 100), RED, "inside the triangle");
    assert_eq!(px(&f, 115, 75), BLUE, "the child is clipped to the path");
    assert_eq!(px(&f, 60, 150), WHITE, "outside the bottom-left corner");
    assert_eq!(px(&f, 170, 150), WHITE, "outside the bottom-right corner");
    assert_eq!(px(&f, 60, 100), WHITE);
    // Hit testing follows the path, and the overflowing child is hit only inside it.
    let v = view(&page(style));
    let hit = |x, y| v.hit_test(x, y).map(|h| h.id.unwrap_or(h.tag));
    assert_eq!(hit(115.0, 100.0).as_deref(), Some("b"));
    assert_eq!(hit(115.0, 75.0).as_deref(), Some("k"));
    assert_eq!(hit(60.0, 150.0).as_deref(), Some("html"));
    assert_eq!(hit(170.0, 150.0).as_deref(), Some("html"));

    // Two subpaths with the even-odd fill rule leave a hole; nonzero fills it.
    let ring = "M0 0 H130 V130 H0 Z M30 30 H100 V100 H30 Z";
    let f = frame(&format!("clip-path:path(evenodd, '{ring}')"));
    assert_eq!(px(&f, 115, 115), WHITE, "the even-odd hole");
    assert_eq!(px(&f, 60, 150), RED, "the ring");
    let f = frame(&format!("clip-path:path(nonzero, '{ring}')"));
    assert_eq!(px(&f, 115, 115), RED, "the same direction fills it");

    // A full circle from two SVG arcs of radius 65 around the centre (115, 115).
    let f = frame("clip-path:path('M65 0 A65 65 0 1 1 65 130 A65 65 0 1 1 65 0 Z')");
    assert_eq!(px(&f, 115, 115), RED);
    assert_eq!(px(&f, 115, 75), BLUE);
    assert_eq!(px(&f, 55, 55), WHITE, "the corner is outside the circle");
    assert_eq!(px(&f, 175, 175), WHITE);
}

/// `clip: rect()` (CSS Masking 1 §8.1): offsets from the border box's top left corner, for an
/// absolutely positioned box and everything in it; other boxes ignore it.
#[test]
fn clip_cuts_an_absolutely_positioned_box() {
    let f = frame("clip:rect(20px, 90px, auto, 10px)");
    assert_eq!(px(&f, 100, 90), RED);
    assert_eq!(px(&f, 100, 75), BLUE);
    assert_eq!(px(&f, 100, 65), WHITE, "above the clip");
    assert_eq!(px(&f, 55, 90), WHITE, "left of it");
    assert_eq!(px(&f, 145, 75), WHITE, "right of it, the child as well");
    assert_eq!(px(&f, 100, 175), RED, "auto is the border box's edge");
    // `auto` ends at the border box, so an overflowing child is cut there.
    let f = frame("clip:rect(auto, auto, auto, auto);width:50px");
    assert_eq!(px(&f, 140, 75), WHITE);
    // The idiom that hides text from sight.
    let f = frame("clip:rect(0 0 0 0)");
    assert_eq!(px(&f, 100, 100), WHITE);
    let f = frame("clip:rect(0 0 0 0);position:relative;left:0;top:0");
    assert_eq!(px(&f, 50, 50), RED);
}
