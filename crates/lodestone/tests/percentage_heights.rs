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
