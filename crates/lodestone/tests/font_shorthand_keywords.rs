//! CSS system font keywords in the `font` shorthand (`caption`, `icon`, `menu`,
//! `message-box`, `small-caption`, `status-bar`): fixed longhands through layout and CSSOM.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 200,
            height: 60,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn is_red(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i..i + 4] == [255, 0, 0, 255]
}

fn red_width(f: &Frame, y: u32) -> u32 {
    (0..f.width).filter(|&x| is_red(f, x, y)).count() as u32
}

#[test]
fn system_font_keywords_give_fixed_font_sizes_in_layout() {
    for (keyword, size) in [
        ("caption", 13),
        ("icon", 12),
        ("menu", 13),
        ("message-box", 13),
        ("small-caption", 10),
        ("status-bar", 12),
    ] {
        let page = |family| {
            format!(
                "<!DOCTYPE html><style>body{{margin:0}}\
                 div{{font:{family};width:1em;height:10px;background:#f00}}</style><div></div>"
            )
        };
        assert_eq!(red_width(&render(&page(keyword)), 5), size, "{keyword}");
        let upper = keyword.to_ascii_uppercase();
        assert_eq!(red_width(&render(&page(&upper)), 5), size, "{upper}");
    }
}

/// The text that the script of `html` leaves in `#out`.
fn output_of(html: &str) -> String {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(
        ViewConfig {
            width: 320,
            height: 80,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.pump(std::time::Instant::now());
    view.mutate(|d| {
        let p = d.element_by_id("out").unwrap();
        d.text_content(p)
    })
    .expect("the script ran")
}

#[test]
fn scripts_see_the_system_font_longhands_and_serialization() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let out = output_of(
                "<body style='margin:0'>\
                 <div id=a style='font-style:italic;font-weight:bold;line-height:40px;\
                 font-variant-caps:small-caps;font:menu;font-weight:700'>x</div>\
                 <p id=b style='font: caption'>y</p>\
                 <p id=out></p>\
                 <script>\
                 const a=getComputedStyle(document.getElementById('a'));\
                 const b=getComputedStyle(document.getElementById('b'));\
                 const c=document.getElementById('b').style;\
                 document.getElementById('out').textContent=[a.font,a.fontSize,\
                 a.fontFamily,a.fontWeight,a.fontStyle,a.fontVariantCaps,a.lineHeight,\
                 b.font,c.font].join('|');\
                 </script></body>",
            );
            assert_eq!(
                out,
                "700 13px sans-serif|13px|sans-serif|700|normal|normal|normal|\
                 13px sans-serif|caption"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
