//! End to end: CSS `env()` with the view's safe-area insets (`View::set_safe_area_insets`,
//! `View::set_safe_area_max_insets`): the variables in sizes, fallbacks, media queries,
//! restyling on a change, and frame documents.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, SafeAreaInsets, Url, View, ViewConfig};

fn make(w: u32, h: u32, html: &str) -> (Engine, View) {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://example.test/").unwrap());
    (engine, v)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// Width in device pixels of the red run on row `y`.
fn red_width(f: &Frame, y: u32) -> u32 {
    (0..f.width).take_while(|&x| px(f, x, y) == RED).count() as u32
}

#[test]
fn safe_area_insets_size_boxes_and_restyle_on_change() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{height:10px;background:#f00;\
                width:env(safe-area-inset-left)}</style><div></div>";
    let (_e, mut v) = make(200, 100, html);
    // Default: 0.
    let f = v.render();
    assert_eq!(red_width(&f, 5), 0);
    v.set_safe_area_insets(SafeAreaInsets {
        left: 40.0,
        ..SafeAreaInsets::default()
    });
    let f = v.render();
    assert_eq!(red_width(&f, 5), 40);
    assert_eq!(px(&f, 39, 5), RED);
    assert_eq!(px(&f, 40, 5), WHITE);
    // A change restyles the page without a new load.
    v.set_safe_area_insets(SafeAreaInsets {
        left: 80.0,
        ..SafeAreaInsets::default()
    });
    let f = v.render();
    assert_eq!(red_width(&f, 5), 80);
    // The same value again keeps the layout.
    v.set_safe_area_insets(SafeAreaInsets {
        left: 80.0,
        ..SafeAreaInsets::default()
    });
    assert_eq!(red_width(&v.render(), 5), 80);
    // Negative and non-finite values count as 0.
    v.set_safe_area_insets(SafeAreaInsets {
        left: -10.0,
        ..SafeAreaInsets::default()
    });
    assert_eq!(red_width(&v.render(), 5), 0);
    v.set_safe_area_insets(SafeAreaInsets {
        left: f32::NAN,
        ..SafeAreaInsets::default()
    });
    assert_eq!(red_width(&v.render(), 5), 0);
}

#[test]
fn all_eight_insets_and_max_insets_are_available() {
    let names = [
        "safe-area-inset-top",
        "safe-area-inset-right",
        "safe-area-inset-bottom",
        "safe-area-inset-left",
        "safe-area-max-inset-top",
        "safe-area-max-inset-right",
        "safe-area-max-inset-bottom",
        "safe-area-max-inset-left",
    ];
    let mut html = String::from(
        "<!DOCTYPE html><style>body{margin:0}div{height:10px;background:#f00}</style>",
    );
    for name in names {
        html.push_str(&format!("<div style=\"width: env({name})\"></div>"));
    }
    let (_e, mut v) = make(200, 100, &html);
    // Defaults are 0 for all of them.
    let f = v.render();
    for (i, name) in names.iter().enumerate() {
        assert_eq!(red_width(&f, i as u32 * 10 + 5), 0, "{name}");
    }
    v.set_safe_area_insets(SafeAreaInsets {
        top: 11.0,
        right: 12.0,
        bottom: 13.0,
        left: 14.0,
    });
    v.set_safe_area_max_insets(SafeAreaInsets {
        top: 21.0,
        right: 22.0,
        bottom: 23.0,
        left: 24.0,
    });
    assert_eq!(
        v.safe_area_insets(),
        SafeAreaInsets {
            top: 11.0,
            right: 12.0,
            bottom: 13.0,
            left: 14.0
        }
    );
    assert_eq!(
        v.safe_area_max_insets(),
        SafeAreaInsets {
            top: 21.0,
            right: 22.0,
            bottom: 23.0,
            left: 24.0
        }
    );
    let expected = [11, 12, 13, 14, 21, 22, 23, 24];
    let f = v.render();
    for (i, want) in expected.into_iter().enumerate() {
        assert_eq!(red_width(&f, i as u32 * 10 + 5), want, "{}", names[i]);
    }
}

#[test]
fn undefined_variables_use_the_fallback_in_the_page() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{height:10px;background:#f00}</style>\
        <div style=\"width: env(titlebar-area-x, 33px)\"></div>\
        <div style=\"width: env(keyboard-inset-width, 44px)\"></div>\
        <div style=\"width: env(safe-area-inset-left, 55px)\"></div>\
        <div style=\"width: env(titlebar-area-y)\"></div>";
    let (_e, mut v) = make(200, 100, html);
    let f = v.render();
    assert_eq!(red_width(&f, 5), 33, "titlebar-area-x fallback");
    assert_eq!(red_width(&f, 15), 44, "keyboard-inset-width fallback");
    // `safe-area-inset-left` is defined (0), so its fallback does not apply.
    assert_eq!(red_width(&f, 25), 0);
    // No fallback: invalid at computed-value time, `width: auto` fills the body (200px).
    assert_eq!(red_width(&f, 35), 200);
}

#[test]
fn env_in_media_queries_restyles_the_page() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{height:10px;background:#00f}\
        @media (min-width: env(safe-area-inset-left)){div{background:#0f0}}</style><div></div>";
    let (_e, mut v) = make(200, 100, html);
    // Default 0: `min-width: 0px` matches.
    assert_eq!(px(&v.render(), 5, 5), GREEN);
    // 300 > 200: does not match.
    v.set_safe_area_insets(SafeAreaInsets {
        left: 300.0,
        ..SafeAreaInsets::default()
    });
    assert_eq!(px(&v.render(), 5, 5), BLUE);
    // 150 <= 200: matches again.
    v.set_safe_area_insets(SafeAreaInsets {
        left: 150.0,
        ..SafeAreaInsets::default()
    });
    assert_eq!(px(&v.render(), 5, 5), GREEN);
}

#[test]
fn env_reaches_iframe_documents_and_follows_the_view() {
    let frame = "<!DOCTYPE html><style>body{margin:0}div{height:10px;background:#f00;\
                 width:env(safe-area-inset-left)}</style><div></div>";
    let html = format!(
        "<!DOCTYPE html><body style=\"margin:0\">\
         <iframe style=\"display:block;border:0;width:200px;height:60px\" srcdoc='{frame}'></iframe>\
         </body>"
    );
    let (_e, mut v) = make(200, 100, &html);
    v.set_safe_area_insets(SafeAreaInsets {
        left: 40.0,
        ..SafeAreaInsets::default()
    });
    let f = v.render();
    assert_eq!(px(&f, 20, 5), RED, "frame used the view's inset");
    assert_eq!(px(&f, 50, 5), WHITE);
    // A change restyles the frame document too.
    v.set_safe_area_insets(SafeAreaInsets {
        left: 20.0,
        ..SafeAreaInsets::default()
    });
    let f = v.render();
    assert_eq!(px(&f, 19, 5), RED);
    assert_eq!(px(&f, 20, 5), WHITE);
    assert_eq!(px(&f, 35, 5), WHITE);
}

#[test]
fn setters_sanitize_values_and_work_without_a_page() {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    assert_eq!(v.safe_area_insets(), SafeAreaInsets::default());
    assert_eq!(v.safe_area_max_insets(), SafeAreaInsets::default());
    // No page: stores the values, does nothing else.
    v.set_safe_area_insets(SafeAreaInsets {
        top: 1.0,
        right: 2.0,
        bottom: 3.0,
        left: 4.0,
    });
    v.set_safe_area_max_insets(SafeAreaInsets {
        top: 5.0,
        right: 6.0,
        bottom: 7.0,
        left: 8.0,
    });
    assert_eq!(
        v.safe_area_insets(),
        SafeAreaInsets {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.0
        }
    );
    assert_eq!(
        v.safe_area_max_insets(),
        SafeAreaInsets {
            top: 5.0,
            right: 6.0,
            bottom: 7.0,
            left: 8.0
        }
    );
    v.set_safe_area_insets(SafeAreaInsets {
        top: -1.0,
        right: f32::NAN,
        bottom: f32::INFINITY,
        left: f32::NEG_INFINITY,
    });
    assert_eq!(v.safe_area_insets(), SafeAreaInsets::default());
    // The max insets are untouched by the other setter.
    assert_eq!(
        v.safe_area_max_insets(),
        SafeAreaInsets {
            top: 5.0,
            right: 6.0,
            bottom: 7.0,
            left: 8.0
        }
    );
}

#[test]
fn container_insets_follow_the_view() {
    let html = "<style>body{margin:0;container-type:inline-size}div{height:20px;background:blue}@container (min-width:calc(env(safe-area-inset-left) + 10px)){div{background:lime}}</style><div></div>";
    let (_, mut v) = make(200, 100, html);
    assert_eq!(px(&v.render(), 5, 5), GREEN);
    v.set_safe_area_insets(SafeAreaInsets {
        left: 195.,
        ..Default::default()
    });
    assert_eq!(px(&v.render(), 5, 5), BLUE);
}
