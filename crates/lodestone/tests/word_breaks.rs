//! `<wbr>`, and kerning between elements. The widths and heights are Chromium's for the same
//! pages, in the same fonts.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

fn said(html: &str) -> Vec<String> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
    view.load_html(html, Url::parse("https://a.test/").unwrap());
    view.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

/// The size of the `<div>` around each of `parts`, 60 px wide unless its class says `w`.
fn sizes(parts: &[&str]) -> Vec<String> {
    said(&format!(
        "<!DOCTYPE html><style>div{{font:16px Arial;width:60px}}.w{{width:max-content}}
        .m{{width:min-content}}.n{{white-space:nowrap}}.p{{white-space:pre-wrap}}
        .g::after{{content:'zz'}}</style>{}
        <script>for(const d of document.querySelectorAll('div')){{
        const r=d.getBoundingClientRect();
        console.log(r.width.toFixed(0)+' '+r.height+' '+JSON.stringify(d.innerText))}}</script>",
        parts.concat()
    ))
}

#[test]
fn a_line_can_break_at_wbr() {
    let got = sizes(&[
        "<div>abcdefg<wbr>hijkl</div>",
        "<div class=n>abcdefg<wbr>hijkl</div>",
        "<div><nobr>abcdefg<wbr>hijkl</nobr></div>",
        "<div class=p>ab <wbr> cdefg<wbr>hijkl</div>",
        "<div>abcd<wbr>/efgh<wbr>/ijk<wbr>.x</div>",
        "<div class=m>rr<wbr>rr</div>",
        "<div>abcdefg<wbr style='display:none'>hijkl</div>",
    ]);
    assert_eq!(
        got,
        [
            "60 36 \"abcdefghijkl\"",
            "60 36 \"abcdefghijkl\"",
            "60 36 \"abcdefghijkl\"",
            "60 54 \"ab  cdefghijkl\"",
            "60 54 \"abcd/efgh/ijk.x\"",
            "11 36 \"rrrr\"",
            "60 18 \"abcdefghijkl\"",
        ]
    );
}

#[test]
fn wbr_takes_no_room() {
    let got = sizes(&[
        "<div class=w>a <wbr> b</div>",
        "<div class=w>a<wbr> b</div>",
        "<div class=w style='letter-spacing:5px'>a<wbr>b</div>",
        "<div class=w>a<wbr class=g>b</div>",
        "<div class=w style='display:flex'>a<wbr>b</div>",
    ]);
    assert_eq!(
        got,
        [
            "22 18 \"a b\"",
            "22 18 \"a b\"",
            "28 18 \"ab\"",
            "18 18 \"ab\"",
            "18 18 \"ab\"",
        ]
    );
}

/// Text kerns with that of the next element when both have one font and nothing is between.
#[test]
fn text_kerns_across_elements() {
    let got = said(
        "<!DOCTYPE html><style>div{font:100px Arial;width:max-content}.m{width:min-content}</style>
        <div>r,</div><div><a>r</a>,</div><div class=m><a>r</a>,</div><div>r<i style='font-style:normal'>,</i></div>
        <div>r<!-- -->,</div><div><a style='border:0 solid'>r</a>,</div><div>r<a></a>,</div>
        <div><a style='padding-right:1px'>r</a>,</div><div><a style='letter-spacing:1px'>r</a>,</div>
        <div><a style='font-size:101px'>r</a>,</div><div><a style='vertical-align:3px'>r</a>,</div>
        <div>r<br>,</div><div>r<wbr>,</div>
        <script>const w=[...document.querySelectorAll('div')].map(d=>d.getBoundingClientRect().width);
        console.log(w.slice(1,7).map(x=>Math.abs(x-w[0])<.1).join());
        console.log(w.slice(7).map(x=>x>w[0]+5||x<w[0]-5).join());
        // Where the comma is, too.
        const [a,b]=[0,1].map(i=>{const r=document.createRange(),t=document.querySelectorAll('div')[i].lastChild;
        r.setStart(t,t.length-1);r.setEnd(t,t.length);return r.getBoundingClientRect().x});
        console.log(Math.abs(a-b)<.1);</script>",
    );
    assert_eq!(
        got,
        [
            "true,true,true,true,true,true",
            "true,true,true,true,true,true",
            "true"
        ]
    );
}
