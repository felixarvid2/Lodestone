//! End to end: `will-change` parsing and its side effects (CSS Will Change 1): a stacking
//! context for properties that would create one, and a containing block for fixed and
//! absolute descendants for `transform`, `perspective`, `filter` and `contain`.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 136, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 120,
            height: 120,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.drain_events();
    view
}

fn render(html: &str) -> Frame {
    view(html).render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn scroll_to(v: &mut View, y: f32) {
    let d = y - v.scroll_y();
    v.send_input(InputEvent::Wheel { delta_y: d });
    assert_eq!(v.scroll_y(), y, "scroll position reached");
}

/// A red 100x100 `#a` (positioned, not yet a stacking context) with a green 100x100 child
/// at z-index 10, and a blue 50x50 `#b` at z-index 1 overlapping it at (50, 50). With
/// `#a` a stacking context its child stays below `#b` (blue); otherwise the child's z 10
/// is in the root context and paints over `#b` (green).
fn overlap(prop: &str) -> [u8; 4] {
    let f = render(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}\
         #a{{position:relative;width:100px;height:100px;background:#f00;will-change:{prop}}}\
         #a i{{position:absolute;inset:0;z-index:10;background:#0f0}}\
         #b{{position:absolute;top:25px;left:25px;width:50px;height:50px;\
             background:#00f;z-index:1}}</style>\
         <div id=a><i></i></div><div id=b></div>"
    ));
    px(&f, 50, 50)
}

#[test]
fn will_change_makes_a_stacking_context_for_stacking_properties() {
    for prop in [
        "opacity",
        "transform",
        "perspective",
        "filter",
        "clip-path",
        "mask",
        "mix-blend-mode",
        "isolation",
        "z-index",
    ] {
        assert_eq!(overlap(prop), BLUE, "{prop}");
    }
    // Keywords and properties that create no stacking context do not change paint order.
    for prop in ["auto", "contents", "scroll-position", "color", "width"] {
        assert_eq!(overlap(prop), LIME, "{prop}");
    }
}

#[test]
fn will_change_containing_block_contains_a_fixed_child() {
    // `#a` sits at document (20, 100); its fixed child at (10, 10) relative to `#a` is at
    // document (30..60, 110..140). Scrolled by 50 it is at viewport y 60..90 and moves with
    // the page instead of staying in the viewport.
    let html = |prop: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             #c{{height:1000px;background:#f00}}\
             #a{{position:absolute;top:100px;left:20px;width:100px;height:100px;\
                 background:#080;will-change:{prop}}}\
             #f{{position:fixed;top:10px;left:10px;width:30px;height:30px;\
                 background:#00f}}</style>\
             <div id=c></div><div id=a><div id=f></div></div>"
        )
    };
    for prop in ["transform", "perspective", "filter", "contain"] {
        let mut v = view(&html(prop));
        let f = v.render();
        assert_eq!(px(&f, 35, 115), BLUE, "{prop} unscrolled");
        assert_eq!(px(&f, 25, 115), GREEN, "{prop} unscrolled");
        scroll_to(&mut v, 50.0);
        let f = v.render();
        assert_eq!(px(&f, 35, 65), BLUE, "{prop} scrolled");
        assert_eq!(px(&f, 25, 65), GREEN, "{prop} scrolled");
        // The viewport point where a viewport-fixed box would be is page red.
        assert_eq!(px(&f, 25, 25), RED, "{prop} scrolled");
        assert_eq!(px(&f, 5, 65), RED, "{prop} scrolled");
    }
    // `auto` and a property without a containing block side effect leave the fixed child
    // attached to the viewport.
    for prop in ["auto", "opacity", "z-index"] {
        let mut v = view(&html(prop));
        scroll_to(&mut v, 50.0);
        let f = v.render();
        assert_eq!(px(&f, 25, 25), BLUE, "{prop} fixed in viewport");
        assert_eq!(px(&f, 35, 65), GREEN, "{prop} not at the containing block");
    }
}

#[test]
fn will_change_containing_block_contains_an_absolute_child() {
    // `#a` is static at document (40, 40); its absolute child at (0, 0) sits at `#a`'s
    // padding box with `will-change` naming a containing-block property.
    let html = |prop: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0}}\
             #a{{margin:40px;width:100px;height:100px;background:#080;\
                 will-change:{prop}}}\
             #f{{position:absolute;top:0;left:0;width:20px;height:20px;\
                 background:#00f}}</style>\
             <div id=a><div id=f></div></div>"
        )
    };
    for prop in ["transform", "perspective", "filter", "contain"] {
        let f = render(&html(prop));
        assert_eq!(px(&f, 45, 45), BLUE, "{prop}");
        assert_eq!(px(&f, 5, 5), WHITE, "{prop}");
    }
    for prop in ["auto", "opacity", "z-index"] {
        let f = render(&html(prop));
        assert_eq!(px(&f, 5, 5), BLUE, "{prop}");
        assert_eq!(px(&f, 45, 45), GREEN, "{prop}");
    }
}
