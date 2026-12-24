//! The presentational attributes of older HTML, `<center>` and floated tables. The boxes are
//! those that Chromium gives for the same documents.

use lodestone::{AllowAll, Engine, EngineConfig, View, ViewConfig, ViewEvent};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
    view.load_html(
        &format!("<!DOCTYPE html><body style='margin:0;font:16px/20px monospace'>{html}"),
        "https://example.test/".parse().unwrap(),
    );
    view
}

fn log(view: &mut View) -> Vec<String> {
    view.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } | ViewEvent::ScriptError { message } => {
                Some(message)
            }
            _ => None,
        })
        .collect()
}

/// `id: x width` of every element with an `id`, rounded.
fn boxes(html: &str) -> Vec<String> {
    log(&mut view(&format!(
        "{html}<script>for (const e of document.querySelectorAll('[id]')) {{ \
         const r = e.getBoundingClientRect(); \
         console.log(`${{e.id}}: ${{Math.round(r.x)}} ${{Math.round(r.width)}}`) }}</script>"
    )))
}

#[test]
fn center_and_align_place_blocks_and_tables() {
    assert_eq!(
        boxes(
            "<center><table id=a width=200><tr><td id=b><div id=c style=width:40px>x</div>\
             </table><div id=d style=width:100px></div>\
             <div id=e style='width:100px;margin-left:20px'></div>\
             <div id=f style='width:100px;margin-left:auto'></div></center>\
             <div align=right><div id=g style=width:50px></div></div>\
             <div align=left dir=rtl><div id=h style=width:50px></div></div>\
             <center dir=rtl><div id=i style=width:50px></div></center>\
             <div style=text-align:center><div id=j style=width:50px></div></div>\
             <center><div id=k style=width:900px></div></center>"
        ),
        [
            "a: 300 200",
            "b: 302 196",
            // What places the table does not place what is in it.
            "c: 303 40",
            "d: 350 100",
            "e: 360 100",
            "f: 700 100",
            "g: 750 50",
            "h: 0 50",
            "i: 375 50",
            "j: 0 50",
            "k: 0 900",
        ]
    );
}

#[test]
fn tables_and_cells_take_align() {
    assert_eq!(
        boxes(
            "<table id=a align=center width=50% cellspacing=0><tr align=right><td id=b>\
             <div id=c style=width:10px></div><td id=d align=center width=100>\
             <div id=e style=width:10px></div></table>\
             <table id=f align=right width=100></table><table id=g align=left width=100></table>\
             <hr id=h align=right width=100>"
        ),
        [
            "a: 200 400",
            "b: 200 298",
            "c: 487 10",
            "d: 498 102",
            "e: 544 10",
            "f: 700 100",
            "g: 0 100",
            "h: 698 102",
        ]
    );
}

#[test]
fn floated_tables_float() {
    assert_eq!(
        boxes(
            "<table id=a style='float:right;margin:0 10px' cellspacing=0><caption>a \
             caption</caption><tr><td>float</table>\
             <table id=b style=float:right width=100><tr><td></table>\
             <table id=c align=left width=40%><tr><td>r</table><p id=d>beside <span id=e>it</span>"
        ),
        [
            // As wide as the longest word of its caption.
            "a: 723 67",
            "b: 613 100",
            "c: 0 320",
            "d: 0 800",
            "e: 387 19",
        ]
    );
}

#[test]
fn attributes_lose_to_rules_and_change_with_the_attribute() {
    let mut view = view(
        "<style>.r { background: red; vertical-align: top }</style>\
         <table bgcolor=f0f0f0 cellpadding=3 border=2><tr><td bgcolor=ff6600 valign=bottom nowrap>x\
         <td class=r bgcolor=ff6600 valign=bottom>y</table>\
         <font color=#00f size=+1 face='Arial, serif'>f</font><ol type=A></ol>\
         <script>const t = document.querySelector('table'), \
         css = (e, ...p) => console.log(p.map(p => getComputedStyle(e)[p]).join(' '));\
         css(t, 'backgroundColor', 'borderTopWidth', 'borderTopStyle');\
         for (const td of document.querySelectorAll('td')) \
         css(td, 'backgroundColor', 'verticalAlign', 'whiteSpace', 'paddingTop', 'borderTopStyle');\
         css(document.querySelector('font'), 'color', 'fontSize', 'fontFamily');\
         css(document.querySelector('ol'), 'listStyleType');\
         t.setAttribute('cellpadding', '7'); t.removeAttribute('border');\
         css(document.querySelector('td'), 'paddingTop', 'borderTopStyle')</script>",
    );
    assert_eq!(
        log(&mut view),
        [
            "rgb(240, 240, 240) 2px outset",
            "rgb(255, 102, 0) bottom nowrap 3px inset",
            "rgb(255, 0, 0) top normal 3px inset",
            "rgb(0, 0, 255) 18px Arial, serif",
            "upper-alpha",
            "7px none",
        ]
    );
}

/// Only a missing URL attribute gives nothing: an empty one is the address of the document.
#[test]
fn an_empty_url_attribute_is_the_address_of_the_document() {
    let mut v = view(
        "<script>const wrong=[];
        for(const pair of ['a href','area href','img src','img longDesc','img lowsrc','script src',
            'iframe src','iframe longDesc','frame src','embed src','object data','object codeBase',
            'video src','video poster','audio src','source src','track src','input src','link href',
            'blockquote cite','q cite','ins cite']){
            const [tag,key]=pair.split(' '),e=document.createElement(tag),before=e[key];
            e.setAttribute(key,'');
            if(before!==''||e[key]!==document.URL)wrong.push(pair+' '+e[key]);
        }
        console.log(document.URL+wrong.join())</script>",
    );
    assert_eq!(log(&mut v), ["https://example.test/"]);
}

/// The text of a broken image in a line has the size of a text, whatever ratio the image is given;
/// any other broken image keeps the place of the image, and grows with its text.
#[test]
fn the_ratio_of_an_image_does_not_size_its_alternative_text() {
    let mut v = view(
        "<style>img{width:100px;height:auto}</style>
        <div><img src=data:image/png,x width=400 height=300 alt='Some text'></div>
        <div><img src=data:image/png,x alt='Some text' style='aspect-ratio:2'></div>
        <div><img src=data:image/png,x width=400 height=300 alt=''></div>
        <div><img src=data:image/png,x width=400 height=300></div>
        <div><img src=data:image/png,x width=400 height=300 alt='Some text' style='display:block'></div>
        <div style='display:flex'><img src=data:image/png,x width=400 height=300 alt='Some text'></div>
        <div><img src=data:image/png,x width=400 height=40 alt='Some text'
          style='display:inline-block;width:20px'></div>
        <div><img src=data:image/png,x width=400 height=40 alt='Some text'
          style='display:block;width:20px;overflow:hidden'></div>
        <script>console.log([...document.images].map(i => i.offsetHeight).join())</script>",
    );
    assert_eq!(log(&mut v), ["20,20,75,75,75,75,56,2"]);
}

/// Elements with the same rules share a style, but not what follows from their names: a `<br>` has
/// no box with `display: contents`, a `<span>` keeps its text.
#[test]
fn what_a_name_makes_of_a_style_is_not_shared() {
    let mut v = view(
        "<style>.c{display:contents} .t{display:table-cell} .l{display:list-item;padding:3px}</style>
        <p><br class=c>a<span class=c>b</span><img class=c><b class=c>c</b></p>
        <p><meter class=t></meter><span class=t></span><button class=l></button><i class=l></i></p>
        <p><input class=l type=checkbox><input class=l><u class=l></u></p>
        <script>const seen = [...document.querySelectorAll('.c, .t, .l')].map(e =>
            getComputedStyle(e).display);
        console.log(seen.join());
        console.log(document.querySelector('p').innerText.trim());
        console.log([...document.querySelectorAll('.l')].map(e => getComputedStyle(e).paddingTop).join())
        </script>",
    );
    assert_eq!(
        log(&mut v),
        [
            "none,contents,none,contents,inline-block,table-cell,block,list-item,block,block,list-item",
            "abc",
            "3px,3px,0px,3px,3px"
        ]
    );
}
