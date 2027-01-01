//! End to end scroll-driven animations: `animation-timeline: scroll(...)`, named
//! `scroll-timeline` and an inactive timeline.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};
use std::time::{Duration, Instant};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter()
        .zip(b)
        .all(|(&x, y)| (i32::from(x) - i32::from(y)).abs() <= tol)
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn scroll_root_timeline_drives_opacity_from_zero_to_one() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:600px}\
        @keyframes fade { from { opacity: 0 } to { opacity: 1 } }\
        #box{position:fixed;left:0;top:0;width:100px;height:100px;background:red;\
             opacity:.5;animation:fade linear;animation-timeline:scroll(root)}\
        </style><div id=box></div>";
    let mut v = view(html);
    let f = v.render();
    assert!(near(px(&f, 50, 50), WHITE, 3), "{:?}", px(&f, 50, 50));

    v.scroll_page_to(200.0);
    let f = v.render();
    let mid = px(&f, 50, 50);
    assert!(
        mid[0] > 240 && (110..=145).contains(&mid[1]) && (110..=145).contains(&mid[2]),
        "{mid:?}"
    );

    v.scroll_page_to(400.0);
    let f = v.render();
    assert!(near(px(&f, 50, 50), RED, 3), "{:?}", px(&f, 50, 50));
}

#[test]
fn inactive_timeline_leaves_the_base_style() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:600px}\
        @keyframes fade { from { opacity: 0 } to { opacity: 1 } }\
        #box{position:fixed;left:0;top:0;width:100px;height:100px;background:red;\
             animation:fade linear;animation-timeline:none}\
        </style><div id=box></div>";
    let mut v = view(html);
    for y in [0.0, 200.0, 400.0] {
        v.scroll_page_to(y);
        let f = v.render();
        assert!(
            near(px(&f, 50, 50), RED, 3),
            "offset {y}: {:?}",
            px(&f, 50, 50)
        );
    }
}

#[test]
fn named_scroll_timeline_on_a_scroll_container_updates_on_scroll() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff}\
        @keyframes swap { from { background-color: rgb(0,0,255) } to { background-color: rgb(255,0,0) } }\
        #s{width:100px;height:100px;overflow:auto;scroll-timeline-name:--t;\
           scroll-timeline-axis:y;animation:swap linear;animation-timeline:--t}\
        #content{height:300px}\
        </style><div id=s><div id=content></div></div>";
    let mut v = view(html);
    let s = v
        .mutate(|e| e.element_by_id("s"))
        .flatten()
        .expect("scroller handle");
    let f = v.render();
    assert!(near(px(&f, 50, 50), BLUE, 3), "{:?}", px(&f, 50, 50));

    assert_eq!(v.set_scroll_offset_of(s, 0.0, 100.0), Some((0.0, 100.0)));
    let f = v.render();
    let mid = px(&f, 50, 50);
    assert!(
        (110..=145).contains(&mid[0]) && mid[1] < 10 && (110..=145).contains(&mid[2]),
        "{mid:?}"
    );

    v.set_scroll_offset_of(s, 0.0, 200.0);
    let f = v.render();
    assert!(near(px(&f, 50, 50), RED, 3), "{:?}", px(&f, 50, 50));
}

fn assert_tint(f: &Frame, x: u32, y: u32, progress: f32) {
    let p = px(f, x, y);
    let r = (255.0 * progress).round() as i32;
    let b = (255.0 * (1.0 - progress)).round() as i32;
    assert!(
        (i32::from(p[0]) - r).abs() <= 8
            && i32::from(p[1]) <= 8
            && (i32::from(p[2]) - b).abs() <= 8
            && p[3] == 255,
        "progress {progress} at ({x}, {y}): {p:?}"
    );
}

fn view_page(range: &str) -> String {
    format!(
        "<!DOCTYPE html><style>\
         html,body{{margin:0;background:#fff}} body{{height:700px}}\
         @keyframes tint{{from{{background-color:rgb(0,0,255)}} to{{background-color:rgb(255,0,0)}}}}\
         #box{{position:absolute;left:0;top:300px;width:100px;height:100px;background:green;\
         animation:tint linear;animation-timeline:view(y);animation-range:{range}}}\
         </style><div id=box></div>"
    )
}

#[test]
fn view_timeline_ranges_drive_the_animation_from_subject_position() {
    // Viewport 200px high; the subject is at document y 300..400 and the page scrolls to 500.
    // cover 100..400, entry 100..200, contain 200..300, exit 300..400.
    type Sample = (f32, f32, u32, u32);
    let cases: [(&str, &[Sample]); 4] = [
        (
            "cover",
            &[
                (175.0, 0.25, 50, 150),
                (250.0, 0.5, 50, 75),
                (300.0, 2.0 / 3.0, 50, 25),
            ],
        ),
        (
            "entry",
            &[
                (125.0, 0.25, 50, 185),
                (150.0, 0.5, 50, 175),
                (200.0, 1.0, 50, 150),
            ],
        ),
        (
            "contain",
            &[
                (200.0, 0.0, 50, 150),
                (250.0, 0.5, 50, 75),
                (300.0, 1.0, 50, 25),
            ],
        ),
        (
            "exit",
            &[
                (300.0, 0.0, 50, 25),
                (340.0, 0.4, 50, 25),
                (380.0, 0.8, 50, 10),
            ],
        ),
    ];
    for (range, points) in cases {
        let mut v = view(&view_page(range));
        for &(offset, progress, x, y) in points {
            v.scroll_page_to(offset);
            let f = v.render();
            assert_tint(&f, x, y, progress);
        }
    }
}

#[test]
fn inactive_view_timeline_leaves_the_base_style() {
    // The document does not scroll, so the view timeline has no scroll range.
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:200px}\
        @keyframes tint{from{background-color:rgb(0,0,255)} to{background-color:rgb(255,0,0)}}\
        #box{position:absolute;left:0;top:50px;width:100px;height:100px;background:rgb(0,128,0);\
        animation:tint linear;animation-timeline:view()}\
        </style><div id=box></div>";
    let mut v = view(html);
    let f = v.render();
    let p = px(&f, 50, 100);
    assert!(
        p[1] > 100 && p[0] < 20 && p[2] < 20,
        "base style expected: {p:?}"
    );
}

#[test]
fn named_view_timeline_on_an_inner_scroller_follows_the_subject() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff}\
        @keyframes tint{from{background-color:rgb(0,0,255)} to{background-color:rgb(255,0,0)}}\
        #s{width:100px;height:100px;overflow:auto}\
        #box{width:100px;height:50px;background:green;view-timeline-name:--v;\
        view-timeline-axis:y;animation:tint linear;animation-timeline:--v;animation-range:cover}\
        </style><div id=s><div style=\"height:100px\"></div><div id=box></div>\
        <div style=\"height:300px\"></div></div>";
    let mut v = view(html);
    let s = v
        .mutate(|e| e.element_by_id("s"))
        .flatten()
        .expect("scroller handle");
    // Subject at content y 100..150 in a 100px port: cover is scroll 0..150.
    assert_eq!(v.set_scroll_offset_of(s, 0.0, 75.0), Some((0.0, 75.0)));
    let f = v.render();
    assert_tint(&f, 50, 40, 0.5);
    v.set_scroll_offset_of(s, 0.0, 100.0);
    let f = v.render();
    assert_tint(&f, 50, 25, 100.0 / 150.0);
}

/// `timeline-scope`: an animation can follow the timeline of an element that is not above it.
/// The values are Chromium's, which does
/// not know `all`.
#[test]
fn timeline_scope_reaches_another_subtree() {
    let html = "<!DOCTYPE html><style>body{margin:0}\
        @keyframes k{from{margin-left:0}to{margin-left:100px}}\
        .s{timeline-scope:--v}.a{animation:k linear both;animation-timeline:--v;width:9px;height:1px}\
        .t{height:100px;view-timeline:--v}.h{height:3000px}#w{height:50px;overflow:auto;scroll-timeline:--v}\
        </style><div class=s><div class=a id=a></div><div class=t></div></div>\
        <div class=a id=b></div>\
        <div class=s><div class=a id=c></div><div class=t></div><div class=t></div></div>\
        <div class=s><div class=a id=d></div><div class=s><div class=t></div></div></div>\
        <div style='timeline-scope:all'><div class=a id=e></div><div id=w><div class=h></div></div></div>\
        <div class=h></div><script>\
        const at = () => [...'abcde'].map(i => Math.round(parseFloat(getComputedStyle(window[i]).marginLeft))).join();\
        const t = document.body.children[0];\
        console.log(getComputedStyle(t).timelineScope, getComputedStyle(w.parentNode).timelineScope,\
            getComputedStyle(a).timelineScope, CSS.supports('timeline-scope', '--a, --b'),\
            CSS.supports('timeline-scope', 'x'), CSS.supports('timeline-scope', 'none, --a'));\
        scrollTo(0, 51); w.scrollTop = 1475;\
        requestAnimationFrame(() => requestAnimationFrame(() => console.log(at())));</script>";
    let mut v = view(html);
    let start = std::time::Instant::now();
    for i in 0..6 {
        v.pump(start + std::time::Duration::from_millis(20 * i));
        v.render();
    }
    assert_eq!(
        console(&mut v),
        ["--v all none true false false", "83,100,0,0,50"]
    );
}

fn console(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => Some(format!("error: {message}")),
            _ => None,
        })
        .collect()
}

/// The announcement bar of linear.app: the frame clips its own padding away while the page is
/// at the top, so that the bar behind it shows.
const ANNOUNCEMENT: &str = "<!DOCTYPE html><style>\
    @property --overscroll{syntax:'<length>';inherits:true;initial-value:0px}\
    html,body{margin:0;background:#fff} body{height:700px}\
    :root{--height:64px;--inset:8px;--radius:12px}\
    #bar{position:absolute;left:0;top:0;width:200px;height:64px;background:red}\
    .frame{--corner:calc(var(--radius) + var(--overscroll) / 4);\
      --gutter:calc(var(--inset) + var(--overscroll) / 4);\
      animation:linear backwards settle;animation-timeline:scroll(root);\
      animation-range:0 var(--height);position:relative;padding-top:var(--height);\
      height:400px;background:blue}\
    @keyframes settle{0%{clip-path:inset(var(--height) var(--gutter) 0 round var(--corner) var(--corner) 0 0)}\
      to{clip-path:inset(var(--height) 0 0 round 0)}}\
    </style><div id=bar></div><div class=frame id=frame></div>";

#[test]
fn a_length_range_clips_the_frame_so_that_the_bar_above_shows() {
    let mut v = view(ANNOUNCEMENT);
    let f = v.render();
    assert!(near(px(&f, 100, 30), RED, 3), "{:?}", px(&f, 100, 30));
    assert!(near(px(&f, 3, 100), WHITE, 3), "{:?}", px(&f, 3, 100));
    assert!(near(px(&f, 100, 100), BLUE, 3), "{:?}", px(&f, 100, 100));

    // Half way the gutter is 4px; past the range there is no clip path left.
    v.scroll_page_to(32.0);
    let f = v.render();
    assert!(near(px(&f, 2, 100), WHITE, 3), "{:?}", px(&f, 2, 100));
    assert!(near(px(&f, 6, 100), BLUE, 3), "{:?}", px(&f, 6, 100));
    v.scroll_page_to(100.0);
    let f = v.render();
    assert!(near(px(&f, 2, 100), BLUE, 3), "{:?}", px(&f, 2, 100));
}

#[test]
fn scripts_see_the_computed_value_and_the_animation() {
    let mut v = view(&format!(
        "{ANNOUNCEMENT}<script>setTimeout(()=>{{\
         const f=document.getElementById('frame'),s=getComputedStyle(f);\
         console.log(s.clipPath);console.log(s.animationRange);\
         const a=f.getAnimations();\
         console.log(a.length+' '+a[0].animationName+' '+a[0].playState);\
         console.log(a[0].effect.getKeyframes().length);\
         }},0)</script>"
    ));
    v.render();
    let t = Instant::now();
    v.pump(t);
    v.pump(t + Duration::from_millis(20));
    assert_eq!(
        console(&mut v),
        [
            "inset(64px 8px 0px round 12px 12px 0px 0px)",
            "0px 64px",
            "1 settle running",
            "2"
        ]
    );
}

#[test]
fn scroll_animation_timeline_duration_is_100_percent() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0} body{height:600px}\
        @keyframes fade{from{opacity:0} to{opacity:1}}\
        #box{width:100px;height:100px;animation:fade 1s linear}\
        #scroller{width:100px;height:100px;animation:fade linear;animation-timeline:scroll(root)}\
        </style><div id=box></div><div id=scroller></div><script>setTimeout(()=>{\
        const s=document.getElementById('scroller').getAnimations()[0];\
        const b=document.getElementById('box').getAnimations()[0];\
        const t=s.timeline;\
        console.log([t instanceof AnimationTimeline,t===document.timeline,t.duration.toString(),\
            t.duration instanceof CSSUnitValue,t.duration.value,t.duration.unit,\
            b.timeline===document.timeline,b.timeline.duration===null,\
            document.timeline.duration===null].join('/'));\
        CSS.percent=()=>{throw Error('page factory')};\
        console.log(t.duration.toString());\
        },0)</script>";
    let mut v = view(html);
    v.render();
    let start = Instant::now();
    v.pump(start);
    v.pump(start + Duration::from_millis(20));
    assert_eq!(
        console(&mut v),
        ["true/false/100%/true/100/percent/true/true/true", "100%"]
    );
}

#[test]
fn pseudo_elements_and_custom_properties_follow_the_timeline() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:400px}\
        @keyframes tint{from{--c:rgb(0,0,255)} to{--c:rgb(255,0,0)}}\
        @keyframes grow{from{width:var(--from)} to{width:var(--to)}}\
        @property --c{syntax:'<color>';inherits:false;initial-value:black}\
        #box{position:fixed;left:0;top:0}\
        #box::before{content:'';display:block;height:50px;width:10px;background:var(--c);\
          --from:40px;--to:160px;animation:tint linear,grow linear;\
          animation-timeline:scroll(root);animation-range:0 var(--end,200px)}\
        </style><div id=box></div>";
    let mut v = view(html);
    let f = v.render();
    assert!(near(px(&f, 30, 25), BLUE, 3), "{:?}", px(&f, 30, 25));
    assert!(near(px(&f, 50, 25), WHITE, 3), "{:?}", px(&f, 50, 25));
    v.scroll_page_to(100.0);
    let f = v.render();
    assert_tint(&f, 90, 25, 0.5);
    assert!(near(px(&f, 110, 25), WHITE, 3), "{:?}", px(&f, 110, 25));
}

#[test]
fn an_animation_that_only_starts_to_repaint_is_placed_at_once() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:600px}\
        @keyframes red{from,to{background-color:red}}\
        #box{position:fixed;left:0;top:0;width:100px;height:100px;background:blue}\
        #box.go{animation:red linear;animation-timeline:scroll(root)}\
        </style><div id=box></div>";
    let mut v = view(html);
    v.render();
    v.mutate(|e| {
        let b = e.element_by_id("box").unwrap();
        e.set_attribute(b, "class", "go")
    });
    v.render();
    let f = v.render();
    assert!(near(px(&f, 50, 50), RED, 3), "{:?}", px(&f, 50, 50));
}

#[test]
fn scrolling_outside_the_range_restyles_nothing() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:900px}\
        @keyframes fade{from{opacity:0} to{opacity:1}}\
        #box{width:100px;height:100px;background:red;animation:fade linear;\
        animation-timeline:scroll(root);animation-range:0 100px}\
        </style><div id=box></div>";
    let mut v = view(html);
    v.render();
    v.scroll_page_to(200.0);
    v.render();
    let before = v.debug_counters().incremental_restyles;
    for y in [300.0, 400.0, 500.0] {
        v.scroll_page_to(y);
        v.render();
    }
    assert_eq!(v.debug_counters().incremental_restyles, before);
}

#[test]
fn composition_adds_to_the_base_value_on_a_timeline_too() {
    let html = "<!DOCTYPE html><style>\
        html,body{margin:0;background:#fff} body{height:400px}\
        @keyframes wider{from{width:0} to{width:100px}}\
        #box{position:fixed;left:0;top:0;width:50px;height:50px;background:red;\
        animation:wider linear;animation-timeline:scroll(root);animation-composition:add}\
        </style><div id=box></div>";
    let mut v = view(html);
    v.scroll_page_to(100.0);
    let f = v.render();
    assert!(near(px(&f, 95, 25), RED, 3), "{:?}", px(&f, 95, 25));
    assert!(near(px(&f, 105, 25), WHITE, 3), "{:?}", px(&f, 105, 25));
}

/// Without a timeline (`none`, or a name that no element has) an animation stays at the time 0
/// it starts with, which is after one without a duration. As in Chromium.
#[test]
fn an_animation_without_a_timeline_stays_at_its_start() {
    let html = "<!DOCTYPE html><style>@keyframes k{from{margin-left:0}to{margin-left:100px}}\
        div{margin-left:7px;animation-timeline:--x!important}\
        #a{animation:k linear both}#b{animation:k 1s linear}#c{animation:k 5s linear infinite}\
        #d{animation:k linear both;animation-timeline:none!important}#e{animation:k linear}\
        #f{animation:k 1s 1s}#g{animation:k 1s 1s backwards}#h{animation:k 1s -.5s linear}\
        </style><div id=a></div><div id=b></div><div id=c></div><div id=d></div><div id=e></div>\
        <div id=f></div><div id=g></div><div id=h></div><script>\
        setTimeout(() => console.log([...'abcdefgh'].map(i =>\
            parseFloat(getComputedStyle(window[i]).marginLeft)).join()), 90);</script>";
    let mut v = view(html);
    let start = std::time::Instant::now();
    for i in 0..8 {
        v.pump(start + std::time::Duration::from_millis(20 * i));
        v.render();
    }
    assert_eq!(console(&mut v), ["100,0,0,100,7,7,0,50"]);
}
