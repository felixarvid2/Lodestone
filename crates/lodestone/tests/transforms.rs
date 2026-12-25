//! End to end: 2D `transform` and `transform-origin` paint a box (and everything inside it)
//! transformed without changing layout.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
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
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A red `w` x `h` box at (50, 50) with the given extra style.
fn page(style: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         #b{{position:relative;left:50px;top:50px;width:40px;height:40px;background:red;{style}}}\
         </style><div id=b></div>"
    )
}

fn count(f: &Frame, color: [u8; 4]) -> usize {
    f.rgba.chunks(4).filter(|p| *p == color).count()
}

#[test]
fn transform_none_paints_normally() {
    let f = render(&page("transform:none"));
    assert_eq!(px(&f, 70, 70), RED);
    assert_eq!(px(&f, 120, 70), WHITE);
}

#[test]
fn translate_moves_the_box_and_layout_is_unaffected() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #a{width:40px;height:40px;background:red;transform:translate(100px, 20px)}\
         #n{width:40px;height:40px;background:blue}</style>\
         <div id=a></div><div id=n></div>",
    );
    // The red box moved to x 100..140, y 20..60; the blue one stays right below its old place.
    assert_eq!(px(&f, 120, 40), RED);
    assert_eq!(px(&f, 20, 20), WHITE);
    assert_eq!(px(&f, 20, 60), BLUE);
    assert_eq!(px(&f, 20, 79), BLUE);
    assert_eq!(px(&f, 20, 81), WHITE);
}

#[test]
fn translate_percentages_are_of_the_border_box() {
    let f = render(&page(
        "transform:translate(100%, 50%);padding:10px;border:0",
    ));
    // Border box 60x60 at (50,50): moves by (60, 30) -> x 110..170, y 80..140.
    assert_eq!(px(&f, 115, 85), RED);
    assert_eq!(px(&f, 105, 85), WHITE);
    assert_eq!(px(&f, 75, 75), WHITE);
}

#[test]
fn rotate_90_keeps_a_square_in_place_and_turns_a_bar() {
    let f = render(&page("transform:rotate(90deg);height:10px;width:40px"));
    // 40x10 at (50,50), centre (70,55): turned into 10x40, x 65..75, y 35..75.
    assert_eq!(px(&f, 70, 38), RED);
    assert_eq!(px(&f, 70, 72), RED);
    assert_eq!(px(&f, 52, 55), WHITE);
    assert_eq!(px(&f, 88, 55), WHITE);
}

#[test]
fn scale_and_origin() {
    let f = render(&page("transform:scale(2)"));
    // 40x40 at (50,50) doubled around its centre (70,70): 30..110.
    assert_eq!(px(&f, 32, 32), RED);
    assert_eq!(px(&f, 108, 108), RED);
    assert_eq!(px(&f, 28, 70), WHITE);
    assert_eq!(px(&f, 112, 70), WHITE);
    let f = render(&page("transform:scale(2);transform-origin:left top"));
    assert_eq!(px(&f, 52, 52), RED);
    assert_eq!(px(&f, 128, 128), RED);
    assert_eq!(px(&f, 46, 70), WHITE);
    assert_eq!(px(&f, 134, 70), WHITE);
    let f = render(&page("transform:scale(2);transform-origin:100% 100%"));
    assert_eq!(px(&f, 8, 8), WHITE);
    assert_eq!(px(&f, 12, 12), RED);
    assert_eq!(px(&f, 88, 88), RED);
    assert_eq!(px(&f, 94, 94), WHITE);
}

#[test]
fn function_lists_compose_left_to_right() {
    // translate then scale: the scale applies first (about the origin), then the translation.
    let f = render(&page(
        "transform:translate(40px, 0) scale(0.5);transform-origin:0 0",
    ));
    // Scaled to 20x20 at (50,50), then moved right 40: x 90..110, y 50..70.
    assert_eq!(px(&f, 100, 60), RED);
    assert_eq!(px(&f, 80, 60), WHITE);
    assert_eq!(px(&f, 100, 80), WHITE);
}

#[test]
fn nested_transforms_compose() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #o{width:80px;height:80px;padding:10px;transform:translate(60px, 0)}\
         #i{width:20px;height:20px;background:blue;transform:scale(2)}\
         </style><div id=o><div id=i></div></div>",
    );
    // The inner box (10..30) doubled about its centre (20,20) is 0..40, then moved right 60.
    assert_eq!(px(&f, 62, 2), BLUE);
    assert_eq!(px(&f, 98, 38), BLUE);
    assert_eq!(px(&f, 58, 20), WHITE);
    assert_eq!(px(&f, 102, 20), WHITE);
    assert_eq!(px(&f, 15, 15), WHITE);
}

#[test]
fn text_and_children_are_transformed() {
    let html = |t: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff;font:20px sans-serif}}\
             #t{{{t}}}</style><div id=t>HHHH</div>"
        )
    };
    let plain = render(&html(""));
    let moved = render(&html("transform:translate(0, 100px)"));
    let dark = |f: &Frame, y0: u32, y1: u32| {
        (y0..y1)
            .flat_map(|y| (0..200).map(move |x| (x, y)))
            .filter(|&(x, y)| px(f, x, y)[0] < 128)
            .count()
    };
    let before = dark(&plain, 0, 100);
    assert!(before > 50, "text should paint: {before}");
    assert_eq!(dark(&moved, 0, 100), 0);
    // The same ink, moved down by exactly 100 px (integer translation is not resampled).
    assert_eq!(dark(&moved, 100, 200), before);
    // Rotated text still paints ink and ends up elsewhere.
    let rotated = render(&html(
        "transform:translate(100px, 0) rotate(90deg);transform-origin:0 0",
    ));
    assert!(dark(&rotated, 0, 200) > 50);
    assert_ne!(rotated.rgba, plain.rgba);
}

#[test]
fn overflow_clip_of_an_ancestor_clips_the_transformed_box() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #c{width:60px;height:60px;overflow:hidden}\
         #k{width:30px;height:30px;background:red;transform:translate(40px, 0)}\
         </style><div id=c><div id=k></div></div>",
    );
    assert_eq!(px(&f, 50, 10), RED);
    assert_eq!(px(&f, 59, 10), RED);
    assert_eq!(px(&f, 60, 10), WHITE);
    assert_eq!(px(&f, 69, 10), WHITE);
}

#[test]
fn overflow_hidden_on_the_transformed_box_clips_its_content_in_local_space() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #c{width:40px;height:40px;overflow:hidden;transform:translate(100px, 100px)}\
         #k{width:200px;height:200px;background:red}\
         </style><div id=c><div id=k></div></div>",
    );
    assert_eq!(px(&f, 120, 120), RED);
    assert_eq!(px(&f, 139, 139), RED);
    assert_eq!(px(&f, 141, 120), WHITE);
    assert_eq!(px(&f, 20, 20), WHITE);
}

#[test]
fn inline_boxes_are_not_transformable_but_inline_blocks_are() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff;font-size:20px}\
         span{background:red;transform:translate(0, 100px)}\
         i{display:inline-block;width:30px;height:30px;background:blue;\
           transform:translate(0, 100px)}</style>\
         <p style='margin:0'><span>HH</span> <i></i></p>",
    );
    // The span stays on the first line (red background there), the inline-block moved.
    assert!(count(&f, RED) > 100);
    assert_eq!((100..200).filter(|&y| px(&f, 60, y) == RED).count(), 0);
    let blue_rows: Vec<u32> = (0..200)
        .filter(|&y| (0..200).any(|x| px(&f, x, y) == BLUE))
        .collect();
    assert!(!blue_rows.is_empty());
    assert!(blue_rows.iter().all(|&y| y >= 100), "{blue_rows:?}");
}

#[test]
fn degenerate_and_invalid_transforms() {
    // A zero scale is non-invertible: nothing paints.
    let f = render(&page("transform:scale(0)"));
    assert_eq!(count(&f, RED), 0);
    let f = render(&page("transform:matrix(1,2,2,4,0,0)"));
    assert_eq!(count(&f, RED), 0);
    // skewX(90deg) has an infinite tangent: nothing paints either.
    let f = render(&page("transform:skewX(90deg)"));
    assert_eq!(count(&f, RED), 0);
    // Malformed lists and invalid `perspective()` values are dropped.
    for bad in [
        "perspective(10%)",
        "perspective(-10px)",
        "perspective(calc(-10%))",
        "perspective(100px, 200px)",
        "translate3d(10px, 0, 50%)",
        "scale(1,2,3)",
        "rotate(10)",
    ] {
        let f = render(&page(&format!("transform:{bad}")));
        assert_eq!(px(&f, 70, 70), RED, "{bad}");
        assert_eq!(px(&f, 49, 70), WHITE, "{bad}");
        assert_eq!(px(&f, 91, 70), WHITE, "{bad}");
    }
}

#[test]
fn perspective_foreshortens_a_rotated_card() {
    // `perspective()` alone leaves the z = 0 plane unchanged.
    let f = render(&page("transform:perspective(200px)"));
    assert_eq!(px(&f, 52, 52), RED);
    assert_eq!(px(&f, 48, 52), WHITE);
    // rotateY(45deg) with perspective(200px): the right side turns away and is smaller,
    // the left side comes closer and is larger (x ~54.8..83.2 instead of 55.9..84.1).
    let f = render(&page("transform:perspective(200px) rotateY(45deg)"));
    assert_eq!(px(&f, 70, 70), RED);
    assert_eq!(px(&f, 55, 70), RED);
    assert_eq!(px(&f, 54, 70), WHITE);
    assert_eq!(px(&f, 82, 70), RED);
    assert_eq!(px(&f, 83, 70), WHITE);
    assert_eq!(px(&f, 70, 52), RED);
    // Without the perspective the projection is orthographic (x ~55.9..84.1).
    let f = render(&page("transform:rotateY(45deg)"));
    assert_eq!(px(&f, 55, 70), WHITE);
    assert_eq!(px(&f, 83, 70), RED);
    // A perspective distance below 1px is clamped to 1px, not rejected.
    let f = render(&page("transform:perspective(0.25px) rotateY(1deg)"));
    assert_eq!(px(&f, 70, 70), RED);
    // A negative `calc()` result clamps to the 1px minimum at computed-value time.
    let clamped = render(&page("transform:perspective(calc(-10px)) rotateY(1deg)"));
    let one_px = render(&page("transform:perspective(1px) rotateY(1deg)"));
    assert_eq!(clamped.rgba, one_px.rgba);
}

#[test]
fn perspective_property_applies_to_children_only() {
    // The `perspective` property on a parent foreshortens its transformed child.
    let html = |p: &str, c: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}             #p{{position:relative;left:50px;top:50px;width:40px;height:40px;{p}}}             #b{{position:relative;width:40px;height:40px;background:red;{c}}}             </style><div id=p><div id=b></div></div>"
        )
    };
    let f = render(&html("perspective:200px", "transform:rotateY(45deg)"));
    assert_eq!(px(&f, 70, 70), RED);
    assert_eq!(px(&f, 55, 70), RED);
    assert_eq!(px(&f, 54, 70), WHITE);
    assert_eq!(px(&f, 82, 70), RED);
    assert_eq!(px(&f, 83, 70), WHITE);
    // The parent's own background is not transformed by its `perspective` property.
    let mut with_bg = html(
        "perspective:200px;background:blue",
        "transform:rotateY(45deg)",
    );
    with_bg = with_bg.replace(
        "width:40px;height:40px;perspective",
        "width:80px;height:80px;perspective",
    );
    let f = render(&with_bg);
    assert_eq!(px(&f, 52, 52), BLUE);
    // No perspective: orthographic.
    let f = render(&html("", "transform:rotateY(45deg)"));
    assert_eq!(px(&f, 55, 70), WHITE);
    assert_eq!(px(&f, 83, 70), RED);
    // `perspective-origin` moves the vanishing point.
    let f = render(&html(
        "perspective:200px;perspective-origin:left top",
        "transform:rotateY(45deg)",
    ));
    assert_eq!(px(&f, 55, 70), WHITE);
    assert_eq!(px(&f, 56, 70), RED);
    assert_eq!(px(&f, 81, 70), RED);
    assert_eq!(px(&f, 82, 70), WHITE);
    assert_eq!(px(&f, 81, 60), RED);
    // The child comes closer on the left (bigger) and goes away on the right (smaller).
    assert_eq!(px(&f, 81, 89), WHITE);
    assert_eq!(px(&f, 57, 91), RED);
}

#[test]
fn perspective_applies_only_to_dom_children_of_the_perspective_box() {
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    let html = |inner: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #outer{{position:relative;width:100px;height:100px;background:red;\
             transform:scale(1);perspective:100px}}\
             #inner{{position:fixed;left:0;top:0;width:100px;height:100px;background:#0f0;\
             transform:translateZ(-100px)}}</style>\
             <div id=outer>{inner}</div>"
        )
    };
    // A direct DOM child of the perspective box is scaled by its translateZ.
    let f = render(&html("<div id=inner></div>"));
    assert_eq!(px(&f, 5, 5), RED);
    assert_eq!(px(&f, 50, 50), GREEN);
    // A fixed grandchild is reparented to the transformed containing block in layout, but
    // perspective applies only to DOM children: it paints the full 100x100 box.
    let f = render(&html("<div><div id=inner></div></div>"));
    assert_eq!(px(&f, 5, 5), GREEN);
    assert_eq!(px(&f, 95, 95), GREEN);
}

#[test]
fn perspective_property_creates_a_containing_block() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}         #p{margin:60px 0 0 60px;width:100px;height:100px;perspective:200px}         #a{position:absolute;left:10px;top:20px;width:20px;height:20px;background:red}         </style><div id=p><div id=a></div></div>",
    );
    assert_eq!(px(&f, 80, 90), RED);
    assert_eq!(px(&f, 15, 25), WHITE);
}

#[test]
fn backface_visibility_with_perspective_uses_the_projected_normal() {
    for hidden in [
        "transform:perspective(200px) rotateY(180deg);backface-visibility:hidden",
        "transform:rotateY(180deg) perspective(200px);backface-visibility:hidden",
        "transform:matrix3d(0.5,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1);backface-visibility:visible",
    ] {
        let f = render(&page(hidden));
        if hidden.contains("visible") {
            assert!(count(&f, RED) > 0, "{hidden}");
        } else {
            assert_eq!(count(&f, RED), 0, "{hidden}");
        }
    }
    // A hidden child turned away under a parent's perspective is hidden.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}         #p{perspective:200px}         #b{width:40px;height:40px;background:red;transform:rotateY(180deg);            backface-visibility:hidden}</style><div id=p><div id=b></div></div>",
    );
    assert_eq!(count(&f, RED), 0);
    // A box that crosses the viewer plane (a corner at w <= 0) paints nothing.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}         #b{position:absolute;left:0;top:0;width:200px;height:40px;background:red;            transform-origin:center;transform:perspective(50px) rotateY(80deg)}         </style><div id=b></div>",
    );
    assert_eq!(count(&f, RED), 0);
}

#[test]
fn opacity_and_transform_together() {
    let f = render(&page("transform:translate(60px, 0);opacity:.5"));
    assert_eq!(px(&f, 130, 70), [255, 128, 128, 255]);
    assert_eq!(px(&f, 70, 70), WHITE);
}

#[test]
fn a_page_scrolls_to_where_a_transform_shows_a_box() {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        "<!DOCTYPE html><style>body{margin:0}\
         #b{width:40px;height:40px;background:red;transform:translate(0, 5000px) scale(10)}\
         </style><div id=b></div>",
        Url::parse("https://example.test/").unwrap(),
    );
    // 400 px tall around its middle, 5000 px down (CSS Overflow 3 §2.2; the same in Chromium).
    assert_eq!(view.document_height(), 5220.0);
}

#[test]
fn many_nested_transforms_do_not_crash() {
    let mut html = String::from(
        "<!DOCTYPE html><style>div{transform:rotate(1deg);padding:2px;background:#eee}</style>",
    );
    for _ in 0..200 {
        html.push_str("<div>");
    }
    html.push('x');
    for _ in 0..200 {
        html.push_str("</div>");
    }
    let f = render(&html);
    assert_eq!((f.width, f.height), (200, 200));
}

#[test]
fn a_transformed_box_is_the_containing_block_of_absolute_descendants() {
    // Without the transform the absolute box would sit at the page's top-left (static ancestor).
    let html = |t: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{margin:60px 0 0 60px;width:100px;height:100px;{t}}}\
             #a{{position:absolute;left:10px;top:20px;width:20px;height:20px;background:red}}\
             </style><div id=p><div id=a></div></div>"
        )
    };
    let f = render(&html("transform:translate(0, 0.0001px)"));
    // Placed against #p's padding box (60,60): x 70..90, y 80..100.
    assert_eq!(px(&f, 80, 90), RED);
    assert_eq!(px(&f, 15, 25), WHITE);
    // The absolute child moves with its transformed containing block.
    let f = render(&html("transform:translate(50px, 0)"));
    assert_eq!(px(&f, 130, 90), RED);
    assert_eq!(px(&f, 80, 90), WHITE);
    // No transform: the page is the containing block.
    let f = render(&html(""));
    assert_eq!(px(&f, 15, 25), RED);
    assert_eq!(px(&f, 80, 90), WHITE);
}

#[test]
fn a_transformed_box_is_the_containing_block_of_fixed_descendants() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #p{margin:60px 0 0 60px;width:100px;height:100px;transform:scale(1.0001)}\
         #a{position:fixed;left:10px;top:20px;width:20px;height:20px;background:red}\
         </style><div id=p><div id=a></div></div>",
    );
    assert_eq!(px(&f, 80, 90), RED);
    assert_eq!(px(&f, 15, 25), WHITE);
}

#[test]
fn z_index_children_of_a_transformed_box_stay_inside_it() {
    // The child with z-index -1 stays above the transformed parent's background (the parent is
    // a stacking context).
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #p{width:60px;height:60px;background:#0f0;transform:translate(100px, 0)}\
         #n{position:relative;z-index:-1;width:30px;height:30px;background:blue}\
         </style><div id=p><div id=n></div></div>",
    );
    assert_eq!(px(&f, 110, 10), BLUE);
    assert_eq!(px(&f, 140, 40), [0, 255, 0, 255]);
}

#[test]
fn rotate_y_flips_a_box_and_squeezes_it() {
    // rotateY(45deg) halves nothing but scales x by cos(45deg): 40px -> ~28px around x = 70.
    let f = render(&page("transform:rotateY(45deg)"));
    assert_eq!(px(&f, 70, 70), RED);
    assert_eq!(px(&f, 60, 70), RED);
    assert_eq!(px(&f, 54, 70), WHITE);
    assert_eq!(px(&f, 70, 52), RED);
    // Edge on (rotateY(90deg)) the box is degenerate and paints nothing.
    let f = render(&page("transform:rotateY(90deg)"));
    assert_eq!(count(&f, RED), 0);
    // Rotations compose in 4x4 before the projection: rotateX(60) rotateX(-60) is identity.
    let f = render(&page("transform:rotateX(60deg) rotateX(-60deg)"));
    assert_eq!(px(&f, 52, 52), RED);
    assert_eq!(px(&f, 88, 88), RED);
    // translateZ and scaleZ do not move a box in the orthographic projection.
    let f = render(&page("transform:translateZ(30px) scaleZ(3)"));
    assert_eq!(px(&f, 52, 52), RED);
    assert_eq!(px(&f, 48, 52), WHITE);
}

#[test]
fn backface_hidden_hides_a_box_turned_away() {
    // Flipped by rotateY(180deg): the mirror image of a symmetric box is in the same place.
    let f = render(&page("transform:rotateY(180deg)"));
    assert_eq!(px(&f, 70, 70), RED);
    for hidden in [
        "transform:rotateY(180deg);backface-visibility:hidden",
        "transform:rotateX(180deg);backface-visibility:hidden",
        "transform:rotateY(135deg);backface-visibility:hidden",
        "transform:rotateY(180deg) rotateX(180deg) rotateX(180deg);backface-visibility:hidden",
        "transform:scaleX(-1);backface-visibility:hidden",
    ] {
        let f = render(&page(hidden));
        assert_eq!(count(&f, RED), 0, "{hidden}");
    }
    for shown in [
        "transform:rotateY(180deg);backface-visibility:visible",
        "transform:rotateY(0);backface-visibility:hidden",
        "transform:rotateY(45deg);backface-visibility:hidden",
        "transform:rotateY(-45deg);backface-visibility:hidden",
        "transform:rotateY(360deg);backface-visibility:hidden",
        "transform:rotateY(180deg) rotateY(180deg);backface-visibility:hidden",
        "transform:rotateZ(180deg);backface-visibility:hidden",
        "backface-visibility:hidden",
    ] {
        let f = render(&page(shown));
        assert_eq!(px(&f, 70, 70), RED, "{shown}");
    }
}

#[test]
fn backface_hidden_hides_children_and_is_not_inherited() {
    // A flipped hidden card hides what is inside it.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #c{width:80px;height:80px;transform:rotateY(180deg);backface-visibility:hidden}\
         #k{width:40px;height:40px;background:blue}</style><div id=c><div id=k></div></div>",
    );
    assert_eq!(count(&f, BLUE), 0);
    // The property is not inherited: a hidden parent does not hide a flipped visible child.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #c{width:80px;height:80px;backface-visibility:hidden}\
         #k{width:40px;height:40px;background:blue;transform:rotateY(180deg)}\
         </style><div id=c><div id=k></div></div>",
    );
    assert_eq!(px(&f, 20, 20), BLUE);
    // Front and back faces of a card: only the facing one shows.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         .f{position:absolute;left:0;top:0;width:40px;height:40px;backface-visibility:hidden}\
         #front{background:red}#back{background:blue;transform:rotateY(180deg)}\
         #card{transform:none}</style><div id=card>\
         <div class=f id=front></div><div class=f id=back></div></div>",
    );
    assert_eq!(px(&f, 20, 20), RED);
    assert_eq!(count(&f, BLUE), 0);
}

#[test]
fn hostile_3d_transforms_do_not_panic() {
    for t in [
        "matrix3d(1e30,0,0,0,0,1e30,0,0,0,0,1e30,0,0,0,0,1)",
        "matrix3d(0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1)",
        "rotate3d(1e30,1e-30,0,1e30deg)",
        "rotate3d(0,0,0,1deg)",
        "scale3d(1e38,1e38,1e38)",
        "translate3d(1e30px,1e30px,1e30px)",
        "rotateY(1e30deg) rotateX(-1e30deg)",
        "perspective(1e30px) rotateY(45deg)",
        "perspective(1px) rotateY(89.9deg)",
        "matrix3d(1,0,0,0.001,0,1,0,0.001,0,0,1,0,0,0,0,1)",
        "perspective(100px) matrix3d(1e30,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1)",
    ] {
        render(&page(&format!("transform:{t};backface-visibility:hidden")));
    }
}

#[test]
fn transform_style_preserve_3d_composes_children_rotations_in_3d() {
    // Nested rotateX(60deg): flat flattens the child's rotation to a 0.5 scale and then the
    // parent scales it again to 0.25; preserve-3d composes them to rotateX(120deg), which
    // mirrors the box and gives it half its height.
    let html = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{position:absolute;left:50px;top:50px;width:80px;height:80px;\
             transform:rotateX(60deg);transform-style:{style}}}\
             #c{{width:80px;height:80px;background:red;transform:rotateX(60deg)}}\
             </style><div id=p><div id=c></div></div>"
        )
    };
    // preserve-3d: rotateX(120deg) mirrors the 80x80 child (y 50..130)
    // about its centre (90, 90) to y 70..110.
    let f = render(&html("preserve-3d"));
    assert_eq!(px(&f, 90, 72), RED);
    assert_eq!(px(&f, 90, 108), RED);
    assert_eq!(px(&f, 90, 66), WHITE);
    assert_eq!(px(&f, 90, 114), WHITE);
    // flat: both scales (0.5 then 0.5) apply: y 80..100.
    let f = render(&html("flat"));
    assert_eq!(px(&f, 90, 82), RED);
    assert_eq!(px(&f, 90, 98), RED);
    assert_eq!(px(&f, 90, 78), WHITE);
    assert_eq!(px(&f, 90, 102), WHITE);
    // Default is flat.
    let f = render(&html("initial"));
    assert_eq!(px(&f, 90, 78), WHITE);
}

#[test]
fn transform_style_preserve_3d_composes_rotations_around_y() {
    let html = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{position:absolute;left:50px;top:50px;width:80px;height:80px;\
             transform:rotateY(60deg);transform-style:{style}}}\
             #c{{width:80px;height:80px;background:red;transform:rotateY(60deg)}}\
             </style><div id=p><div id=c></div></div>"
        )
    };
    // preserve-3d: rotateY(120deg) mirrors the 80px width to x 70..110.
    let f = render(&html("preserve-3d"));
    assert_eq!(px(&f, 90, 90), RED);
    assert_eq!(px(&f, 72, 90), RED);
    assert_eq!(px(&f, 108, 90), RED);
    assert_eq!(px(&f, 66, 90), WHITE);
    assert_eq!(px(&f, 114, 90), WHITE);
    // flat: 0.25 of the width, x 80..100.
    let f = render(&html("flat"));
    assert_eq!(px(&f, 90, 90), RED);
    assert_eq!(px(&f, 82, 90), RED);
    assert_eq!(px(&f, 98, 90), RED);
    assert_eq!(px(&f, 78, 90), WHITE);
    assert_eq!(px(&f, 102, 90), WHITE);
}

#[test]
fn transform_style_preserve_3d_through_a_non_layered_box() {
    let html = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{position:absolute;left:50px;top:50px;width:80px;height:80px;\
             transform:rotateY(60deg);transform-style:preserve-3d}}\
             #m{{transform-style:{style}}}\
             #c{{width:80px;height:80px;background:red;transform:rotateY(60deg)}}\
             </style><div id=p><div id=m><div id=c></div></div></div>"
        )
    };
    let f = render(&html("preserve-3d"));
    assert_eq!(px(&f, 90, 90), RED);
    assert_eq!(px(&f, 72, 90), RED);
    assert_eq!(px(&f, 66, 90), WHITE);
    let f = render(&html("flat"));
    assert_eq!(px(&f, 90, 90), RED);
    assert_eq!(px(&f, 78, 90), WHITE);
}

#[test]
fn transform_style_preserve_3d_shares_a_parents_perspective() {
    let html = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{position:absolute;left:50px;top:50px;width:100px;height:100px;\
             perspective:100px;transform-style:preserve-3d}}\
             #m{{transform-style:{style}}}\
             #c{{width:50px;height:50px;background:red;transform:translateZ(-50px)}}\
             </style><div id=p><div id=m><div id=c></div></div></div>"
        )
    };
    // preserve-3d: the grandchild at z -50 is 2/3 size around (100, 100): x 67..100.
    let f = render(&html("preserve-3d"));
    assert_eq!(px(&f, 90, 84), RED);
    assert_eq!(px(&f, 70, 70), RED);
    assert_eq!(px(&f, 60, 70), WHITE);
    // flat: the grandchild is flattened into the middle box's plane and keeps its size.
    let f = render(&html("flat"));
    assert_eq!(px(&f, 60, 60), RED);
    assert_eq!(px(&f, 95, 95), RED);
}

#[test]
fn transform_style_preserve_3d_backface_visibility_uses_the_context() {
    // A child with no transform is hidden by the parent's rotateY(180deg) when it is
    // backface-visibility: hidden and the parent preserves 3D; flat ancestors do not count.
    let html = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{position:absolute;left:50px;top:50px;width:40px;height:40px;\
             transform:rotateY(180deg);transform-style:{style};background:#00f}}\
             #c{{width:40px;height:40px;background:red;backface-visibility:hidden}}\
             </style><div id=p><div id=c></div></div>"
        )
    };
    assert_eq!(count(&render(&html("preserve-3d")), RED), 0);
    assert!(count(&render(&html("flat")), RED) > 0);
    // A child turned back by rotateY(180deg) faces the viewer again.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #p{position:absolute;left:50px;top:50px;width:40px;height:40px;\
         transform:rotateY(180deg);transform-style:preserve-3d}\
         #c{width:40px;height:40px;background:red;transform:rotateY(180deg);\
         backface-visibility:hidden}</style><div id=p><div id=c></div></div>",
    );
    assert_eq!(count(&f, RED), 40 * 40);
}

#[test]
fn transform_style_preserve_3d_projects_a_positioned_childs_outline_once() {
    // A positioned box with `z-index: auto` is not a stacking context: it paints in the
    // parent's 3D space through a transform group around the box and its outline. Its
    // outline must be projected once, not a second time inside a wrapper of its own.
    let html = |style: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{position:absolute;left:50px;top:50px;width:80px;height:80px;\
             transform:rotateX(60deg);transform-style:{style}}}\
             #c{{position:relative;width:80px;height:80px;background:#00f;\
             outline:8px solid red}}\
             </style><div id=p><div id=c></div></div>"
        )
    };
    // rotateX(60deg) halves y around (90, 90): the 80x80 box (y 50..130) paints y 70..110
    // and its 8px outline (y 42..138) paints y 66..114. A second projection would put the
    // outline at y 78..80 and 100..102 inside the box, covering the blue background.
    for style in ["preserve-3d", "flat"] {
        let f = render(&html(style));
        assert_eq!(px(&f, 90, 68), RED, "{style}");
        assert_eq!(px(&f, 90, 112), RED, "{style}");
        assert_eq!(px(&f, 90, 79), BLUE, "{style}");
        assert_eq!(px(&f, 90, 90), BLUE, "{style}");
        assert_eq!(px(&f, 90, 102), BLUE, "{style}");
        assert_eq!(px(&f, 90, 65), WHITE, "{style}");
        assert_eq!(px(&f, 90, 115), WHITE, "{style}");
        // The left and right outline strips (x 42..50 and 130..138) are unscaled in x.
        assert_eq!(px(&f, 46, 90), RED, "{style}");
        assert_eq!(px(&f, 134, 90), RED, "{style}");
    }
}
