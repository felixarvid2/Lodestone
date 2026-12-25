//! Inline `<svg>`: the size of its box, and what it is painted with (the computed styles of its
//! elements, and what it refers to elsewhere in the document).

use lodestone::{
    AllowAll, Engine, EngineConfig, FindOptions, Frame, InputEvent, Url, View, ViewConfig,
    ViewEvent,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Page scripts need the stack of the shell's main thread.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load_at(html: &str, scale_factor: f32) -> (View, Vec<String>) {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    let m = messages(&v.drain_events());
    (v, m)
}

fn load(body: &str) -> View {
    let head = "<!DOCTYPE html><style>body{margin:0;background:#fff}svg{display:block}</style>";
    load_at(&format!("{head}{body}"), 1.0).0
}

fn messages(events: &[ViewEvent]) -> Vec<String> {
    let text = |e: &ViewEvent| match e {
        ViewEvent::Console { message, .. } => Some(message.clone()),
        _ => None,
    };
    events.iter().filter_map(text).collect()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

/// Runs `src` and gives the pixel at (`x`, `y`) after it.
fn after(v: &mut View, src: &str, x: u32, y: u32) -> [u8; 4] {
    assert!(v.evaluate_script(src));
    px(&v.render(), x, y)
}

/// The sizes are those of Chromium.
#[test]
fn the_box_has_the_size_of_a_replaced_element() {
    big_stack(|| {
        let page = r##"<!DOCTYPE html><style>body{margin:0;font:16px/20px sans-serif}.w{width:300px}.f{display:flex;width:300px}.g{display:grid;grid-template-columns:200px;grid-template-rows:80px}.r{position:relative;width:200px;height:80px}.a{position:absolute;inset:0}</style>
<div class=w><svg id=none></svg></div>
<div class=w><svg id=ratio viewBox="0 0 20 10" style="display:block"></svg></div>
<div class=w><svg id=attrs width=40 height=30 viewBox="0 0 20 10"></svg></div>
<div class=w><svg id=onlyw width=40 viewBox="0 0 20 10"></svg></div>
<div class=w><svg id=onlyh height=40 viewBox="0 0 20 10"></svg></div>
<div class=w><svg id=css width=40 height=30 style="width:50%;height:auto" viewBox="0 0 20 10"></svg></div>
<div class=w><svg id=em width=2em height=1em></svg></div>
<div class=f><svg id=flex viewBox="0 0 24 24" style="height:24px"></svg><span style="flex:1"></span></div>
<div class=f><svg id=grow viewBox="0 0 30 10" style="flex:1"></svg></div>
<div class=g><svg id=grid viewBox="0 0 30 10"></svg></div>
<div class=r><svg id=abs class=a viewBox="0 0 30 10" style="width:100%;height:100%"></svg></div>
<div class=r><svg id=absw class=a viewBox="0 0 30 10" style="width:60px"></svg></div>
<noscript>never shown</noscript>
<script>
            for (const s of document.querySelectorAll("svg")) {
                const r = s.getBoundingClientRect();
                console.log(s.id, r.width.toFixed(1), r.height.toFixed(1));
            }
            </script>"##;
        let (mut v, sizes) = load_at(page, 1.0);
        assert_eq!(
            sizes,
            [
                "none 300.0 150.0",
                "ratio 300.0 150.0",
                "attrs 40.0 30.0",
                "onlyw 40.0 20.0",
                "onlyh 80.0 40.0",
                "css 150.0 112.5",
                "em 32.0 16.0",
                "flex 24.0 24.0",
                "grow 300.0 100.0",
                "grid 200.0 66.7",
                "abs 200.0 80.0",
                "absw 60.0 20.0",
            ]
        );
        assert_eq!(v.find("never shown", FindOptions::default()).matches, 0);
    });
}

/// A drawing with a ratio of 2 in a flex container of 500 px. The sizes are those of Chromium.
#[test]
fn height_limits_and_stretched_heights_reach_the_width_through_the_ratio() {
    big_stack(|| {
        let mut page = String::from(
            "<!DOCTYPE html><style>.w{display:flex;width:500px}\
             svg{display:block}.h{height:60px}.c{flex-direction:column}.s{align-items:start}\
             .i{display:inline-block;width:auto}.g{display:grid}</style>",
        );
        let cases = [
            ("", "", "500x250"),
            ("", "max-height:40px", "80x40"),
            ("", "max-height:40px;max-width:100%", "80x40"),
            ("", "max-height:40px;min-width:120px", "120x40"),
            ("", "max-height:40px;flex:1", "500x40"),
            ("s", "max-height:40px", "80x40"),
            ("c", "max-height:40px", "500x40"),
            ("c s", "max-height:40px", "80x40"),
            ("h", "", "120x60"),
            ("h s", "", "500x250"),
            ("h", "max-height:40px", "80x40"),
            ("h", "max-height:50%", "60x30"),
            ("h", "margin:10px", "80x40"),
            ("h", "margin:auto 0", "500x250"),
            ("i", "min-height:300px", "600x300"),
            ("g", "max-height:50%", "250x125"),
            ("g h", "max-height:100%", "120x60"),
        ];
        for (class, style, _) in cases {
            page += &format!(
                "<div class='w {class}'><svg viewBox='0 0 200 100' style='{style}'></svg></div>"
            );
        }
        page += "<script>for (const s of document.querySelectorAll('svg')) {
            const r = s.getBoundingClientRect();
            console.log(Math.round(r.width) + 'x' + Math.round(r.height));
        }</script>";
        let (_, sizes) = load_at(&page, 1.0);
        for ((class, style, expected), got) in cases.into_iter().zip(sizes) {
            assert_eq!(got, expected, "{class} | {style}");
        }
    });
}

const BOX: &str = "viewBox='0 0 10 10' style='width:100px;height:100px'";

#[test]
fn sheets_and_attributes_paint_it() {
    big_stack(|| {
        let f = load(&format!(
            "<style>a:not(.x) .i{{color:lime}}.i path{{fill:currentColor}}.i rect{{stroke:blue}}</style>
             <a><svg class=i {BOX}><path d='M0 0h5v10h-5z'/>
             <rect x=6 y=1 width=3 height=8 fill=red stroke-width=1 /></svg></a>"
        ))
        .render();
        assert_eq!(px(&f, 20, 50), LIME);
        assert_eq!(px(&f, 75, 50), RED);
        assert_eq!(px(&f, 60, 50), BLUE);
        assert_eq!(px(&f, 99, 50), WHITE);
    });
}

/// It is drawn at the size it is shown in, so its edges are sharp.
#[test]
fn it_is_drawn_at_the_scale_of_the_screen() {
    big_stack(|| {
        let page = "<!DOCTYPE html><style>body{margin:0}svg{display:block}</style>
            <svg viewBox='0 0 4 4' style='width:100px;height:100px'><path fill=blue d='M0 0h2v4h-2z'/></svg>";
        let (mut v, _) = load_at(page, 2.0);
        let f = v.render();
        assert_eq!(px(&f, 99, 100), BLUE);
        assert_eq!(px(&f, 100, 100), WHITE);
    });
}

#[test]
fn changed_styles_redraw_it() {
    big_stack(|| {
        let mut v = load(&format!(
            "<style>path{{fill:red}}#w:hover path{{fill:lime}}.on path{{fill:blue}}</style>
             <div id=w style='width:100px'><svg {BOX}><path d='M0 0h10v10h-10z'/></svg></div>"
        ));
        assert_eq!(px(&v.render(), 50, 50), RED);
        v.send_input(InputEvent::PointerMove { x: 50.0, y: 50.0 });
        assert_eq!(px(&v.render(), 50, 50), LIME);
        v.send_input(InputEvent::PointerMove { x: 50.0, y: 200.0 });
        assert_eq!(px(&v.render(), 50, 50), RED);
        assert_eq!(after(&mut v, "w.className='on'", 50, 50), BLUE);
        let shrink = "document.querySelector('svg').style.width='40px'";
        assert_eq!(after(&mut v, shrink, 50, 50), WHITE);
        assert_eq!(px(&v.render(), 20, 50), BLUE);
        assert_eq!(
            after(&mut v, "document.querySelector('path').remove()", 20, 50),
            WHITE
        );
    });
}

#[test]
fn another_base_leaves_it() {
    big_stack(|| {
        let mut v = load(
            "<svg id=s width=50 height=50><rect id=r width=50 height=50 fill=#f00></rect></svg>",
        );
        assert_eq!(px(&v.render(), 25, 25), RED);
        let base = "const b=document.createElement('base');b.href='/x/';document.head.append(b)";
        assert_eq!(after(&mut v, base, 25, 25), RED);
        let blue = "document.getElementById('r').setAttribute('fill','#00f')";
        assert_eq!(after(&mut v, blue, 25, 25), BLUE);
    });
}

#[test]
fn what_it_refers_to_can_be_elsewhere_in_the_document() {
    big_stack(|| {
        let mut v = load(&format!(
            "<style>.dot{{fill:currentColor}}.g{{fill:url(#grad)}}</style>
             <svg width=0 height=0><symbol id=s viewBox='0 0 10 10'><path class=dot d='M0 0h10v10h-10z'/></symbol>
             <linearGradient id=grad><stop stop-color=blue /></linearGradient></svg>
             <svg {BOX} color=lime><use href='#s'/></svg>
             <svg {BOX}><path class=g d='M0 0h10v10h-10z'/></svg>"
        ));
        let f = v.render();
        assert_eq!(px(&f, 50, 50), LIME);
        assert_eq!(px(&f, 50, 150), BLUE);
        let edit = "document.querySelector('stop').setAttribute('stop-color','red')";
        assert_eq!(after(&mut v, edit, 50, 150), RED);
    });
}

/// A sheet of many rules, as sites have, does not keep it from being drawn.
#[test]
fn a_long_sheet_does_not_matter() {
    big_stack(|| {
        let rules: String = (0..3000)
            .map(|i| format!(".c{i}{{fill:red;clip-path:none}}"))
            .collect();
        let f = load(&format!(
            "<style>{rules}.i{{fill:lime}}</style><svg class=i {BOX}><path d='M0 0h10v10h-10z'/></svg>"
        ))
        .render();
        assert_eq!(px(&f, 50, 50), LIME);
    });
}

#[test]
fn a_mask_shows_what_is_light() {
    big_stack(|| {
        let f = load(&format!(
            "<svg {BOX}><mask id=m><path fill=white d='M0 0h5v10h-5z'/><path fill=black d='M5 0h5v10h-5z'/></mask>
             <path mask='url(#m)' fill=blue d='M0 0h10v10h-10z'/></svg>"
        ))
        .render();
        assert_eq!(px(&f, 25, 50), BLUE);
        assert_eq!(px(&f, 75, 50), WHITE);
    });
}

/// A drawing is kept through changes to the rest of the page, and only through those: after
/// every step it is what it would be if the page were drawn from the start.
#[test]
fn the_rest_of_the_page_leaves_it() {
    big_stack(|| {
        let mut v = load(
            r##"<style>.r{fill:red}.b rect{fill:blue}.w svg{width:40px}.c{color:lime}.in{color:blue}</style>
<svg style="display:none"><symbol id=s viewBox="0 0 10 10"><rect id=sr class=r width=10 height=10 /></symbol></svg>
<p id=p>text</p>
<div id=d><svg id=v width=20 height=20><rect id=o class=r width=20 height=20 /></svg></div>
<div id=e class=c><svg width=20 height=20><use href="#s"/></svg><svg width=20 height=20><rect fill=currentColor width=20 height=20 /></svg></div>"##,
        );
        v.render();
        v.debug_check_incremental_layout().unwrap();
        for step in [
            // Another layout around it, other styles beside it.
            "p.textContent = 'more text '.repeat(40)",
            "p.style.color = 'red'",
            "p.style.height = '3px'",
            // Its own size, by itself and by what is around it.
            "v.setAttribute('height', 10)",
            "d.className = 'w'",
            // Its own styles, by itself and by what is around it.
            "o.style.fill = 'lime'",
            "o.style.fill = ''; d.className = 'b'",
            "e.className = 'in'",
            // What it refers to.
            "sr.setAttribute('width', 5)",
            "sr.style.fill = 'blue'; p.style.height = '9px'",
            "sr.remove()",
            // It comes and goes.
            "d.style.display = 'none'",
            "o.setAttribute('x', 3)",
            "d.style.display = ''",
            "e.append(v.cloneNode(true)); v.remove()",
        ] {
            assert!(v.evaluate_script(step), "{step}");
            v.render();
            if let Err(e) = v.debug_check_incremental_layout() {
                panic!("after {step}: {e}");
            }
        }
    });
}

/// Another size brings styles whose pictures nothing asked for before.
#[test]
fn pictures_of_styles_that_start_to_apply() {
    const PICTURE: &str = "url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' \
        width='50' height='50'%3E%3Crect width='50' height='50' fill='%2300f'/%3E%3C/svg%3E\")";
    let mut v = load(&format!(
        "<style>#a{{height:50px}}@media (max-width:300px){{#a{{background:{PICTURE} no-repeat}}\
             #b::before{{content:{PICTURE};display:block;height:50px}}rect{{fill:#0f0}}}}</style>\
             <div id=a></div><div id=b></div>\
             <svg width=50 height=50><rect width=50 height=50 fill=#f00></rect></svg>"
    ));
    assert_eq!(px(&v.render(), 25, 25), WHITE);
    v.resize(ViewConfig {
        width: 300,
        height: 300,
        scale_factor: 1.0,
    });
    let f = v.render();
    assert_eq!(px(&f, 25, 25), BLUE, "background");
    assert_eq!(px(&f, 25, 75), BLUE, "content");
    assert_eq!(px(&f, 25, 125), LIME, "inline");
}

/// Whatever changes, in which one or beside them, each shows what one drawn from scratch does.
#[test]
fn only_those_that_changed_are_drawn_again() {
    big_stack(|| {
        let mut v = load(
            r##"<style>.a rect { fill: red } .b { color: blue } .c > g { opacity: .5 } rect { width: 9px }</style>
<svg class=x style="display:none"><symbol id=s viewBox="0 0 9 9"><rect class=y width=9 height=9 /></symbol>
<linearGradient id=g><stop stop-color=red /><stop offset=1 stop-color=currentColor /></linearGradient></svg>
<div class=x><svg class=x width=20 height=20><g class=y><rect class=y width=9 height=9 fill=currentColor /></g></svg>
<svg class=x width=20 height=20><use href="#s"/></svg></div>
<div class=x><svg class=x width=20 height=20><rect class=y width=9 height=9 style="fill:url(#g)"/></svg>
<svg class=x width=20 height=20><foreignObject class=y width=20 height=20><p class=x><svg class=x width=9 height=9><rect class=y width=9 height=9 /></svg></p></foreignObject></svg></div>
<p class=x>text</p>
<script>
var n = 7;
function r(k) { n = (n * 1103515245 + 12345) % 2147483648; return (n >> 8) % k; }
function any(s) { var all = document.querySelectorAll(s); return all[r(all.length)]; }
function step() {
  var e = any('.x, .y'), y = any('.y');
  switch (r(9)) {
    case 0: e.classList.toggle('a'); break;
    case 1: e.classList.toggle('b'); break;
    case 2: e.classList.toggle('c'); break;
    case 3: e.style.color = ['red', 'lime', ''][r(3)]; break;
    case 4: y.setAttribute(['x', 'height', 'fill'][r(3)], r(9)); break;
    case 5: y.style.opacity = r(3) / 2; break;
    case 6: e.style.display = r(2) ? 'none' : ''; break;
    case 7: { var to = any('svg.x, g.y, symbol'); if (!y.contains(to)) to.append(r(2) ? y : y.cloneNode(true)); break; }
    case 8: { var s = document.getElementById('s'); s.id = ''; any('g.y, symbol').id = 's'; break; }
  }
}
</script>"##,
        );
        for step in 0..400 {
            v.evaluate_script("step(); if (r(3) == 0) step()");
            v.render();
            if let Err(e) = v.debug_check_incremental_layout() {
                panic!("after step {step}: {e}");
            }
        }
    });
}

#[test]
fn an_alt_attribute_does_not_make_an_svg_a_broken_image() {
    let mut v = load(
        "<svg alt='Choose a language' width=50 height=50>\
         <rect width=50 height=50 fill=#f00></rect></svg>",
    );
    assert_eq!(px(&v.render(), 5, 5), RED);
    assert_eq!(px(&v.render(), 45, 45), RED);
}

/// `cx`, `r`, `d` and the others are properties too: a rule wins over the attribute, a script can
/// set them in a style, and what is measured follows.
#[test]
fn rules_give_shapes_their_geometry() {
    big_stack(|| {
        let mut v = load(&format!(
            "<style>#c{{cx:2px;cy:20%;r:1px}}#c.big{{r:2px}}#p{{d:path('M5 0h5v3h-5z')}}
             #r{{x:5px;y:50%;width:4px;height:3px}}</style>
             <svg id=s {BOX}><circle id=c cx=9 r=9 fill=red /><path id=p d='M0 9h1v1z' fill=blue />
             <rect id=r width=1 height=1 fill=lime /></svg>"
        ));
        let f = v.render();
        let at = v.evaluate_script_string("const at=c.getBBox();[at.x,at.y,at.width].join()");
        assert_eq!(at.as_deref(), Some("1,1,2"));
        let long = v.evaluate_script_string("String([p,r].map(e=>e.getTotalLength()))");
        assert_eq!(long.as_deref(), Some("16,14"));
        assert_eq!(px(&f, 20, 20), RED);
        assert_eq!(px(&f, 35, 20), WHITE);
        assert_eq!(px(&f, 75, 15), BLUE);
        assert_eq!(px(&f, 5, 95), WHITE);
        assert_eq!(px(&f, 85, 75), LIME);
        assert_eq!(px(&f, 95, 75), WHITE);
        assert_eq!(after(&mut v, "c.classList.add('big')", 35, 20), RED);
        assert_eq!(after(&mut v, "p.style.d='none'", 75, 15), WHITE);
        assert_eq!(after(&mut v, "c.style.cx='8px'", 85, 15), RED);
        let said = v.evaluate_script_string(
            "const s=getComputedStyle(c),b=c.getBBox();[s.cx,s.cy,s.r,s.d,b.x,b.y,b.width].join()",
        );
        assert_eq!(said.as_deref(), Some("8px,20%,2px,none,6,0,4"));
    });
}
