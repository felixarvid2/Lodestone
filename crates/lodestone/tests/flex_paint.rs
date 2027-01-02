//! End to end: the flex fixes of
//! WPT `css/css-flexbox` (floating flex containers, `overflow: clip` items, `space-around` with
//! negative free space, percentage heights below stretched items, inline `::before` / `::after`
//! items, column-wrap intrinsic widths), checked on painted pixels.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view: View = engine.create_view(
        ViewConfig {
            width: 400,
            height: 400,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn page(css: &str, body: &str) -> String {
    format!("<!DOCTYPE html><style>body{{margin:0;background:#fff}}{css}</style>{body}")
}

#[test]
fn an_overflowing_flex_item_paints_over_the_later_blocks() {
    let css = ".f{display:flex;height:0} .f>div{width:50px;height:30px;background:blue} \
         .after{height:10px;background:red}";
    let f = render(&page(
        css,
        "<div class=f><div></div></div><div class=after></div>",
    ));
    // Flexbox 1 §4.2: the item paints atomically like an inline block, in the inline step,
    // so it is over the later block's background where they overlap.
    assert_eq!(px(&f, 5, 5), BLUE);
    assert_eq!(px(&f, 75, 5), RED);
    assert_eq!(px(&f, 5, 25), BLUE);
}

#[test]
fn a_flex_container_floats_with_its_own_width() {
    let css = ".f{float:left;width:40px;height:20px;margin:0 5px 0 0} .g{display:flex}";
    let f = render(&page(
        css,
        "<div class='f g' style='background:red'></div><div class='f g' style='background:lime'></div>\
         <div class='f' style='background:blue'></div>",
    ));
    assert_eq!(px(&f, 10, 10), RED);
    assert_eq!(px(&f, 50, 10), LIME, "beside the first, not below it");
    assert_eq!(px(&f, 95, 10), BLUE);
    assert_eq!(px(&f, 10, 30), WHITE);
}

#[test]
fn overflow_clip_does_not_make_the_automatic_minimum_size_zero() {
    // `overflow: clip` is not a scroll container: the item keeps its 150px content minimum.
    let css = ".f{display:flex;width:100px} .f>div{background:lime} \
         .f>div>div{width:150px;height:10px}";
    let f = render(&page(
        css,
        "<div class=f><div style='overflow:clip'><div></div></div></div>\
         <div class=f style='margin-top:20px'><div style='overflow:hidden'><div></div></div></div>",
    ));
    assert_eq!(px(&f, 140, 5), LIME, "clip: 150px wide");
    assert_eq!(px(&f, 140, 35), WHITE, "hidden: shrinks to 100px");
    assert_eq!(px(&f, 90, 35), LIME);
}

#[test]
fn space_around_and_evenly_overflow_on_the_end_side_only() {
    for j in ["space-around", "space-evenly"] {
        let css = format!(
            ".f{{display:flex;width:50px;justify-content:{j}}} \
             .f>div{{flex:none;width:40px;height:10px;background:lime}}"
        );
        let f = render(&page(&css, "<div class=f><div></div><div></div></div>"));
        assert_eq!(px(&f, 1, 5), LIME, "{j}: starts at the left edge");
        assert_eq!(px(&f, 79, 5), LIME, "{j}: overflows to the right");
        assert_eq!(px(&f, 81, 5), WHITE, "{j}");
    }
}

#[test]
fn a_stretched_flex_item_gives_its_children_a_definite_height() {
    // The inner container is stretched to 100px (its `min-height`); the span's `min-height:
    // 100%` resolves against it.
    let css = ".o,.o>div{display:flex} \
         .item{width:100px;background:red;align-items:center;min-height:100px} \
         .item span{min-height:100%;width:100%;background:lime}";
    let f = render(&page(
        css,
        "<div class=o><div class=item><span></span></div></div>",
    ));
    assert_eq!(px(&f, 50, 5), LIME);
    assert_eq!(px(&f, 50, 95), LIME);
}

#[test]
fn inline_pseudo_elements_are_blockified_flex_items_with_their_background() {
    let css = ".f{display:flex} .f::before{content:'b';background:lime;order:1;width:20px} \
         .f>div{width:30px;height:10px;background:blue}";
    let f = render(&page(css, "<div class=f><div></div></div>"));
    assert_eq!(px(&f, 10, 5), BLUE, "the real item first");
    assert_eq!(
        px(&f, 40, 3),
        LIME,
        "the pseudo-element's box, 20px wide, after it"
    );
    assert_eq!(px(&f, 60, 3), WHITE);
}

#[test]
fn absolutely_positioned_pseudo_elements_are_not_flex_items() {
    // As wide as the container: as an item it would take the real one's place.
    for which in ["before", "after"] {
        let css = format!(
            ".f{{display:flex;position:relative;width:100px;height:20px}} \
             .f::{which}{{content:'';position:absolute;width:100%;height:5px;bottom:0;\
             background:lime}} .f>div{{flex:1 1 60px;height:10px;background:blue}}"
        );
        let f = render(&page(&css, "<div class=f><div></div></div>"));
        assert_eq!(px(&f, 2, 5), BLUE, "{which}: the item starts at the left");
        assert_eq!(px(&f, 97, 5), BLUE, "{which}: and takes the whole line");
        assert_eq!(px(&f, 50, 17), LIME, "{which}: placed by its insets");
        assert_eq!(px(&f, 50, 12), WHITE, "{which}");
    }
}

#[test]
fn a_column_wrap_container_is_as_wide_as_its_lines_in_max_content() {
    // By `order` 90 + 10 fit the 100px height in line 1, the 100px item is line 2: two 50px
    // columns.
    let css = ".f{display:flex;flex-flow:column wrap;width:max-content;height:100px;\
         background:lime} .f>div{flex:none;width:50px;min-height:0}";
    let f = render(&page(
        css,
        "<div class=f><div style='height:90px;order:0'></div><div style='height:100px;order:2'></div>\
         <div style='height:10px;order:1'></div></div>",
    ));
    assert_eq!(px(&f, 95, 50), LIME);
    assert_eq!(px(&f, 105, 50), WHITE);
}

#[test]
fn a_body_with_overflow_hidden_still_collapses_its_margins() {
    // The body's overflow belongs to the viewport: the paragraph's margin collapses through it.
    let f = render(
        "<!DOCTYPE html><style>html{background:#fff}body{margin:0;overflow:hidden}\
         p{margin:30px 0 0;height:10px;background:red}</style><p></p>",
    );
    assert_eq!(px(&f, 5, 25), WHITE);
    assert_eq!(px(&f, 5, 35), RED);
}

#[test]
fn a_clipped_uniform_border_has_no_antialiasing_seam_on_the_diagonals() {
    // A 30px solid border inside an `overflow: hidden` box (painted under a device clip) is one
    // ring: the corners show no seam of the background behind it.
    let css = ".s{width:100px;height:100px;overflow:hidden;background:red} \
         .b{width:20px;height:20px;border:30px solid lime;background:blue}";
    let f = render(&page(css, "<div class=s><div class=b></div></div>"));
    for t in 1..30 {
        assert_eq!(px(&f, t, t), LIME, "diagonal {t}");
        assert_eq!(px(&f, 79 - t, t), LIME, "anti-diagonal {t}");
    }
}

// Flex and grid items paint atomically in order-modified order (Flexbox 1 §4.2, Grid 1 §5.4).

#[test]
fn a_flex_items_descendant_block_paints_in_order_modified_order() {
    // DOM order: A (blue, overflowing over B's box), B (with a red block child). `order` puts B
    // first, so A paints later and covers B's descendant.
    let css = ".f{display:flex} .f>div{width:50px;height:30px} \
         .a{background:blue;order:2;margin-right:-30px} \
         .b{order:1;margin-right:-30px;background:lime} .b>div{height:30px;background:red}";
    let body = "<div class=f><div class=a></div><div class=b><div></div></div></div>";
    let f = render(&page(css, body));
    // B is at x=0..50, A at x=20..70 on top of it.
    assert_eq!(px(&f, 30, 5), BLUE);
    assert_eq!(px(&f, 10, 5), RED);
    // Without `order`, B (later in the tree) paints over A.
    let css = css.replace("order:2", "").replace("order:1", "");
    let f = render(&page(&css, body));
    assert_eq!(px(&f, 30, 5), RED);
}

#[test]
fn grid_items_paint_in_order_modified_order() {
    // Both items sit in the same cell; the later one in order-modified order paints on top.
    let css = ".g{display:grid;grid-template-columns:50px} \
         .g>div{grid-area:1/1;height:30px} .a{background:blue;order:2} .b{background:red;order:1}";
    let body = "<div class=g><div class=a></div><div class=b></div></div>";
    let f = render(&page(css, body));
    assert_eq!(px(&f, 5, 5), BLUE);
    let css = css.replace("order:2", "").replace("order:1", "");
    let f = render(&page(&css, body));
    assert_eq!(px(&f, 5, 5), RED);
}

#[test]
fn an_overflowing_grid_item_paints_over_the_later_blocks() {
    let css = ".g{display:grid;height:0} .g>div{width:50px;height:30px;background:blue} \
         .after{height:10px;background:red}";
    let f = render(&page(
        css,
        "<div class=g><div></div></div><div class=after></div>",
    ));
    assert_eq!(px(&f, 5, 5), BLUE);
    assert_eq!(px(&f, 75, 5), RED);
}

#[test]
fn z_index_items_keep_their_own_stacking_context() {
    let css = ".f{display:flex} .f>div{width:50px;height:30px} \
         .a{background:blue;z-index:1;margin-right:-30px} .b{background:red}";
    let f = render(&page(
        css,
        "<div class=f><div class=a></div><div class=b></div></div>",
    ));
    // A (z-index 1) is above B although B is later in the tree.
    assert_eq!(px(&f, 30, 5), BLUE);
    assert_eq!(px(&f, 60, 5), RED);
}

#[test]
fn a_flex_container_nested_in_a_grid_paints_atomically() {
    let css = ".g{display:grid;grid-template-columns:50px 50px;height:0} \
         .in{display:flex} .in>div{width:40px;height:30px;background:blue} \
         .after{height:10px;background:red}";
    let f = render(&page(
        css,
        "<div class=g><div class=in><div></div></div><div></div></div><div class=after></div>",
    ));
    assert_eq!(px(&f, 5, 5), BLUE, "nested item over the later block");
    assert_eq!(px(&f, 75, 5), RED);
}

#[test]
fn flex_intrinsic_bases_resolve_before_distribution() {
    // Two 50px atomic items with a break between them.
    for (basis, width) in [
        ("min-content", 50),
        ("fit-content(70px)", 70),
        ("max-content", 100),
    ] {
        let f = render(&format!(
            "<style>body{{margin:0}}div{{display:flex}}section{{flex:0 0 {basis};background:red;height:30px;font-size:0}}i{{display:inline-block;width:50px;height:5px}}</style><div><section><i></i> <i></i></section></div>"
        ));
        assert_eq!(px(&f, width - 1, 20), [255, 0, 0, 255], "{basis}");
        assert_ne!(px(&f, width, 20), [255, 0, 0, 255], "{basis}");
    }
}

#[test]
fn grid_fit_content_respects_both_intrinsic_bounds() {
    for (cap, width) in [("20px", 50), ("35%", 70), ("200px", 100)] {
        let f = render(&format!(
            "<style>body{{margin:0}}div{{display:grid;width:200px;grid-template-columns:fit-content({cap})}}section{{background:red;height:30px;font-size:0}}i{{display:inline-block;width:50px;height:5px}}</style><div><section><i></i> <i></i></section></div>"
        ));
        assert_eq!(px(&f, width - 1, 20), [255, 0, 0, 255], "{cap}");
        assert_ne!(px(&f, width, 20), [255, 0, 0, 255], "{cap}");
    }
}

#[test]
fn intrinsic_block_size_precedes_cross_axis_stretch() {
    for mode in ["flex", "grid"] {
        for value in [
            "min-content",
            "max-content",
            "fit-content",
            "fit-content(8px)",
        ] {
            let frame = render(&format!(
                "<style>body{{margin:0}}div{{display:{mode};height:100px}}section{{width:100px;background:red;height:{value}}}article{{height:20px}}</style><div><section><article></article></section></div>"
            ));
            assert_eq!(px(&frame, 5, 19), [255, 0, 0, 255], "{mode} {value}");
            assert_ne!(px(&frame, 5, 20), [255, 0, 0, 255], "{mode} {value}");
        }
    }
}

/// `content: ""` with a size and a background or mask is how sites draw icons: as the
/// `::before` or `::after` of a flex or grid container it is an item without any text.
#[test]
fn an_empty_generated_item_has_its_size() {
    let css = "div{align-items:center} \
         div::after{content:'';width:20px;height:20px;background:red} \
         b{width:30px;height:40px;background:blue}";
    for (display, x, y) in [("flex", 35, 20), ("inline-flex", 35, 20), ("grid", 5, 50)] {
        let f = render(&page(
            &format!("{css} div{{display:{display}}}"),
            "<div><b></b></div>",
        ));
        assert_eq!(px(&f, 5, 20), BLUE, "{display}");
        assert_eq!(px(&f, x, y), RED, "{display}");
    }
    // Without `content` there is no box.
    let f = render(&page(
        "div{display:flex} div::after{width:20px;height:20px;background:red}",
        "<div></div>",
    ));
    assert_eq!(px(&f, 5, 5), WHITE);
}

/// A percentage height of an item resolves once its container has a height: the item is not
/// centred at the size it was measured with before that.
#[test]
fn a_percentage_height_item_follows_its_containers_final_height() {
    let f = render(&page(
        "section{display:flex;height:60px} ol{display:flex;align-items:center;height:100%;\
         margin:0;padding:0} li{display:flex;height:100%;width:20px;background:red} \
         a{width:20px;height:24px}",
        "<section><nav><ol><li><a></a></li></ol></nav></section>",
    ));
    for y in [2, 30, 57] {
        assert_eq!(px(&f, 10, y), RED, "{y}");
    }
    assert_eq!(px(&f, 10, 62), WHITE);
}

/// An `<svg>` or image whose height is a percentage of the container gets its width from its
/// ratio, in rows and columns.
#[test]
fn a_percentage_height_gives_a_replaced_item_its_width() {
    let svg = "<svg viewBox='0 0 120 60' style='height:50%'>\
               <rect width='120' height='60' fill='red'/></svg>";
    let img = "<img style='height:50%' src=\"data:image/svg+xml,\
               <svg xmlns='http://www.w3.org/2000/svg' width='12' height='6'>\
               <rect width='12' height='6' fill='red'/></svg>\">";
    for item in [svg, img] {
        for css in ["flex-direction:column;", "", "align-items:center;"] {
            let f = render(&page(
                &format!(
                    "div{{display:flex;align-items:flex-start;width:300px;height:80px;{css}}}"
                ),
                &format!("<div>{item}</div>"),
            ));
            // 40 px high, so 80 px wide.
            assert_eq!(px(&f, 2, 38), RED, "{css} {item}");
            assert_eq!(px(&f, 77, 38), RED, "{css} {item}");
            assert_eq!(px(&f, 83, 38), WHITE, "{css} {item}");
        }
    }
}

/// White space between the items is no item of its own under any `white-space`, so it takes no
/// `gap` either.
#[test]
fn white_space_alone_is_not_an_item() {
    for space in ["normal", "nowrap", "pre", "pre-wrap", "pre-line"] {
        for display in ["flex", "grid;grid-auto-flow:column;justify-content:start"] {
            let f = render(&page(
                &format!(
                    "div{{display:{display};gap:10px;white-space:{space}}} \
                     b{{width:20px;height:20px;background:red}}"
                ),
                "<div>\n <b></b> \n <b></b>\n</div>",
            ));
            assert_eq!(px(&f, 1, 5), RED, "{space} {display}");
            assert_eq!(px(&f, 25, 5), WHITE, "{space} {display}");
            assert_eq!(px(&f, 31, 5), RED, "{space} {display}");
            assert_eq!(px(&f, 49, 5), RED, "{space} {display}");
        }
    }
}

#[test]
fn flex_row_min_content_uses_desired_flex_fractions() {
    // WPT `intrinsic-size/row-008.html` case flex-grow 0 and 0.1: flex base sizes 200 and
    // 100, 500px and 200px preferred widths, 100px content. The ideal algorithm in CSS
    // Flexbox 1 §9.9.1 gives a 310px min-content width, not the plain sum of contributions.
    let css = ".f{display:flex;width:min-content;height:20px;background:lime} \
         .f>div>div{width:100px;height:4px}";
    let body = "<div class=f>\
         <div style='flex:0 1 200px;width:500px;flex-grow:0'><div></div></div>\
         <div style='flex:0 0 100px;width:200px;flex-grow:.1'><div></div></div></div>";
    let f = render(&page(css, body));
    assert_eq!(px(&f, 309, 5), LIME);
    assert_eq!(px(&f, 310, 5), WHITE);
}

#[test]
fn a_column_wrap_container_wraps_at_its_max_height_for_max_content_width() {
    // WPT `intrinsic-size/col-wrap-002.html`: two 50px wide, 100px tall items wrap into two
    // lines under `max-height: 100px`, so the max-content width is 100px.
    let css = ".f{display:flex;flex-flow:column wrap;width:max-content;max-height:100px;\
         background:lime} .f>div{flex:0 0 100px;width:50px;min-height:0}";
    let f = render(&page(css, "<div class=f><div></div><div></div></div>"));
    assert_eq!(px(&f, 99, 50), LIME);
    assert_eq!(px(&f, 100, 50), WHITE);
}
