//! Values and selectors that pages write and Chromium accepts: the pictures, boxes and strings
//! are those that Chromium gives for the same documents.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, View, ViewConfig, ViewEvent};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let config = ViewConfig {
        width: 640,
        height: 400,
        scale_factor: 1.0,
    };
    let mut view = engine.create_view(config, Box::new(AllowAll));
    view.load_html(
        &format!("<!DOCTYPE html><body style='margin:0'>{html}"),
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

fn px(f: &Frame, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

#[test]
fn old_gradients_and_path_clips_paint() {
    let mut view = view(
        "<style>body{width:600px}div{width:200px;height:100px;float:left}</style>
<div style='background:-webkit-gradient(linear,left top,left bottom,from(red),color-stop(.5,blue),to(lime))'></div>
<div style='background:-webkit-gradient(linear,left top,right bottom,color-stop(80%,#f03),to(#ff2791))'></div>
<div style='background:-webkit-gradient(linear,right 0,20 0,from(red),to(lime))'></div>
<div style='background:-webkit-gradient(radial,center center,10,center center,60,from(red),to(lime))'></div>
<div style='background:radial-gradient(min(50vw,50px) 80%,red,blue)'></div>
<div style='background:navy;clip-path:path(\"M 0 0 L 0 44 l 30.8 44 q 40 10 50-60 a20 20 0 1 1 30 20z\")'></div>
<div style='background:navy;clip-path:path(evenodd,\"M0 0H100V80H0zM20 20h40v40h-40z\")'></div>
<div style='background:navy;padding:20px;box-sizing:border-box;clip-path:circle(50%) fill-box'></div>",
    );
    let f = view.render();
    let navy = [0, 0, 128];
    let white = [255, 255, 255];
    for (x, y, want) in [
        (100, 25, [125, 0, 130]),
        (100, 75, [0, 130, 125]),
        (300, 50, [255, 0, 51]),
        (390, 90, [255, 28, 118]),
        (395, 60, [255, 20, 100]),
        (350, 95, [255, 0, 51]),
        (450, 50, [43, 211, 0]),
        (550, 50, [184, 70, 0]),
        (100, 110, [104, 150, 0]),
        (100, 150, [255, 0, 0]),
        (330, 150, [99, 0, 155]),
        (300, 185, [142, 0, 113]),
        (405, 140, navy),
        (500, 130, navy),
        (470, 185, white),
        (10, 210, navy),
        (40, 240, white),
        (150, 220, white),
        (300, 215, navy),
        (330, 250, navy),
        (210, 250, white),
    ] {
        let got = px(&f, x, y);
        let near = got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 3);
        assert!(near, "({x}, {y}): {got:?}, not {want:?}");
    }
}

#[test]
fn logical_clear_and_baseline_content() {
    let mut view = view(
        "<div id=r style='width:300px'></div><script>
for (const dir of ['ltr', 'rtl']) for (const c of ['inline-start', 'inline-end', 'both']) {
  r.dir = dir;
  r.innerHTML = `<div style='float:left;width:40px;height:20px'></div>
    <div style='float:right;width:40px;height:30px'></div><p style='margin:0;height:10px;clear:${c}'></p>
    <div style='float:left;width:10px;height:40px'></div><i style='float:right;clear:${c}'>x</i>`;
  const top = n => r.children[n].getBoundingClientRect().top;
  console.log(dir, c, top(2), top(4));
}
r.innerHTML = `<div style='display:flex;flex-wrap:wrap;height:100px;align-content:first baseline'>
  <p style='margin:0;width:200px;height:10px'></p><p style='margin:0;width:200px;height:10px'></p></div>`;
const box = r.firstChild;
console.log(getComputedStyle(box).alignContent, box.lastElementChild.getBoundingClientRect().top);
</script>",
    );
    assert_eq!(
        log(&mut view),
        [
            "ltr inline-start 20 70",
            "ltr inline-end 30 40",
            "ltr both 30 80",
            "rtl inline-start 30 40",
            "rtl inline-end 20 70",
            "rtl both 30 80",
            "baseline 10",
        ]
    );
}

#[test]
fn touch_action_keeps_its_keywords() {
    let mut view = view(
        "<div id=f></div><script>
console.log(['pan-y', 'pan-x pinch-zoom', 'pinch-zoom pan-y', 'pan-left pan-down', 'pan-x pan-left',
  'manipulation', 'none', 'auto pan-x', 'pan-x pan-y pinch-zoom', 'pan-left pan-right', 'PAN-Y'].map(v => {
  f.style.touchAction = '';
  f.style.touchAction = v;
  return getComputedStyle(f).touchAction;
}).join());
</script>",
    );
    assert_eq!(
        log(&mut view),
        [
            "pan-y,pan-x pinch-zoom,pan-y pinch-zoom,pan-left pan-down,auto,manipulation,none,auto,\
          manipulation,auto,pan-y"
        ]
    );
}

#[test]
fn selectors_after_a_pseudo_element_keep_their_rule() {
    let mut view = view(
        "<style id=t></style><p id=a class=x>x</p><script>
for (const q of ['p::after:where(.x, .x *)', 'p:before:is(*)', 'p::after:hover', 'p::after:where(',
  'p:nth-child(n of.x)', 'p:nth-child(1 of:is(p))']) {
  t.textContent = q + ' { color: red } #a { top: 1px }';
  console.log(t.sheet.cssRules.length, getComputedStyle(a).color, getComputedStyle(a, '::after').color);
}
</script>",
    );
    let (black, red) = ("rgb(0, 0, 0)", "rgb(255, 0, 0)");
    assert_eq!(
        log(&mut view),
        [
            format!("2 {black} {black}"),
            format!("2 {black} {black}"),
            format!("1 {black} {black}"),
            format!("0 {black} {black}"),
            format!("2 {red} {red}"),
            format!("2 {red} {red}"),
        ]
    );
}

#[test]
fn malformed_media_queries_and_at_rule_conditions() {
    let mut view = view(
        "<script>
console.log(matchMedia('screen and (min-width: 7px) .hide').media);
console.log(matchMedia('SCREEN and (min-width: 1PX), @media screen').media);
console.log(['@media', '@Starting-Style', '@foo', '@charset', 'media', '@media x'].map(r =>
  CSS.supports(`at-rule(${r})`)).join());
</script>",
    );
    assert_eq!(
        log(&mut view),
        [
            "not all",
            "screen and (min-width: 1px), not all",
            "true,true,false,false,false,false",
        ]
    );
}
