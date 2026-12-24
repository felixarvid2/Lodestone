//! `display: -webkit-box`, and an `<svg>` as a flex item. The numbers are Chromium's for the same
//! page.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

/// `display x,y,width,height` of the children of every `div`, from its corner.
fn children(body: &str) -> Vec<String> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
    let page = format!(
        "<!DOCTYPE html><style>body{{font:16px Arial}}p{{margin:16px 0}}
        .b{{display:-webkit-box;-webkit-box-orient:vertical;width:200px}}
        .h{{-webkit-box-orient:horizontal}}s{{display:inline-block}}
        .f{{display:flex;box-sizing:border-box;width:32px;padding:0 12px}}</style>{body}
        <script>for(const d of document.querySelectorAll('div')){{
        const r=d.getBoundingClientRect();
        console.log([...d.children].map(e=>{{const s=e.getBoundingClientRect();
        return getComputedStyle(e).display+' '+[s.x-r.x,s.y-r.y,s.width,s.height]
        .map(Math.round)}}).join(' '))}}</script>"
    );
    view.load_html(&page, Url::parse("https://a.test/").unwrap());
    (view.drain_events().into_iter())
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

#[test]
fn inline_children_of_a_webkit_box_stay_on_a_line() {
    let said = children(
        "<div class=b><i>aa</i><b>bb</b> cc</div>\
         <div class='b h'><i>aa</i><p>pp</p><b>bb</b> cc</div>\
         <div class=b><i>aa</i><p>pp</p><b>bb</b></div>\
         <div class=b><s>aa</s><s>bb</s></div>\
         <div class=b><i style='float:left'>aa</i><b>bb</b></div>",
    );
    assert_eq!(
        said,
        [
            "inline 0,0,18,17 inline 18,0,20,17",
            "inline 0,0,18,17 block 18,16,18,18 inline 36,0,20,17",
            "inline 0,0,18,17 block 0,34,200,18 inline 0,68,20,17",
            "inline-block 0,0,18,18 inline-block 18,0,18,18",
            "block 0,0,200,18 inline 0,18,20,17",
        ]
    );
}

#[test]
fn an_svg_with_visible_overflow_does_not_shrink() {
    let svg = |more: &str| format!("<div class=f><svg width=16 height=16 {more}></svg></div>");
    let said = children(
        &[
            svg(""),
            svg("overflow=visible"),
            svg("style=overflow:visible"),
        ]
        .concat(),
    );
    assert_eq!(
        said,
        ["block 12,0,8,16", "block 12,0,16,16", "block 12,0,16,16"]
    );
}
