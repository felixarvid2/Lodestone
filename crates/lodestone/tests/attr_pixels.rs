//! End to end: typed `attr()` in a property, and restyling when the attribute changes through
//! the DOM editor or a script.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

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
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// Width in device pixels of the red run on row `y`.
fn red_width(f: &Frame, y: u32) -> u32 {
    (0..f.width).take_while(|&x| px(f, x, y) == RED).count() as u32
}

#[test]
fn attr_sizes_a_box_and_restyles_when_the_attribute_changes() {
    let html = "<!DOCTYPE html><style>body{margin:0}div{height:10px;background:#f00;\
                width:attr(data-w px)}</style><div id=d data-w=40></div>";
    let (_e, mut v) = make(200, 100, html);
    let f = v.render();
    assert_eq!(red_width(&f, 5), 40);
    assert_eq!(px(&f, 39, 5), RED);
    assert_eq!(px(&f, 40, 5), WHITE);

    let h = v.mutate(|e| e.element_by_id("d")).flatten().unwrap();
    assert!(v.mutate(|e| e.set_attribute(h, "data-w", "90")) == Some(true));
    let f = v.render();
    assert_eq!(red_width(&f, 5), 90);
    assert_eq!(px(&f, 89, 5), RED);
    assert_eq!(px(&f, 90, 5), WHITE);

    // Removing the attribute takes the fallback (none: `width: auto`, the body width).
    assert!(v.mutate(|e| e.remove_attribute(h, "data-w")) == Some(true));
    let f = v.render();
    assert_eq!(red_width(&f, 5), 200);
}

#[test]
fn attr_values_from_a_script_and_a_color_type() {
    // Inline scripts need `scripting` on and a thread with a 256 MiB stack (see tests/scripting.rs).
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let html = "<!DOCTYPE html><style>body{margin:0}\
                #a{height:10px;width:50px;background-color:attr(data-c type(<color>))}\
                #b{height:10px;width:attr(data-w px, 30px);background:#0f0}</style>\
                <div id=a data-c=\"red\"></div><div id=b data-w=\"25\"></div>\
                <script>document.getElementById('a').setAttribute('data-c', 'blue');\
                 document.getElementById('b').setAttribute('data-w', '35')</script>";
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(
                ViewConfig {
                    width: 200,
                    height: 100,
                    scale_factor: 1.0,
                },
                Box::new(AllowAll),
            );
            v.load_html(html, Url::parse("https://example.test/").unwrap());
            let f = v.render();
            // The script changed both attributes during load: the computed values follow them.
            assert_eq!(px(&f, 5, 5), BLUE);
            assert_eq!(px(&f, 34, 15), GREEN);
            assert_eq!(px(&f, 35, 15), WHITE);
            // Setting a value of the wrong type uses the fallback (30px green).
            let h = v.mutate(|e| e.element_by_id("b")).flatten().unwrap();
            assert!(v.mutate(|e| e.set_attribute(h, "data-w", "wide")) == Some(true));
            let f = v.render();
            assert_eq!(px(&f, 29, 15), GREEN);
            assert_eq!(px(&f, 30, 15), WHITE);
        })
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[test]
fn attr_url_security_holds_in_the_page() {
    // Neither form loads the attribute's text as an image.
    let html = "<!DOCTYPE html><style>body{margin:0}#a{height:10px;background-image:url(attr(u))}\
        #b{height:10px;background-image:image-set(attr(u) 1x)}</style>\
        <div id=a data-u=\"secret.png\"></div><div id=b data-u=\"secret.png\"></div>";
    let (_e, mut v) = make(200, 100, html);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 5, 15), WHITE);
}

#[test]
fn namespaced_attr_reads_a_foreign_attribute() {
    // The HTML parser puts `xlink:title` on an SVG element in the XLink namespace.
    let html = "<!DOCTYPE html><style>@namespace xl \"http://www.w3.org/1999/xlink\";\
        body{margin:0}#a{display:block;height:10px;background:#f00;width:attr(xl|title px, 5px)}\
        #b{display:block;height:10px;background:#00f;width:attr(|title px, 7px)}</style>\
        <svg id=a xlink:title=40></svg><svg id=b xlink:title=40></svg>";
    let (_e, mut v) = make(200, 100, html);
    let f = v.render();
    assert_eq!(red_width(&f, 5), 40);
    // `|title` is the null namespace: the prefixed attribute does not match, so the fallback.
    assert_eq!(px(&f, 6, 15), BLUE);
    assert_eq!(px(&f, 7, 15), WHITE);
    assert_eq!(px(&f, 0, 15), BLUE);
    assert_eq!(px(&f, 6, 15), BLUE);
}

#[test]
fn attr_url_type_is_tainted_in_the_page() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        #a{height:10px;background-image:attr(u type(<url>))}\
        #b{height:10px;background-image:attr(u type(<url>), none);background-color:#0f0}</style>\
        <div id=a data-u=\"url(secret.png)\"></div>\
        <div id=b data-u=\"not-a-url\"></div>";
    let (_e, mut v) = make(200, 100, html);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE);
    assert_eq!(px(&f, 5, 15), GREEN);
}
