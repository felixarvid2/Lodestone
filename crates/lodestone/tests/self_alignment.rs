//! `justify-self`, `justify-items`, `align-self` and `align-items` with values that depend on a
//! direction: `left`, `right`, `self-start` and `self-end`. The expected values are those of
//! Chromium.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

/// Page scripts need the stack of the shell's main thread.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[test]
fn sides_and_own_directions_place_items() {
    let html = r#"<!DOCTYPE html><style>body{margin:0}.g{display:grid;grid-template-columns:100px 100px 100px;width:300px}.g div,.f div{width:50px;height:20px}.f{display:flex;flex-direction:column;width:200px}
.r{direction:rtl}.l{direction:ltr}.p{position:relative;width:200px;height:20px}.p div{position:absolute;left:0;right:0;width:50px;height:20px}</style>
<div class=g><div style="justify-self:right">1</div><div style="justify-self:left">2</div><div style="justify-self:self-end">3</div></div>
<div class="g r"><div style="justify-self:right">4</div><div style="justify-self:left">5</div><div class=l style="justify-self:self-start">6</div></div>
<div class="g" style="justify-items:right"><div>7</div><div style="justify-self:safe right">8</div><div style="justify-self:unsafe left">9</div></div>
<div class="g"><div class=r style="justify-self:self-start">10</div><div class=r style="justify-self:self-end">11</div><div class=r style="justify-self:start">12</div></div>
<div class="g" style="height:60px;align-items:self-end"><div>13</div><div style="align-self:self-start">14</div></div>
<div class="f"><div class=r style="align-self:self-start">15</div><div style="align-self:self-end">16</div></div>
<div class="f r"><div class=l style="align-self:self-start">17</div><div style="align-self:self-start">18</div></div>
<div class=p><div style="justify-self:right">19</div></div><div class="p r"><div style="justify-self:right">20</div></div><div class="p r"><div style="justify-self:left">21</div></div><div class="p"><div class=r style="justify-self:self-start">22</div></div>
<script>
console.log([...document.querySelectorAll('div div')].map(x => {
    const r = x.getBoundingClientRect();
    return r.x + ' ' + r.y;
}).join());
const own = getComputedStyle(document.querySelectorAll('div div')[2]).justifySelf;
const has = [['justify-self', 'safe left'], ['align-self', 'left'], ['align-items', 'self-start'],
    ['align-self', 'unsafe self-end'], ['justify-items', 'right'], ['justify-content', 'self-end'],
    ['align-content', 'self-end']].map(([k, v]) => CSS.supports(k, v));
console.log(own, has.join());
</script>"#;
    big_stack(move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let config = ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        };
        let mut v = engine.create_view(config, Box::new(AllowAll));
        v.load_html(html, Url::parse("https://a.test/").unwrap());
        let events = v.drain_events().into_iter();
        let log: Vec<_> = events
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        let places = "50 0,100 0,250 0,250 20,100 20,0 20,50 40,150 40,200 40,50 60,100 60,200 60,0 120,100 80,150 140,150 160,0 180,150 200,150 220,150 240,0 260,150 280";
        assert_eq!(
            log,
            [places, "self-end true,false,true,true,true,false,false"]
        );
    });
}

/// The expected `(x, y, width, height)` of an absolutely positioned box with `inset: 0` in a
/// 40x40 containing block and a 20x20 content child, for one self-alignment value on `prop`
/// (`"justify-self"` or `"align-self"`). `container` and `item` are the given writing mode and
/// direction. The rules are CSS Positioned Layout 3 §4.1, §4.3 and CSS Box Alignment 3 §6.1.2,
/// §6.2.2.
fn expected_abspos(
    prop: &str,
    value: &str,
    container: (&str, bool),
    item: (&str, bool),
) -> (u32, u32, u32, u32) {
    let (cwm, crtl) = container;
    let (iwm, irtl) = item;
    let c_vertical = cwm != "horizontal-tb";
    let axis_vertical = if prop == "justify-self" {
        c_vertical
    } else {
        !c_vertical
    };
    let start_is_min = |wm: &str, rtl: bool| {
        let inline = axis_vertical == (wm != "horizontal-tb");
        if inline { !rtl } else { wm != "vertical-rl" }
    };
    let start = |wm: &str, rtl: bool| if start_is_min(wm, rtl) { 0 } else { 1 };
    let (cs, is) = (start(cwm, crtl), start(iwm, irtl));
    // `normal`/`stretch` fill an auto size; the other alignment values shrink to fit and place
    // the box in the remaining space.
    let (offset, size) = match value {
        "stretch" => (0, 40),
        "center" => (10, 20),
        "start" | "baseline" => (cs * 20, 20),
        "end" | "last baseline" => ((1 - cs) * 20, 20),
        "self-start" => (is * 20, 20),
        "self-end" => ((1 - is) * 20, 20),
        "left" => (0, 20),
        "right" => (20, 20),
        _ => unreachable!(),
    };
    // The other axis is `normal`, so its auto size stretches to the containing block.
    if axis_vertical {
        (0, offset, 40, size)
    } else {
        (offset, 0, size, 40)
    }
}

fn abspos_self_alignment(prop: &str, values: &[&str]) {
    let modes = ["horizontal-tb", "vertical-lr", "vertical-rl"];
    let dirs = [false, true];
    let mut html = String::from(
        "<!DOCTYPE html><style>body{margin:0}\
         .c{position:absolute;left:0;top:0;width:40px;height:40px;padding:0;border:0}\
         .i{position:absolute;inset:0;margin:0}.i>b{display:block;width:20px;height:20px;margin:0}\
         </style>",
    );
    let mut expected = Vec::new();
    for cwm in modes {
        for crtl in dirs {
            for iwm in modes {
                for irtl in dirs {
                    for value in values {
                        html.push_str(&format!(
                            "<div class=c style='writing-mode:{cwm};direction:{}'><div class=i \
                             style='writing-mode:{iwm};direction:{};{prop}:{value}'><b></b></div></div>",
                            if crtl { "rtl" } else { "ltr" },
                            if irtl { "rtl" } else { "ltr" },
                        ));
                        expected.push(expected_abspos(prop, value, (cwm, crtl), (iwm, irtl)));
                    }
                }
            }
        }
    }
    html.push_str(
        "<script>console.log([...document.querySelectorAll('.c')].map(c=>{\
         const r=c.firstElementChild.getBoundingClientRect(),b=c.getBoundingClientRect();\
         return [r.x-b.x,r.y-b.y,r.width,r.height].map(v=>Math.round(v)).join(' ');\
         }).join(';'));</script>",
    );
    let expected = expected
        .iter()
        .map(|(x, y, w, h)| format!("{x} {y} {w} {h}"))
        .collect::<Vec<_>>()
        .join(";");
    big_stack(move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let config = ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        };
        let mut v = engine.create_view(config, Box::new(AllowAll));
        v.load_html(&html, Url::parse("https://a.test/").unwrap());
        let log: Vec<_> = v
            .drain_events()
            .into_iter()
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        assert_eq!(log, [expected]);
    });
}

#[test]
fn abspos_justify_self_aligns_in_the_containing_block_inline_axis() {
    abspos_self_alignment(
        "justify-self",
        &[
            "start",
            "center",
            "end",
            "baseline",
            "last baseline",
            "self-start",
            "self-end",
            "left",
            "right",
            "stretch",
        ],
    );
}

#[test]
fn abspos_align_self_aligns_in_the_containing_block_block_axis() {
    abspos_self_alignment(
        "align-self",
        &[
            "start",
            "center",
            "end",
            "baseline",
            "last baseline",
            "self-start",
            "self-end",
            "stretch",
        ],
    );
}

/// `normal` and `stretch` only stretch an `auto` size; a specified size stays as specified and
/// the box falls back to the flow-start edge (CSS Position 3 §4.1, §4.3).
#[test]
fn abspos_stretch_keeps_a_specified_size_and_starts() {
    let cases = [
        ("horizontal-tb", "ltr", "justify-self:stretch", "0 0 10 10"),
        ("horizontal-tb", "rtl", "justify-self:stretch", "30 0 10 10"),
        ("vertical-lr", "ltr", "justify-self:stretch", "0 0 10 10"),
        ("vertical-rl", "ltr", "justify-self:stretch", "30 0 10 10"),
        ("horizontal-tb", "ltr", "justify-self:center", "15 0 10 10"),
        ("horizontal-tb", "rtl", "justify-self:center", "15 0 10 10"),
        ("horizontal-tb", "ltr", "align-self:center", "0 15 10 10"),
    ];
    let mut html = String::from(
        "<!DOCTYPE html><style>body{margin:0}\
         .c{position:absolute;left:0;top:0;width:40px;height:40px;padding:0;border:0}\
         .i{position:absolute;inset:0;margin:0;width:10px;height:10px}</style>",
    );
    for (wm, dir, style, _) in cases {
        html.push_str(&format!(
            "<div class=c style='writing-mode:{wm};direction:{dir}'><div class=i \
             style='writing-mode:{wm};direction:{dir};{style}'></div></div>"
        ));
    }
    html.push_str(
        "<script>console.log([...document.querySelectorAll('.c')].map(c=>{\
         const r=c.firstElementChild.getBoundingClientRect(),b=c.getBoundingClientRect();\
         return [r.x-b.x,r.y-b.y,r.width,r.height].map(v=>Math.round(v)).join(' ');\
         }).join(';'));</script>",
    );
    let expected = cases.iter().map(|c| c.3).collect::<Vec<_>>().join(";");
    big_stack(move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let config = ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        };
        let mut v = engine.create_view(config, Box::new(AllowAll));
        v.load_html(&html, Url::parse("https://a.test/").unwrap());
        let log: Vec<_> = v
            .drain_events()
            .into_iter()
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        assert_eq!(log, [expected]);
    });
}
