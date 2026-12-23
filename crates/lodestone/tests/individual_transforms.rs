//! `translate`, `rotate` and `scale`. The expected values are those of Chromium.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

/// Page scripts need the stack of the shell's main thread.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// Loads `body` and gives what the page logs, also from its `load` event.
fn load(body: &str) -> (View, Vec<String>) {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let config = ViewConfig {
        width: 300,
        height: 200,
        scale_factor: 1.0,
    };
    let mut v = engine.create_view(config, Box::new(AllowAll));
    let html = format!("<!DOCTYPE html><style>body{{margin:0}}</style>{body}");
    v.load_html(&html, Url::parse("https://a.test/").unwrap());
    v.pump(std::time::Instant::now());
    let log = v.drain_events().into_iter().filter_map(|e| match e {
        ViewEvent::Console { message, .. } => Some(message),
        ViewEvent::ScriptError { message, .. } => Some(format!("error: {message}")),
        _ => None,
    });
    let log = log.collect();
    (v, log)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i..i + 4].try_into().unwrap()
}

#[test]
fn computed_values() {
    let cases = [
        ("translate", "none", "none"),
        ("translate", "10px 0", "10px"),
        ("translate", "10px 20%", "10px 20%"),
        ("translate", "10px 0 5px", "10px 0px 5px"),
        ("translate", "1em 2em", "16px 32px"),
        ("translate", "10px 5px 5%", "none"),
        ("translate", "10px, 5px", "none"),
        ("translate", "5", "none"),
        ("rotate", "z 45deg", "45deg"),
        ("rotate", "0.5turn", "180deg"),
        ("rotate", "45deg x", "x 45deg"),
        ("rotate", "0 0 -1 45deg", "-45deg"),
        ("rotate", "2 0 0 30deg", "x 30deg"),
        ("rotate", "1 1 0 45deg", "1 1 0 45deg"),
        ("rotate", "0 0 0 45deg", "0 0 0 45deg"),
        ("rotate", "0", "none"),
        ("rotate", "0 45deg", "none"),
        ("scale", "2", "2"),
        ("scale", "2 2 1", "2"),
        ("scale", "50% 200%", "0.5 2"),
        ("scale", "1 1 2", "1 1 2"),
        ("scale", "2px", "none"),
        ("scale", "1 2 3 4", "none"),
    ];
    big_stack(move || {
        let list: Vec<_> = cases
            .iter()
            .map(|(p, v, _)| format!("['{p}','{v}']"))
            .collect();
        let (_, log) = load(&format!(
            "<div id=t></div><script>for(const [p,v] of [{}]){{t.style.cssText='';\
             t.style.setProperty(p,v);const s=getComputedStyle(t);\
             console.log(s[p]+' '+s.transform)}}</script>",
            list.join(",")
        ));
        let want: Vec<_> = cases.iter().map(|c| format!("{} none", c.2)).collect();
        assert_eq!(log, want);
    });
}

#[test]
fn they_come_before_the_functions_of_transform() {
    big_stack(|| {
        let (mut v, log) = load(
            "<div id=t style='width:50px;height:20px;background:red;translate:10px 50%;rotate:90deg;\
             scale:2 1;transform:translateX(5px);transform-origin:0 0'></div><script>\
             const b=t.getBoundingClientRect();\
             console.log([b.x,b.y,b.width,b.height].map(Math.round).join(' '))</script>",
        );
        assert_eq!(log, ["-10 20 20 100"]);
        let f = v.render();
        assert_eq!(px(&f, 5, 25), [255, 0, 0, 255]);
        assert_eq!(px(&f, 5, 115), [255, 0, 0, 255]);
        assert_eq!(px(&f, 5, 15), [255, 255, 255, 255]);
        assert_eq!(px(&f, 15, 25), [255, 255, 255, 255]);
    });
}

#[test]
fn a_value_that_moves_nothing_still_places_fixed_boxes() {
    big_stack(|| {
        let (_, log) = load(
            "<div id=t style='margin-left:7px'><i style='position:fixed;left:0;top:0'>x</i></div>\
             <script>for(const s of ['translate:none','translate:0','rotate:0deg','scale:1',\
             'will-change:translate']){t.style.cssText='margin-left:7px;'+s;\
             console.log(t.firstChild.getBoundingClientRect().x)}</script>",
        );
        assert_eq!(log, ["0", "7", "7", "7", "7"]);
    });
}

#[test]
fn they_animate_on_their_own() {
    let cases = [
        ("translate", "none", "100px", "25px"),
        ("translate", "10px 20px", "50%", "calc(12.5% + 7.5px) 15px"),
        ("translate", "none", "none", "none"),
        ("rotate", "none", "90deg", "22.5deg"),
        ("rotate", "x 90deg", "none", "x 67.5deg"),
        ("rotate", "0deg", "720deg", "180deg"),
        ("scale", "none", "3", "1.5"),
        ("scale", "1 2", "3 4 5", "1.5 2.5 2"),
    ];
    big_stack(move || {
        let list: Vec<_> = cases
            .iter()
            .map(|(p, a, b, _)| format!("['{p}','{a}','{b}']"))
            .collect();
        let (_, log) = load(&format!(
            "<div id=t></div><script>addEventListener('load',()=>{{for(const [p,a,b] of [{}]){{\
             const x=t.animate({{[p]:[a,b]}},1000);x.pause();x.currentTime=250;\
             console.log(getComputedStyle(t)[p]);x.cancel()}}\
             for(const [p,u,c,v] of [['translate','10px 5%','add','5px 10px'],\
             ['rotate','x 90deg','add','y 90deg'],['scale','2','add','3']]){{t.style[p]=u;\
             const x=t.animate({{[p]:[v,v]}},{{duration:1000,composite:c}});x.pause();\
             x.currentTime=1;console.log(getComputedStyle(t)[p]);x.cancel()}}}})</script>",
            list.join(",")
        ));
        let mut want: Vec<_> = cases.iter().map(|c| c.3).collect();
        want.extend([
            "15px calc(5% + 10px)",
            "0.57735 0.57735 0.57735 120deg",
            "6",
        ]);
        assert_eq!(log, want);
    });
}

#[test]
fn a_static_body_is_no_origin_of_offsets() {
    big_stack(|| {
        let (_, log) = load(
            "<style>body{margin:8px}</style><div id=t>x</div><script>\
             const log=()=>console.log(t.offsetLeft,t.offsetTop,t.offsetParent.localName);\
             log();document.body.style.position='relative';log()</script>",
        );
        assert_eq!(log, ["8 8 body", "0 0 body"]);
    });
}
