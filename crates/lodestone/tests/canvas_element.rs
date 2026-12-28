//! `<canvas>` in layout and painting (HTML §4.12.5): the intrinsic size from the `width` /
//! `height` attributes, CSS sizing, transparent paint without a drawing context, a bitmap
//! scaled into its content box with `object-fit`, and fallback content laid out only while
//! scripting is disabled.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn render(scripting: bool, html: &str) -> Frame {
    let html = html.to_string();
    let run = move || {
        let engine = Engine::new(EngineConfig {
            scripting,
            ..EngineConfig::default()
        });
        let mut view: View = engine.create_view(
            ViewConfig {
                width: 400,
                height: 300,
                scale_factor: 1.0,
            },
            Box::new(AllowAll),
        );
        view.load_html(&html, Url::parse("https://example.test/").unwrap());
        view.pump(std::time::Instant::now());
        view.render()
    };
    if scripting {
        // Scripts need a thread with a stack the script engine can use.
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(run)
            .expect("spawn")
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e))
    } else {
        run()
    }
}

fn scripted_console(html: &str) -> Vec<String> {
    let html = html.to_string();
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..EngineConfig::default()
            });
            let mut view: View = engine.create_view(
                ViewConfig {
                    width: 400,
                    height: 300,
                    scale_factor: 1.0,
                },
                Box::new(AllowAll),
            );
            view.load_html(&html, Url::parse("https://example.test/").unwrap());
            view.pump(std::time::Instant::now());
            view.drain_events()
                .into_iter()
                .filter_map(|e| match e {
                    ViewEvent::Console { message, .. } => Some(message),
                    _ => None,
                })
                .collect()
        })
        .expect("spawn")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

#[test]
fn a_canvas_is_transparent_without_a_drawing_context() {
    // A replaced canvas paints nothing itself, so the blue body shows through it, while it
    // still takes its 40 x 20 intrinsic size and pushes the red sibling below it.
    let f = render(
        true,
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <canvas width=40 height=20 style='display:block'></canvas>\
         <div style='width:10px;height:10px;background:#f00'></div>",
    );
    assert_eq!(px(&f, 10, 10), BLUE);
    assert_eq!(px(&f, 5, 25), RED);
    assert_eq!(px(&f, 50, 10), BLUE);

    // A 2D context that draws nothing is transparent too.
    let f = render(
        true,
        "<!DOCTYPE html><style>html,body{margin:0;background:#00f}</style>\
         <canvas width=40 height=20 style='display:block'></canvas>\
         <script>document.querySelector('canvas').getContext('2d')</script>",
    );
    assert_eq!(px(&f, 10, 10), BLUE);
}

#[test]
fn a_canvas_bitmap_is_scaled_into_its_box_with_object_fit() {
    // Each canvas is 20 x 10 pixels, red on the left half and blue on the right. The first is
    // shown at 100 x 100 with `object-fit: contain` (a 100 x 50 image centred vertically),
    // the second with `object-fit: fill` over the whole 100 x 100 box.
    let f = render(
        true,
        "<!DOCTYPE html><style>html,body{margin:0;background:#fff}\
         canvas{display:block;width:100px;height:100px}</style>\
         <canvas id=c width=20 height=10 style='object-fit:contain'></canvas>\
         <canvas id=f width=20 height=10 style='object-fit:fill'></canvas>\
         <script>for (const id of ['c','f']) { const g=document.getElementById(id)\
           .getContext('2d'); g.fillStyle='red'; g.fillRect(0,0,10,10);\
           g.fillStyle='blue'; g.fillRect(10,0,10,10); }</script>",
    );
    // contain: red and blue halves in y 25..75.
    assert_eq!(px(&f, 25, 50), RED);
    assert_eq!(px(&f, 75, 50), BLUE);
    assert_eq!(px(&f, 50, 10), WHITE);
    assert_eq!(px(&f, 50, 90), WHITE);
    // fill: stretched over the whole box.
    assert_eq!(px(&f, 25, 110), RED);
    assert_eq!(px(&f, 75, 190), BLUE);
    assert_eq!(px(&f, 75, 110), BLUE);

    // A lone CSS width keeps the intrinsic ratio: the default 300 x 150 at width 80 is
    // 80 x 40.
    let f = render(
        true,
        "<!DOCTYPE html><style>html,body{margin:0;background:#fff}\
         canvas{display:block;width:80px}</style>\
         <canvas></canvas>\
         <script>const g=document.querySelector('canvas').getContext('2d');\
           g.fillStyle='red'; g.fillRect(0,0,300,150)</script>",
    );
    assert_eq!(px(&f, 75, 35), RED);
    assert_eq!(px(&f, 75, 45), WHITE);
}

#[test]
fn canvas_dimensions_follow_html_integer_parsing() {
    let out = scripted_console(
        "<!DOCTYPE html><canvas id=a></canvas>\
         <canvas id=b width=' 60px ' height='+30'></canvas>\
         <canvas id=c width='-5' height='abc'></canvas>\
         <canvas id=d width='0' height='0'></canvas>\
         <script>for (const id of ['a','b','c','d']) { const e=document.getElementById(id);\
           const r=e.getBoundingClientRect();\
           console.log([id, e.width, e.height, Math.round(r.width), Math.round(r.height)]\
             .join(' ')); }</script>",
    );
    assert_eq!(
        out,
        [
            "a 300 150 300 150",
            "b 60 30 60 30",
            "c 300 150 300 150",
            "d 0 0 0 0"
        ]
    );
}

#[test]
fn canvas_fallback_content_is_laid_out_only_without_scripting() {
    // A block canvas with a fallback block: without scripting the fallback is laid out and
    // painted, and the red sibling comes after it.
    let html = "<!DOCTYPE html><style>html,body{margin:0}</style>\
         <canvas style='display:block;width:100px;height:60px'>\
           <div style='width:100px;height:60px;background:#0f0'></div></canvas>\
         <div style='width:100px;height:20px;background:#f00'></div>";
    let f = render(false, html);
    assert_eq!(px(&f, 10, 10), GREEN);
    assert_eq!(px(&f, 10, 65), RED);
    // With scripting that canvas is replaced and transparent: the fallback is not laid out.
    let f = render(true, html);
    assert_eq!(px(&f, 10, 10), WHITE);
    assert_eq!(px(&f, 10, 65), RED);
    assert_eq!(f.rgba.chunks_exact(4).filter(|p| *p == GREEN).count(), 0);

    // An inline canvas with inline fallback: shown without scripting, gone with it.
    let html = "<!DOCTYPE html><style>html,body{margin:0}</style>\
         <canvas><span style='display:inline-block;width:12px;height:12px;\
           background:#0f0'></span></canvas>";
    let f = render(false, html);
    assert_eq!(px(&f, 3, 3), GREEN);
    let f = render(true, html);
    assert_eq!(px(&f, 3, 3), WHITE);
    assert_eq!(f.rgba.chunks_exact(4).filter(|p| *p == GREEN).count(), 0);
}
