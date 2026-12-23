//! Fixed and absolute boxes belong to the stacking context around them in the document, also when
//! their containing block is outside of it (CSS 2.1 Appendix E).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, InputEvent, Url, View, ViewConfig};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];

/// `.r` is a red and `.l` a lime square of 40 px, at the top left.
fn load(body: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 100,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}
         .r,.l{{position:fixed;left:0;top:0;width:40px;height:40px;background:red}}
         .l{{background:lime}}.a{{position:absolute}}</style>{body}"
    );
    view.load_html(&html, Url::parse("https://example.test/").unwrap());
    view
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

/// The pixel and the element at (`x`, `y`).
fn at(v: &mut View, x: u32, y: u32) -> ([u8; 4], Option<String>) {
    let hit = v.hit_test(x as f32, y as f32).and_then(|h| h.id);
    (px(&v.render(), x, y), hit)
}

#[track_caller]
fn on_top(body: &str, color: [u8; 4], id: &str) {
    assert_eq!(
        at(&mut load(body), 20, 20),
        (color, Some(id.into())),
        "{body}"
    );
}

#[test]
fn a_fixed_box_is_in_the_layer_of_its_ancestor() {
    // A dialog in a header with a layer, and a dim layer after it in a lower one.
    for class in ["l", "l a"] {
        on_top(
            &format!(
                "<header style='position:relative;z-index:14'><div id=l class='{class}' style='z-index:1'></div></header>
                 <div id=r class=r style='z-index:13'></div>"
            ),
            LIME,
            "l",
        );
        // And the other way around: a high z-index does not lift it out of a low layer.
        on_top(
            &format!(
                "<header style='position:static;opacity:.999;z-index:1'><div id=l class='{class}' style='z-index:99'></div></header>
                 <div id=r class=r style='z-index:2'></div>"
            ),
            RED,
            "r",
        );
    }
}

#[test]
fn a_box_without_a_context_around_it_stays_in_the_root() {
    on_top(
        "<header><div id=l class=l style='z-index:3'></div></header><div id=r class=r style='z-index:2'></div>",
        LIME,
        "l",
    );
}

#[test]
fn the_group_of_the_ancestor_holds_it() {
    let mut v = load("<div style='opacity:0.5'><div id=l class=l></div></div>");
    assert_eq!(px(&v.render(), 20, 20), [128, 255, 128, 255]);
}

/// A box is not clipped by an ancestor that is not its containing block, but keeps its layer.
#[test]
fn an_ancestor_that_clips_does_not_clip_it() {
    let clip = "position:static;isolation:isolate;overflow:hidden;width:10px;height:10px";
    let mut v = load(&format!(
        "<div style='{clip}'><div id=l class=l></div></div>"
    ));
    assert_eq!(at(&mut v, 20, 20), (LIME, Some("l".into())));
}

#[test]
fn it_does_not_move_with_a_scrolled_or_sticky_ancestor() {
    let mut v = load(
        "<div style='position:sticky;top:0;z-index:5;height:10px'><div id=l class=l></div></div>
         <div id=r class=r style='z-index:4'></div><div style='height:1000px'></div>",
    );
    for y in [0.0, 300.0] {
        let delta_y = y - v.scroll_y();
        v.send_input(InputEvent::Wheel { delta_y });
        assert_eq!(at(&mut v, 20, 20), (LIME, Some("l".into())), "scroll {y}");
        assert_eq!(px(&v.render(), 60, 60), WHITE);
    }
}
