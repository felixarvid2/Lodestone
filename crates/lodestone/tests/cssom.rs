//! `getBoundingClientRect`, `getComputedStyle` and the forced flush (the page lease) through the
//! public API. Scripts run with `View::evaluate_script`; results come back as console messages.
//! Every test runs on a thread with a 256 MiB stack (the script engine recurses natively).

use lodestone::{AllowAll, ConsoleLevel, Engine, EngineConfig, Url, View, ViewConfig, ViewEvent};

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view(scripting: bool) -> View {
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    )
}

fn load(html: &str) -> (View, Vec<String>) {
    let mut v = view(true);
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    let m = messages(&v.drain_events());
    (v, m)
}

fn messages(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// Runs `src` and returns its console output.
fn run(v: &mut View, src: &str) -> Vec<String> {
    assert!(v.evaluate_script(src), "scripting is on");
    messages(&v.drain_events())
}

fn one(v: &mut View, src: &str) -> String {
    let m = run(v, src);
    assert_eq!(m.len(), 1, "{m:?}");
    m[0].clone()
}

const RECT: &str = "function r(e){var b=e.getBoundingClientRect();return [b.x,b.y,b.width,b.height].map(function(n){return Math.round(n*100)/100}).join(',')}";

#[test]
fn block_rect_includes_margin_padding_border() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0'><div id=a style='margin:10px 20px;padding:5px;border:3px solid;width:100px;height:40px'></div>",
        );
        let m = one(
            &mut v,
            &format!("{RECT};console.log(r(document.getElementById('a')))"),
        );
        assert_eq!(m, "20,10,116,56");
    });
}

#[test]
fn inline_spans_lines() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0;width:100px;font:16px/20px sans-serif'><span id=s>aaa bbb ccc ddd eee fff ggg hhh</span>",
        );
        let m = one(
            &mut v,
            "var b=document.getElementById('s').getBoundingClientRect();console.log(b.height+' '+b.width)",
        );
        let (h, w) = m.split_once(' ').unwrap();
        let h: f64 = h.parse().unwrap();
        assert!(h >= 40.0 && h % 20.0 == 0.0, "{m}");
        assert!(w.parse::<f64>().unwrap() <= 100.0, "{m}");
    });
}

#[test]
fn transforms() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0'><div id=t style='width:100px;height:50px;transform:translate(10px,20px)'></div>\
             <div id=r style='width:100px;height:50px;transform:rotate(90deg);margin-top:100px'></div>\
             <div id=z style='width:100px;height:50px;transform:scale(0)'></div>",
        );
        let m = run(
            &mut v,
            &format!(
                "{RECT};console.log(r(document.getElementById('t')));console.log(r(document.getElementById('r')));console.log(r(document.getElementById('z')))"
            ),
        );
        assert_eq!(m[0], "10,20,100,50");
        // 100x50 rotated about its centre: 50 wide, 100 tall, centred on (50, 175).
        assert_eq!(m[1], "25,125,50,100");
        // A non-invertible transform is ignored: the untransformed box.
        assert_eq!(m[2], "0,200,100,50");
    });
}

#[test]
fn no_box_gives_zeros() {
    big_stack(|| {
        let (mut v, _) = load(
            "<div id=n style='display:none'><p id=c>x</p></div><div id=k style='display:contents'></div>",
        );
        let m = run(
            &mut v,
            &format!(
                "{RECT};console.log(r(document.getElementById('n')));console.log(r(document.getElementById('c')));\
                 console.log(r(document.getElementById('k')));console.log(r(document.createElement('div')))"
            ),
        );
        assert_eq!(m, ["0,0,0,0"; 4]);
    });
}

#[test]
fn scrolled_page_moves_rect_but_not_fixed() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0'><div style='height:1000px'></div><div id=a style='height:10px'></div>\
             <div id=f style='position:fixed;top:5px;left:0;height:10px;width:10px'></div>",
        );
        let before = one(
            &mut v,
            &format!("{RECT};console.log(r(document.getElementById('a')))"),
        );
        assert_eq!(before, "0,1000,400,10");
        v.send_input(lodestone::InputEvent::Wheel { delta_y: 100.0 });
        let m = run(
            &mut v,
            &format!(
                "{RECT};console.log(r(document.getElementById('a')));console.log(r(document.getElementById('f')))"
            ),
        );
        assert_eq!(m[0], "0,900,400,10");
        assert_eq!(m[1], "0,5,10,10");
    });
}

#[test]
fn forced_flush_sees_script_writes_and_counts() {
    big_stack(|| {
        let (mut v, _) = load("<body style='margin:0'><div id=a style='height:10px'></div>");
        let c0 = v.debug_counters();
        let m = run(
            &mut v,
            "var a=document.getElementById('a');var h1=a.getBoundingClientRect().height;\
             a.setAttribute('style','height:70px');var h2=a.getBoundingClientRect().height;\
             var h3=a.getBoundingClientRect().height;console.log(h1+','+h2+','+h3)",
        );
        assert_eq!(m, ["10,70,70"]);
        let c1 = v.debug_counters();
        assert!(c1.relayouts - c0.relayouts <= 2, "{c0:?} {c1:?}");
        assert!(c1.relayouts > c0.relayouts);
        // The page shows the change without another script run.
        let again = one(
            &mut v,
            "console.log(document.getElementById('a').getBoundingClientRect().height)",
        );
        assert_eq!(again, "70");
        assert_eq!(v.debug_counters().relayouts, c1.relayouts);
    });
}

#[test]
fn computed_values() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>#a{width:50%;padding:2px;box-sizing:border-box;color:rgba(255,0,0,.5);font-size:2em;--x:hello;\
             position:relative;left:7px;margin-left:1em}#a::before{content:'x';color:blue}</style>\
             <body style='margin:0;font-size:10px'><div style='width:200px'><div id=a>t</div></div>",
        );
        let m = run(
            &mut v,
            "var s=getComputedStyle(document.getElementById('a'));\
             ['width','color','font-size','display','position','left','margin-left','--x','box-sizing','visibility'].forEach(function(p){console.log(p+'='+s.getPropertyValue(p))});\
             console.log('len='+(s.length>50));\
             console.log('before='+getComputedStyle(document.getElementById('a'),'::before').color);\
             console.log('marker='+getComputedStyle(document.getElementById('a'),'::bogus').length);\
             try{s.setProperty('color','red')}catch(e){console.log(e.name)}",
        );
        assert_eq!(m[0], "width=100px");
        assert_eq!(m[1], "color=rgba(255, 0, 0, 0.5)");
        assert_eq!(m[2], "font-size=20px");
        assert_eq!(m[3], "display=block");
        assert_eq!(m[4], "position=relative");
        assert_eq!(m[5], "left=7px");
        assert_eq!(m[6], "margin-left=20px");
        assert_eq!(m[7], "--x=hello");
        assert_eq!(m[8], "box-sizing=border-box");
        assert_eq!(m[9], "visibility=visible");
        assert_eq!(m[10], "len=true");
        assert_eq!(m[11], "before=rgb(0, 0, 255)");
        assert_eq!(m[12], "marker=0");
        assert_eq!(m[13], "NoModificationAllowedError");
    });
}

#[test]
fn parse_time_reads() {
    big_stack(|| {
        let (v, m) = load(
            "<body style='margin:0'><style>#a{height:33px}</style><div id=a></div>\
             <script>console.log(document.getElementById('a').getBoundingClientRect().height)</script>",
        );
        assert_eq!(m, ["33"]);
        assert_eq!(v.debug_counters().restyles, 1, "{:?}", v.debug_counters());
    });
}

#[test]
fn parse_time_quota() {
    big_stack(|| {
        let (_v, m) = load(
            "<div id=a></div><script>var a=document.getElementById('a'),n=0;\
             try{for(var i=0;i<200;i++){a.setAttribute('style','height:'+i+'px');a.getBoundingClientRect();n++}}\
             catch(e){console.log(e.name+' '+(n>=1))}</script>",
        );
        assert_eq!(m, ["QuotaExceededError true"]);
    });
}

#[test]
fn evaluate_without_scripting_is_false() {
    big_stack(|| {
        let mut v = view(false);
        v.load_html("<p>x</p>", Url::parse("https://a.test/").unwrap());
        assert!(!v.evaluate_script("1"));
    });
}

#[test]
fn console_level_is_log() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html("<p>x</p>", Url::parse("https://a.test/").unwrap());
        assert!(v.evaluate_script("console.log('x')"));
        let e = v.drain_events();
        assert!(e.iter().any(|e| matches!(
            e,
            ViewEvent::Console {
                level: ConsoleLevel::Log,
                ..
            }
        )));
    });
}

#[test]
fn kept_wrapper_works_in_a_later_run() {
    big_stack(|| {
        let (mut v, _) = load("<div id=a style='height:9px'></div>");
        run(&mut v, "globalThis.k=document.getElementById('a')");
        let m = one(&mut v, "console.log(k.getBoundingClientRect().height)");
        assert_eq!(m, "9");
    });
}

const SCROLL_PAGE: &str = r#"<style>body{margin:0;height:1500px}
    #port{position:relative;overflow:auto;width:100px;height:80px;border:3px solid;margin:20px}
    #target{width:300px;height:220px}
    </style><div id=port><div id=target></div></div><script>
    var port=document.getElementById('port'), target=document.getElementById('target');
    </script>"#;

#[test]
fn layout_metrics_and_scrolling_elements() {
    big_stack(|| {
        let (mut v, _) = load(SCROLL_PAGE);
        assert_eq!(
            one(
                &mut v,
                r#"console.log([port.clientLeft,port.clientTop,port.clientWidth,port.clientHeight,
          port.offsetWidth,port.offsetHeight,port.scrollWidth,port.scrollHeight,
          target.offsetLeft,target.offsetTop,target.offsetParent===port].join(','))"#
            ),
            "3,3,100,80,106,86,300,220,0,0,true"
        );
        assert_eq!(
            one(
                &mut v,
                r#"port.scrollLeft=40; port.scrollTop=20; port.scrollBy({top:10});
            let boxes=target.getClientRects();
            console.log([port.scrollTop,port.scrollLeft,boxes.length,boxes.item(0).x,boxes[0].y,
              boxes.item(1),target.offsetTop,document.createElement('a').getClientRects().length].join(','))"#
            ),
            "30,40,1,-17,-7,,0,0"
        );
        assert_eq!(
            one(
                &mut v,
                r#"port.scrollTo(999,999);console.log([port.scrollLeft,port.scrollTop].join(','))"#
            ),
            "200,140"
        );
        assert_eq!(
            one(
                &mut v,
                r#"target.scrollIntoView({inline:'start'});console.log([port.scrollLeft,port.scrollTop,window.scrollY].join(','))"#
            ),
            "0,0,23"
        );
    });
}

#[test]
fn scroll_events_are_coalesced_after_layout() {
    big_stack(|| {
        let (mut v, _) = load(SCROLL_PAGE);
        assert!(run(&mut v,r#"window.onscroll=()=>console.log('view '+scrollY);
             port.onscroll=()=>console.log('port '+port.scrollTop);
             window.scrollTo(0,30); window.scrollBy({top:10}); port.scrollTop=17; port.scrollTop=20;"#).is_empty());
        assert_eq!(v.scroll_y(), 40.);
        v.pump(std::time::Instant::now());
        assert_eq!(messages(&v.drain_events()), ["view 40", "port 20"]);
        v.pump(std::time::Instant::now());
        assert!(messages(&v.drain_events()).is_empty());
    });
}

#[test]
fn parser_scroll_carries_into_the_committed_page() {
    big_stack(|| {
        let html = format!("{SCROLL_PAGE}<script>port.scrollTop=40;scrollTo(0,100)</script>");
        let (mut v, _) = load(&html);
        assert_eq!(
            one(
                &mut v,
                "console.log([port.scrollTop,scrollX,scrollY,document.documentElement.scrollTop].join(','))"
            ),
            "40,0,100,100"
        );
    });
}
