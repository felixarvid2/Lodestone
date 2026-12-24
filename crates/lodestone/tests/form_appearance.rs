//! `appearance: none` on form controls (CSS Basic User Interface 4 §7.2), end to end through
//! `View`: the UA sheet sets `appearance: auto` on controls, so an author `none` removes the
//! marks of checkboxes, radio buttons, `range`, `progress` and `meter` and the `select` arrow
//! and the author's background and border show; `auto` and the compat keywords keep the marks.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(body: &str, w: u32, h: u32) -> (View, Frame) {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: w,
            height: h,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}</style>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    let f = view.render();
    (view, f)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn is_white(p: [u8; 4]) -> bool {
    p[0] > 250 && p[1] > 250 && p[2] > 250
}

fn red(p: [u8; 4]) -> bool {
    p[0] > 200 && p[1] < 60 && p[2] < 60
}

fn green(p: [u8; 4]) -> bool {
    p[1] > 200 && p[0] < 60 && p[2] < 60
}

fn blue(p: [u8; 4]) -> bool {
    p[2] > 200 && p[0] < 60 && p[1] > 90
}

/// The bounding box `(x0, y0, x1, y1)` (exclusive end) of the non-white pixels.
fn bbox(f: &Frame) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..f.height {
        for x in 0..f.width {
            if !is_white(px(f, x, y)) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    assert!(x1 > 0, "nothing was painted");
    (x0, y0, x1, y1)
}

fn count_pixels(f: &Frame, pred: impl Fn([u8; 4]) -> bool) -> usize {
    (0..f.height)
        .flat_map(|y| (0..f.width).map(move |x| (x, y)))
        .filter(|&(x, y)| pred(px(f, x, y)))
        .count()
}

/// The controls with a mark the UA sheet can draw, as a body with `style` on the control.
fn control_body(kind: usize, style: &str) -> String {
    let s = format!(" style='{style}'");
    match kind {
        0 => format!("<input type=checkbox checked{s}>"),
        1 => format!("<input type=radio checked{s}>"),
        2 => format!("<input type=range{s}>"),
        3 => format!("<progress value=0.5{s}></progress>"),
        4 => format!("<meter value=0.5{s}></meter>"),
        _ => format!("<select{s}><option>One</option></select>"),
    }
}

#[test]
fn auto_and_the_compat_keywords_keep_the_marks() {
    for kind in 0..6 {
        let (_v, base) = render(&control_body(kind, ""), 200, 60);
        for decl in [
            "appearance:auto",
            "appearance:button",
            "appearance:checkbox",
            "appearance:menulist",
        ] {
            let (_v, f) = render(&control_body(kind, decl), 200, 60);
            assert_eq!(f.rgba, base.rgba, "control {kind} with {decl}");
        }
    }
}

#[test]
fn appearance_none_removes_the_checkbox_and_radio_marks() {
    // The author's red background and green border fill the 20 x 20 box; the mark (the accent
    // square and white check, or the ring, white face and dot) is gone.
    let style = "appearance:none;box-sizing:border-box;width:20px;height:20px;margin:0;\
                 padding:0;border:2px solid #0f0;background:#f00";
    for ty in ["checkbox", "radio"] {
        for checked in ["", " checked"] {
            let body = format!("<input type={ty}{checked} style='{style}'>");
            let (_v, f) = render(&body, 40, 30);
            let (x0, y0, x1, y1) = bbox(&f);
            assert_eq!((x1 - x0, y1 - y0), (20, 20), "{ty}{checked}");
            assert!(
                green(px(&f, x0, (y0 + y1) / 2)),
                "{ty}{checked}: the border"
            );
            for y in y0 + 2..y1 - 2 {
                for x in x0 + 2..x1 - 2 {
                    assert!(red(px(&f, x, y)), "{ty}{checked} ({x}, {y})");
                }
            }
            assert_eq!(count_pixels(&f, blue), 0, "{ty}{checked}: no accent mark");
        }
    }
}

#[test]
fn appearance_none_removes_the_range_slider() {
    let style = "appearance:none;box-sizing:content-box;width:129px;height:16px;margin:0;\
                 padding:0;border:0;background:#f00";
    let body = format!("<input type=range style='{style}'>");
    let (_v, f) = render(&body, 200, 40);
    let (x0, y0, x1, y1) = bbox(&f);
    assert_eq!((x1 - x0, y1 - y0), (129, 16));
    // The author's red box only: no grey track, accent fill or thumb.
    for y in y0..y1 {
        for x in x0..x1 {
            assert!(red(px(&f, x, y)), "({x}, {y}) {:?}", px(&f, x, y));
        }
    }
    assert_eq!(count_pixels(&f, blue), 0);
}

#[test]
fn appearance_none_removes_the_progress_and_meter_bars() {
    let style = "appearance:none;box-sizing:content-box;width:120px;height:16px;margin:0;\
                 padding:0;border:0;background:#f00";
    for body in [
        format!("<progress value=0.5 style='{style}'></progress>"),
        format!("<meter value=0.5 style='{style}'></meter>"),
    ] {
        let (_v, f) = render(&body, 200, 40);
        let (x0, y0, x1, y1) = bbox(&f);
        assert_eq!((x1 - x0, y1 - y0), (120, 16), "{body}");
        // The author's red box only: no grey track or coloured fill.
        for y in y0..y1 {
            for x in x0..x1 {
                assert!(red(px(&f, x, y)), "({x}, {y}) {:?}", px(&f, x, y));
            }
        }
        assert_eq!(count_pixels(&f, blue), 0);
        assert_eq!(
            count_pixels(&f, |p| {
                let g = [30u8, 160, 60];
                let y = [245u8, 190, 0];
                let r = [220u8, 50, 47];
                [g, y, r]
                    .iter()
                    .any(|c| (0..3).all(|i| (i32::from(p[i]) - i32::from(c[i])).abs() <= 6))
            }),
            0
        );
    }
}

#[test]
fn appearance_none_removes_the_select_arrow() {
    let style = "appearance:none;box-sizing:border-box;width:80px;height:20px;margin:0;\
                 padding:0;border:0;border-radius:0;background:#f00;color:transparent";
    let body = format!("<select style='{style}'><option>One</option></select>");
    let (_v, f) = render(&body, 120, 40);
    let (x0, y0, x1, y1) = bbox(&f);
    assert_eq!((x1 - x0, y1 - y0), (80, 20));
    // The author's red box only: the selected label is transparent and no arrow is drawn.
    for y in y0..y1 {
        for x in x0..x1 {
            assert!(red(px(&f, x, y)), "({x}, {y}) {:?}", px(&f, x, y));
        }
    }
    // With `auto` (and the UA default) the arrow shows over the red box, in the text's color.
    let auto = style
        .replace("appearance:none", "appearance:auto")
        .replace("transparent", "#00f");
    let body = format!("<select style='{auto}'><option>One</option></select>");
    let (_v, f) = render(&body, 120, 40);
    assert!(count_pixels(&f, |p| !red(p) && !is_white(p)) > 0);
}

#[test]
fn the_color_swatch_stays_with_appearance_none() {
    // The swatch is the value of the colour input; `appearance: none` keeps it.
    let style = "appearance:none;box-sizing:border-box;width:50px;height:27px;margin:0;\
                 padding:0;border:0;background:#00f";
    let body = format!("<input type=color value='#ff0000' style='{style}'>");
    let (_v, f) = render(&body, 80, 40);
    let (x0, y0, x1, y1) = bbox(&f);
    assert_eq!((x1 - x0, y1 - y0), (50, 27));
    assert!(red(px(&f, (x0 + x1) / 2, (y0 + y1) / 2)));
}

/// What a field shows is no flex or grid item: it is laid out as in a block, and the computed
/// `display` stays.
#[test]
fn a_field_that_is_a_flex_or_grid_container_shows_its_text() {
    let fields = [
        "<input value=Text style='STYLE'>",
        "<input placeholder=Text style='STYLE'>",
        "<input type=button value=Text style='STYLE'>",
        "<textarea rows=1 style='STYLE'>Text</textarea>",
        "<select style='STYLE'><option>Text</select>",
    ];
    for field in fields {
        for (display, like) in [
            ("flex", "block"),
            ("inline-flex", "inline-block"),
            ("grid", "block"),
            ("inline-grid", "inline-block"),
        ] {
            let of = |d: &str| {
                let style = format!("display: {d}; width: 100px");
                render(&field.replace("STYLE", &style), 160, 60).1.rgba
            };
            assert!(of(display) == of(like), "{field} {display}");
        }
    }
}

/// The text of a one-line field ends at the content edge, not under the padding.
#[test]
fn the_text_of_a_field_is_cut_at_the_content_edge() {
    let dark = |field: &str| {
        let style = "border:0;margin:0;box-sizing:border-box;width:100px;height:30px;\
                     padding:0 30px 0 10px;color:#000;background:#fff";
        let f = render(&field.replace("STYLE", style), 120, 40).1;
        let columns = |from, to| (from..to).any(|x| (0..30).any(|y| !is_white(px(&f, x, y))));
        (columns(10, 70), columns(71, 100))
    };
    assert_eq!(
        dark("<input value=mmmmmmmmmmmmmmmm style='STYLE'>"),
        (true, false)
    );
    let area = "<textarea style='STYLE;white-space:pre'>mmmmmmmmmmmmmmmm</textarea>";
    assert_eq!(dark(area), (true, true));
}
