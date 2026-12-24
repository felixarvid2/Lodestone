//! SVG files as images: the size they are shown at, and that they are drawn for it.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Page scripts need the stack of the shell's main thread.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load(html: &str, scale_factor: f32) -> (View, Vec<String>) {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let config = ViewConfig {
        width: 400,
        height: 300,
        scale_factor,
    };
    let mut v = engine.create_view(config, Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.pump(std::time::Instant::now());
    let log = v.drain_events().into_iter().filter_map(|e| match e {
        ViewEvent::Console { message, .. } => Some(message),
        _ => None,
    });
    let log = log.collect();
    (v, log)
}

/// An image that is blue to the left and red to the right.
fn halves(attrs: &str) -> String {
    format!(
        "data:image/svg+xml,<svg xmlns=%22http://www.w3.org/2000/svg%22 {}>\
         <rect width=%221%22 height=%222%22 fill=%22blue%22/>\
         <rect x=%221%22 width=%221%22 height=%222%22 fill=%22red%22/></svg>",
        attrs.replace('"', "%22")
    )
}

const VIEW: &str = r#"viewBox="0 0 2 2""#;

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i..i + 4].try_into().unwrap()
}

#[test]
fn an_image_is_sharp_at_every_size() {
    big_stack(|| {
        let u = halves(VIEW);
        for (what, body) in [
            (
                "img",
                format!("<img src='{u}' style='width:100px;display:block'>"),
            ),
            (
                "background",
                format!("<div style='width:100px;height:100px;background:url(\"{u}\")'></div>"),
            ),
            (
                "contain",
                format!(
                    "<div style='width:100px;height:100px;background:url(\"{u}\") 0 0/contain'></div>"
                ),
            ),
            (
                "content",
                format!(
                    "<style>p{{margin:0}}p::before{{content:url(\"{u}\");display:block;width:100px;height:100px}}</style><p></p>"
                ),
            ),
            (
                "fraction",
                format!(
                    "<img src='{u}' style='width:100px;display:block;position:relative;left:.2px;top:.2px'>"
                ),
            ),
        ] {
            for scale in [1, 2] {
                let (mut v, _) = load(
                    &format!("<style>body{{margin:0}}</style>{body}"),
                    scale as f32,
                );
                let f = v.render();
                for y in [1, 50, 98] {
                    let row = [49, 50].map(|x| px(&f, x * scale, y * scale));
                    assert_eq!(row, [BLUE, RED], "{what} at {scale}, {y}");
                }
                let edge = [100 * scale - 1, 100 * scale].map(|x| px(&f, x, 50 * scale));
                assert_eq!(edge, [RED, WHITE], "{what} at {scale}");
            }
        }
    });
}

#[test]
fn a_mask_and_a_border_image_are_drawn_from_the_file() {
    big_stack(|| {
        let u = halves(r#"width="2" viewBox="0 0 2 2""#);
        let (mut v, _) = load(
            &format!(
                "<style>body{{margin:0}}div{{width:80px;height:80px}}</style>
                 <div style='border:10px solid;border-image:url(\"{u}\") 0 1 / 10px'></div>
                 <div style='background:red;mask:url(\"{u}\") 0 0/40px no-repeat'></div>"
            ),
            1.0,
        );
        let f = v.render();
        assert_eq!(
            [px(&f, 4, 50), px(&f, 95, 50), px(&f, 50, 50)],
            [BLUE, RED, WHITE]
        );
        assert_eq!(
            [px(&f, 39, 139), px(&f, 40, 139), px(&f, 39, 140)],
            [RED, WHITE, WHITE]
        );
    });
}

/// The sizes are those of Chromium.
#[test]
fn an_image_without_a_size_takes_one_from_its_box() {
    big_stack(|| {
        let wide = r#"viewBox="0 0 20 10""#;
        let images = [
            ("", ["300x150/300x150", "100x150", "30x150", "300x60"]),
            (wide, ["300x150/200x100", "100x50", "30x15", "120x60"]),
            (
                r#"width="40""#,
                ["40x150/40x150", "100x150", "30x150", "40x60"],
            ),
            (
                &format!(r#"height="30" {wide}"#),
                ["60x30/60x30", "100x50", "30x15", "120x60"],
            ),
            (
                r#"width="0" height="30""#,
                ["0x30/0x30", "100x30", "0x30", "0x60"],
            ),
        ];
        for (attrs, expected) in images {
            let u = halves(attrs);
            let imgs: String = ["", "width:100px", "max-width:30px", "height:60px"]
                .iter()
                .map(|s| format!("<div><img src='{u}' style='{s}'></div>"))
                .collect();
            let (_, log) = load(
                &format!(
                    "<style>div{{width:200px}}</style>{imgs}<script>onload = () => {{
                    const i = document.images;
                    console.log([...i].map((e, n) => (n ? '' : e.naturalWidth + 'x' + e.naturalHeight + '/')
                        + e.width + 'x' + e.height).join(' '))}}</script>"
                ),
                1.0,
            );
            assert_eq!(log, [expected.join(" ")], "{attrs}");
        }
    });
}

#[test]
fn the_width_of_an_img_is_the_one_it_is_shown_at() {
    big_stack(|| {
        let u = halves(r#"width="20.6" height="10.3""#);
        let (_, log) = load(
            &format!(
                "<img src='{u}' style='width:100px;padding:5px;border:2px solid'>
                 <img src='{u}' width=7 style='display:none'><img src='{u}' style='display:none'>
                 <img src='{u}' style='width:33.4px;transform:scale(2)'><img src='{u}' width=7 style='width:0'>
                 <script>onload = () => {{ const d = new Image; d.width = 12;
                 console.log([...document.images, d].map(e => e.width + 'x' + e.height).join(' ')) }}</script>"
            ),
            1.0,
        );
        assert_eq!(log, ["100x50 7x10 21x10 33x17 0x0 12x0"]);
    });
}

#[test]
fn a_style_sheet_in_a_cdata_section_of_an_svg_file_applies() {
    big_stack(|| {
        let u = "data:image/svg+xml,<svg xmlns=%22http://www.w3.org/2000/svg%22 width=%2210%22 \
                 height=%2210%22><style><![CDATA[rect{fill:blue}]]></style>\
                 <rect width=%2210%22 height=%2210%22/></svg>";
        let (mut v, _) = load(&format!("<body style=margin:0><img src='{u}'>"), 1.0);
        assert_eq!(px(&v.render(), 5, 5), BLUE);
    });
}

/// The fragment of the URL of an SVG image chooses what it shows: with `:target` in its styles
/// (a "stack" of icons) or as a `<view>` (SVG 2 §16.3). The colours are those of Chromium.
#[test]
fn a_fragment_chooses_a_part_of_an_image() {
    big_stack(|| {
        let icon = |id: &str, fill: &str| {
            format!(
                "<svg viewBox=%220 0 4 4%22 class=%22i%22 id=%22{id}%22>\
                 <path fill=%22{fill}%22 d=%22M0 0h4v4H0z%22/></svg>"
            )
        };
        let stack = |css: &str| {
            format!(
                "data:image/svg+xml,<svg xmlns=%22http://www.w3.org/2000/svg%22 \
                 viewBox=%220 0 4 4%22><style>{css}</style>{}{}</svg>",
                icon("r", "red"),
                icon("b", "blue")
            )
        };
        let nested = stack(":root>svg{display:none}:root>svg:target{display:block}");
        let class = stack(".i{display:none}.i:target{display:inline}");
        let negated = stack("svg:not(:root):not(:target){display:none}");
        let views = "data:image/svg+xml,<svg xmlns=%22http://www.w3.org/2000/svg%22 \
                     viewBox=%220 0 8 4%22><view id=%22l%22 viewBox=%220 0 4 4%22/>\
                     <view id=%22s%22 viewBox=%224 0 4 4%22/><path fill=%22red%22 d=%22M0 \
                     0h4v4H0z%22/><path fill=%22blue%22 d=%22M4 0h4v4H4z%22/></svg>";
        let shown = [
            format!("{nested}#r"),
            format!("{nested}#b"),
            nested.clone(),
            format!("{nested}#none"),
            format!("{class}#b"),
            format!("{negated}#%62"),
            format!("{views}#l"),
            format!("{views}#s"),
        ];
        let row = |f: &dyn Fn(&str) -> String| shown.iter().map(|u| f(u)).collect::<String>();
        let html = format!(
            "<!doctype html><style>body{{margin:0}}div{{height:20px;display:flex}}\
             i,img{{width:20px;height:20px;background-size:100% 100%}}</style><div>{}</div><div>{}</div>",
            row(&|u| format!("<i style=\"background-image:url('{u}')\"></i>")),
            row(&|u| format!("<img src='{u}'>")),
        );
        if let Ok(p) = std::env::var("LODE_DUMP") {
            std::fs::write(p, &html).unwrap();
        }
        let f = load(&html, 1.0).0.render();
        for y in [10, 30] {
            let got: Vec<_> = (0..8).map(|i| px(&f, i * 20 + 10, y)).collect();
            assert_eq!(got, [RED, BLUE, WHITE, WHITE, BLUE, BLUE, RED, BLUE], "{y}");
        }
    });
}
