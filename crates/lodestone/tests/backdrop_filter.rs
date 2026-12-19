//! End to end: the CSS `backdrop-filter` property filters the area behind a box (clipped to
//! its border box and rounded corners) before the box paints, and makes it a stacking context,
//! a containing block and a backdrop root.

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

fn render(html: &str) -> Frame {
    view(html).render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn near(got: [u8; 4], want: [u8; 3]) -> bool {
    got[3] == 255
        && got[..3]
            .iter()
            .zip(want)
            .all(|(g, w)| (i32::from(*g) - i32::from(w)).abs() <= 3)
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A red 120 x 120 area at (20, 20) with a 60 x 60 box at (50, 50) over it. The box has a
/// translucent white background, the given `extra` style, and rounded corners when `round`.
fn overlay(extra: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         #behind{{position:absolute;left:20px;top:20px;width:120px;height:120px;background:red}}\
         #box{{position:absolute;left:50px;top:50px;width:60px;height:60px;\
         background:rgba(255,255,255,0.5);{extra}}}\
         </style><div id=behind></div><div id=box></div>"
    )
}

#[test]
fn grayscale_filters_the_backdrop_behind_a_translucent_box() {
    let f = render(&overlay("backdrop-filter:grayscale(1)"));
    // Grayscale red is (54, 54, 54); half of white over it is about (155, 155, 155).
    assert!(
        near(px(&f, 80, 80), [155, 155, 155]),
        "{:?}",
        px(&f, 80, 80)
    );
    // Outside the box the backdrop is untouched.
    assert_eq!(px(&f, 30, 30), RED);
    assert_eq!(px(&f, 150, 150), WHITE);
}

#[test]
fn grayscale_filters_a_transparent_box_area_too() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #behind{position:absolute;left:20px;top:20px;width:120px;height:120px;background:red}\
         #box{position:absolute;left:50px;top:50px;width:60px;height:60px;\
         backdrop-filter:grayscale(1)}</style><div id=behind></div><div id=box></div>",
    );
    assert!(near(px(&f, 80, 80), [54, 54, 54]), "{:?}", px(&f, 80, 80));
    assert_eq!(px(&f, 30, 30), RED);
}

#[test]
fn none_changes_nothing() {
    let plain = [
        px(&render(&overlay("")), 80, 80),
        px(&render(&overlay("backdrop-filter:none")), 80, 80),
    ];
    // White at 50 % over red is (255, 128, 128).
    assert!(near(plain[0], [255, 128, 128]), "{:?}", plain[0]);
    assert_eq!(plain[0], plain[1]);
}

#[test]
fn border_radius_clips_the_filtered_backdrop() {
    let f = render(&overlay("backdrop-filter:grayscale(1);border-radius:20px"));
    // The centre is filtered, the corner outside the rounded box is not.
    assert!(near(px(&f, 80, 80), [155, 155, 155]));
    assert_eq!(px(&f, 51, 51), RED);
    assert_eq!(px(&f, 108, 108), RED);
    // A point well inside the rounded corner is filtered.
    assert_ne!(px(&f, 68, 68), [255, 128, 128, 255]);
}

#[test]
fn a_backdrop_filtered_box_is_a_stacking_context() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #p{position:absolute;left:20px;top:20px;width:60px;height:60px;\
         backdrop-filter:grayscale(0)}\
         #n{position:relative;z-index:-1;width:30px;height:30px;background:blue}\
         </style><div id=p><div id=n></div></div>",
    );
    assert_eq!(px(&f, 30, 30), BLUE);
    assert_eq!(px(&f, 70, 70), WHITE);
}

#[test]
fn a_backdrop_filtered_box_is_the_containing_block_of_absolute_descendants() {
    let html = |s: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
             #p{{margin:60px 0 0 60px;width:100px;height:100px;{s}}}\
             #a{{position:absolute;left:10px;top:20px;width:20px;height:20px;background:red}}\
             </style><div id=p><div id=a></div></div>"
        )
    };
    let f = render(&html("backdrop-filter:grayscale(0)"));
    assert_eq!(px(&f, 75, 85), RED);
    assert_eq!(px(&f, 15, 25), WHITE);
    let f = render(&html(""));
    assert_eq!(px(&f, 15, 25), RED);
    assert_eq!(px(&f, 75, 85), WHITE);
}

#[test]
fn a_backdrop_filtered_box_is_a_backdrop_root_for_descendants() {
    // The parent forms a backdrop root at (20, 20, 80, 80). Its child sticks out past the
    // parent's border box; the child's grayscale cannot see the red page outside the root.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #behind{position:absolute;left:0;top:0;width:200px;height:200px;background:red}\
         #p{position:absolute;left:20px;top:20px;width:80px;height:80px;\
         backdrop-filter:grayscale(0)}\
         #c{position:absolute;left:40px;top:40px;width:60px;height:60px;\
         backdrop-filter:grayscale(1)}\
         </style><div id=behind></div><div id=p><div id=c></div></div>",
    );
    // Inside the parent's border box the child filters the page (red -> grey).
    assert!(near(px(&f, 80, 80), [54, 54, 54]), "{:?}", px(&f, 80, 80));
    // Outside it the parent's backdrop root has nothing behind, so red shows unfiltered.
    assert_eq!(px(&f, 110, 110), RED);
}

#[test]
fn backdrop_filter_opacity_fades_the_filtered_backdrop_too() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #behind{position:absolute;left:20px;top:20px;width:120px;height:120px;background:red}\
         #box{position:absolute;left:50px;top:50px;width:60px;height:60px;\
         backdrop-filter:grayscale(1);opacity:0.5}\
         </style><div id=behind></div><div id=box></div>",
    );
    // Grayscale red is (54, 54, 54), faded 50 % over the red backdrop.
    assert!(near(px(&f, 80, 80), [154, 27, 27]), "{:?}", px(&f, 80, 80));
}

/// A red strip 2 px wide at the left edge of the box and blue for the rest of it, green
/// outside it, and a box with no background and the given `filter` style.
fn mirror_scene(filter: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         #outside{{position:absolute;left:0;top:0;width:200px;height:200px;background:#0f0}}\
         #r{{position:absolute;left:50px;top:50px;width:2px;height:60px;background:red}}\
         #b{{position:absolute;left:52px;top:50px;width:58px;height:60px;background:blue}}\
         #box{{position:absolute;left:50px;top:50px;width:60px;height:60px;{filter}}}\
         </style><div id=outside></div><div id=r></div><div id=b></div><div id=box></div>"
    )
}

#[test]
fn blur_filters_the_backdrop_behind_a_translucent_box() {
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #l{position:absolute;left:50px;top:50px;width:30px;height:60px;background:red}\
         #r{position:absolute;left:80px;top:50px;width:30px;height:60px;background:blue}\
         #box{position:absolute;left:50px;top:50px;width:60px;height:60px;\
         background:rgba(255,255,255,0.5);backdrop-filter:blur(6px)}\
         </style><div id=l></div><div id=r></div><div id=box></div>",
    );
    // Across the red/blue boundary the backdrop is mixed, then half of white is painted over.
    assert!(
        near(px(&f, 80, 80), [188, 128, 196]),
        "{:?}",
        px(&f, 80, 80)
    );
    assert!(
        near(px(&f, 76, 80), [219, 128, 164]),
        "{:?}",
        px(&f, 76, 80)
    );
    // Far from the boundary the backdrop is unchanged by the blur.
    assert!(
        near(px(&f, 55, 80), [255, 128, 128]),
        "{:?}",
        px(&f, 55, 80)
    );
    assert!(
        near(px(&f, 105, 80), [128, 128, 255]),
        "{:?}",
        px(&f, 105, 80)
    );
}

#[test]
fn blur_samples_the_backdrop_with_mirror_at_the_border_box() {
    let f = render(&mirror_scene("backdrop-filter:blur(4px)"));
    // The 2 px red strip reflects into the left edge (and blue from inside the box does too),
    // rather than sampling the green outside the border box or transparent black.
    assert!(near(px(&f, 50, 80), [96, 0, 159]), "{:?}", px(&f, 50, 80));
    assert!(near(px(&f, 51, 80), [92, 0, 163]), "{:?}", px(&f, 51, 80));
    // Outside the box is untouched.
    assert_eq!(px(&f, 49, 80), [0, 255, 0, 255]);
}

#[test]
fn a_list_of_backdrop_functions_applies_in_order() {
    let f = render(&mirror_scene("backdrop-filter:blur(4px) invert(1)"));
    // Blur mixes the red strip and blue to (96, 0, 159); invert then gives (159, 255, 96).
    assert!(near(px(&f, 50, 80), [159, 255, 96]), "{:?}", px(&f, 50, 80));
    assert!(near(px(&f, 51, 80), [163, 255, 92]), "{:?}", px(&f, 51, 80));
}

#[test]
fn drop_shadow_casts_the_backdrop_alpha_below_it() {
    // The parent backdrop root's surface is opaque only inside its border box (20..60); the
    // child at 50..90 sticks out past it. Its backdrop image has opaque white at 50..60 and
    // transparent elsewhere, so its red drop shadow shows to the right at 60..70.
    let f = render(
        "<!DOCTYPE html><style>body{margin:0;background:#fff}\
         #p{position:absolute;left:20px;top:20px;width:40px;height:40px;\
         backdrop-filter:grayscale(0)}\
         #c{position:absolute;left:30px;top:0;width:40px;height:40px;color:red;\
         backdrop-filter:drop-shadow(10px 0px)}\
         </style><div id=p><div id=c></div></div>",
    );
    assert_eq!(px(&f, 65, 30), [255, 0, 0, 255]);
    assert_eq!(px(&f, 55, 30), [255, 255, 255, 255]);
    assert_eq!(px(&f, 85, 30), [255, 255, 255, 255]);
}

#[test]
fn invalid_backdrop_filters_leave_the_backdrop_unfiltered() {
    for decl in [
        "blur(-1px)",
        "drop-shadow(2px 3px -4px)",
        "url(#f)",
        "grayscale(-1)",
    ] {
        let f = render(&overlay(&format!("backdrop-filter:{decl}")));
        assert!(
            near(px(&f, 80, 80), [255, 128, 128]),
            "{decl}: {:?}",
            px(&f, 80, 80)
        );
    }
}

#[test]
fn hostile_backdrop_filters_render() {
    for decl in [
        "backdrop-filter:grayscale(1e30)",
        "backdrop-filter:brightness(1e30) contrast(1e30) saturate(1e30)",
        "backdrop-filter:hue-rotate(1e30deg)",
        "backdrop-filter:blur(1e30px)",
        "backdrop-filter:drop-shadow(1e30px -1e30px 1e30px red)",
        "backdrop-filter:blur(4px) drop-shadow(2px 2px 4px red)",
    ] {
        let f = render(&overlay(decl));
        assert_eq!((f.width, f.height), (200, 200), "{decl}");
    }
    // Over the 32-function cap: invalid and unfiltered.
    let many = "invert(1) ".repeat(33);
    let f = render(&overlay(&format!("backdrop-filter:{many}")));
    assert!(near(px(&f, 80, 80), [255, 128, 128]));
}

#[test]
fn backdrop_filter_hit_testing_is_unaffected() {
    let v = view(&overlay("backdrop-filter:grayscale(1)"));
    let hit = v.hit_test(80.0, 80.0).expect("inside the box");
    let _ = hit;
    assert!(v.hit_test(30.0, 30.0).is_none_or(|h| h.node != hit.node));
}
