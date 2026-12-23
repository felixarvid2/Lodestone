//! `ch` and `ex` from the bundled fonts' metrics.

use lode_css::{GenericFamily, font_unit_ratios};
use lode_text::{Family, FontContext, FontQuery};
use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

/// `lode-css` cannot depend on `lode-text`, so it carries the ratios as constants; this keeps
/// them equal to what the text crate measures on the real faces.
#[test]
fn font_unit_ratios_match_the_bundled_fonts() {
    let ctx = FontContext::with_bundled_fonts();
    let families = [
        (GenericFamily::SansSerif, Family::SansSerif),
        (GenericFamily::Serif, Family::Serif),
        (GenericFamily::Monospace, Family::Monospace),
    ];
    for (css, text) in families {
        for weight in [100, 400, 500, 599, 600, 700, 900] {
            let face = ctx.select(&FontQuery {
                family: text,
                weight,
                italic: false,
            });
            let size = 1000.0;
            let r = font_unit_ratios(css, weight);
            let ch = ctx.zero_advance(face, size) / size;
            let ex = ctx.x_height(face, size) / size;
            assert!(
                (r.ch - ch).abs() < 0.0005,
                "{css:?} {weight}: ch {} vs {ch}",
                r.ch
            );
            assert!(
                (r.ex - ex).abs() < 0.0005,
                "{css:?} {weight}: ex {} vs {ex}",
                r.ex
            );
        }
    }
}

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

/// Number of red pixels in row `y`.
fn red_width(f: &Frame, y: u32) -> u32 {
    (0..f.width).filter(|&x| is_red(f, x, y)).count() as u32
}

#[test]
fn ch_sizes_a_box_by_the_zero_advance() {
    let page = |family: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;font:20px {family}}}\
             div{{width:10ch;height:10px;background:#f00}}</style><div></div>"
        )
    };
    // 10ch = 10 * 20 * ratio: 111.2 (sans), 120.5 (mono).
    assert_eq!(red_width(&render(&page("sans-serif")), 5), 111);
    assert_eq!(red_width(&render(&page("monospace")), 5), 120);
}

#[test]
fn ex_sizes_a_box_by_the_x_height() {
    let g = render(
        "<!DOCTYPE html><style>body{margin:0;font:10px serif}\
         div{width:10px;height:10ex;background:#f00}</style><div></div>",
    );
    // 10ex = 10 * 10 * 940/2048 = 45.9px: the background snaps to device pixels, so 46 rows
    // (0.5em would give 50).
    let rows = (0..g.height).filter(|&y| is_red(&g, 5, y)).count();
    assert_eq!(rows, 46);
}

const AHEM: &[u8] = include_bytes!("../../../tests/wpt/fonts/Ahem.ttf");

fn base64(data: &[u8]) -> String {
    let t = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() {
                t[(n >> (18 - 6 * k) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// A page whose `@font-face` Ahem (x-height 0.8em, `0` advance 1em) is a `data:` URL.
fn ahem_page(css: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{})}}\
         body{{margin:0;font:20px Ahem}}{css}</style>{body}",
        base64(AHEM)
    )
}

fn red_height(f: &Frame, x: u32) -> u32 {
    (0..f.height).filter(|&y| is_red(f, x, y)).count() as u32
}

#[test]
fn named_bundled_faces_drive_font_units_without_system_fonts() {
    let ctx = FontContext::with_bundled_fonts();
    for family in ["DejaVu Sans", "Open Sans"] {
        let q = FontQuery {
            family: Family::SansSerif,
            weight: 700,
            italic: false,
        };
        let face = ctx.select_named(&q, &[family]);
        assert_ne!(face, ctx.select(&q));
        let frame = render(&format!(
            "<!DOCTYPE html><style>body{{margin:0;font:700 20px Missing,'{family}',sans-serif}}\
             div{{width:10ch;height:4ex;background:red}}</style><div></div>"
        ));
        assert_eq!(
            red_width(&frame, 5),
            (10. * ctx.zero_advance(face, 20.)).round() as u32
        );
        assert_eq!(
            red_height(&frame, 5),
            (4. * ctx.x_height(face, 20.)).round() as u32
        );
    }
}

#[test]
fn wrapping_uses_the_named_faces_advance() {
    let lines = |family: &str| {
        let frame = render(&format!(
            "<!DOCTYPE html><style>body{{margin:0}}div{{font:16px/20px {family};\
             width:84px;background:red}}</style><div>Hello world</div>"
        ));
        red_height(&frame, 83)
    };
    // The phrase is 79px in Liberation Sans and 90px in DejaVu Sans.
    assert_eq!(lines("Arial, sans-serif"), 20);
    assert_eq!(lines("DejaVu Sans, sans-serif"), 40);
}

#[test]
fn ex_and_ch_come_from_a_web_font() {
    // Ahem at 20px: 1ex = 16px, 1ch = 20px (the view is 60px high).
    let g = render(&ahem_page(
        "div{width:5ch;height:3ex;background:#f00}",
        "<div></div>",
    ));
    assert_eq!(red_width(&g, 5), 100);
    assert_eq!(red_height(&g, 5), 48);
}

#[test]
fn size_adjust_scales_web_font_units() {
    let page = format!(
        "<!DOCTYPE html><style>@font-face{{font-family:AhemAdjust;\
         src:url(data:font/ttf;base64,{});size-adjust:50%}}\
         body{{margin:0;font:20px AhemAdjust}}\
         div{{width:5ch;height:3ex;background:#f00}}</style><div></div>",
        base64(AHEM)
    );
    let g = render(&page);
    // 50% at 20px: 1ch = 10px (Ahem's `0` is 1em) and 1ex = 8px (its x-height is 0.8em).
    assert_eq!(red_width(&g, 5), 50);
    assert_eq!(red_height(&g, 5), 24);
    // Zero gives zero-sized units.
    let page = format!(
        "<!DOCTYPE html><style>@font-face{{font-family:AhemZero;\
         src:url(data:font/ttf;base64,{});size-adjust:0%}}\
         body{{margin:0;font:20px AhemZero}}\
         div{{width:5ch;height:3ex;background:#f00}}</style><div></div>",
        base64(AHEM)
    );
    let g = render(&page);
    assert_eq!(red_width(&g, 5), 0);
    assert_eq!(red_height(&g, 5), 0);
}

#[test]
fn font_size_uses_the_parents_font_and_the_element_its_own() {
    // `ex` in `font-size` uses the parent's font (Ahem), the element's own `ch` its own.
    let g = render(&ahem_page(
        "p{margin:0;font-family:sans-serif;font-size:2ex}\
         i{display:block;width:1ch;height:10px;background:#f00;font:10px sans-serif}",
        "<p><i></i></p>",
    ));
    assert_eq!(red_width(&g, 2), 6);
}

#[test]
fn a_family_without_a_web_face_keeps_the_bundled_ratios() {
    let g = render(&ahem_page(
        "div{font-family:NoSuchFont,sans-serif;width:10ch;height:10px;background:#f00}",
        "<div></div>",
    ));
    assert_eq!(red_width(&g, 5), 111);
}
