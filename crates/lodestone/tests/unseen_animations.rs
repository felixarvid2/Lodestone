//! Animations that nobody sees rest, and the layout observers look only where something moved.

use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, InputEvent, Url, View, ViewConfig};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn load(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let size = ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    };
    let mut v = engine.create_view(size, Box::new(AllowAll));
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v
}

fn eval(v: &mut View, source: &str) -> String {
    v.evaluate_script_string(source)
        .unwrap_or_else(|| panic!("{source}"))
}

/// Pumps every time the view asks for it, from `start` for `time`; how often that was.
fn run(v: &mut View, start: Instant, time: Duration) -> usize {
    let (mut now, mut pumps) = (start, 0);
    while now <= start + time {
        let wake = v.pump(now).next_wakeup;
        pumps += 1;
        now = wake.unwrap_or(start + time * 2).max(now + ms(1));
    }
    pumps
}

const FADE: &str = "@keyframes fade {from {opacity: 1} to {opacity: 0}}
    @keyframes shine {from {background-position: 100% 0} to {background-position: 0 0}}
    @keyframes paint {from {background-color: red} to {background-color: blue}}
    @keyframes move {from {transform: none} to {transform: translateY(-2000px)}}
    body {margin: 0} div {height: 20px} #a {margin-top: 2000px; animation: fade 4s linear infinite}";

#[test]
fn an_animation_out_of_view_rests_until_it_is_near() {
    let mut v = load(&format!("<style>{FADE}</style><div id=a></div>"));
    let t0 = Instant::now();
    run(&mut v, t0, ms(200));
    let pumps = run(&mut v, t0 + ms(201), ms(3000));
    assert!((2..=6).contains(&pumps), "{pumps}");

    // A script reads the value of the last pump, not of the last time it was shown.
    v.pump(t0 + ms(3500));
    v.pump(t0 + ms(3600));
    let read = "getComputedStyle(document.querySelector('#a')).opacity";
    let opacity: f32 = eval(&mut v, read).parse().unwrap();
    assert!((opacity - 0.1).abs() < 0.01, "{opacity}");

    // In view it has every frame again, at once.
    v.send_input(InputEvent::Wheel { delta_y: 5000.0 });
    v.pump(t0 + ms(4400));
    let pumps = run(&mut v, t0 + ms(4401), ms(500));
    assert!(pumps >= 25, "{pumps}");
}

#[test]
fn only_what_cannot_come_into_view_rests() {
    for (css, html) in [
        // It moves.
        ("#a {animation-name: move}", "<div id=a></div>"),
        (
            "#a {animation: fade 4s infinite, move 4s infinite}",
            "<div id=a></div>",
        ),
        // Something in it is in view, or paints far outside its box.
        ("b {position: absolute; top: 0}", "<div id=a><b>x</b></div>"),
        ("#a {box-shadow: 0 -1900px red}", "<div id=a></div>"),
        ("#a {filter: blur(2px)}", "<div id=a></div>"),
        // It is near.
        ("#a {margin-top: 300px}", "<div id=a></div>"),
        // A generated box in view, or that can be.
        (
            "#a {animation: none} #a::after {content: ''; position: absolute; top: 0; animation: fade 4s infinite}",
            "<div id=a></div>",
        ),
        (
            "#a {animation: none; position: relative}
             #a::after {content: ''; position: absolute; top: -1950px; animation: fade 4s infinite}",
            "<div id=a></div>",
        ),
        (
            "#a {animation: none} #a::before {content: ''; position: fixed; animation: fade 4s infinite}",
            "<div id=a></div>",
        ),
        (
            "#a {animation: none} #a::before {content: 'x'; text-shadow: 0 -1950px red; animation: fade 4s infinite}",
            "<div id=a></div>",
        ),
        // The background of the canvas.
        (
            "#a {animation: none} body {margin-top: 2000px; animation: paint 4s infinite}",
            "<div id=a></div>",
        ),
    ] {
        let mut v = load(&format!("<style>{FADE} {css}</style>{html}"));
        let t0 = Instant::now();
        run(&mut v, t0, ms(200));
        let pumps = run(&mut v, t0 + ms(201), ms(500));
        assert!(pumps >= 25, "{css}: {pumps}");
    }
}

#[test]
fn what_is_out_of_view_rests() {
    for css in [
        "#a {animation-name: paint}",
        "#a {background: linear-gradient(red, blue) 0 0 / 250% no-repeat; animation-name: shine}",
        "#a {animation: none} #a::after {content: ''; display: block; height: 9px; animation: paint 4s infinite}",
        "#a {animation: none} #a::before {content: 'x'; animation: fade 4s infinite}",
        "#a {animation: none; position: relative}
         #a::before {content: 'x'; position: absolute; top: 9px; animation: fade 4s infinite}",
    ] {
        let mut v = load(&format!("<style>{FADE} {css}</style><div id=a></div>"));
        let t0 = Instant::now();
        run(&mut v, t0, ms(200));
        let pumps = run(&mut v, t0 + ms(201), ms(3000));
        assert!((2..=6).contains(&pumps), "{css}: {pumps}");
        // In view it goes on where the time is.
        v.send_input(InputEvent::Wheel { delta_y: 5000.0 });
        v.pump(t0 + ms(3400));
        let pumps = run(&mut v, t0 + ms(3401), ms(500));
        assert!(pumps >= 25, "{css}: {pumps}");
    }
}

/// A script reads the value of a generated box as of the last pump, too.
#[test]
fn a_resting_generated_box_is_read_as_it_is() {
    let mut v = load(&format!(
        "<style>{FADE} #a {{animation: none}} #a::after {{content: 'x'; animation: fade 4s linear}}
         </style><div id=a></div>"
    ));
    let t0 = Instant::now();
    run(&mut v, t0, ms(200));
    v.pump(t0 + ms(900));
    v.pump(t0 + ms(1000));
    let read = "getComputedStyle(document.querySelector('#a'), '::after').opacity";
    let opacity: f32 = eval(&mut v, read).parse().unwrap();
    assert!((opacity - 0.75).abs() < 0.01, "{opacity}");
}

#[test]
fn the_events_of_a_resting_animation_come_in_time() {
    let mut v = load(&format!(
        "<style>{FADE} #a {{animation: fade 300ms linear 100ms 3}}</style><div id=a></div>
         <script>const seen = [];
         for (const name of ['start', 'iteration', 'end'])
             addEventListener('animation' + name, e => seen.push(name + e.elapsedTime.toFixed(1)));
         </script>"
    ));
    let t0 = Instant::now();
    run(&mut v, t0, ms(50));
    let mut last = 0;
    for (until, want) in [
        (90, ""),
        (130, "start0.0"),
        (390, "start0.0"),
        (430, "start0.0,iteration0.3"),
        (730, "start0.0,iteration0.3,iteration0.6"),
        (1030, "start0.0,iteration0.3,iteration0.6,end0.9"),
    ] {
        let from = t0 + ms(51 + last);
        run(&mut v, from, ms(until - 51 - last));
        last = until - 51;
        assert_eq!(eval(&mut v, "seen.join()"), want, "{until}");
    }
}

#[test]
fn observers_look_where_something_moved() {
    let mut v = load(&format!(
        "<style>{FADE} #a {{margin-top: 0}} #b {{transform: translateX(0)}}</style>
         <div id=a></div><div id=b></div><div id=c></div>
         <script>const seen = [];
         const at = new IntersectionObserver(l => seen.push('at ' + l.map(e =>
             e.target.id + ' ' + e.isIntersecting)));
         const size = new ResizeObserver(l => seen.push('size ' + l.map(e =>
             e.target.id + ' ' + e.contentRect.height)));
         const take = () => seen.splice(0).join();</script>"
    ));
    let mut now = Instant::now();
    let mut step = |v: &mut View, script: &str| {
        eval(v, &format!("{script}; ''"));
        now += ms(100);
        run(v, now, ms(100));
        now += ms(100);
        eval(v, "take()")
    };
    // The page fades all the time, which moves nothing.
    assert_eq!(step(&mut v, ""), "");
    assert_eq!(step(&mut v, "at.observe(b)"), "at b true");
    assert_eq!(step(&mut v, "size.observe(c)"), "size c 20");
    assert_eq!(step(&mut v, ""), "");
    assert_eq!(
        step(&mut v, "b.style.transform = 'translateX(900px)'"),
        "at b false"
    );
    assert_eq!(step(&mut v, "c.style.height = '30px'"), "size c 30");
    assert_eq!(step(&mut v, "b.style.color = 'red'"), "");
    assert_eq!(
        step(&mut v, "b.style.transform = 'translateX(0)'"),
        "at b true"
    );
    // A callback that changes a size again is heard of again.
    let grow = "new ResizeObserver(() => {if (c.offsetHeight < 60) c.style.height = c.offsetHeight + 10 + 'px'}).observe(c)";
    step(&mut v, grow);
    assert_eq!(eval(&mut v, "String(c.offsetHeight)"), "60");
}

#[test]
fn one_that_ends_lets_the_others_rest() {
    for css in [
        "animation-iteration-count: 1",
        "animation-play-state: paused",
    ] {
        let mut v = load(&format!(
            "<style>{FADE} #b {{animation: fade 500ms}}</style><div id=a></div><div id=b></div>"
        ));
        let t0 = Instant::now();
        run(&mut v, t0, ms(300));
        eval(&mut v, &format!("b.style.cssText = '{css}'; ''"));
        run(&mut v, t0 + ms(301), ms(2000));
        let pumps = run(&mut v, t0 + ms(2400), ms(3000));
        assert!((2..=6).contains(&pumps), "{css}: {pumps}");
    }
}

#[test]
fn an_animation_wants_no_frame_before_its_start() {
    let mut v = load(&format!(
        "<style>{FADE} #a {{margin: 0; animation: fade 1s linear 2s both}}</style><div id=a></div>"
    ));
    let t0 = Instant::now();
    run(&mut v, t0, ms(100));
    let pumps = run(&mut v, t0 + ms(101), ms(1800));
    assert!(pumps <= 3, "{pumps}");
    let pumps = run(&mut v, t0 + ms(1950), ms(550));
    assert!(pumps >= 25, "{pumps}");
    let read = "getComputedStyle(document.querySelector('#a')).opacity";
    let opacity: f32 = eval(&mut v, read).parse().unwrap();
    assert!((opacity - 0.5).abs() < 0.05, "{opacity}");
}

#[test]
fn events_alone_paint_nothing() {
    let mut v = load(&format!(
        "<style>{FADE} #a {{animation-duration: 100ms}}</style><div id=a></div>
         <script>let seen = 0; addEventListener('animationiteration', () => seen++)</script>"
    ));
    let t0 = Instant::now();
    run(&mut v, t0, ms(1100));
    eval(&mut v, "seen = 0; ''");
    let before = v.debug_counters().display_list_builds;
    run(&mut v, t0 + ms(1101), ms(3000));
    let builds = v.debug_counters().display_list_builds - before;
    let seen: u32 = eval(&mut v, "String(seen)").parse().unwrap();
    assert!((28..=31).contains(&seen), "{seen}");
    assert!(builds <= 4, "{builds}");
}

/// `translate`, `transform-origin` and `clip-path` are painted without a layout, too, and a
/// shadow can come to reach into view.
#[test]
fn every_change_that_moves_what_is_shown_counts() {
    let mut v = load(&format!(
        "<style>{FADE} #a {{margin-top: 0}} #b {{translate: 0 0}}
         #c {{width: 20px; transform: rotate(180deg)}}</style>
         <div id=a></div><div id=b></div><div id=c></div>
         <script>const seen = [];
         const at = new IntersectionObserver(l => seen.push(l.map(e =>
             e.target.id + ' ' + e.isIntersecting).join()));
         at.observe(b); at.observe(c)</script>"
    ));
    let mut now = Instant::now();
    let mut step = |v: &mut View, script: &str| {
        eval(v, &format!("{script}; ''"));
        now += ms(100);
        run(v, now, ms(100));
        now += ms(100);
        eval(v, "seen.splice(0).join()")
    };
    assert_eq!(step(&mut v, ""), "b true,c true");
    assert_eq!(step(&mut v, "b.style.translate = '900px 0'"), "b false");
    assert_eq!(step(&mut v, "b.style.translate = '1px 0'"), "b true");
    assert_eq!(
        step(&mut v, "c.style.transformOrigin = '900px 0'"),
        "c false"
    );

    // Out of view it rests, until its shadow reaches far.
    let mut v = load(&format!(
        "<style>{FADE} #a {{box-shadow: 0 1px red}}</style><div id=a></div>"
    ));
    let t0 = Instant::now();
    run(&mut v, t0, ms(200));
    let pumps = run(&mut v, t0 + ms(201), ms(500));
    assert!(pumps <= 3, "{pumps}");
    eval(&mut v, "a.style.boxShadow = '0 -1900px red'; ''");
    run(&mut v, t0 + ms(702), ms(400));
    let pumps = run(&mut v, t0 + ms(1103), ms(500));
    assert!(pumps >= 25, "{pumps}");
}
