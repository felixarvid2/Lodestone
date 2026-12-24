//! Pages without a doctype, or with an old one (<https://quirks.spec.whatwg.org/>). The numbers
//! are Chromium's for the same pages, in the same fonts.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

const STYLE: &str = "<style>body{font:20px/30px Arial}i{font:10px/12px Arial}</style>";
const LIMITED: &str = "<!DOCTYPE HTML PUBLIC '-//W3C//DTD HTML 4.01 Transitional//EN' \
                       'http://www.w3.org/TR/html4/loose.dtd'>";
const STANDARD: &str = "<!DOCTYPE html>";

fn said(html: &str) -> String {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(
        ViewConfig {
            width: 600,
            height: 400,
            ..Default::default()
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://a.test/").unwrap());
    let said: Vec<String> = (view.drain_events().into_iter())
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    said.join(" ")
}

/// The top and height of the root element, the `body` and every element with an `m` attribute.
fn places(doctype: &str, body: &str) -> String {
    said(&format!(
        "{doctype}{STYLE}{body}<script>onload=()=>{{
        for(const e of document.querySelectorAll('html,body,[m]')){{
        const r=e.getBoundingClientRect();
        console.log(Math.round(r.y)+','+Math.round(r.height))}}}}</script>"
    ))
}

#[test]
fn only_the_text_on_a_line_makes_it_high() {
    let lines = "<div m><i>x</i></div><div m><i>x</i> y</div>\
                 <div m><b style='padding-left:1px'><i>x</i></b></div>\
                 <div m><b style='line-height:50px'><i>x</i></b></div>\
                 <li m><i>x</i></li><div m><br></div>";
    let quirky = "8,12 20,30 50,30 80,12 92,30 122,30";
    assert_eq!(places("", lines), format!("0,400 8,384 {quirky}"));
    assert_eq!(places(LIMITED, lines), format!("0,160 8,144 {quirky}"));
    assert_eq!(
        places(STANDARD, lines),
        "0,216 8,200 8,30 38,30 68,30 98,50 148,30 178,30"
    );
}

#[test]
fn a_table_has_its_own_font_and_no_margins_at_the_start_of_cells() {
    let table = "<table m><td>a</table>\
                 <table style='font:italic 9px Arial;margin:0;border-spacing:0' m>\
                 <td style='padding:0' m><p m>a</p>\
                 <td style='padding:0' m><h1 style='font-size:20px' m>a</h1>\
                 <td style='padding:0' m><p style='margin:1em 0' m>a</p>\
                 <td style='padding:0' m><p></p><div m>a</div></table>";
    assert_eq!(
        places("", table),
        "0,400 8,384 8,24 32,36 32,36 45,10 32,36 32,23 32,36 45,10 32,36 45,10"
    );
    assert_eq!(
        places(STANDARD, table),
        "0,102 8,86 8,36 44,50 44,50 64,10 44,50 57,23 44,50 64,10 44,50 68,10"
    );
}

#[test]
fn the_page_fills_the_window_and_percentages_go_by_it() {
    let half = "<div><div style='height:50%' m></div></div>";
    for (doctype, body, want) in [
        ("", "<p m>x</p>", "0,400 8,372 8,30"),
        (STANDARD, "<p m>x</p>", "0,70 20,30 20,30"),
        ("", half, "0,400 8,384 8,192"),
        (STANDARD, half, "0,8 8,0 8,0"),
        (
            "",
            "<body style='position:absolute'><p m>x</p>",
            "0,400 8,30 8,30",
        ),
        (
            "",
            "<div style='height:500px' m></div>",
            "0,516 8,500 8,500",
        ),
        // The width of a text field is that of its border box; a form has a margin below.
        (
            "",
            "<input style='width:100px' m><form style='margin-top:0' m>a</form><div m></div>",
            "0,400 8,372 8,21 29,30 79,0",
        ),
    ] {
        assert_eq!(places(doctype, body), want, "{doctype}{body}");
    }
}

#[test]
fn lengths_need_no_unit_and_colors_no_hash() {
    let page = "<style>a{width:50;color:abcdef;margin:1 2}
                b{width:calc(50);line-height:2;padding:1,2}</style><a></a><b></b><s></s><script>
                const c=(e)=>getComputedStyle(document.querySelector(e));
                const s=document.querySelector('s').style;s.left=7;s.color='12';
                console.log(c('a').width,c('a').color,c('a').marginLeft,
                c('b').width,c('b').lineHeight,c('b').paddingLeft,s.left,c('s').color,
                CSS.supports('width','50'),
                document.styleSheets[0].cssRules[0].style.width)</script>";
    assert_eq!(
        said(page),
        "50px rgb(171, 205, 239) 2px auto 32px 0px 7px rgb(0, 0, 18) false 50px"
    );
    assert_eq!(
        said(&format!("{STANDARD}{page}")),
        "auto rgb(0, 0, 0) 0px auto 32px 0px  rgb(0, 0, 0) false "
    );
}

#[test]
fn the_body_scrolls_the_page() {
    let page = "<div style='height:900px'></div><script>onload=()=>{
                document.body.scrollTop=50;
                for(const e of [document.documentElement,document.body])
                console.log(e.clientHeight,e.scrollHeight,e.scrollTop);
                console.log(scrollY,document.scrollingElement.tagName)}</script>";
    assert_eq!(said(page), "916 916 0 400 916 50 50 BODY");
    assert_eq!(
        said(&format!("{STANDARD}{page}")),
        "400 916 0 900 900 0 0 HTML"
    );
}
