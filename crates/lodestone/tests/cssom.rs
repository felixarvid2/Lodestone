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
        // From the top of the text of the first line to the bottom of that of the last one.
        assert!(h >= 37.0 && (h - 17.0) % 20.0 == 0.0, "{m}");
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
        // Scaled to nothing it is a point, its centre, as in browsers.
        assert_eq!(m[2], "50,225,0,0");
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

/// A fixed box in one with a transform moves with that, for scripts as on the screen.
#[test]
fn a_fixed_box_is_measured_where_its_holder_is() {
    let (mut v, _) = load(
        "<!doctype html><body style='margin:0'><div style='height:3000px'></div>\
         <div style='position:fixed;left:0;top:50px;width:200px;transform:translateX(100%)'>\
         <p id=p style='margin:0;position:fixed;width:80px;height:40px;transform:translateX(100%)'>\
         </p></div>\
         <section style='position:absolute;top:0;transform:translateY(30px)'>\
         <p id=q style='margin:0;position:fixed;top:5px;width:10px;height:10px'></p></section>",
    );
    let rect = |v: &mut View, id: &str| {
        one(
            v,
            &format!(
                "var r=document.getElementById('{id}').getBoundingClientRect();\
                 console.log([r.x,r.y,r.width,r.height].join())"
            ),
        )
    };
    assert_eq!(rect(&mut v, "p"), "280,50,80,40");
    assert_eq!(rect(&mut v, "q"), "0,35,10,10");
    run(&mut v, "scrollTo(0,20)");
    assert_eq!(rect(&mut v, "p"), "280,50,80,40");
    // The box that holds this one scrolls with the page.
    assert_eq!(rect(&mut v, "q"), "0,15,10,10");
}

/// `justify-self` gives a block in normal flow the width of its content, and places it in the room
/// that its margins leave. Measured in Chromium.
#[test]
fn justify_self_places_a_block() {
    let (mut v, _) = load(
        "<!doctype html><style>body{margin:0}div{width:400px}p{margin:0;height:20px}\
         i{display:block;width:30px;height:9px}</style><div id=d><p id=p><i></i></p></div>",
    );
    for (style, parent, expected) in [
        ("justify-self:center", "", "185,30"),
        ("justify-self:end", "", "370,30"),
        ("justify-self:start", "", "0,30"),
        ("justify-self:stretch", "", "0,400"),
        ("", "", "0,400"),
        ("justify-self:start", "direction:rtl", "370,30"),
        ("justify-self:end", "direction:rtl", "0,30"),
        ("justify-self:center;display:flex", "", "185,30"),
        ("justify-self:center;width:100px", "", "150,100"),
        ("justify-self:center;margin-left:auto", "", "370,30"),
        ("justify-self:end;margin:0 30px 0 10px", "", "340,30"),
        ("justify-self:center;width:500px", "", "-50,500"),
        ("justify-self:safe center;width:500px", "", "0,500"),
        ("justify-self:center;max-width:10px", "", "195,10"),
        (
            "justify-self:end;width:100px",
            "text-align:-webkit-center",
            "300,100",
        ),
        ("justify-self:center;float:left", "", "0,30"),
    ] {
        let got = one(
            &mut v,
            &format!(
                "d.style.cssText='{parent}';p.style.cssText='{style}';\
                 var r=p.getBoundingClientRect();console.log([r.x,r.width].join())"
            ),
        );
        assert_eq!(got, expected, "{style} in {parent}");
    }
}

/// `justify-items` and the direction-aware `justify-self` sides place block children in normal
/// flow; auto margins, overflow, floats and the initial value keep their documented behaviour.
/// Measured in Chromium where the existing block cases were.
#[test]
fn justify_items_and_direction_aware_sides_place_block_children() {
    let (mut v, _) = load(
        "<!doctype html><style>body{margin:0}div{width:400px}p{margin:0;height:20px}\
         i{display:block;width:30px;height:9px}</style><div id=d><p id=p><i></i></p></div>",
    );
    // (child style, container style, expected "x,width").
    for (style, parent, expected) in [
        // The container's `justify-items` applies when `justify-self` is `auto`.
        ("", "justify-items:center", "185,30"),
        ("", "justify-items:end", "370,30"),
        ("", "justify-items:start", "0,30"),
        ("", "justify-items:stretch", "0,400"),
        ("", "justify-items:normal", "0,400"),
        ("", "", "0,400"),
        ("", "justify-items:left", "0,30"),
        ("", "justify-items:right", "370,30"),
        ("", "justify-items:center;direction:rtl", "185,30"),
        ("", "justify-items:start;direction:rtl", "370,30"),
        ("", "justify-items:end;direction:rtl", "0,30"),
        ("", "justify-items:left;direction:rtl", "0,30"),
        ("", "justify-items:right;direction:rtl", "370,30"),
        // The child's own `justify-self` wins over the container.
        ("justify-self:start", "justify-items:center", "0,30"),
        ("justify-self:center", "justify-items:start", "185,30"),
        // `left` and `right` are physical; `self-start` and `self-end` follow the item.
        ("justify-self:left", "direction:rtl", "0,30"),
        ("justify-self:right", "direction:rtl", "370,30"),
        (
            "justify-self:self-start;direction:ltr",
            "direction:rtl",
            "0,30",
        ),
        (
            "justify-self:self-start;direction:rtl",
            "direction:ltr",
            "370,30",
        ),
        (
            "justify-self:self-end;direction:ltr",
            "direction:rtl",
            "370,30",
        ),
        (
            "justify-self:self-end;direction:rtl",
            "direction:ltr",
            "0,30",
        ),
        // `justify-items` with direction-dependent values uses the child's direction.
        ("direction:rtl", "justify-items:self-start", "370,30"),
        (
            "direction:rtl",
            "justify-items:self-start;direction:rtl",
            "370,30",
        ),
        (
            "direction:ltr",
            "justify-items:self-start;direction:rtl",
            "0,30",
        ),
        ("direction:ltr", "justify-items:self-end", "370,30"),
        ("direction:rtl", "justify-items:self-end", "0,30"),
        // Auto margins take the room before `justify-items`.
        (
            "width:100px;margin-left:auto",
            "justify-items:center",
            "300,100",
        ),
        (
            "width:100px;margin-right:auto",
            "justify-items:center",
            "0,100",
        ),
        (
            "width:100px;margin-left:auto;margin-right:auto",
            "justify-items:center",
            "150,100",
        ),
        ("margin-left:auto", "justify-items:center", "370,30"),
        (
            "width:100px;margin-left:auto",
            "justify-items:center;direction:rtl",
            "300,100",
        ),
        // Overflow: `center` and `end` overflow on the other side; `safe` falls back to the
        // start edge.
        ("width:500px", "justify-items:center", "-50,500"),
        ("width:500px", "justify-items:safe center", "0,500"),
        (
            "width:500px",
            "justify-items:start;direction:rtl",
            "-100,500",
        ),
        (
            "width:500px",
            "justify-items:center;direction:rtl",
            "-50,500",
        ),
        ("justify-self:center;width:500px", "", "-50,500"),
        (
            "justify-self:safe center;width:500px",
            "direction:rtl",
            "-100,500",
        ),
        ("justify-self:safe end;width:500px", "", "0,500"),
        // Floats stay unaligned.
        ("float:left", "justify-items:center", "0,30"),
        ("float:right", "justify-items:center", "370,30"),
    ] {
        let got = one(
            &mut v,
            &format!(
                "d.style.cssText='{parent}';p.style.cssText='{style}';\
                 var r=p.getBoundingClientRect();console.log([r.x,r.width].join())"
            ),
        );
        assert_eq!(got, expected, "{style} in {parent}");
    }
}

/// A transform may leave a box without an area. It is then a point or a line, not the box that it
/// was without the transform.
#[test]
fn a_box_scaled_to_nothing_has_no_size() {
    let (mut v, _) = load(
        "<!doctype html><style>body{margin:0}div{position:absolute;left:100px;top:50px;\
         width:80px;height:40px}p{margin:0;height:10px}</style>\
         <div style='transform:scale(0)'><p></p></div><div style='transform:scaleX(0)'><p></p></div>\
         <div style='transform:matrix(0,0,0,0,10,20)'><p></p></div>",
    );
    let found = one(
        &mut v,
        "console.log([...document.querySelectorAll('div,p')].map(e=>{\
         const r=e.getBoundingClientRect();return [r.x,r.y,r.width,r.height].join()}).join(' '))",
    );
    assert_eq!(
        found,
        "140,70,0,0 140,70,0,0 140,50,0,40 140,50,0,10 150,90,0,0 150,90,0,0"
    );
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
fn computed_values_of_placeholder() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>input::placeholder{color:red;font-size:20px;opacity:.5}</style>\
             <input id=i placeholder='Name'><div id=d></div>",
        );
        let m = run(
            &mut v,
            "var p=getComputedStyle(document.getElementById('i'),'::placeholder');\
             console.log('color='+p.color);\
             console.log('font-size='+p.fontSize);\
             console.log('opacity='+p.opacity);\
             console.log('div='+getComputedStyle(document.getElementById('d'),'::placeholder').opacity);",
        );
        assert_eq!(
            m,
            [
                "color=rgb(255, 0, 0)",
                "font-size=20px",
                "opacity=0.5",
                "div=1"
            ]
        );
    });
}

#[test]
fn computed_values_of_file_selector_button() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>#f::file-selector-button{color:red;background:#010203;\
             padding-left:7px;border-radius:5px}</style>\
             <input id=f type=file><input id=x type=file disabled><input id=t><div id=d></div>",
        );
        let m = run(
            &mut v,
            "var p=getComputedStyle(document.getElementById('f'),'::file-selector-button');\
             console.log('color='+p.color);\
             console.log('background='+p.backgroundColor);\
             console.log('padding='+p.paddingLeft);\
             console.log('radius='+p.borderRadius);\
             console.log('disabled='+getComputedStyle(document.getElementById('x'),'::file-selector-button').color);\
             console.log('text='+getComputedStyle(document.getElementById('t'),'::file-selector-button').color);\
             console.log('div='+getComputedStyle(document.getElementById('d'),'::file-selector-button').color);",
        );
        assert_eq!(
            m,
            [
                "color=rgb(255, 0, 0)",
                "background=rgb(1, 2, 3)",
                "padding=7px",
                "radius=5px",
                "disabled=rgba(16, 16, 16, 0.3)",
                "text=rgb(0, 0, 0)",
                "div=rgb(0, 0, 0)"
            ]
        );
    });
}

#[test]
fn computed_values_of_marker() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>\
             li { font: 10px/10px sans-serif; color: rgb(0, 128, 0); text-indent: 9px;\
                  text-transform: lowercase; text-wrap-style: balance }\
             .inside { list-style-position: inside }\
             .none { list-style-type: none }\
             .content::marker { content: none }\
             .rule::marker { color: rgb(255, 0, 0); background-color: rgb(1, 2, 3);\
                             width: 99px; text-indent: 5px }\
             </style>\
             <ol><li id=o>a</li><li id=i class=inside>a</li>\
             <li id=n class=none>a</li><li id=c class=content>a</li>\
             <li id=m class=rule>a</li></ol>",
        );
        let m = run(
            &mut v,
            "function v(id,p){return getComputedStyle(document.getElementById(id),'::marker')[p]}\
             console.log([v('o','display'),v('o','height'),v('o','color'),v('o','unicodeBidi'),\
                          v('o','textTransform'),v('o','textIndent'),v('o','textWrapStyle')].join('|'));\
             console.log(v('o','width'));\
             console.log([v('i','display'),v('i','width'),v('i','height')].join('|'));\
             console.log([v('n','width'),v('n','height')].join('|'));\
             console.log([v('c','width'),v('c','height')].join('|'));\
             console.log([v('m','display'),v('m','color'),v('m','backgroundColor'),\
                          v('m','textIndent'),v('m','height')].join('|'));\
             console.log(v('m','width'));",
        );
        assert_eq!(
            m[0], "inline-block|10px|rgb(0, 128, 0)|isolate|none|0px|auto",
            "{m:?}"
        );
        let width = |s: &str| s.strip_suffix("px").and_then(|n| n.parse::<f64>().ok());
        let o_width = width(&m[1]).unwrap_or_else(|| panic!("{m:?}"));
        assert!(o_width > 0.0 && o_width < 99.0, "{o_width}");
        // Inside markers are inline and have no box size; `list-style-type: none` and
        // `content: none` generate no marker box.
        assert_eq!(m[2], "inline|auto|auto");
        assert_eq!(m[3], "auto|auto");
        assert_eq!(m[4], "auto|auto");
        // Only the marker properties apply: background and width declared on the marker stay
        // initial (the used width of the existing marker box is reported instead of 99px).
        assert_eq!(
            m[5],
            "inline-block|rgb(255, 0, 0)|rgba(0, 0, 0, 0)|0px|10px"
        );
        let m_width = width(&m[6]).unwrap_or_else(|| panic!("{m:?}"));
        assert!(m_width > 0.0 && m_width < 99.0, "{m_width}");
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

/// A margin that is a length is reported as it is: layout widens the one at the end of the line.
#[test]
fn a_margin_does_not_take_what_a_block_leaves_of_its_line() {
    let html = "<style>.o{width:700px}.o>*{width:300px;height:10px}</style><div class=o>\
        <p style='margin:0'></p><p style='margin:0 5px 0 3px'></p><p style='margin:0 10%'></p>\
        <p style='margin:0 auto'></p><p style='margin:0 auto 0 20px'></p>\
        <p style='margin:0 5px;zoom:2'></p></div>";
    big_stack(move || {
        let (mut v, _) = load(html);
        assert_eq!(
            one(
                &mut v,
                "console.log([...document.querySelectorAll('p')].map(e => {\
                 const s = getComputedStyle(e); return s.marginLeft + ' ' + s.marginRight }).join())"
            ),
            "0px 0px,3px 5px,70px 70px,200px 200px,20px 380px,5px 5px"
        );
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
            "<div id=a></div><div id=b hidden></div><script>var a=document.getElementById('a'),n=0;\
             document.getElementById('b').innerHTML='<!---->'.repeat(49000);\
             try{for(var i=0;i<200;i++){a.setAttribute('style','height:'+i+'px');a.getBoundingClientRect();n++}}\
             catch(e){console.log(e.name+' '+n)}</script>",
        );
        assert_eq!(m, ["QuotaExceededError 81"]);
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
fn viewport_scroll_reaches_visible_overflow_below_a_percentage_height_root() {
    big_stack(|| {
        for height in ["min-height", "height"] {
            let (mut v, _) = load(&format!(
                "<!doctype html><style>html{{height:100%}}body{{margin:0;display:flex;
                 flex-direction:column;{height}:100%}}main{{flex:none;height:960px}}</style>
                 <main></main>"
            ));
            assert_eq!(v.document_height(), 960.);
            assert_eq!(
                one(
                    &mut v,
                    "scrollTo({top:240,behavior:'instant'});console.log([scrollY,
                     document.documentElement.scrollHeight,document.documentElement.clientHeight].join(','))"
                ),
                "240,960,300"
            );
            assert_eq!(one(&mut v, "scrollTo(0,2000);console.log(scrollY)"), "660");
        }
    });
}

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
fn scrollbar_gutter_widths_and_computed_style() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0'>             <div id=a style='width:100px;padding:10px;overflow:auto;scrollbar-gutter:stable'></div>             <div id=b style='width:100px;overflow:hidden;scrollbar-gutter:stable both-edges'></div>             <div id=c style='width:100px;overflow:hidden;scrollbar-gutter:auto'></div>",
        );
        let m = one(
            &mut v,
            r#"var a=document.getElementById('a'),b=document.getElementById('b'),
              c=document.getElementById('c'),rb=b.getBoundingClientRect();
              console.log([a.clientWidth,a.offsetWidth,getComputedStyle(a).scrollbarGutter,
              b.clientWidth,rb.x,rb.width,c.clientWidth,
              getComputedStyle(c).scrollbarGutter].join(','))"#,
        );
        assert_eq!(m, "112,120,stable,84,0,100,100,auto");
    });
}

#[test]
fn scrollbar_gutter_on_a_non_scrolling_box_reserves_nothing() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0'>             <div id=v style='width:100px;overflow:visible;scrollbar-gutter:stable'></div>             <div id=c style='width:100px;overflow:clip;scrollbar-gutter:stable both-edges'></div>             <div id=h style='width:100px;overflow:hidden;scrollbar-gutter:stable'></div>",
        );
        let m = one(
            &mut v,
            r#"var v=document.getElementById('v'),c=document.getElementById('c'),
              h=document.getElementById('h');
              console.log([v.clientWidth,v.offsetWidth,c.clientWidth,c.offsetWidth,
              h.clientWidth,h.offsetWidth].join(','))"#,
        );
        assert_eq!(m, "100,100,100,100,92,100");
    });
}

#[test]
fn root_scrollbar_gutter_narrows_the_root_client_width() {
    big_stack(|| {
        let (mut v, _) =
            load("<html style='scrollbar-gutter:stable'><body style='margin:0'></body></html>");
        assert_eq!(
            one(&mut v, "console.log(document.documentElement.clientWidth)"),
            "392"
        );
        let (mut v, _) = load(
            "<html style='scrollbar-gutter:stable both-edges'><body style='margin:0'></body></html>",
        );
        assert_eq!(
            one(&mut v, "console.log(document.documentElement.clientWidth)"),
            "384"
        );
    });
}

#[test]
fn zoomed_metrics_are_unscaled_and_rects_are_scaled() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0;display:flow-root'>\
             <div id=outer style='width:100px;height:100px;padding:5px;border:1px solid;margin:10px;zoom:2'>\
               <div id=inner style='width:20px;height:10px;margin:3px;padding:2px;zoom:0.5'></div>\
             </div>\
             <div id=port style='width:50px;height:20px;overflow:auto;zoom:2'>\
               <div style='width:200px;height:100px'></div></div>\
             <div id=none style='display:none;zoom:3'></div>",
        );
        let m = one(
            &mut v,
            r#"var o=document.getElementById('outer'),i=document.getElementById('inner'),
                p=document.getElementById('port'),n=document.getElementById('none');
              var so=getComputedStyle(o),si=getComputedStyle(i),ro=o.getBoundingClientRect(),
                  ri=i.getBoundingClientRect();
              p.scrollLeft=30;p.scrollTop=10;
              console.log([so.width,so.height,so.paddingTop,so.marginLeft,so.borderTopWidth,
                si.width,si.paddingTop,si.marginTop,
                ro.x,ro.y,ro.width,ro.height,ri.x,ri.y,ri.width,ri.height,
                o.offsetLeft,o.offsetTop,o.offsetWidth,o.offsetHeight,
                o.clientWidth,o.clientHeight,o.clientTop,o.clientLeft,
                i.offsetParent===o,i.offsetWidth,i.offsetLeft,i.offsetTop,
                p.scrollWidth,p.scrollHeight,p.scrollLeft,p.scrollTop,
                o.currentCSSZoom,i.currentCSSZoom,p.currentCSSZoom,n.currentCSSZoom,
                document.elementFromPoint(80,40)===o,
                document.elementFromPoint(250,30)===o].join(','))"#,
        );
        assert_eq!(
            m,
            "100px,100px,5px,10px,1px,\
             20px,2px,3px,\
             20,20,224,224,35,35,24,14,\
             10,10,112,112,\
             110,110,1,1,\
             true,24,13,13,\
             200,100,30,10,\
             2,1,2,1,\
             true,false"
        );
        // The scroll offsets clamp in unscaled CSS px; the layout stores them scaled.
        assert_eq!(
            one(
                &mut v,
                "p.scrollTo(999,999);console.log([p.scrollLeft,p.scrollTop].join(','))"
            ),
            "150,80"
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
fn load_handler_sees_parser_scroll_and_its_own_scroll_survives_history_commit() {
    big_stack(|| {
        let (mut v, logs) = load(
            r#"<!doctype html><style>body{margin:0;height:50vh}main{height:200vh}</style>
            <body onload="console.log(scrollY);window.scroll(0,document.body.offsetHeight)">
            <main></main><script>scrollTo(0,75)</script>"#,
        );
        assert_eq!(logs, ["75"]);
        assert_eq!(v.scroll_y(), 150.);
        assert_eq!(one(&mut v, "console.log(scrollY)"), "150");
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
                "console.log([port.scrollTop,scrollX,scrollY,document.scrollingElement.scrollTop].join(','))"
            ),
            "40,0,100,100"
        );
    });
}

fn sample(v: &mut View) -> Vec<String> {
    v.pump(std::time::Instant::now());
    messages(&v.drain_events())
}

#[test]
fn resize_observer_samples_once_per_rendering_update() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}div{width:50vw;height:20px;padding:2px;border:1px solid}</style><div></div>",
        );
        assert!(run(&mut v,r#"var div=document.querySelector('div'), ro=new ResizeObserver(([e],o)=>{
          console.log([e.target===div,ro===o,e.contentRect.x,e.contentRect.width,e.borderBoxSize[0].inlineSize].join(','));
          if(e.contentRect.width===200) div.style.width="25vw";
        });ro.observe(div);ro.observe(div);__lodeLayoutObservers();"#).is_empty());
        assert_eq!(sample(&mut v), ["true,true,2,200,206"]);
        assert_eq!(sample(&mut v), ["true,true,2,100,106"]);
        assert!(sample(&mut v).is_empty());
        v.resize(ViewConfig {
            width: 800,
            height: 300,
            scale_factor: 1.,
        });
        assert_eq!(sample(&mut v), ["true,true,2,200,206"]);
        run(&mut v, "ro.unobserve(div);div.style.width='300px';");
        assert!(sample(&mut v).is_empty());
    })
}

#[test]
fn intersections_follow_view_scrolling_clips_and_threshold_crossings() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0;height:1500px}div{position:absolute;top:320px;width:50px;height:100px}</style><div></div>",
        );
        assert_eq!(
            one(
                &mut v,
                r#"var box=document.querySelector('div'), io=new IntersectionObserver(([e])=>{
           console.log([e.isIntersecting,e.intersectionRatio,e.rootBounds.bottom].join(','));
        },{rootMargin:'0px 0px 10px', threshold:[1,0.5,0]});
        console.log(io.rootMargin+' '+io.thresholds.join(','));io.observe(box);"#
            ),
            "0px 0px 10px 0px 0,0.5,1"
        );
        assert_eq!(sample(&mut v), ["false,0,310"]);
        for (y, expected) in [
            (20, "true,0.1,310"),
            (60, "true,0.5,310"),
            (110, "true,1,310"),
        ] {
            run(&mut v, &format!("scrollTo(0,{y})"));
            assert_eq!(sample(&mut v), [expected]);
        }
        run(&mut v, "scrollBy(0,30)");
        assert!(sample(&mut v).is_empty());
        assert_eq!(
            one(
                &mut v,
                "io.disconnect();scrollTo(0,0);console.log(io.takeRecords().length)"
            ),
            "0"
        );
        assert!(sample(&mut v).is_empty());
    });
}

#[test]
fn explicit_intersection_root_and_observer_limits() {
    big_stack(|| {
        let (mut v, _) = load(SCROLL_PAGE);
        assert!(run(&mut v,r#"target.style.width="100px";target.style.height="40px";target.style.marginTop="100px";
           var io=new IntersectionObserver(([e])=>console.log(e.intersectionRatio),{root:port,threshold:[.5]});
           io.observe(target);"#).is_empty());
        assert_eq!(sample(&mut v), ["0"]);
        run(&mut v, "port.scrollTop=40;");
        assert_eq!(sample(&mut v), ["0.5"]);
        assert_eq!(
            run(
                &mut v,
                r#"io.disconnect();
          for(const opts of [{threshold:-1},{rootMargin:'1em'},{root:{}}]){
             try { new IntersectionObserver(()=>{},opts); }catch(e){console.log(e.name)}
          }
          try { for(let i=0;i<1025;i++)new ResizeObserver(()=>{}).observe(target); }catch(e){console.log(e.name)}"#
            ),
            [
                "RangeError",
                "SyntaxError",
                "TypeError",
                "QuotaExceededError"
            ]
        );
    })
}

#[test]
fn observer_target_quota_recovers_after_disconnect() {
    big_stack(|| {
        let (mut v, _) = load(SCROLL_PAGE);
        assert_eq!(
            run(
                &mut v,
                r#"let a=new ResizeObserver(()=>{});let b=new IntersectionObserver(()=>{});
            for(let i=0;i<4096;i++)a.observe(document.createElement('span'));
            try{b.observe(port)}catch(e){console.log(e.name)}
            a.disconnect();b.observe(port);b.disconnect();
            const all=[];try{for(;;){const o=new ResizeObserver(()=>{});o.observe(port);all.push(o)}}
            catch(e){console.log(all.length,e.name)}
            all.pop().disconnect();b.observe(port);console.log('done')"#
            ),
            ["QuotaExceededError", "1024 QuotaExceededError", "done"]
        );
    })
}

#[test]
fn inline_fragments_are_counted_once_and_offsets_ignore_viewport_scroll() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0;width:100px;height:1200px;font:16px/20px sans-serif}</style>\
            <div style='height:80px'></div><span style='background:red'>aaa bbb ccc ddd eee fff ggg hhh</span>",
        );
        assert_eq!(
            one(
                &mut v,
                r#"let s=document.querySelector('span');
          const y=s.offsetTop;scrollTo(0,40);
          console.log([s.getClientRects().length,s.offsetParent===document.body,s.offsetTop===y,
            Math.round(s.getClientRects()[0].top)===y-40].join(','))"#
            ),
            "3,true,true,true"
        );
    });
}

#[test]
fn visible_overflow_is_measured_but_does_not_scroll() {
    big_stack(|| {
        let (mut v, _) = load(
            "<div style='width:60px;height:60px'><div style='width:300px;height:120px'></div></div>",
        );
        assert_eq!(
            one(
                &mut v,
                r#"let p=document.querySelector('div');p.scrollTo(120,50);
            console.log([p.scrollWidth,p.scrollHeight,p.scrollLeft,p.scrollTop].join(','))"#
            ),
            "300,120,0,0"
        );
    })
}

#[test]
fn dom_rect_lists_are_indexed_snapshots_for_ranges_and_elements() {
    big_stack(|| {
        let (mut v, _) = load("<p>visible</p>");
        let result = one(
            &mut v,
            r#"
          const p=document.querySelector('p'),r=document.createRange();
          r.selectNodeContents(p);
          const lists=[p.getClientRects(),r.getClientRects()];
          const List=DOMRectList, original=p.getClientRects;
          Element.prototype.getClientRects=()=>{throw Error("public getter")};
          window.DOMRectList=function(){throw Error("page constructor")};
          r.selectNode(p);
          lists.push(original.call(p),r.getClientRects());
          p.remove();
          console.log(lists.every(list=>list instanceof List && !Array.isArray(list)
            && list.length===1 && list[0] instanceof DOMRect
            && list.item(0)===list[0] && list.item(1)===null
            && Array.from(list)[0]===list[0] && Object.keys(list).join()==="0"))
        "#,
        );
        assert_eq!(result, "true");
    });
}

#[test]
fn range_rects_use_laid_out_glyphs_and_selection_is_unpainted() {
    big_stack(|| {
        let (mut v, _) =
            load("<style>body{margin:0}p{margin:0;font:20px/30px monospace}</style><p>abcde</p>");
        let before = v.render();
        let m = run(
            &mut v,
            r#"let t=document.querySelector("p").firstChild,r=document.createRange();
          r.setStart(t,1);r.setEnd(t,3);
          let box=r.getBoundingClientRect();
          console.log(box.x>0,box.width>box.x,box.height,r.getClientRects().length);
          document.onselectionchange=()=>console.log(String(getSelection()));
          getSelection().addRange(r);"#,
        );
        assert_eq!(m, ["true true 24 1", "bc"]);
        assert!(v.render().rgba == before.rgba);
    })
}

#[test]
fn cssom_rule_mutations_restyle_and_external_rules_stay_opaque() {
    big_stack(|| {
        let (mut v, _) = load(
            r#"<style title=local>body{margin:0}div{width:50px;height:50px;background:red}</style>
            <link rel=stylesheet href="https://elsewhere.test/other.css"><div></div>"#,
        );
        assert_eq!(&v.render().rgba[..4], &[255, 0, 0, 255]);
        assert_eq!(
            one(
                &mut v,
                r#"let list=document.styleSheets,s=list[0],rs=s.cssRules;
            console.log(list.length,s===document.querySelector("style").sheet,s.title,rs.length,rs[1].selectorText)"#
            ),
            "2 true local 2 div"
        );
        assert_eq!(
            one(
                &mut v,
                r#"s.insertRule("div { background:blue }",2);
          console.log(rs.length,getComputedStyle(document.querySelector("div")).backgroundColor)"#
            ),
            "3 rgb(0, 0, 255)"
        );
        assert_eq!(&v.render().rgba[..4], &[0, 0, 255, 255]);
        assert_eq!(
            one(
                &mut v,
                r#"rs[2].style.backgroundColor="lime";console.log(rs[2].style.backgroundColor)"#
            ),
            "lime"
        );
        assert_eq!(&v.render().rgba[..4], &[0, 255, 0, 255]);
        assert_eq!(
            run(
                &mut v,
                r#"s.deleteRule(2);
            for(const op of [()=>list[1].cssRules,()=>list[1].insertRule("a{}"),()=>list[1].deleteRule(0)]){
                try{op()}catch(e){console.log(e.name)}
            }"#
            ),
            ["SecurityError", "SecurityError", "SecurityError"]
        );
        assert_eq!(&v.render().rgba[..4], &[255, 0, 0, 255]);
    })
}

#[test]
fn constructed_sheets_apply_media_and_are_free_of_style_src() {
    big_stack(|| {
        let script = r#"const sheet=new CSSStyleSheet();sheet.replaceSync("@media (min-width: 100px){body{background:blue}}");
          document.adoptedStyleSheets=[sheet];console.log(sheet.cssRules[0].cssRules[0].selectorText);"#;
        let (mut v, _) = load("<body>");
        assert_eq!(one(&mut v, script), "body");
        assert_eq!(&v.render().rgba[..4], &[0, 0, 255, 255]);
        run(&mut v, "sheet.disabled=true");
        assert_eq!(&v.render().rgba[..4], &[255; 4]);
        run(
            &mut v,
            "sheet.disabled=false;sheet.cssRules[0].insertRule('body { background: red }',1)",
        );
        assert_eq!(&v.render().rgba[..4], &[255, 0, 0, 255]);
        run(&mut v, "document.adoptedStyleSheets=[]");
        assert_eq!(&v.render().rgba[..4], &[255; 4]);
        // As in Chromium: the script that makes one may set any style through the CSSOM.
        let (mut strict, _) = load(
            r#"<meta http-equiv="Content-Security-Policy" content="style-src 'none'"><style>body{background:red}</style><body>"#,
        );
        assert_eq!(&strict.render().rgba[..4], &[255; 4]);
        assert_eq!(one(&mut strict, script), "body");
        assert_eq!(&strict.render().rgba[..4], &[0, 0, 255, 255]);
    })
}

#[test]
fn hit_testing_uses_paint_order_and_current_layout() {
    big_stack(|| {
        let (mut v, log) = load(
            r#"<style>div{position:absolute;left:15px;top:15px;width:50px;height:50px}#skip{pointer-events:none}</style><div id=a></div><div id=b></div><div id=skip></div><script>console.log(document.elementFromPoint(20,20).id)</script>"#,
        );
        assert_eq!(log, ["b"]);
        let log = run(
            &mut v,
            r#"
            console.log(document.elementsFromPoint(20,20).map(e=>e.id).filter(Boolean).join());
            document.querySelector('#b').style.display='none';
            console.log(document.elementFromPoint(20,20).id,document.elementFromPoint(400,0),document.elementsFromPoint(0,-1).length);
        "#,
        );
        assert_eq!(log, ["b,a", "a null 0"]);
    });
}
#[test]
fn idle_work_runs_after_animation_and_can_cancel_or_reschedule() {
    big_stack(|| {
        let (mut v, _) = load("<script>void 0</script><p>hi");
        let start = std::time::Instant::now();
        v.pump(start);
        run(
            &mut v,
            r#"
            requestAnimationFrame(()=>console.log('frame'));
            const id=requestIdleCallback(()=>console.log('cancelled'));cancelIdleCallback(id);
            requestIdleCallback(d=>{
                console.log('idle',d instanceof IdleDeadline,d.didTimeout,d.timeRemaining());
                requestIdleCallback(d=>console.log('next',d.didTimeout,d.timeRemaining()>=0));
            },{timeout:5});
        "#,
        );
        let status = v.pump(start + std::time::Duration::from_millis(32));
        assert!(status.next_wakeup.is_some());
        assert_eq!(messages(&v.drain_events()), ["frame", "idle true true 0"]);
        for i in 2..12 {
            v.pump(start + std::time::Duration::from_millis(i * 32));
            let out = messages(&v.drain_events());
            if !out.is_empty() {
                assert_eq!(out, ["next false true"]);
                return;
            }
        }
        panic!("no idle turn");
    });
}

#[test]
fn parser_upgrades_registered_elements_and_restyles_defined() {
    big_stack(|| {
        let (mut v, log) = load(
            r#"<style>x-note{display:block;color:red}x-note:defined{color:green}</style>
        <x-note id="before"></x-note>
        <script>
        class Note extends HTMLElement{
            connectedCallback(){console.log(this.id,this.matches(':defined'))}
        }
        console.log(getComputedStyle(document.querySelector('x-note')).color);
        customElements.define('x-note',Note);
        console.log(getComputedStyle(document.querySelector('x-note')).color);
        document.addEventListener("DOMContentLoaded",()=>console.log("ready"));
        </script>
        <x-note id="mid"></x-note><script>console.log(document.querySelector('#mid') instanceof Note)</script>
        <x-note id="end"></x-note>"#,
        );
        assert_eq!(
            log,
            [
                "rgb(255, 0, 0)",
                "before true",
                "rgb(0, 128, 0)",
                "mid true",
                "true",
                "end true",
                "ready"
            ]
        );
        assert_eq!(
            one(
                &mut v,
                "document.body.innerHTML='<x-note id=late></x-note>'"
            ),
            "late true"
        );
    });
}

#[test]
fn typed_om_uses_inline_declarations_and_live_computed_values() {
    big_stack(|| {
        let (mut v, _) = load("<style>main{width:200px}</style><main><div id=a></div></main>");
        let out = run(
            &mut v,
            r#"
 const a=document.getElementById("a"), style=a.attributeStyleMap, read=a.computedStyleMap();
 style.set("width",CSS.percent(25));style.set("display",new CSSKeywordValue("block"));
 console.log(style.get("width").unit,read.get("width").value,read.get("width").unit,read.get("display").value);
 style.set("width",CSS.px(65));console.log(read.get("width").value,String(style.get("width")),Array.from(style).length);
 style.set("font-family","serif");style.append("font-family","monospace");
 console.log(style.getAll("font-family").length,style.has("width"));
 style.delete("width");style.clear();console.log(style.size,typeof read.set);
 "#,
        );
        assert_eq!(
            out,
            [
                "percent 25 percent block",
                "65 65px 2",
                "2 true",
                "0 undefined"
            ]
        );
    })
}

#[test]
fn inserting_in_nested_supports_restyles_the_page() {
    big_stack(|| {
        let (mut v, _) = load("<body>");
        assert_eq!(
            one(
                &mut v,
                r#"const sheet=new CSSStyleSheet();sheet.replaceSync("@layer a {@supports (display: block) {}}");
 document.adoptedStyleSheets=[sheet];const group=sheet.cssRules[0].cssRules[0];
 console.log(group.conditionText);"#
            ),
            "(display: block)"
        );
        run(&mut v, "group.insertRule('body { background: red }')");
        assert_eq!(&v.render().rgba[..4], &[255, 0, 0, 255]);
        run(&mut v, "group.deleteRule(0)");
        assert_eq!(&v.render().rgba[..4], &[255; 4]);
    });
}

#[test]
fn hit_text_and_modify_selection_across_wrapped_lines() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}p{margin:0;width:58px;font:16px monospace;line-height:24px}</style><p>one two three four five</p>",
        );
        let out = run(
            &mut v,
            r#"
        const t=document.querySelector("p").firstChild,c=document.caretPositionFromPoint(2,8);
        console.log(c instanceof CaretPosition,c.offsetNode===t,c.offset,c.getClientRect().height>0);
        const r=document.caretRangeFromPoint(2,8);
        console.log(r.collapsed,r.startContainer===t,document.caretPositionFromPoint(-1,4)===null);
        const s=getSelection();s.addRange(r);
        s.modify("extend","forward","word");console.log(String(s),s.containsNode(t,true),s.containsNode(t));
        s.collapseToStart();s.modify("move","forward","line");console.log(s.focusOffset>=4);
        s.modify("extend","right","lineboundary");console.log(!s.isCollapsed);
        s.collapseToEnd();s.modify("extend","backward","character");console.log(String(s).length);
        "#,
        );
        assert_eq!(
            out,
            [
                "true true 0 true",
                "true true true",
                "one true false",
                "true",
                "true",
                "1"
            ]
        );
    });
}

#[test]
fn visibility_options_see_ancestor_opacity_and_live_layout() {
    big_stack(|| {
        let (mut v, _) = load("<div style='opacity:0'><p style='visibility:hidden'>text</p></div>");
        assert_eq!(
            run(
                &mut v,
                r#"
 const p=document.querySelector("p");console.log(p.checkVisibility(),p.checkVisibility({opacityProperty:true}),p.checkVisibility({checkVisibilityCSS:true}));
 p.parentElement.style.opacity="1";p.style.visibility="visible";
 console.log(p.checkVisibility({checkOpacity:true,visibilityProperty:true}));
 p.style.display="none";console.log(p.checkVisibility());
 "#
            ),
            ["true false false", "true", "false"]
        );
    });
}

#[test]
fn computed_shorthands_follow_layout_but_only_longhands_are_indexed() {
    big_stack(|| {
        let (mut v, _) = load(
            r##"<style>
        body{margin:0} #c{width:200px} #a{margin:10% 5%;padding:5px 8px; border: 2px solid red;
        color:blue; box-shadow:1px 2px; background:linear-gradient(to right,red,blue) center/cover;
        aspect-ratio:auto 16/9;grid-template-columns:20px 1fr;grid-column:span 2;
        font-synthesis:weight; text-emphasis:open circle; column-rule:3px solid green;
        scroll-margin:2px 3px; filter:brightness(1.5);counter-reset:step 5}
        #a::before{content: 'x' counter(step);counter-increment:step}
        </style><body><div id=c><div id=a>item</div></div>"##,
        );
        let lines = run(
            &mut v,
            r#"
          const el=document.getElementById("a"),styles=getComputedStyle(el);
          const props=Array.from({length:styles.length},(_,i)=>styles.item(i));
          // CSSOM lists standard longhands first and vendor-prefixed ones last.
          // Require strict lexical order within both groups.
          const sortKey=name=>(name.startsWith("-")?"1":"0")+name;
          console.log(props.includes("margin"),props.includes("grid-template-columns"),
            props.includes("background-image"),new Set(props).size===props.length,
            props.every((p,i)=>!i||sortKey(props[i-1])<sortKey(p)));
          console.log(styles.margin,styles.padding,styles.border,styles.aspectRatio);
          console.log(styles.backgroundImage,styles.getPropertyValue("BACKGROUND-SIZE"),styles.boxShadow);
          console.log(styles.gridTemplateColumns,styles.gridColumn,styles["scroll-margin"],styles.filter);
          console.log(styles.fontSynthesis,styles.textEmphasis,styles.columnRule,styles.counterReset);
          const p=getComputedStyle(el,"::before"); console.log(p.content,p.counterIncrement);
          el.style.marginLeft="22px"; el.style.borderTopColor="yellow"; el.style.filter="none";
          console.log(styles.margin,styles.border==="",styles.filter);
        "#,
        );
        assert_eq!(
            lines,
            [
                "false true true true true",
                "20px 10px 5px 8px 2px solid rgb(255, 0, 0) auto 16 / 9",
                "linear-gradient(90deg, rgb(255, 0, 0), rgb(0, 0, 255)) cover rgb(0, 0, 255) 1px 2px 0px 0px",
                "20px 1fr span 2 2px 3px brightness(1.5)",
                "weight open circle rgb(0, 0, 255) 3px solid rgb(0, 128, 0) step 5",
                r#""x" counter(step) step 1"#,
                "20px 10px 20px 22px true none",
            ]
        );
    })
}

#[test]
fn observer_batches_keep_private_state_out_of_page_methods_and_setters() {
    big_stack(|| {
        let (mut v, _) =
            load("<style>body{margin:0}div{width:100px;height:40px}</style><div></div>");
        assert!(
            run(
                &mut v,
                r#"
            const t=document.querySelector("div");
            let calls=0;
            function unexpected(){calls++;throw Error("page method called")}
            Object.defineProperty(Array.prototype,"0",{set:unexpected,configurable:true});
            Object.defineProperty(Array.prototype,Symbol.iterator,{value:unexpected});
            Object.defineProperty(RegExp.prototype,Symbol.split,{value:unexpected});
            for(let i=0;i<2;i++){
                const proto=i?DOMRect.prototype:DOMRectReadOnly.prototype;
                Object.defineProperty(proto,"width",{get:unexpected,configurable:true});
                Object.defineProperty(proto,"left",{get:unexpected,configurable:true});
                proto.toJSON=unexpected;
            }
            for(const k in {queue:1,thresholds:1,margin:1,root:1,rootMargin:1})
                Object.defineProperty(Object.prototype,k,{set:unexpected,configurable:true});
            const io=new IntersectionObserver(entries=>{
                console.log(io.rootMargin,io.thresholds[0],entries[0].intersectionRatio,calls);
            },{rootMargin:"1px 2% 3px",threshold:[0.75,0.25]});
            const ro=new ResizeObserver(entries=>{
                console.log(entries[0].contentBoxSize[0].inlineSize,calls);
            });
            io.observe(t);
            ro.observe(t);
            "#
            )
            .is_empty()
        );
        assert_eq!(sample(&mut v), ["1px 2% 3px 2% 0.25 1 0", "100 0"]);
        assert!(sample(&mut v).is_empty());
    });
}

#[test]
fn typed_maps_capture_the_original_style_and_layout_accessors() {
    big_stack(|| {
        let (mut v, _) = load("<p id=a style='width:10px'>Value</p>");
        let m = one(
            &mut v,
            r#"
            const el=document.getElementById("a"),fail=()=>{throw Error("replaced")};
            window.getComputedStyle=CSSStyleDeclaration.prototype.getPropertyValue=fail;
            Object.defineProperty(el,"style",{get:fail});
            const inline=el.attributeStyleMap,read=el.computedStyleMap();
            const before=read.get("width");
            inline.set("width",CSS.in(1).add(CSS.px(4)).to("px"));
            console.log([String(before),read.has("width"),String(read.get("width")),
                String(inline.get("width")),read===el.computedStyleMap()].join("|"));
        "#,
        );
        assert_eq!(m, "10px|true|100px|100px|true");
    });
}

#[test]
fn scroll_into_view_validates_once_and_can_stop_at_the_nearest_container() {
    big_stack(|| {
        let (mut v, _) = load(SCROLL_PAGE);
        assert_eq!(
            one(
                &mut v,
                r#"
            port.scrollTo(120,60);
            let reads=0;
            const options={get behavior(){reads++;return "instant"},block:"start",inline:"start",container:"nearest"};
            target.scrollIntoView(options);
            console.log(port.scrollLeft,port.scrollTop,window.scrollY,reads)"#
            ),
            "0 0 0 1"
        );
        assert_eq!(
            one(
                &mut v,
                r#"
            port.scrollTo(120,60);
            let failures=0;
            for(const k of ["behavior","block","inline","container"]){
                try{target.scrollIntoView({[k]:"invalid"})}catch(e){if(e instanceof TypeError)failures++}
            }
            try{port.scrollBy({top:10,behavior:"invalid"})}catch(e){if(e instanceof TypeError)failures++}
            console.log(port.scrollLeft,port.scrollTop,window.scrollY,failures)"#
            ),
            "120 60 0 5"
        );
        assert_eq!(
            one(
                &mut v,
                r#"
            options.container="all";
            target.scrollIntoView(options);
            console.log(port.scrollLeft,port.scrollTop,window.scrollY,reads)"#
            ),
            "0 0 23 2"
        );
    })
}

#[test]
fn scroll_into_view_in_a_fixed_box_leaves_the_page_where_it_is() {
    big_stack(|| {
        let (mut v, _) = load(
            "<div id=side style='position:fixed;top:0;height:200px;width:90px;overflow:auto'>
             <div style='height:900px'></div><a id=a style='display:block;height:20px'>A</a>
             <div style='height:900px'></div></div><div style='height:3000px'></div>",
        );
        assert_eq!(
            one(
                &mut v,
                "a.scrollIntoView({block:'center'});side.scrollIntoView();
                 console.log(side.scrollTop,scrollY)"
            ),
            "810 0"
        );
    })
}

#[test]
fn first_geometry_query_uses_original_viewport_and_layout_operations() {
    big_stack(|| {
        let (mut v, _) = load(SCROLL_PAGE);
        assert_eq!(
            one(
                &mut v,
                r#"
            const fail=()=>{throw Error("replaced")};
            const before=Object.getOwnPropertyDescriptor(window,"VisualViewport").get;
            Object.defineProperty(window,"innerWidth",{get:fail});
            Object.defineProperty(window,"innerHeight",{get:fail});
            Element.prototype.getBoundingClientRect=fail;
            DOMRectReadOnly.prototype.toJSON=fail;
            CSSStyleDeclaration.prototype.getPropertyValue=fail;
            window.getComputedStyle=fail;
            const vv=visualViewport;
            Object.defineProperty(window,"visualViewport",{value:null});
            vv.addEventListener=vv.removeEventListener=fail;
            vv.onresize=fail;
            vv.onresize=()=>console.log("resize",vv.width,vv.height);
            port.scrollTop=20;
            target.scrollIntoView({container:"nearest"});
            console.log(typeof before,vv.width,vv.height,port.scrollTop,target.checkVisibility())"#
            ),
            "function 400 300 0 true"
        );
        v.resize(ViewConfig {
            width: 480,
            height: 320,
            scale_factor: 1.0,
        });
        v.pump(std::time::Instant::now());
        assert_eq!(messages(&v.drain_events()), ["resize 480 320"]);
    })
}

#[test]
fn horizontal_viewport_metrics_follow_parse_and_live_scroll() {
    big_stack(|| {
        let (mut v, logs) = load(
            r#"<!doctype html><style>body{margin:0}main{width:700px;height:20px}</style>
            <main id="wide"></main><script>window.scrollTo(75,0);console.log(scrollX)</script>"#,
        );
        assert_eq!(logs, ["75"]);
        assert_eq!(v.scroll_x(), 75.);
        let wide = v.mutate(|e| e.element_by_id("wide")).flatten().unwrap();
        assert_eq!(v.viewport_rect(wide).unwrap().x, -75.);
        assert_eq!(
            one(
                &mut v,
                "scrollBy(100,0);console.log([scrollX,pageXOffset,visualViewport.pageLeft,document.documentElement.scrollLeft,document.querySelector('main').getBoundingClientRect().left].join(','))"
            ),
            "175,175,175,175,-175"
        );
        assert_eq!(one(&mut v, "scrollTo(500,0);console.log(scrollX)"), "300");
        assert_eq!(
            one(
                &mut v,
                "document.querySelector('main').style.width='100px';console.log(scrollX)"
            ),
            "0"
        );
        assert_eq!(v.scroll_x(), 0.);
    });
}

/// The widths are those of Chromium. Each cell has a minimum and a maximum content width.
#[test]
fn table_columns_share_the_width_as_in_css_tables_3() {
    big_stack(|| {
        let (_, widths) = load(
            r##"<!doctype html><style>body{margin:0;font:16px/20px sans-serif}table{border-spacing:0;border-collapse:separate}td{padding:0;height:10px}i{display:inline-block;height:5px}</style>
<div id=o></div><script>
const cases=[
 [600,['100%',50,50],['',30,30]],
 [600,['100%',50,150],['',30,90],['',20,20]],
 [600,['50%',50,50],['',30,30],['',30,90]],
 [600,['50%',50,50],['20%',30,30]],
 [600,['100px',50,50],['',30,30]],
 [600,['100px',50,50],['200px',30,30]],
 [100,['100px',50,50],['',30,90]],
 [130,['100px',50,50],['',30,90]],
 [600,['60%',50,50],['60%',50,50],['',30,30]],
 [600,['100px',50,50],['50%',30,30]],
 [600,['0%',50,50],['',30,30]],
 [60,['50%',50,50],['',30,60]],
];
for(const [w,...c] of cases){const t=document.createElement('table');t.style.width=w+'px';const r=t.insertRow();
for(const [cw,mn,mx] of c){const d=r.insertCell();d.style.width=cw;let h=`<i style="width:${mn}px"></i>`;for(let x=mn;x<mx;x+=10)h+='<wbr><i style="width:10px"></i>';d.innerHTML=h}
o.append(t);console.log(t.offsetWidth,[...r.cells].map(d=>Math.round(d.getBoundingClientRect().width)).join(' '))}
</script>"##,
        );
        assert_eq!(
            widths,
            [
                "600 570 30",
                "600 550 30 20",
                "600 300 75 225",
                "600 429 171",
                "600 100 500",
                "600 200 400",
                "100 70 30",
                "130 100 30",
                "600 341 229 30",
                "600 300 300",
                "600 50 550",
                "80 50 30",
            ]
        );
    });
}

/// Content that is not as tall as its box: in the middle of a button, and where `align-content`
/// says in a block (CSS Box Alignment 3 §5.1.1). The positions are those of Chromium.
#[test]
fn content_is_aligned_in_a_tall_box() {
    big_stack(|| {
        let (_, tops) = load(
            r##"<style>body{margin:0;font:16px/20px sans-serif}
            button,div{display:block;position:absolute;top:0;margin:0;padding:0;border:0;width:60px;height:60px}
            i{display:block;height:20px}</style>
            <button><i></i></button>
            <button style="display:inline-block;height:auto;min-height:40px"><i></i></button>
            <button style="height:10px"><i></i></button>
            <button style="display:grid"><i></i></button>
            <button><i style="margin:5px 0 15px"></i></button>
            <div><i></i></div>
            <div style="align-content:center"><i></i></div>
            <div style="align-content:end"><i></i></div>
            <div style="align-content:space-evenly"><i></i></div>
            <div style="align-content:space-between"><i></i></div>
            <div style="align-content:center;height:10px"><i></i></div>
            <div style="align-content:center"><b style="position:relative;display:block;height:20px"><i style="position:absolute;top:3px"></i></b></div>
            <div style="align-content:center"><i style="position:absolute"></i><b style="display:block;height:30px"></b></div>
            <div style="align-content:center"><i style="float:left"></i></div>
            <section style="display:flex;height:80px"><button style="position:static;height:auto"><i></i></button></section>
            <script>console.log([...document.querySelectorAll("i")].map(e => e.getBoundingClientRect().top).join(" "))</script>"##,
        );
        assert_eq!(tops, ["20 10 0 0 15 0 20 40 20 0 0 23 15 20 30"]);
    });
}

/// The line of a text field is in the middle, whatever its height.
#[test]
fn the_text_of_a_tall_field_is_in_the_middle() {
    big_stack(|| {
        for (style, value) in [
            ("height:60px", "value"),
            ("height:60px", "placeholder"),
            ("min-height:60px;height:auto", "value"),
            ("height:40px;padding:10px 0", "value"),
        ] {
            let (mut v, _) = load(&format!(
                "<!doctype html><style>body{{margin:0}}input,input::placeholder{{color:#000;background:#fff}}</style>
                 <input {value}=HHHH style='display:block;border:0;padding:0;font:20px/24px sans-serif;{style}'>"
            ));
            let f = v.render();
            let dark = |y: &u32| (0..60).any(|x| f.rgba[((y * f.width + x) * 4) as usize] < 60);
            let (top, bottom) = (
                (0..60).find(dark).expect("ink"),
                (0..60).rev().find(dark).expect("ink"),
            );
            assert!(
                top.abs_diff(59 - bottom) <= 3,
                "{style} {value}: {top} {bottom}"
            );
        }
    });
}

/// Likewise with `table-layout: fixed`.
#[test]
fn fixed_table_columns_share_the_width() {
    big_stack(|| {
        let (_, widths) = load(
            r##"<!doctype html><style>body{margin:0;font:16px/20px sans-serif}.t{display:table;width:600px;table-layout:fixed;border-spacing:0}.r{display:table-row}.c{display:table-cell;padding:0 20px}</style><div id=o></div>
<script>for(const ws of [['60%','40%'],['100%','100px'],['90%','10%','auto'],['60%','auto'],['80%','200px'],['80%','200px','auto'],['50%','20%'],['50%','100px'],['100px','200px'],['400px','300px'],['100%','auto'],['100%','0%'],['50%','50%','50%'],['30%','30%','30%','100px']]){
let h='<div class=t><div class=r>'+ws.map(w=>`<div class=c style="width:${w}"></div>`).join('')+'</div></div>';o.innerHTML=h;console.log(o.firstChild.offsetWidth,[...o.querySelectorAll('.c')].map(e=>e.getBoundingClientRect().width.toFixed(1)).join(' '))}</script>"##,
        );
        assert_eq!(
            widths,
            [
                "600 352.9 247.1",
                "600 460.0 140.0",
                "600 511.8 88.2 0.0",
                "600 400.0 200.0",
                "600 360.0 240.0",
                "600 360.0 240.0 0.0",
                "600 408.0 192.0",
                "600 340.0 260.0",
                "600 221.1 378.9",
                "780 440.0 340.0",
                "600 600.0 0.0",
                "600 564.7 35.3",
                "600 200.0 200.0 200.0",
                "600 153.3 153.3 153.3 140.0",
            ]
        );
        let (_, border_box) = load(
            r##"<table style="table-layout:fixed;width:600px;border-spacing:0"><tr><td id=a style="box-sizing:border-box;padding:0 12px;width:60%"><td style="box-sizing:border-box;width:40%"></table>
            <script>console.log(a.offsetWidth)</script>"##,
        );
        assert_eq!(border_box, ["360"]);
    });
}

/// A script that asks for layout again and again gets it each time, and the display list is made
/// once, when the page is painted. A hit test in the script sees its changes.
#[test]
fn a_script_that_reads_a_style_needs_no_layout() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>#a{height:10px;width:50%} #a.big{height:70px;color:red;--x:1}
              .off{display:none}</style>
             <body style='margin:0'><div id=a></div><div id=b style='height:5px'></div>",
        );
        let before = v.debug_counters();
        let read = "var a = document.getElementById('a'), b = document.getElementById('b'),
              s = getComputedStyle(a);";
        let m = run(
            &mut v,
            &format!(
                "{read} var seen = [];
                 for (let i = 0; i < 10; i++) {{
                     a.className = i % 2 ? '' : 'big';
                     b.className = i % 2 ? 'off' : '';
                     seen.push(s.color === 'rgb(255, 0, 0)', s.getPropertyValue('--x').trim(),
                         getComputedStyle(b).display);
                 }}
                 a.className = 'big'; b.className = '';
                 console.log(seen.slice(0, 6).join() + ' ' + s.display)"
            ),
        );
        assert_eq!(m, ["true,1,block,false,,none block"]);
        // The layout that waits is made for the end of the script, once.
        assert!(v.debug_counters().relayouts - before.relayouts <= 1);

        // Nor does one that asks for a length that the styles tell, of a box or of none.
        let before = v.debug_counters();
        let m = run(
            &mut v,
            &format!(
                "{read} const got = [], t = getComputedStyle(b);
                 for (let i = 0; i < 10; i++) {{
                     a.style.cssText = `padding: ${{i}}px 5%; max-width: ${{i + 40}}%;
                         border-left: ${{i}}px solid; margin-top: ${{i}}px`;
                     b.className = 'off'; b.style.width = i + '%';
                     got[i] = [s.paddingTop, s.maxWidth, s.borderLeftWidth, s.marginTop,
                         s.transform, t.width, t.paddingLeft].join();
                 }}
                 a.style.cssText = b.className = ''; b.style.width = '';
                 console.log(got[0] + ' ' + got[7])"
            ),
        );
        assert_eq!(
            m,
            ["0px,40%,0px,0px,none,0%,0px 7px,47%,7px,7px,none,7%,0px"]
        );
        assert!(v.debug_counters().relayouts - before.relayouts <= 1);

        // What a layout decides is fresh after a read that made none, whatever comes first.
        for (last, want) in [
            ("s.height + ' ' + s.width", "70px 200px"),
            (
                "a.offsetHeight + ' ' + b.getBoundingClientRect().top",
                "70 70",
            ),
            ("s.height + ' ' + s.display", "70px block"),
            ("s.transformOrigin", "100px 35px"),
            ("(a.style.padding = '0 5%', s.paddingLeft)", "20px"),
            ("document.elementFromPoint(5, 60).id", "a"),
        ] {
            let src = format!(
                "{read} a.className = ''; s.color; a.className = 'big'; s.color; s.display;
                 console.log({last})"
            );
            assert_eq!(one(&mut v, &src), want, "{last}");
        }
        // And what is shown.
        run(
            &mut v,
            &format!(
                "{read} a.style.background = 'lime'; s.display; a.style.height = '90px'; s.display"
            ),
        );
        let frame = v.render();
        assert_eq!(&frame.rgba[(85 * 400 + 5) * 4..][..4], [0, 255, 0, 255]);
    });
}

#[test]
fn a_style_that_depends_on_the_layout_is_read_with_it() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>#c{container-type:inline-size;width:300px}
              @container (max-width: 200px) { #a { color: red } }</style>
             <div id=c><div id=a>x</div></div>",
        );
        let m = run(
            &mut v,
            "var c = document.getElementById('c'), s = getComputedStyle(document.getElementById('a'));
             const seen = [s.color]; c.style.width = '100px'; seen.push(s.color);
             c.style.width = '250px'; seen.push(s.color); console.log(seen.join(' '))",
        );
        assert_eq!(m, ["rgb(0, 0, 0) rgb(255, 0, 0) rgb(0, 0, 0)"]);
    });
}

/// The styles of what no query container is around are read without a layout, also on a page with
/// container queries, and those of what is in one are right after that.
#[test]
fn only_what_is_in_a_container_waits_for_its_size() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>#c{container-type:inline-size;width:50%} .wide{width:80%}
              body {container-type:inline-size}
              @container (max-width: 200px) { #a { color: red } body::before { width: 7px } }
              </style><body style='margin:0'><div id=c><div id=a>x</div></div>",
        );
        let ids = "var [a, b, c] = [document.getElementById('a'), document.body,
             document.getElementById('c')], s = getComputedStyle(b), t = getComputedStyle(a);";
        let before = v.debug_counters();
        let m = run(
            &mut v,
            &format!(
                "{ids} var seen = [];
                 for (let i = 0; i < 10; i++) {{
                     b.style.cssText = `margin:0; padding: 0 ${{i}}px`;
                     seen.push(s.paddingLeft);
                 }}
                 console.log(seen[0] + ' ' + seen[9])"
            ),
        );
        assert_eq!(m, ["0px 9px"]);
        assert!(v.debug_counters().relayouts - before.relayouts <= 1);
        // What is in the container is asked for while a layout waits, and after it.
        let m = run(
            &mut v,
            &format!(
                "{ids} var seen = [];
                 for (const wide of [true, false, true]) {{
                     b.style.cssText = 'margin:0; color:' + (wide ? 'lime' : 'blue');
                     seen.push(s.color);
                     c.className = wide ? 'wide' : '';
                     c.style.width = wide ? '80%' : '';
                     seen.push(s.color, t.color);
                 }}
                 const before = getComputedStyle(b, '::before');
                 b.style.padding = '0 150px'; seen.push(s.paddingLeft, t.color, before.width);
                 console.log(seen.join(' '))"
            ),
        );
        let (lime, blue, red) = ("rgb(0, 255, 0)", "rgb(0, 0, 255)", "rgb(255, 0, 0)");
        let wide = format!("{lime} {lime} {lime}");
        assert_eq!(
            m,
            [format!("{wide} {blue} {blue} {red} {wide} 150px {red} 7px")]
        );
        v.debug_check_incremental_layout().unwrap();
    });
}

#[test]
fn a_style_is_fresh_after_a_change_of_text_while_a_layout_waits() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>#a:empty, #c:has(:empty) { color: red }</style>
             <div id=c><div id=a>x</div></div><p id=b>b</p><p id=d dir=auto>d</p>",
        );
        let m = run(
            &mut v,
            "const [a, b, c, d] = ['a', 'b', 'c', 'd'].map(i => document.getElementById(i));
             b.style.margin = '5px'; getComputedStyle(b).color;
             a.firstChild.data = ''; d.firstChild.data = 'ש';
             console.log(getComputedStyle(a).color, getComputedStyle(c).color,
                 getComputedStyle(d).direction)",
        );
        assert_eq!(m, ["rgb(255, 0, 0) rgb(255, 0, 0) rtl"]);
    });
}

/// What a form control shows and asks for reaches the elements beside it and around it, and
/// `:is()` in `:has()` can look at what is beside and around the anchor.
#[test]
fn states_that_reach_other_elements_restyle_them() {
    big_stack(|| {
        for (selector, body, changes, want) in [
            (
                "#i:placeholder-shown + #m",
                "<input id=i placeholder=p><p id=m>m</p>",
                "i.value = 'a'; i.value = ''; i.placeholder = ''",
                "1010",
            ),
            (
                "#s:has(:placeholder-shown) #m",
                "<div id=s><input id=i placeholder=p><p id=m>m</p></div>",
                "i.value = 'a'; i.value = ''; i.placeholder = ''",
                "1010",
            ),
            (
                "#i:placeholder-shown ~ #m",
                "<textarea id=i placeholder=p></textarea><b></b><p id=m>m</p>",
                "i.append('x'); i.firstChild.data = ''; i.textContent = 'y'; i.value = ''",
                "10101",
            ),
            (
                "#s:has(> :placeholder-shown) #m",
                "<div id=s><textarea id=i placeholder=p></textarea><p id=m>m</p></div>",
                "i.append('x'); i.firstChild.data = ''; i.value = 'z'",
                "1010",
            ),
            (
                "#i:required + #m",
                "<input id=i><p id=m>m</p>",
                "i.required = true; i.type = 'hidden'; i.type = 'text'; i.required = false",
                "01010",
            ),
            (
                "#s:has(:optional) #m",
                "<div id=s><select id=i></select><p id=m>m</p></div>",
                "i.required = true; i.required = false",
                "101",
            ),
            (
                "#m:has(:is(div:first-child b))",
                "<div id=i><p id=m><b>m</b></p></div>",
                "i.before(document.createElement('hr')); i.previousSibling.remove()",
                "101",
            ),
            (
                "#m:has(:is(hr + div b))",
                "<div id=i><p id=m><b>m</b></p></div>",
                "i.before(document.createElement('hr')); i.previousSibling.remove()",
                "010",
            ),
        ] {
            let (mut v, _) = load(&format!("<style>{selector} {{ color: red }}</style>{body}"));
            let changes: Vec<&str> = changes.split("; ").collect();
            let seen = run(
                &mut v,
                &format!(
                    "const [i, m] = ['i', 'm'].map(i => document.getElementById(i));
                     const on = () => getComputedStyle(m).color === 'rgb(255, 0, 0)' ? 1 : 0;
                     let seen = '' + on(); {}; console.log(seen)",
                    changes.join("; seen += on(); ") + "; seen += on()"
                ),
            );
            assert_eq!(seen, [want], "{selector}");
        }
    });
}

#[test]
fn design_mode_changes_what_can_be_written() {
    big_stack(|| {
        let (mut v, _) = load("<style>p:read-write { color: red }</style><p id=p>t</p>");
        let m = run(
            &mut v,
            "const s = getComputedStyle(document.getElementById('p')), seen = [s.color];
             document.designMode = 'on'; seen.push(s.color);
             document.designMode = 'off'; seen.push(s.color); console.log(seen.join(' '))",
        );
        assert_eq!(m, ["rgb(0, 0, 0) rgb(255, 0, 0) rgb(0, 0, 0)"]);
    });
}

#[test]
fn a_script_that_asks_for_layout_leaves_the_paint_to_the_update() {
    big_stack(|| {
        let mut v = view(true);
        v.load_html(
            "<body style='margin:0'><div id=a style='height:10px;background:red'></div>",
            Url::parse("https://a.test/").unwrap(),
        );
        let mut now = std::time::Instant::now();
        v.pump(now);
        v.drain_events();
        let before = v.debug_counters();
        assert!(v.evaluate_script(
            "setTimeout(() => {
                const a = document.getElementById('a'), seen = [];
                for (let h = 20; h < 120; h += 10) {
                    a.style.height = h + 'px';
                    seen.push(a.offsetHeight);
                }
                console.log(seen.join());
            })"
        ));
        now += std::time::Duration::from_millis(5);
        v.pump(now);
        let events = v.drain_events();
        assert_eq!(messages(&events), ["20,30,40,50,60,70,80,90,100,110"]);
        let frames = events
            .iter()
            .filter(|e| matches!(e, ViewEvent::FrameInvalidated));
        assert_eq!(frames.count(), 1);
        let after = v.debug_counters();
        assert_eq!(after.relayouts - before.relayouts, 10);
        assert_eq!(after.display_list_builds - before.display_list_builds, 1);
        let frame = v.render();
        assert_eq!(&frame.rgba[(105 * 400 + 5) * 4..][..4], [255, 0, 0, 255]);

        // Outside a pump the page is whole again when the script ends.
        let hit = "a.style.height = '200px'; console.log(document.elementFromPoint(5, 190).id);
            a.style.background = 'blue'; console.log(a.offsetHeight)";
        assert_eq!(run(&mut v, hit), ["a", "200"]);
        let frame = v.render();
        assert_eq!(&frame.rgba[(190 * 400 + 5) * 4..][..4], [0, 0, 255, 255]);
    });
}

/// The scroll state of a container that an update gives or takes, and the sizes of nested ones,
/// which take a pass each.
#[test]
fn an_update_reaches_what_asks_for_scroll_states_and_nested_sizes() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>#s{container-type:scroll-state;overflow-y:auto;height:100px}
             #m{color:red}@container scroll-state(scrollable: bottom){#m{color:lime}}
             .c{container-type:inline-size}#o{width:300px}
             @container (min-width:250px){#i{width:80px}}
             @container (max-width:100px){#t{color:lime}}#t{transition:color 9s}</style>
             <div id=s><p id=m>x</p><div id=g></div></div>
             <div id=o class=c><div id=i class=c><b id=t>x</b></div></div>",
        );
        let of = "console.log([m, t].map(e => getComputedStyle(e).color).join())";
        // The first styles start no transition, however many passes they took.
        assert_eq!(one(&mut v, of), "rgb(255, 0, 0),rgb(0, 255, 0)");
        let grow = format!("g.style.height = '500px'; {of}");
        assert_eq!(one(&mut v, &grow), "rgb(0, 255, 0),rgb(0, 255, 0)");
        let shrink = format!("g.style.height = '5px'; {of}");
        assert_eq!(one(&mut v, &shrink), "rgb(255, 0, 0),rgb(0, 255, 0)");
    });
}

/// A question about the styles leaves the layout for the first that needs it.
#[test]
fn styles_and_sizes_asked_in_turns_while_it_parses() {
    big_stack(|| {
        let (_v, m) = load(
            "<style>#a{width:50%;color:red}#a.b{width:25%;color:blue;display:flow-root}
             #c{height:auto}</style>
             <div style='width:400px'><div id=a><p id=c style='margin:0;height:10px'></p></div></div>
             <script>
             const out = [], a = document.getElementById('a'), c = document.getElementById('c');
             const s = getComputedStyle(a);
             out.push(s.color, a.offsetWidth, s.width);
             a.className = 'b';
             out.push(s.color, s.display, s.width, a.offsetWidth);
             c.style.height = '30px';
             out.push(s.display, a.offsetHeight);
             a.style.color = 'lime';
             out.push(s.color, a.offsetHeight);
             a.append(document.createElement('hr'));
             out.push(getComputedStyle(a.lastChild).display, a.lastChild.offsetTop > 29);
             c.style.height = '20px';
             out.push(s.color); a.className = ''; out.push(s.display, s.width, c.offsetHeight);
             console.log(out.join())
             </script>",
        );
        assert_eq!(
            m,
            [
                "rgb(255, 0, 0),200,200px,rgb(0, 0, 255),flow-root,100px,100,flow-root,30,\
              rgb(0, 255, 0),30,block,true,rgb(0, 255, 0),block,200px,20"
            ]
        );
    });
}

#[test]
fn a_small_page_can_measure_often_while_it_parses() {
    big_stack(|| {
        let (_v, m) = load(
            "<div id=a></div><script>var a=document.getElementById('a'),sum=0;\
             for(var i=0;i<200;i++){a.style.height=i+'px';sum+=a.offsetHeight}\
             console.log(sum)</script>",
        );
        assert_eq!(m, ["19900"]);
    });
}

/// The computed `display` of a flex or grid item is blockified (CSS Display 3 §2.7), also for a
/// generated box and through `display: contents`; other boxes keep theirs.
#[test]
fn items_have_a_blockified_display() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>.f{display:flex}.i{display:inline-grid}.c{display:contents}
             [id]::after{content:''}</style>
             <div class=f id=f><a id=a>x</a><div class=c id=c><a id=b style='display:inline-flex'>
             x</a></div><b id=n style='display:none'>x</b></div>
             <div class=i><i id=g style='display:inline-block'>x</i></div><p><a id=p>x</a></p>",
        );
        assert_eq!(
            one(
                &mut v,
                "var d=function(i,p){return getComputedStyle(document.getElementById(i),p).display};
                 console.log([d('a'),d('c'),d('b'),d('n'),d('g'),d('p'),d('f','::after'),
                 d('c','::after'),d('a','::after')].join(','))"
            ),
            "block,contents,flex,none,block,inline,block,block,inline"
        );
    });
}

#[test]
fn an_automatic_minimum_is_zero_but_for_flex_and_grid_items() {
    big_stack(|| {
        let (mut v, _) = load(
            "<div id=a style='word-spacing:normal;border-spacing:3px 3px'></div>\
             <div style='display:flex'><p id=b></p><p id=c style='display:none'></p></div>\
             <div style='display:grid'><p id=d style='min-width:5px'></p></div>",
        );
        let got = one(
            &mut v,
            "console.log(['a','b','c','d'].map(i=>{const s=getComputedStyle(document.getElementById(i));\
             return s.minWidth+' '+s.minHeight}).join('|'));",
        );
        assert_eq!(got, "0px 0px|auto auto|0px 0px|5px auto");
        let got = one(
            &mut v,
            "const s=getComputedStyle(document.getElementById('a'));\
             console.log(s.wordSpacing,s.letterSpacing,s.borderSpacing);",
        );
        assert_eq!(got, "0px normal 3px");
    });
}

#[test]
fn a_list_item_without_text_has_a_line_for_its_marker() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>ul{margin:0;line-height:20px}p{margin:10px 0}</style>\
             <ul><li></li></ul><ul><li><p></p></li></ul><ul><li><ul><li></li></ul></li></ul>\
             <ul><li><div style='height:5px'></div></li></ul>\
             <ul><li><div style='height:50px'></div></li></ul><ul><li style='height:3px'></li></ul>\
             <ul><li><div style='float:left;height:9px'>a</div></li></ul>\
             <ul style='clear:both;list-style:none'><li></li></ul>",
        );
        let got = one(
            &mut v,
            "console.log([...document.querySelectorAll('body>ul')]\
             .map(e=>e.getBoundingClientRect().height).join(' '));",
        );
        assert_eq!(got, "20 20 20 20 50 3 20 0");
    });
}

/// `id x,y,width,height` for every element with an id, rounded to whole pixels, then the number
/// of its client rects when it is not one.
const PLACES: &str = "for(const e of document.querySelectorAll('[id]')){const b=e.getBoundingClientRect(),n=e.getClientRects().length;console.log(e.id+' '+[b.x,b.y,b.width,b.height].map(Math.round).join()+(n==1?'':' '+n))}";

#[test]
fn an_inline_element_is_as_tall_as_its_font_and_an_empty_one_has_a_place() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0;width:300px;font:16px/30px Liberation Sans'>\
             <p style='margin:0'><span id=text>text</span> <span id=padded style='padding:3px 5px;border:2px solid'>padded</span> <span id=empty></span><span id=big style='font-size:24px'>big</span> <span id=wraps>wraps over several lines because it is a long text here</span></p>\
             <p style='margin:0;line-height:20px'><span id=around><img id=img style='width:20px;height:40px'></span><span id=broken>a<br id=br>b</span><span id=nested><b style='font-size:30px'>x</b></span><span id=in><span></span></span></p>\
             <section><span id=block>a<div style='height:10px'></div>b</span></section>",
        );
        assert_eq!(
            run(&mut v, PLACES),
            [
                "text 0,9,26,17",
                "padded 30,4,67,27",
                "empty 102,9,0,17",
                "big 102,1,32,27",
                "wraps 0,9,273,47 2",
                "around 0,89,20,17",
                "img 0,63,20,40",
                "broken 0,89,29,42 2",
                "br 29,89,0,17",
                "nested 9,114,17,17",
                "in 26,114,0,17",
                "block 0,139,300,57 3",
            ]
        );
    });
}

#[test]
fn a_line_with_only_empty_inline_elements_has_no_height() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0;font:16px/30px sans-serif'>\
             <div id=a><span style='position:relative'></span></div>\
             <div id=b><span style='font-size:40px'> <i></i></span></div>\
             <div id=c><span></span><br></div>\
             <div id=d><span style='padding-left:1px'></span></div>\
             <div id=e>x<br><span></span></div>",
        );
        let m = run(&mut v, PLACES);
        let heights: Vec<_> = m.iter().map(|m| m.rsplit(',').next().unwrap()).collect();
        assert_eq!(heights, ["0", "0", "30", "30", "30"], "{m:?}");
    });
}

#[test]
fn elements_in_an_inline_svg_have_rectangles() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0;font:16px/30px Liberation Sans'><svg id=svg width=200 height=120 viewBox='0 0 100 60' style='display:block;padding:10px'>\
             <rect id=rect x=10 y=10 width=20 height=10 /><circle id=circle cx=50 cy=20 r=5 stroke=red stroke-width=2 />\
             <g id=g transform='translate(5 5)'><path id=path d='M0 0H10V10'/><line id=line x1=20 y1=20 x2=30 y2=25 /></g>\
             <ellipse id=turned cx=80 cy=40 rx=10 ry=5 transform='rotate(45 80 40)'/><g id=none></g>\
             <defs><rect id=def width=5 height=5 /></defs><use id=use href=#def x=50 y=50 />\
             <svg id=inner x=60 y=5 width=10 height=10><rect id=half width='50%' height=5 /></svg>\
             <text id=words x=50 y=50 font-size=10 text-anchor=middle>ab<tspan id=span dy=5>cd</tspan></text></svg>",
        );
        assert_eq!(
            run(&mut v, PLACES),
            [
                "svg 0,0,220,140",
                "rect 30,30,40,20",
                "circle 100,40,20,20",
                "g 20,20,60,50",
                "path 20,20,20,20",
                "line 60,60,20,10",
                "turned 149,69,42,42",
                "none 10,10,0,0",
                "def 0,0,0,0 0",
                "use 110,110,10,10",
                "inner 130,20,10,10",
                "half 130,20,10,10",
                "words 88,92,43,32",
                "span 111,102,21,22",
            ]
        );
        // They follow the document.
        let m = run(
            &mut v,
            "const $=i=>document.getElementById(i),R=b=>[b.x,b.y,b.width,b.height].map(Math.round).join();\
             $('g').setAttribute('transform','scale(2)');console.log(R($('path').getBoundingClientRect()));\
             console.log(R($('g').getBBox()),R($('half').getBBox()),R($('svg').getBBox()));",
        );
        assert_eq!(m, ["10,10,40,40", "0,0,30,25 0,0,5,5 0,0,91,57"]);
    });
}

#[test]
fn the_outline_of_a_shape_has_a_length_and_points() {
    big_stack(|| {
        let (mut v, _) = load(
            "<svg><path id=p d='M0 0H30V40M100 100h10'/><circle id=c cx=10 r=10 /><path id=n /></svg>",
        );
        let m = run(
            &mut v,
            "const $=i=>document.getElementById(i),P=(e,d)=>{const p=e.getPointAtLength(d);return Math.round(p.x)+','+Math.round(p.y)};\
             console.log($('p').getTotalLength(),P($('p'),-1),P($('p'),40),P($('p'),75),P($('p'),99));\
             console.log(Math.round($('c').getTotalLength()),$('n').getTotalLength(),'getTotalLength' in document.createElementNS('http://www.w3.org/2000/svg','g'));\
             try{$('p').getPointAtLength(NaN)}catch(e){console.log(e.name)}",
        );
        assert_eq!(
            m,
            ["80 0,0 30,10 105,100 110,100", "63 0 false", "TypeError"]
        );
    });
}

/// A percentage `max-width` lets a button be narrower than its text for its container, but its own
/// `width: min-content` is that of the text.
#[test]
fn a_button_with_a_percentage_max_width_is_as_wide_as_its_text() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{width:600px}b{display:block;white-space:nowrap;overflow:hidden;\
             width:auto}button{max-width:100%;padding:0;border:0;width:min-content}\
             i{display:inline-block}b i{width:80px;height:9px}</style>\
             <i><button style='display:inline-flex'><b><i></i></b></button></i>\
             <div><button style='display:inline-flex'><b><i></i></b></button></div>\
             <div style='display:flex'><button style='display:flex'><b><i></i></b></button></div>\
             <div><button><b><i></i></b></button></div>\
             <div style='display:flex;width:50px'><button style='width:100%'><b><i></i></b></button>\
             </div>",
        );
        let m = run(
            &mut v,
            "for(const b of document.querySelectorAll('button'))console.log(b.offsetWidth)",
        );
        assert_eq!(m, ["80", "80", "80", "80", "50"]);
    });
}

/// Sites keep the name of a breakpoint in the `content` of an `::after` without a box.
#[test]
fn a_pseudo_element_without_a_box_has_a_computed_style() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body::after{content:'wide';display:none}p{color:rgb(1,2,3)}\
             p::before{content:none;width:7px}i::after{content:'x';color:rgb(4,5,6)}\
             .off::after{display:none}</style><p id=p>t</p><i id=i>t</i>",
        );
        let m = run(
            &mut v,
            "const $=i=>document.getElementById(i),q=(e,p)=>{const s=getComputedStyle(e,p);\
             console.log(s.content,s.display,s.color,s.width,s.length>99)};\
             q(document.body,':after');q($('p'),'::before');q($('p'),'::after');q($('i'),'::after');\
             $('i').className='off';q($('i'),'after');$('i').className='';q($('i'),'::after');\
             q($('p'),'::nope')",
        );
        assert_eq!(
            m,
            [
                "\"wide\" none rgb(0, 0, 0) auto true",
                "none inline rgb(1, 2, 3) 7px true",
                "none inline rgb(1, 2, 3) auto true",
                "\"x\" inline rgb(4, 5, 6) auto true",
                "\"x\" none rgb(4, 5, 6) auto true",
                "\"x\" inline rgb(4, 5, 6) auto true",
                "    false",
            ]
        );
    });
}

/// A clearfix: an empty `display: table` keeps the margins around it apart.
#[test]
fn an_empty_generated_table_keeps_margins_apart() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0}.c::before,.c::after{content:'';display:table}\
             section{display:flow-root}</style>\
             <section><div class=c style='margin-top:20px'></div><p style='margin:6px 0 0'>t</p>\
             </section><section><div class=c><p style='margin:9px 0;height:10px'></p></div>\
             </section>",
        );
        let m = run(
            &mut v,
            "for(const s of document.querySelectorAll('section'))console.log(\
             s.querySelector('p').offsetTop-s.offsetTop,s.querySelector('.c').offsetHeight)",
        );
        assert_eq!(m, ["26 0", "9 28"]);
    });
}

/// Values as in Chromium.
#[test]
fn math_functions_stand_for_numbers_times_and_angles() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>:root{--a:.25;--n:3;--t:200ms}#v{opacity:calc(1 - var(--a));\
             transition:opacity calc(var(--t)*2) ease calc(1s - 200ms);\
             order:calc(var(--n) - 5);aspect-ratio:calc(var(--n)/2)}</style>\
             <p id=v></p><p id=d></p>",
        );
        let m = run(
            &mut v,
            "const s=getComputedStyle(document.getElementById('v'));\
             console.log(s.opacity,s.transitionDuration,s.transitionDelay,s.order,s.aspectRatio);\
             const d=document.getElementById('d');\
             for(const [p,x] of [['opacity','calc(0)'],['opacity','calc(10%*5)'],\
             ['order','calc(1.5)'],['order','calc(-1.5)'],['z-index','calc(7/2)'],\
             ['flex-grow','calc(-1)'],['width','calc(0)'],['width','calc(1 - 1)'],\
             ['rotate','calc(45deg*2)'],['transform','rotate(calc(0))'],\
             ['transition-duration','calc(-1s)'],['transition-duration','calc(1s + 1)'],\
             ['transition-duration','clamp(1s,3s,2s)'],['transition-duration','calc(0)'],\
             ['animation-iteration-count','calc(1 + .5)'],\
             ['flex','calc(1 + 1) 0 calc(10px + 1px)'],\
             ['grid-row','calc(1 + 1) / span calc(1*2)'],['stroke-width','calc(1 + 1)'],\
             ['counter-reset','a calc(1 + 2)'],['opacity','-webkit-calc(1/2)'],\
             ['background-position','calc(100% - 9px)']]){\
             d.style.cssText='';d.style.setProperty(p,x);\
             console.log(p,x,'|',getComputedStyle(d).getPropertyValue(p),CSS.supports(p,x))}",
        );
        assert_eq!(
            m,
            [
                "0.75 0.4s 0.8s -2 1.5 / 1",
                "opacity calc(0) | 0 true",
                "opacity calc(10%*5) | 0.5 true",
                "order calc(1.5) | 2 true",
                "order calc(-1.5) | -1 true",
                "z-index calc(7/2) | 4 true",
                "flex-grow calc(-1) | 0 true",
                "width calc(0) | 384px false",
                "width calc(1 - 1) | 384px false",
                "rotate calc(45deg*2) | 90deg true",
                "transform rotate(calc(0)) | none false",
                "transition-duration calc(-1s) | 0s true",
                "transition-duration calc(1s + 1) | 0s false",
                "transition-duration clamp(1s,3s,2s) | 2s true",
                "transition-duration calc(0) | 0s false",
                "animation-iteration-count calc(1 + .5) | 1.5 true",
                "flex calc(1 + 1) 0 calc(10px + 1px) | 2 0 11px true",
                "grid-row calc(1 + 1) / span calc(1*2) | 2 / span 2 true",
                "stroke-width calc(1 + 1) | 2px true",
                "counter-reset a calc(1 + 2) | a 3 true",
                "opacity -webkit-calc(1/2) | 0.5 true",
                "background-position calc(100% - 9px) | calc(100% - 9px) 50% true",
            ]
        );
    });
}

/// The arrow of a menu button, `background: url(…) calc(100% - 10px)/16px 16px no-repeat`.
#[test]
fn background_and_mask_shorthands_take_math_functions_in_a_position() {
    big_stack(|| {
        let (mut v, _) = load("<p id=d></p>");
        let m = run(
            &mut v,
            "const d=document.getElementById('d'),s=getComputedStyle(d);\
             for(const x of ['url(/a.svg) calc(100% - 9px)/16px 9px no-repeat',\
             'linear-gradient(red,blue)calc(50% + 1px)calc(50% - 1px)/9px 8px red',\
             'url(/a.svg) right calc(10px + 1px) top 5px/calc(1px*2) 3px repeat-x',\
             'none calc(9px*2) red']){\
             d.style.background=x;console.log(s.backgroundPosition,'|',s.backgroundSize,'|',\
             s.backgroundRepeat,'|',s.backgroundColor)}\
             d.style.mask='url(/a.svg) calc(100% - 9px)/16px 9px no-repeat';\
             console.log(s.maskPosition,'|',s.maskSize)",
        );
        assert_eq!(
            m,
            [
                "calc(100% - 9px) 50% | 16px 9px | no-repeat | rgba(0, 0, 0, 0)",
                "calc(50% + 1px) calc(50% - 1px) | 9px 8px | repeat | rgb(255, 0, 0)",
                "calc(100% - 11px) 5px | 2px 3px | repeat-x | rgba(0, 0, 0, 0)",
                "18px 50% | auto | repeat | rgb(255, 0, 0)",
                "calc(100% - 9px) 50% | 16px 9px",
            ]
        );
    });
}

/// Values as in Chromium.
#[test]
fn the_line_height_unit() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0;font:16px/1.5 sans-serif}#a{line-height:30px;height:2lh}\
             #b{height:calc(1lh + 2px);line-height:2;font-size:10px}\
             #c{line-height:2lh;height:1lh}#d{line-height:normal;height:1lh;width:3lh}\
             #e{font-size:.5lh;height:1lh}#f{line-height:normal;font:20px serif;height:1lh}\
             #g{margin-top:.5lh;padding:calc(.5lh - .5em)}#g::before{content:'';width:1lh}</style>\
             <p id=a>x<p id=b>x<p id=c>x<p id=d>x<p id=e>x<p id=f>x<p id=g>x",
        );
        let m = run(
            &mut v,
            "const g=(e,...p)=>{const s=getComputedStyle(document.getElementById(e));\
             console.log(e,...p.map(x=>s[x]))};\
             for(const e of 'abcdef')g(e,'height','fontSize');g('d','width');\
             g('g','marginTop','paddingTop');\
             console.log(getComputedStyle(document.getElementById('g'),'::before').width);\
             document.getElementById('a').style.lineHeight='40px';g('a','height');\
             document.body.style.lineHeight='2';g('e','height','fontSize');g('c','height');\
             console.log(CSS.supports('height','1lh'),CSS.supports('height','-1lh'))",
        );
        assert_eq!(
            m,
            [
                "a 60px 16px",
                "b 22px 10px",
                "c 48px 16px",
                "d 18px 16px",
                "e 18px 12px",
                "f 23px 20px",
                "d 54px",
                "g 12px 4px",
                "24px",
                "a 80px",
                "e 32px 16px",
                "c 64px",
                "true false",
            ]
        );
    });
}

#[test]
fn values_that_older_sheets_use() {
    big_stack(|| {
        let (mut v, _) = load("<p id=d></p>");
        let m = run(
            &mut v,
            "const d=document.getElementById('d'),s=getComputedStyle(d);\
             for(const [p,x] of [['overflow-y','overlay'],['overflow','overlay'],\
             ['transform','scaleX(50%) scale(200%,3)'],['transform','scale3d(1,50%,2)'],\
             ['outline','auto 5px -webkit-focus-ring-color'],\
             ['outline','5px auto -webkit-focus-ring-color']]){\
             d.style.cssText='';d.style.setProperty(p,x);console.log(s.getPropertyValue(p))}",
        );
        assert_eq!(
            m,
            [
                "auto",
                "auto",
                "matrix(1, 0, 0, 3, 0, 0)",
                "matrix3d(1, 0, 0, 0, 0, 0.5, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1)",
                "rgb(16, 16, 16) auto 5px",
                "rgb(16, 16, 16) auto 5px",
            ]
        );
    });
}

/// What `getComputedStyle` gives for shorthands and short values, as in Chromium.
#[test]
fn computed_values_are_short() {
    big_stack(|| {
        let (mut v, _) = load("<body style=color:#010203><p id=d></p>");
        let m = run(
            &mut v,
            "const d=document.getElementById('d'),s=getComputedStyle(d);\
             for(const [p,...vs] of [\
             ['transition','none','all 0s','opacity 1s ease','opacity 0s .5s','1s','none 1s',\
             'opacity 1s linear .2s,color .3s','opacity 1s allow-discrete'],\
             ['text-decoration','none','underline','underline 2px dotted red','none dotted'],\
             ['scroll-snap-align','start','start end'],\
             ['background-size','auto','10px','cover'],\
             ['transform','translateZ(0) scale(2)','translate3d(1px,2px,0)','rotateX(0)'],\
             ['outline','1px solid red'],['cursor','ne-resize','w-resize'],\
             ['border-image','none']])for(const x of vs){\
             d.style.cssText='';d.style.setProperty(p,x);console.log(s.getPropertyValue(p))}",
        );
        assert_eq!(
            m,
            [
                "none",
                "all",
                "opacity 1s",
                "opacity 0s 0.5s",
                "1s",
                "none 1s",
                "opacity 1s linear 0.2s, color 0.3s",
                "opacity 1s allow-discrete",
                "none",
                "underline",
                "underline 2px dotted rgb(255, 0, 0)",
                "dotted",
                "start",
                "start end",
                "auto",
                "10px auto",
                "cover",
                "matrix(2, 0, 0, 2, 0, 0)",
                "matrix(1, 0, 0, 1, 1, 2)",
                "matrix(1, 0, 0, 1, 0, 0)",
                "rgb(255, 0, 0) solid 1px",
                "ne-resize",
                "w-resize",
                "none",
            ]
        );
    });
}

/// Floats in the lines of a block, inline elements with blocks inside, and the widths of boxes
/// with floats: the boxes of the `<i>` and `<b>`, the height of the block and its first child are
/// those of Chromium.
#[test]
fn floats_and_blocks_among_text() {
    big_stack(|| {
        let (mut v, _) = load(
            "<!DOCTYPE html><style>body{margin:0;font:16px/20px sans-serif}\
             #o{width:200px;position:relative}\
             i{display:inline-block;height:20px;vertical-align:top}</style><div id=o></div>",
        );
        let m = run(
            &mut v,
            r#"const o=document.getElementById('o');const R=r=>[r.left,r.top,r.width,r.height].map(Math.round).join(',');
const out=[];
const b=w=>'<i style="width:'+w+'px"></i>',f=(s,w,h,x)=>'<b style="float:'+s+';width:'+w+'px;height:'+h+'px;'+(x||'')+'"></b>';
for(const h of [b(50)+f('left',80,30)+b(40),b(50)+' '+f('right',160,30)+' '+b(40),b(50)+' '+f('left',160,30)+f('left',20,10)+' '+b(40)+' '+b(120),b(50)+f('left',30,30)+' '+b(40)+f('left',20,10,'clear:left')+' '+b(40),
f('left',20,40)+b(30)+f('left',190,10)+f('right',20,10)+b(20),'<div style="float:left">'+b(50)+f('left',30,10)+b(40)+f('right',20,10)+'</div>','<div style="display:flow-root">'+b(50)+f('left',30,60)+'</div>'+b(10),'<div>'+b(50)+f('left',30,60)+'</div>'+b(10),
'<a style="background:red"><div>'+b(10)+'</div></a>','<a style="padding:0 7px">'+b(10)+'<div>'+b(10)+'</div>'+b(20)+'</a>'+b(5),'<a style="padding-right:7px"><div>'+b(10)+'</div></a>','<a style="position:relative;left:9px">'+b(10)+'<div>'+b(10)+'</div>'+b(20)+'</a>',
'<div style="float:left">'+f('left',60,10)+f('right',70,10)+f('left',30,10,'clear:left')+'</div>','<div style="float:left">'+f('left',60,10)+'<div style="overflow:hidden">'+b(50)+'</div></div>',f('left',100,40)+f('left',50,20)+f('left',90,10)])
{o.innerHTML=h;out.push([...o.querySelectorAll('i,b')].map(e=>R(e.getBoundingClientRect())).join(' ')+' | '+o.offsetHeight+' '+R(o.firstChild.getBoundingClientRect()))}
console.log(out.join('\n'));"#,
        );
        let expected = [
            "80,0,50,20 0,0,80,30 130,0,40,20 | 20 80,0,50,20",
            "0,0,50,20 40,20,160,30 54,0,40,20 | 20 0,0,50,20",
            "0,0,50,20 0,20,160,30 160,20,20,10 54,0,40,20 0,50,120,20 | 70 0,0,50,20",
            "30,0,50,20 0,0,30,30 84,0,40,20 0,30,20,10 129,0,40,20 | 20 30,0,50,20",
            "0,0,20,40 20,0,30,20 0,40,190,10 180,50,20,10 50,0,20,20 | 20 0,0,20,40",
            "30,0,50,20 0,0,30,10 80,0,40,20 120,0,20,10 | 0 0,0,140,20",
            "30,0,50,20 0,0,30,60 0,60,10,20 | 80 0,0,200,60",
            "30,0,50,20 0,0,30,60 30,20,10,20 | 40 0,0,200,20",
            "0,0,10,20 | 20 0,0,200,20",
            "7,0,10,20 0,20,10,20 0,40,20,20 27,40,5,20 | 60 0,1,200,57",
            "0,0,10,20 | 40 0,0,200,38",
            "9,0,10,20 9,20,10,20 9,40,20,20 | 60 9,1,200,57",
            "0,0,60,10 60,0,70,10 0,10,30,10 | 0 0,0,130,20",
            "0,0,60,10 60,0,50,20 | 0 0,0,110,20",
            "0,0,100,40 100,0,50,20 100,20,90,10 | 0 0,0,100,40",
        ];
        assert_eq!(m[0].lines().collect::<Vec<_>>(), expected);
    });
}

/// A column holds all of a float that starts in it, and the columns are as tall as the tallest.
#[test]
fn floats_among_text_in_columns() {
    big_stack(|| {
        let (mut v, _) = load(
            "<!DOCTYPE html><style>body{margin:0;font:16px/20px sans-serif;width:320px}\
             i{display:inline-block;width:90px;height:20px;vertical-align:top}\
             b{float:left;width:30px;height:30px}</style>\
             <div id=o style='columns:3;column-gap:10px'><i></i> <i></i><b></b> <i></i> <i></i> \
             <i></i> <i></i></div>",
        );
        let m = run(
            &mut v,
            "const o=document.getElementById('o'),f=document.querySelector('b');\
             const r=f.getBoundingClientRect(),b=o.getBoundingClientRect();\
             console.log(b.height,r.height,r.bottom<=b.height)",
        );
        // Chromium cuts the float at the end of the first column, and is 60 px tall.
        assert_eq!(m, ["70 30 true"]);
    });
}

/// A float with `clear` has its top margin edge, not its border edge, below the floats it clears; a
/// block has its border edge there. Positions as in Chromium.
#[test]
fn cleared_floats_keep_their_top_margin() {
    big_stack(|| {
        let (mut v, _) = load(
            "<!DOCTYPE html><style>body{margin:0;font:16px/20px sans-serif;width:400px}p{margin:0 0 10px}\
             .f{float:right;clear:right;margin:8px 0 20px 22px;width:100px;height:50px}\
             .l{float:left;clear:left}.d{clear:both;margin-top:13px;height:5px}.n{margin-top:-9px}\
             section{display:flow-root;margin-bottom:10px}</style>\
             <section><b class=f></b><p>aaa bbb</p><b class=f></b><p>ccc</p><b class=f></b>\
             <div class=d></div></section>\
             <section>aaa <b class=f></b> bbb <b class=f></b> ccc <b class='f l'></b> ddd \
             <b class='f l n'></b> eee</section>\
             <section><b class=f></b><div class=d></div><b class=f></b>\
             <div class='d n'><b class='f n'></b></div></section>",
        );
        let m = run(
            &mut v,
            "console.log([...document.querySelectorAll('section')].map(s=>[...s.querySelectorAll('b,div')]\
             .map(e=>{const r=e.getBoundingClientRect();\
             return r.x+' '+(r.y-s.getBoundingClientRect().y)}).join()).join(' / '))",
        );
        assert_eq!(
            m,
            [
                "300 8,300 86,300 164,0 234 / 300 8,300 86,22 86,22 147 / 300 8,0 78,300 91,0 161,300 152"
            ]
        );
    });
}

/// The resolved value of the grid templates is the used size of every track, implicit and collapsed
/// ones included, with the line names. Values from Chromium.
#[test]
fn grid_templates_resolve_to_the_used_tracks() {
    big_stack(|| {
        let (mut v, _) = load(
            "<!DOCTYPE html><style>div{display:grid;width:400px}i{height:12px}</style>\
             <div style='grid-template-columns:repeat(auto-fill,minmax(90px,1fr));gap:5px'><i></i></div>\
             <div style='grid-template-columns:repeat(auto-fit,minmax(90px,1fr));gap:5px'><i></i><i></i></div>\
             <div style='grid-template-columns:repeat(2,[p] 1fr [q])'><i style='grid-column:4'></i>\
             <i style='grid-column:-5'></i></div>\
             <div style='grid-template-columns:50% 25% auto;zoom:2'><i></i></div>\
             <div style='grid-template-columns:1fr 2fr;display:flex'><i></i></div>\
             <div style='grid-template:[r] \"a a\" 20px [s] \"b c\" auto / 1fr 1fr'><i></i></div>",
        );
        let m = run(
            &mut v,
            "for(const d of document.querySelectorAll('div')){const s=getComputedStyle(d);\
             console.log(s.gridTemplateColumns+' | '+s.gridTemplateRows)}",
        );
        assert_eq!(
            m,
            [
                "96.25px 96.25px 96.25px 96.25px | 12px",
                "197.5px 197.5px 0px 0px | 12px",
                "0px 0px [p] 200px [q p] 200px [q] 0px 0px | 12px 12px",
                "200px 100px 100px | 12px",
                "1fr 2fr | none",
                "200px 200px | [r] 20px [s] 0px",
            ]
        );
    });
}

/// A track with an item of its own keeps its size when items that span several tracks grow the
/// others, `minmax(auto, 60px)` caps the automatic minimum, and `max-content` tracks take the
/// max-content size of the items across them. Sizes from Chromium.
#[test]
fn spanning_items_grow_the_unlimited_grid_tracks() {
    big_stack(|| {
        let (mut v, _) = load(
            "<!DOCTYPE html><style>div{display:grid;justify-content:start}i{width:50px;height:5px}\
             b{display:block;height:5px;width:min-content}u{display:inline-block;width:40px}</style>\
             <div style='grid-template-columns:auto auto'><i></i><i style='grid-column:1/3;width:200px'></i></div>\
             <div style='grid-template-columns:auto auto'><i></i><s></s><i style='grid-column:1/3;width:200px'></i></div>\
             <div style='grid-template-columns:minmax(auto,60px) auto'><p style='margin:0'><i style='display:block;width:90px'></i></p></div>\
             <div style='grid-template-columns:minmax(20px,auto) max-content'><p style='margin:0;grid-column:1/3'><u></u><u></u><u></u></p></div>\
             <div style='grid-template-columns:fit-content(50px) fit-content(50px)'><s></s><i style='grid-column:1/3;width:auto;min-width:0'><u></u><u></u><u></u></i></div>",
        );
        let m = run(
            &mut v,
            "for(const d of document.querySelectorAll('div'))console.log(getComputedStyle(d).gridTemplateColumns)",
        );
        assert_eq!(
            m,
            [
                "50px 150px",
                "125px 75px",
                "60px 0px",
                "20px 100px",
                "50px 50px"
            ]
        );
    });
}

/// The lines of each `div`, read with a range per char.
const LINES: &str = "for(const d of document.querySelectorAll('div')){\
    const w=document.createTreeWalker(d,4),r=document.createRange();let o=[],y=-9,s='',t;\
    while(t=w.nextNode())for(let i=0;i<t.length;i++){r.setStart(t,i);r.setEnd(t,i+1);\
    const q=r.getClientRects();if(t.data[i]==' '||!q.length)continue;\
    if(y!=-9&&q[0].y>y+5){o.push(s);s=''}y=q[0].y;s+=t.data[i]}o.push(s);console.log(o.join('|'))}";

/// `text-wrap: balance` never breaks a word to balance, leaves lines alone when one is too wide or a
/// word had to be broken, counts the indent, and balances only the lines before the first forced
/// break. Lines from Chromium.
#[test]
fn balanced_lines_keep_words_whole_and_stop_at_a_forced_break() {
    big_stack(|| {
        let a = "one two three four five six seven eight nine ten";
        let (mut v, _) = load(&format!(
            "<!DOCTYPE html><style>div{{width:199px;font:16px/20px sans-serif;text-wrap:balance}}</style>\
             <div style='overflow-wrap:anywhere;font:bold 24px/30px sans-serif'>Se alla erbjudanden för här!</div>\
             <div style='overflow-wrap:anywhere;font:bold 24px/30px sans-serif;width:90px'>Se alla erbjudanden för här!</div>\
             <div>cd ef gh ij kl aa bb cc dd ee ff gg incomprehensibilitiesincomprehensibilities</div>\
             <div style='text-indent:40px'>{a}</div><div>{a}<br>{a}</div><div><br>{a}</div>"
        ));
        assert_eq!(
            run(&mut v, LINES),
            [
                "Sealla|erbjudanden|förhär!",
                "Sealla|erbjuda|nden|förhär!",
                "cdefghijklaabbccddee|ffgg|incomprehensibilitiesincomprehensibilities",
                "onetwothreefour|fivesixseveneightnineten",
                "onetwothreefourfive|sixseveneightnineten|onetwothreefourfivesix|seveneightnineten",
                "onetwothreefourfivesix|seveneightnineten",
            ]
        );
    });
}

/// A range counts the chars of the source: collapsed white space, soft hyphens, letters that become
/// two in capitals and surrogate pairs do not shift the rectangles after them.
#[test]
fn ranges_find_their_text_behind_collapsed_white_space() {
    big_stack(|| {
        let (mut v, _) = load(
            "<!DOCTYPE html><meta charset=utf-8><style>p{font:20px/20px monospace;margin:0}</style>\
             <p>  a\n      b   c</p><p>a&shy;b  c</p><p style='text-transform:uppercase'>ß  c</p>\
             <p style='white-space:pre'>a\n  c</p><p style='white-space:pre-line'>a  \n  b  c</p>\
             <p>a&nbsp;&nbsp;  c</p><p style='width:4ch'>aaa&shy;aa  c</p>",
        );
        let m = run(
            &mut v,
            "for(const p of document.querySelectorAll('p')){const t=p.firstChild,r=document.createRange(),\
             i=t.data.search(/c/);r.setStart(t,i);r.setEnd(t,i+1);const q=r.getClientRects(),\
             b=p.getBoundingClientRect();r.setStart(t,i-1);r.setEnd(t,i);\
             console.log(q.length,Math.round((q[0].x-b.x)/q[0].width),Math.round((q[0].y-b.y)/20),\
             document.caretRangeFromPoint(q[0].x+1,q[0].y+5).startOffset==i)}",
        );
        assert_eq!(
            m,
            [
                "1 4 0 true",
                "1 3 0 true",
                "1 3 0 true",
                "1 2 1 true",
                "1 2 1 true",
                "1 4 0 true",
                "1 3 1 true"
            ]
        );
    });
}

/// `contain` with each of its keywords: heights, clipping and containing blocks as in Chromium.
#[test]
fn contain_has_all_its_kinds() {
    big_stack(|| {
        let (mut v, _) = load(
            "<style>body{margin:0;font:16px/20px sans-serif}.b{width:100px}\
             .b>i{display:block;width:150px;height:40px;margin:10px 0}</style><div id=o></div>",
        );
        let m = run(
            &mut v,
            "const o=document.getElementById('o');\
             for(const c of ['none','size','inline-size','paint','style','content','strict',\
             'paint layout','style size','size layout paint style','size inline-size',\
             'strict paint','layout layout','PAINT']){\
             o.innerHTML='<div class=b><i></i>t</div>';const d=o.firstChild,s=getComputedStyle(d);\
             d.style.contain=c;const r=d.getBoundingClientRect();\
             console.log(s.contain,s.overflow,r.height,\
             document.elementFromPoint(120,r.top+20)===d.firstChild)}\
             for(const [w,c] of [['float:left','size'],['float:left','inline-size'],\
             ['float:left','content'],['display:inline-block','strict'],\
             ['display:flex;contain-intrinsic-size:33px 22px','size'],\
             ['display:table','size'],['display:inline','strict']]){\
             o.innerHTML='<div style=\"'+w+';contain:'+c+'\"><div style=\"width:80px;height:50px\">\
             </div></div>';const r=o.firstChild.getBoundingClientRect();\
             console.log(w,c,r.height)}",
        );
        assert_eq!(
            m,
            [
                "none visible 70 true",
                "size visible 0 true",
                "inline-size visible 70 true",
                "paint visible 80 false",
                "style visible 70 true",
                "content visible 80 false",
                "strict visible 0 false",
                "layout paint visible 80 false",
                "size style visible 0 true",
                "strict visible 0 false",
                "none visible 70 true",
                "none visible 70 true",
                "none visible 70 true",
                "paint visible 80 false",
                "float:left size 0",
                "float:left inline-size 50",
                "float:left content 50",
                "display:inline-block strict 0",
                "display:flex;contain-intrinsic-size:33px 22px size 22",
                "display:table size 50",
                "display:inline strict 50",
            ]
        );
    });
}

/// The scroll size of a 100 x 60 px box with 10 / 12 / 14 / 16 px of padding, with `overflow`
/// `visible` and with `auto`. The numbers are Chromium's.
/// The answers of Chromium, while the page parses and after that.
#[test]
fn a_moving_box_changes_how_far_what_holds_it_scrolls_and_no_more() {
    big_stack(|| {
        const GO: &str = "var g=i=>document.getElementById(i);\
            var go=(i,x)=>{g(i).style.transform=`translateX(${x}px)`;\
            var r=document.documentElement;\
            console.log([g('o').scrollWidth,g('o').scrollLeft,g('h').scrollWidth,\
            r.scrollWidth-r.clientWidth,g(i).getBoundingClientRect().left].join())};\
            go('t',500);go('t',300);go('u',700);go('u',30);go('t',400);g('o').scrollLeft=999;\
            go('t',90);go('d',5000);go('d',5);g('o').scrollLeft=0;g('t').style.transform='none'";
        let page = format!(
            "<!DOCTYPE html><style>body{{margin:0}}#o,#h{{height:50px}}\
             #o{{width:100px;overflow:auto}}#h{{width:80px;overflow:hidden}}\
             #t,#u,#d{{height:9px;transform:translateX(1px)}}\
             #t{{width:50px}}#u{{width:40px}}#d{{width:30px}}</style>\
             <div id=o><p style=margin:0><b id=t style=display:block></b></p>\
             <div id=h><div id=u></div></div></div><div id=d></div><script>{GO}</script>"
        );
        let (mut v, parsing) = load(&page);
        let expected = [
            "550,0,80,0,500",
            "350,0,80,0,300",
            "350,0,740,0,700",
            "350,0,80,0,30",
            "450,0,80,0,400",
            "140,40,80,0,50",
            "140,40,80,4630,5000",
            "140,40,80,0,5",
        ];
        assert_eq!(parsing, expected);
        v.render();
        assert_eq!(run(&mut v, GO), expected);
    });
}

#[test]
fn a_box_scrolls_to_what_its_content_shows_and_past_its_own_flow_by_its_padding() {
    big_stack(|| {
        let abs = "position:absolute;left:300px;top:200px";
        let cases = [
            ("", "<b style='WIDE'></b>", "216,190", "228,204"),
            (
                "",
                "<b style='WIDE;margin:7px 9px 11px 5px'></b>",
                "221,197",
                "242,222",
            ),
            (
                "",
                "<b style='WIDE;margin:0 -20px -30px 0'></b>",
                "216,190",
                "216,190",
            ),
            (
                "",
                "<b style='WIDE;position:relative;left:30px;top:20px'></b>",
                "246,210",
                "246,210",
            ),
            (
                "",
                "<b style='WIDE;position:absolute;left:0;top:0'></b>",
                "200,180",
                "200,180",
            ),
            (
                "",
                "<b style='position:absolute;inset:0'></b>",
                "100,60",
                "100,60",
            ),
            ("", "<b style='ABS;width:10px'></b>", "100,60", "100,60"),
            (
                "",
                "<b style='height:10px;width:10px'><b style='WIDE'></b></b>",
                "216,190",
                "216,190",
            ),
            (
                "",
                "<b style='float:left;width:120px;height:90px;margin:5px 6px 7px 8px'></b>",
                "144,105",
                "162,126",
            ),
            (
                "",
                "<b><b style='float:left;width:120px;height:90px;margin:5px'></b></b>",
                "141,105",
                "141,105",
            ),
            // The margins at the end collapse and count for a scroll container only.
            (
                "",
                "<b><b style='height:80px'></b><b style='margin:0 0 20px;height:20px'></b></b>",
                "100,110",
                "100,144",
            ),
            (
                "",
                "<b style='height:80px'></b><b style='margin:30px 0'></b>",
                "100,90",
                "100,134",
            ),
            (
                "",
                "<b style='height:80px;margin-bottom:9px'></b><b></b>",
                "100,90",
                "100,113",
            ),
            (
                "",
                "<b style='height:80px'></b><b style='width:300px'></b>",
                "100,90",
                "328,104",
            ),
            // Transforms move what counts, also inside a clip on the other axis.
            (
                "",
                "<b style='height:90px;width:120px;transform:scale(2)'></b>",
                "196,145",
                "196,145",
            ),
            (
                "",
                "<b style='height:90px;width:120px;transform:scale(0)'></b>",
                "100,60",
                "148,114",
            ),
            (
                "",
                "<b style='height:20px;width:120px;transform:rotate(90deg)'></b>",
                "100,80",
                "148,80",
            ),
            (
                "",
                "<b style='height:20px;width:80px;transform:translateX(100%)'></b>",
                "176,60",
                "176,60",
            ),
            (
                "",
                "<b style='height:20px;width:20px;transform:translateX(50px)'><b style='width:200px;height:200px'></b></b>",
                "266,210",
                "266,210",
            ),
            (
                "",
                "<b style='height:20px;width:80px;transform:perspective(100px) translate3d(50px,0,20px)'></b>",
                "169,60",
                "169,60",
            ),
            (
                "",
                "<b style='height:20px;width:20px;overflow-x:clip'><b style='width:200px;height:200px'></b></b>",
                "100,210",
                "100,210",
            ),
            (
                "display:flex;flex-direction:column",
                "<b style='WIDE;flex:none;margin:7px 9px 11px 5px'></b>",
                "221,197",
                "242,222",
            ),
            (
                "display:grid",
                "<b style='WIDE;margin:7px 9px 11px 5px'></b>",
                "221,197",
                "242,222",
            ),
            (
                "display:grid",
                "<b style='position:absolute;inset:0'></b>",
                "100,60",
                "100,60",
            ),
        ];
        let mut page = String::from(
            "<!DOCTYPE html><style>section{display:flow-root}b{display:block}.s{position:relative;width:100px;height:60px;\
             padding:10px 12px 14px 16px;box-sizing:border-box}</style>",
        );
        let mut want = Vec::new();
        for (style, content, visible, auto) in cases {
            let content = (content.replace("WIDE", "width:200px;height:180px")).replace("ABS", abs);
            for (overflow, size) in [("visible", visible), ("clip", visible), ("auto", auto)] {
                page += &format!(
                    "<section><div class=s style='{style};overflow:{overflow}'>{content}</div></section>"
                );
                want.push(format!("{size} {overflow} {content}"));
            }
        }
        let (mut v, _) = load(&page);
        let got = run(
            &mut v,
            "document.querySelectorAll('.s').forEach(e => console.log(e.scrollWidth + ',' + \
             e.scrollHeight + ' ' + e.style.overflow + ' ' + e.innerHTML.replace(/\"/g, \"'\")))",
        );
        let differ: Vec<_> = got.iter().zip(&want).filter(|(a, b)| a != b).collect();
        assert!(differ.is_empty() && got.len() == want.len(), "{differ:#?}");
    });
}

#[test]
fn a_page_scrolls_to_positioned_and_transformed_boxes() {
    big_stack(|| {
        let size = "var d=document.documentElement;console.log(d.scrollWidth+','+d.scrollHeight)";
        for (style, want) in [
            ("position:absolute;left:1500px;top:1500px", "1550,1550"),
            ("position:absolute;right:-300px;bottom:-200px", "700,500"),
            ("position:fixed;left:1500px;top:1500px", "400,300"),
            ("transform:translate(1500px,1500px)", "1550,1550"),
            (
                "position:fixed;right:0;transform:translateX(100%)",
                "400,300",
            ),
        ] {
            let (mut v, _) = load(&format!(
                "<!DOCTYPE html><style>body{{margin:0}}div{{width:50px;height:50px}}</style>\
                 <div style='{style}'></div>"
            ));
            assert_eq!(one(&mut v, size), want, "{style}");
        }
        // A transform changes that without a layout.
        let (mut v, _) = load(
            "<!DOCTYPE html><style>body{margin:0}div{width:50px;height:50px;\
             transform:translateY(900px)}</style><div id=d></div>",
        );
        assert_eq!(one(&mut v, size), "400,950");
        v.render();
        let set = |s: &str| format!("document.getElementById('d').style.transform='{s}';");
        assert_eq!(one(&mut v, &(set("translateY(700px)") + size)), "400,750");
        run(&mut v, &set("none"));
        v.render();
        assert_eq!(one(&mut v, size), "400,300");
        let layouts = v.debug_counters().paint_only_updates;
        assert!(layouts > 0, "the changes were not only painted");
    });
}

#[test]
fn a_computed_style_lists_its_properties_by_index() {
    big_stack(|| {
        let (mut v, _) = load("<p id=a style='color:red'>x</p>");
        assert_eq!(
            one(
                &mut v,
                "const s=getComputedStyle(a),names=Array.prototype.slice.call(s);
                 const copy=names.map(n=>n+':'+s.getPropertyValue(n)),spread=[...s];
                 console.log(names.length===s.length,s[0]===s.item(0),s[s.length],
                   names.every((n,i)=>n===s.item(i)&&n===spread[i]),copy.includes('color:rgb(255, 0, 0)'),
                   0 in s,s instanceof CSSStyleDeclaration,getComputedStyle(document.body)[3]===s[3],
                   'use strict'&&(()=>{'use strict';try{s[0]='x';return 'set'}catch(e){return e.name}})())"
            ),
            "true true undefined true true true true true TypeError"
        );
    });
}

#[test]
fn members_that_came_from_webkit() {
    big_stack(|| {
        let (mut v, _) = load(
            "<body style='margin:0'><div id=box style='height:100px;overflow:auto'>
             <div style='height:300px'></div><p id=a style='margin:0;height:20px'>one<br>two</p>
             <div style='height:300px'></div></div><div id=b>x<i>y</i>z</div>",
        );
        assert_eq!(
            one(
                &mut v,
                "const at=()=>box.scrollTop;const seen=[];
                 a.scrollIntoViewIfNeeded();seen.push(at());
                 box.scrollTop=290;a.scrollIntoViewIfNeeded();seen.push(at());
                 box.scrollTop=0;a.scrollIntoViewIfNeeded(false);seen.push(at());
                 box.scrollTop=310;a.scrollIntoViewIfNeeded(false);seen.push(at());
                 console.log(seen.join())"
            ),
            "260,290,220,300"
        );
        assert_eq!(
            one(
                &mut v,
                "const i=b.querySelector('i'),out=[a.outerText.replace('\\n','/')];
                 i.outerText='1 < 2\\n3';out.push(b.innerHTML);
                 try{document.createElement('p').outerText='x'}catch(e){out.push(e.name)}
                 const s=getSelection();s.setBaseAndExtent(b.firstChild,1,b.lastChild,0);
                 out.push(s.baseNode===s.anchorNode,s.baseOffset,s.extentNode===b.lastChild,s.extentOffset);
                 console.log(out.join('|'))"
            ),
            "one/two|x1 &lt; 2<br>3z|NoModificationAllowedError|true|1|true|0"
        );
    });
}

/// `rlh` (CSS Values 4 §6.1.2) on the root's own `font-size` and `line-height` uses the initial
/// values; below the root it is the root's line height, restyled when that changes, and CSS
/// `zoom` scales it once.
#[test]
fn the_rlh_unit_on_root_and_with_zoom() {
    big_stack(|| {
        let (mut v, _) = load("<div id=m style='position:absolute'>&nbsp;</div>");
        let m = run(
            &mut v,
            "const root=document.documentElement,m=document.getElementById('m');\
             const lh=()=>m.getBoundingClientRect().height;\
             const fs=()=>parseFloat(getComputedStyle(root).fontSize);\
             root.style='font-size:initial;line-height:initial';\
             const initial=lh();\
             const out=[initial];\
             for(const u of ['lh','rlh']){\
               root.style='font-size:142px;line-height:1'+u;out.push(lh());\
               root.style='font-size:142px;line-height:2'+u;out.push(lh());\
               root.style='font-size:1'+u+';line-height:142px';out.push(fs());\
               root.style='font-size:2'+u+';line-height:142px';out.push(fs());\
             }\
             root.style='font-size:initial;line-height:initial';\
             console.log(out.map(n=>Math.round(n*100)/100).join(','));",
        );
        assert_eq!(m.len(), 1, "{m:?}");
        let n: Vec<f64> = m[0].split(',').map(|s| s.parse().unwrap()).collect();
        assert_eq!(n.len(), 9, "{m:?}");
        let initial = n[0];
        assert!(initial > 0.0, "{m:?}");
        for u in 0..2 {
            let p = 1 + u * 4;
            // 1lh/1rlh in line-height and font-size give the initial line height, 2x gives twice.
            for (i, want) in [1.0, 2.0, 1.0, 2.0].into_iter().enumerate() {
                let got = n[p + i];
                let want = want * initial;
                assert!(
                    (got - want).abs() < 1.0,
                    "unit {} case {i}: {got} vs {want} ({m:?})",
                    ["lh", "rlh"][u]
                );
            }
        }

        let (mut v, _) = load(
            "<style>:root{font-size:20px;line-height:1.5;zoom:2}\
             #zoomed{zoom:2;font-size:20px;line-height:1.5}</style>\
             <div id=outside></div><div id=zoomed><div id=inside></div></div>",
        );
        let m = one(
            &mut v,
            "function t(id,u){const e=document.getElementById(id);\
             e.style.height='1'+u;const h=e.getBoundingClientRect().height;\
             e.style.height='';return Math.round(h*100)/100}\
             console.log(['outside','zoomed','inside'].map(id=>t(id,'lh')).join(','),\
             ['outside','zoomed','inside'].map(id=>t(id,'rlh')).join(','))",
        );
        assert_eq!(m, "60,120,120 60,120,120");

        let (mut v, _) = load(
            "<style>html{line-height:20px}#a,#b,#c{height:10px;width:1rlh}\
             #mid{line-height:15px}#c{font-size:1rlh}</style>\
             <div id=a></div><div id=mid><div id=b></div></div><div id=c></div>",
        );
        let m = run(
            &mut v,
            "const w=id=>document.getElementById(id).getBoundingClientRect().width;\
             const fs=()=>parseFloat(getComputedStyle(document.getElementById('c')).fontSize);\
             console.log(w('a'),w('b'),w('c'),fs());\
             document.documentElement.style.lineHeight='40px';\
             console.log(w('a'),w('b'),w('c'),fs())",
        );
        assert_eq!(m[0], "20 20 20 20");
        assert_eq!(m[1], "40 40 40 40");
    });
}
