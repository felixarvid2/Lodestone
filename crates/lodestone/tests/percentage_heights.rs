//! Percentage heights where a box is sized by its contents: images in a box that is as wide as
//! they are, and items of a flex column (CSS Flexbox 1 §4.5, §9.8). The numbers are Chromium's
//! for the same pages.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

/// What the scripts of `html` say, line by line.
fn said(html: &str) -> Vec<String> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let config = ViewConfig {
        width: 600,
        height: 400,
        scale_factor: 1.0,
    };
    let mut view = engine.create_view(config, Box::new(AllowAll));
    view.load_html(html, Url::parse("https://a.test/").unwrap());
    view.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

/// An icon with `height: 100%` in a box as wide as its contents: the width of the box and of the
/// icon, first as the page is and then with a box 60px high.
#[test]
fn an_icon_as_high_as_its_box_makes_the_box_as_wide_as_the_icon() {
    /// The style of the box, those of the boxes between it and the icon, and the widths.
    type Case = (
        &'static str,
        &'static [&'static str],
        &'static str,
        &'static str,
    );
    let cases: &[Case] = &[
        ("height:32px", &[], "32/32", "60/60"),
        ("height:32px", &["height:50%"], "16/16", "30/30"),
        (
            "height:32px",
            &["height:100%", "height:100%"],
            "32/32",
            "60/60",
        ),
        ("height:auto", &["height:100%"], "0/0", "0/0"),
        // A row stretches its items, and their heights are definite.
        ("height:40px;display:flex", &[""], "40/40", "60/60"),
        (
            "height:40px;display:flex",
            &["margin:4px 0;padding:6px 0"],
            "20/20",
            "40/40",
        ),
        (
            "height:40px;display:flex;align-items:center",
            &[""],
            "0/0",
            "0/0",
        ),
        (
            "height:40px;display:flex;flex-direction:column",
            &[""],
            "0/0",
            "0/0",
        ),
        ("height:40px;display:flex", &["", ""], "0/0", "0/0"),
        ("height:40px;max-height:20px", &[], "20/20", "20/20"),
        (
            "height:40px;padding:5px;box-sizing:border-box",
            &[],
            "40/30",
            "60/50",
        ),
    ];
    let mut body = String::new();
    for (outer, inner, ..) in cases {
        let icon = "<svg viewBox='0 0 24 24' style='height:100%'></svg>".to_owned();
        let icon = inner
            .iter()
            .rev()
            .fold(icon, |b, s| format!("<div style='{s}'>{b}</div>"));
        body += &format!("<div class=f><div class=p style='{outer}'>{icon}</div></div>");
    }
    let lines = said(&format!(
        "<!DOCTYPE html><style>body{{margin:0}}svg{{display:block}}\
         .f{{display:flex;align-items:flex-start;width:600px}}</style>{body}<script>\
         const all=[...document.querySelectorAll('.p')],say=()=>console.log(all.map(p=>\
           p.offsetWidth+'/'+p.querySelector('svg').getBoundingClientRect().width).join(' '));\
         onload=()=>{{say();for(const p of all)if(p.style.height!='auto')p.style.height='60px';\
           say()}}</script>"
    ));
    let want = |f: fn(&Case) -> &'static str| cases.iter().map(f).collect::<Vec<_>>().join(" ");
    assert_eq!(lines, [want(|c| c.2), want(|c| c.3)]);
}

/// In a column, an item with a `height` shrinks to its content and no further. The heights of the
/// column, of the item and of a box in it with `height: 50%`, whose content is 40px high.
#[test]
fn an_item_of_a_column_shrinks_to_its_content_whatever_its_height() {
    let items = [
        "flex:1;height:100%",
        "flex:1;height:100%;max-height:270px",
        "height:200px",
        "height:60%;overflow:auto",
        "flex:none;height:200px",
        "height:100%;min-height:0",
        "flex-basis:content;height:200px",
    ];
    // The last item is left out where nothing is known about the column's height.
    let columns = [
        (
            "height:300px",
            "300/100/50 300/100/50 300/100/50 300/100/50 300/200/100 300/100/50 300/40/20",
        ),
        (
            "height:auto",
            "240/40/40 240/40/40 400/200/100 240/40/40 400/200/100 240/40/40",
        ),
        (
            "max-height:300px",
            "240/40/40 240/40/40 300/100/50 240/40/40 300/200/100 240/40/40",
        ),
    ];
    for (column, want) in columns {
        let count = want.split(' ').count();
        let body: String = items[..count]
            .iter()
            .map(|item| {
                format!(
                    "<div class=o><div class=p style='{column}'><div class=t style='{item}'>\
                     <div class=t style='height:50%'><p></p></div></div>\
                     <div style='height:200px;flex:none'></div></div></div>"
                )
            })
            .collect();
        let lines = said(&format!(
            "<!DOCTYPE html><style>body{{margin:0}}p{{margin:0;height:40px}}\
             .o{{height:600px;overflow:hidden}}.p{{display:flex;flex-direction:column}}</style>\
             {body}<script>onload=()=>console.log([...document.querySelectorAll('.p')].map(p=>\
             [p,...p.querySelectorAll('.t')].map(e=>e.offsetHeight).join('/')).join(' '))</script>"
        ));
        assert_eq!(lines, [want], "{column}");
    }
}

/// `width x height` of every element with a class `m` in `body`.
fn sizes(body: &str) -> String {
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}td{{padding:3px}}table{{border-spacing:0}}
        p{{margin:0}}i{{display:inline-block;height:100%;width:9px}}</style>{body}
        <script>console.log([...document.querySelectorAll('.m')]
            .map(e=>e.offsetWidth+'x'+e.offsetHeight).join())</script>"
    );
    said(&html).join("\n")
}

/// The box around the text among blocks is anonymous: a percentage is of the block around it.
#[test]
fn text_beside_blocks_does_not_hide_the_height_around_it() {
    let cases = [
        // Bootstrap's progress bar.
        (
            "<div style='height:5px;width:300px;white-space:nowrap'><div></div>
            <div class=m style='float:left;height:100%;width:34%'></div></div>",
            "102x5",
        ),
        (
            "<div style='height:40px'><p>y</p>x <i class=m></i><div class=m style='float:left;
            width:7px;height:50%'></div></div>",
            "9x40,7x20",
        ),
        // Stretched, the item has a height.
        (
            "<div style='display:flex;height:40px'><div><p>y</p><i class=m></i></div></div>",
            "9x40",
        ),
        ("<div><p>y</p><i class=m></i></div>", "9x0"),
    ];
    for (body, expected) in cases {
        assert_eq!(sizes(body), expected, "{body}");
    }
}

/// Percentages in a cell are of its final height when the cell or the table has a height (CSS
/// Tables 3 §3.11). The other cell of the row is 86px high, and the cell has 6px of padding.
#[test]
fn a_cell_with_a_height_fills_its_content_with_the_height_of_the_row() {
    let full = "<div class=m style='width:9px;height:100%'></div>";
    let half = "<div style='height:100%'><div class=m style='width:9px;height:50%'></div></div>";
    let low = "<div class=m style='width:9px;height:100%'><p style='height:120px'></p></div>";
    let cases = [
        ("", "", "", full, "9x0"),
        ("", "", "height:1px", full, "9x80"),
        ("", "", "height:1px;vertical-align:top", half, "9x40"),
        ("", "", "height:1px", "<i class=m></i>", "9x80"),
        ("", "", "height:1px", "<p>y</p><i class=m></i>", "9x80"),
        ("", "", "height:1px", low, "9x120"),
        ("", "", "height:200px", full, "9x200"),
        // Neither a percentage nor the height of the row counts.
        ("", "", "height:50%", full, "9x0"),
        ("", "height:100px", "", full, "9x0"),
        ("height:200px", "", "", full, "9x194"),
        ("height:100%", "", "", full, "9x80"),
    ];
    for (table, row, cell, content, expected) in cases {
        let body = format!(
            "<table style='{table}'><tr style='{row}'><td style='{cell}'>{content}</td>
            <td><div style='height:80px'></div></td></tr></table>"
        );
        assert_eq!(sizes(&body), expected, "{body}");
    }
}

/// Tables in tables lay their cells out again within a budget: the work does not double with
/// every level.
#[test]
fn nested_tables_with_heights_are_laid_out_in_bounded_time() {
    let open = "<table style='height:100%'><tr><td style='height:1px'><div style='height:100%'>";
    let body = format!("{}<p class=m>x</p>", open.repeat(40));
    assert!(sizes(&body).ends_with("x18"));
}

/// A cell without a line of text takes no part in the baseline of its row.
#[test]
fn a_cell_without_text_does_not_move_the_baseline_of_the_row() {
    let body = "<table class=m><tr><td><div style='height:30px;width:9px'></div></td>
        <td><div style='width:9px'>x</div></td></tr></table>";
    assert_eq!(sizes(body), "30x36");
}

/// Only a height of `auto` is stretched to the line of a flex container. A percentage of a height
/// that is not known gives the height of the content, but it is not `auto`.
#[test]
fn a_percentage_height_is_not_stretched_in_a_flex_container() {
    let content = "<div style='width:9px;height:20px'></div>";
    for (container, item, expected) in [
        ("", "", "9x60"),
        ("", "height:100%", "9x20"),
        ("", "height:calc(100% - 5px)", "9x20"),
        ("", "height:100%;display:grid", "9x20"),
        ("min-height:90px", "height:100%", "9x20"),
        ("height:80px", "height:100%", "9x80"),
        ("", "min-height:100%", "9x60"),
    ] {
        let body = format!(
            "<div style='display:flex;{container}'><div style='height:60px'></div>\
             <div class=m style='{item}'>{content}</div></div>"
        );
        assert_eq!(sizes(&body), expected, "{container} {item}");
    }
}
