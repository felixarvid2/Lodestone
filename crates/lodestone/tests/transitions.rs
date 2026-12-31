//! CSS transitions (CSS Transitions Level 1) driven through `View::pump(now)` with explicit
//! instants: no test sleeps or reads the clock for the transitions (the first `Instant::now()`
//! is only an origin). Script tests run on a thread with a 256 MiB stack.

use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load(html: &str, scripting: bool) -> View {
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.drain_events();
    v
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

fn set_style(v: &mut View, id: &str, style: &str) {
    v.mutate(|d| {
        let el = d.element_by_id(id).unwrap();
        assert!(d.set_attribute(el, "style", style));
    });
}

const BOX: &str = "height:50px;transition:background-color 1s linear";

#[test]
fn a_background_colour_is_half_way_at_half_the_duration() {
    let mut v = load(
        &format!("<body style='margin:0'><div id=a style='{BOX};background:rgb(255,0,0)'></div>"),
        false,
    );
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "no transition yet");
    set_style(&mut v, "a", &format!("{BOX};background:rgb(0,0,255)"));
    let status = v.pump(t0);
    // A running transition asks for the next frame, one frame later (never `now`).
    let wake = status.next_wakeup.expect("a frame is wanted");
    assert!(wake >= t0 + ms(16) && wake <= t0 + ms(17), "{wake:?}");
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    v.pump(t0 + ms(250));
    assert!(
        near(px(&v.render(), 10, 10), [191, 0, 64, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
    assert_eq!(status.next_wakeup, None, "finished: no more frames");
}

#[test]
fn colours_interpolate_premultiplied_by_alpha() {
    let mut v = load(
        &format!(
            "<body style='margin:0;background:white'><div id=a style='{BOX};background:rgba(255,0,0,1)'></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "a", &format!("{BOX};background:rgba(0,0,255,0)"));
    v.pump(t0);
    v.pump(t0 + ms(500));
    // Half-transparent red over white (a transparent end adds no blue).
    assert!(
        near(px(&v.render(), 10, 10), [255, 127, 127, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
}

#[test]
fn a_reversed_transition_is_shortened() {
    let style = "height:50px;transition:background-color 1s linear";
    let mut v = load(
        &format!("<body style='margin:0'><div id=a style='{style};background:rgb(0,0,0)'></div>"),
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "a", &format!("{style};background:rgb(200,0,0)"));
    v.pump(t0);
    v.pump(t0 + ms(250));
    assert!(near(px(&v.render(), 10, 10), [50, 0, 0, 255]));
    // Back to black a quarter of the way: the reverse takes a quarter of the duration.
    set_style(&mut v, "a", &format!("{style};background:rgb(0,0,0)"));
    v.pump(t0 + ms(250));
    v.pump(t0 + ms(375));
    assert!(
        near(px(&v.render(), 10, 10), [25, 0, 0, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(500));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 0, 255]));
    assert_eq!(status.next_wakeup, None);
}

#[test]
fn delays_steps_and_no_transition_without_a_duration() {
    let style = "height:50px;transition:background-color 1s steps(2) 500ms";
    let mut v = load(
        &format!(
            "<body style='margin:0'><div id=a style='{style};background:rgb(0,0,0)'></div><div id=b style='height:50px;background:rgb(0,0,0)'></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "a", &format!("{style};background:rgb(200,0,0)"));
    set_style(&mut v, "b", "height:50px;background:rgb(0,200,0)");
    v.pump(t0);
    let f = v.render();
    assert!(near(px(&f, 10, 10), [0, 0, 0, 255]));
    // No `transition`: the new value at once.
    assert!(near(px(&f, 10, 60), [0, 200, 0, 255]));
    v.pump(t0 + ms(400));
    assert!(
        near(px(&v.render(), 10, 10), [0, 0, 0, 255]),
        "still in the delay"
    );
    v.pump(t0 + ms(1100));
    assert!(
        near(px(&v.render(), 10, 10), [100, 0, 0, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(1500));
    assert!(near(px(&v.render(), 10, 10), [200, 0, 0, 255]));
}

#[test]
fn opacity_and_width_transition() {
    let style = "height:50px;background:rgb(0,0,0);transition:opacity 1s linear, width 1s linear";
    let mut v = load(
        &format!(
            "<body style='margin:0;background:white'><div id=a style='{style};width:100px;opacity:1'></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "a", &format!("{style};width:200px;opacity:0"));
    v.pump(t0);
    v.pump(t0 + ms(500));
    let f = v.render();
    assert!(
        near(px(&f, 10, 10), [127, 127, 127, 255]),
        "{:?}",
        px(&f, 10, 10)
    );
    // 150px wide half way.
    assert!(
        near(px(&f, 145, 10), [127, 127, 127, 255]),
        "{:?}",
        px(&f, 145, 10)
    );
    assert!(
        near(px(&f, 155, 10), [255, 255, 255, 255]),
        "{:?}",
        px(&f, 155, 10)
    );
}

fn console(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            ViewEvent::ScriptError { message } => Some(format!("error: {message}")),
            _ => None,
        })
        .collect()
}

const LISTEN: &str = "var a = document.getElementById('a');\
    ['transitionrun','transitionstart','transitionend','transitioncancel'].forEach(function (t) {\
      a.addEventListener(t, function (e) {\
        console.log(e.type + ' ' + e.propertyName + ' ' + e.elapsedTime + ' [' + e.pseudoElement + ']');\
      });\
    });";

#[test]
fn events_fire_in_order_with_their_details() {
    big_stack(|| {
        let mut v = load(
            &format!(
                "<div id=a style='opacity:0;transition:opacity 1s linear 200ms'></div>\
                 <script>{LISTEN}\
                 setTimeout(function () {{ a.style.opacity = '1'; }}, 100);\
                 setTimeout(function () {{ console.log('mid ' + getComputedStyle(a).opacity); }}, 750);\
                 </script>"
            ),
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 100, 116, 350, 700, 800, 1400] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "transitionrun opacity 0 []",
                "transitionstart opacity 0 []",
                // Started at 100 ms with a 200 ms delay: 0.5 at 800 ms, the frame's time.
                "mid 0.5",
                "transitionend opacity 1 []",
            ]
        );
    });
}

#[test]
fn a_cancelled_transition_fires_transitioncancel() {
    big_stack(|| {
        let mut v = load(
            &format!(
                "<div id=a style='opacity:0;transition:opacity 1s linear'></div>\
                 <script>{LISTEN}\
                 setTimeout(function () {{ a.style.opacity = '1'; }}, 100);\
                 setTimeout(function () {{ a.style.setProperty('transition-property', 'none'); }}, 600);\
                 </script>"
            ),
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 100, 116, 600, 616, 2000] {
            let status = v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
            if t == 2000 {
                assert_eq!(status.next_wakeup, None);
            }
        }
        assert_eq!(
            log,
            [
                "transitionrun opacity 0 []",
                "transitionstart opacity 0 []",
                "transitioncancel opacity 0.5 []",
            ]
        );
    });
}

#[test]
fn a_transition_declared_only_in_the_new_style_runs() {
    // Before the change the element has no `transition` at all (like a `:hover` rule that adds
    // both the colour and the transition).
    let mut v = load(
        "<body style='margin:0'><div id=a style='height:50px;background:rgb(0,0,0)'></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    set_style(
        &mut v,
        "a",
        "height:50px;background:rgb(200,0,0);transition:background-color 1s linear",
    );
    v.pump(t0);
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [100, 0, 0, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [200, 0, 0, 255]));
}

#[test]
fn events_of_several_elements_come_in_tree_order() {
    big_stack(|| {
        let mut v = load(
            "<div id=a style='opacity:0;transition:opacity 1s linear'></div>\
             <div id=b style='opacity:0;transition:opacity 1s linear'></div>\
             <div id=c style='opacity:0;transition:opacity 1s linear'></div>\
             <script>\
             document.addEventListener('transitionend', function (e) { console.log(e.target.id); });\
             setTimeout(function () {\
               ['c', 'a', 'b'].forEach(function (id) {\
                 document.getElementById(id).style.opacity = '1';\
               });\
             }, 100);\
             </script>",
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 100, 116, 1500] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["a", "b", "c"]);
    });
}

fn invalidations(events: &[ViewEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ViewEvent::FrameInvalidated))
        .count()
}

#[test]
fn a_pump_that_starts_a_transition_lays_out_once() {
    // The transitions are decided before the layout: the update that starts one restyles its
    // element with the start value and lays out once, with one `FrameInvalidated`.
    let style = "height:50px;background:rgb(255,0,0);transition:width 1s linear";
    let mut v = load(
        &format!("<body style='margin:0'><div id=a style='{style};width:100px'></div>"),
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.drain_events();
    let before = v.debug_counters();
    set_style(&mut v, "a", &format!("{style};width:200px"));
    v.pump(t0);
    let after = v.debug_counters();
    assert_eq!(after.relayouts - before.relayouts, 1, "one layout");
    assert_eq!(invalidations(&v.drain_events()), 1, "one FrameInvalidated");
    // The layout shows the start value: the box is still 100px wide.
    let f = v.render();
    assert!(near(px(&f, 95, 10), [255, 0, 0, 255]));
    assert!(!near(px(&f, 105, 10), [255, 0, 0, 255]));
    // Half way, the next frame lays out once too.
    let before = v.debug_counters();
    v.pump(t0 + ms(500));
    assert_eq!(v.debug_counters().relayouts - before.relayouts, 1);
    assert_eq!(invalidations(&v.drain_events()), 1);
    let f = v.render();
    assert!(near(px(&f, 145, 10), [255, 0, 0, 255]));
    assert!(!near(px(&f, 155, 10), [255, 0, 0, 255]));
}

#[test]
fn a_resize_that_starts_a_transition_shows_its_start_value() {
    let mut v = load(
        "<body style='margin:0'><div id=a style='height:50px;width:50vw;background:rgb(255,0,0);\
         transition:width 1s linear'></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.drain_events();
    v.resize(ViewConfig {
        width: 400,
        height: 200,
        scale_factor: 1.0,
    });
    assert_eq!(invalidations(&v.drain_events()), 1, "one FrameInvalidated");
    // From 100px to 200px: still 100px wide.
    let f = v.render();
    assert!(near(px(&f, 95, 10), [255, 0, 0, 255]));
    assert!(!near(px(&f, 105, 10), [255, 0, 0, 255]));
    // A resize outside a pump: the transition starts at the next pump.
    v.pump(t0 + ms(100));
    v.pump(t0 + ms(600));
    let f = v.render();
    assert!(near(px(&f, 145, 10), [255, 0, 0, 255]));
    assert!(!near(px(&f, 155, 10), [255, 0, 0, 255]));
}

fn style_text(v: &mut View, id: &str, text: &str) {
    v.mutate(|d| {
        let el = d.element_by_id(id).unwrap();
        let t = d.children(el)[0];
        assert!(d.set_text(t, text));
    });
}

#[test]
fn a_stylesheet_edit_starts_transitions_from_the_old_styles() {
    // The edit adds the transition and changes the colour: a full restyle, whose before-change
    // styles are the stored ones.
    let mut v = load(
        "<style id=s>#a{height:50px;background:rgb(255,0,0)}</style>\
         <body style='margin:0'><div id=a></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    style_text(
        &mut v,
        "s",
        "#a{height:50px;background:rgb(0,0,255);transition:background-color 1s linear}",
    );
    v.pump(t0);
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
}

#[test]
fn a_media_change_starts_transitions_from_the_old_styles() {
    let mut v = load(
        "<style>#a{height:50px;background:rgb(255,0,0)}</style>\
         <style id=m media='(min-width: 1000px)'>\
         #a{background:rgb(0,0,255);transition:background-color 1s linear}</style>\
         <body style='margin:0'><div id=a></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let m = d.element_by_id("m").unwrap();
        assert!(d.set_attribute(m, "media", "all"));
    });
    v.pump(t0);
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
}

#[test]
fn a_child_inheriting_an_animated_colour_keeps_pace_with_its_parent() {
    // The child transitions `color` itself and inherits it, through a `span`, from a parent
    // whose `color` transitions: its after-change colour is the parent's, so its transition is
    // not cancelled and restarted every frame (incremental restyles through `View::pump`).
    big_stack(|| {
        let mut v = load(
            "<div id=p style='color:rgb(255,0,0);transition:color 1s linear'><span>\
             <em id=c style='transition:color 1s linear'>x</em></span></div>\
             <script>\
             var p = document.getElementById('p'), c = document.getElementById('c');\
             c.addEventListener('transitioncancel', function () { console.log('cancel'); });\
             c.addEventListener('transitionend', function () { console.log('end'); });\
             setTimeout(function () { p.style.color = 'rgb(0, 0, 255)'; }, 100);\
             setTimeout(function () {\
               console.log(getComputedStyle(p).color + ' ' + getComputedStyle(c).color);\
             }, 600);\
             </script>",
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        let mut t = 0;
        while t <= 1200 {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
            t += if t < 100 { 100 } else { 16 };
        }
        assert_eq!(log.len(), 2, "{log:?}");
        let colours: Vec<&str> = log[0].split(") ").collect();
        assert_eq!(format!("{})", colours[0]), colours[1], "{log:?}");
        assert_eq!(log[1], "end");
    });
}

// ---- frame documents ----

/// A page with one iframe (100 px wide) whose document has a box that turns blue from 150 px
/// on, with a background transition.
fn framed() -> View {
    load(
        "<body style='margin:0'><iframe id=f style='width:100px;height:100px;border:0;display:block' \
         srcdoc=\"<style>body{margin:0}#b{height:50px;background:rgb(255,0,0);\
         transition:background-color 1s linear}\
         @media (min-width:150px){#b{background:rgb(0,0,255)}}</style><div id=b></div>\"></iframe>",
        false,
    )
}

#[test]
fn a_frame_document_runs_its_own_transitions() {
    let mut v = framed();
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "no transition yet");
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    // The iframe widens: the frame's media query flips and its box transitions.
    set_style(
        &mut v,
        "f",
        "width:180px;height:100px;border:0;display:block",
    );
    let status = v.pump(t0);
    assert!(status.next_wakeup.is_some(), "a frame is wanted");
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
    assert_eq!(status.next_wakeup, None, "finished: no more frames");
}

#[test]
fn removing_or_navigating_a_frame_drops_its_transitions() {
    for removal in [true, false] {
        let mut v = framed();
        let t0 = Instant::now();
        v.pump(t0);
        set_style(
            &mut v,
            "f",
            "width:180px;height:100px;border:0;display:block",
        );
        assert!(v.pump(t0).next_wakeup.is_some());
        v.mutate(|d| {
            let f = d.element_by_id("f").unwrap();
            if removal {
                d.detach(f);
            } else {
                assert!(d.set_attribute(f, "srcdoc", "<p>other</p>"));
            }
        });
        assert_eq!(v.pump(t0 + ms(100)).next_wakeup, None, "removal: {removal}");
        assert_eq!(v.pump(t0 + ms(200)).next_wakeup, None, "removal: {removal}");
    }
}

#[test]
fn a_frame_dispatches_its_transition_events_and_skips_reinserted_elements() {
    big_stack(|| {
        let mut v = load(
            "<iframe id=f srcdoc=\"<style>#a,#b{height:10px;background:rgb(255,0,0);\
             transition:background-color 1s linear} #a.x,#b.x{background:rgb(0,0,255)}</style>\
             <div id=a></div><div id=b></div><script>\
             var a = document.getElementById('a'), b = document.getElementById('b');\
             a.addEventListener('transitionend', function (e) { console.log('end ' + e.propertyName + ' ' + e.elapsedTime); });\
             b.addEventListener('transitionrun', function (e) { console.log('b runs'); });\
             setTimeout(function () {\
               a.className = 'x';\
               var p = b.parentNode; p.removeChild(b); b.className = 'x'; p.appendChild(b);\
             }, 0);\
             </script>\"></iframe>",
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 16, 32, 500, 1100, 1200] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["end background-color 1"]);
        assert_eq!(v.pump(t0 + ms(1300)).next_wakeup, None);
    });
}

#[test]
fn a_container_query_that_flips_during_a_transition_starts_the_childs() {
    // The container's width transitions across the query's threshold: the child's colour
    // changes in a container pass and transitions from the time the query flipped.
    let mut v = load(
        "<style>body{margin:0}#c{container-type:inline-size;width:100px;\
         transition:width 1s linear}#k{height:50px;background:rgb(255,0,0);\
         transition:background-color 1s linear}\
         @container (min-width:140px){#k{background:rgb(0,0,255)}}</style>\
         <div id=c><div id=k></div></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "c", "width:200px");
    assert!(v.pump(t0).next_wakeup.is_some());
    v.pump(t0 + ms(250));
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    // 150 px wide: the query holds now, and the child starts from red.
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [255, 0, 0, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(750));
    assert!(
        near(px(&v.render(), 10, 10), [191, 0, 64, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(1000));
    assert!(
        near(px(&v.render(), 10, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    assert!(
        near(px(&v.render(), 195, 10), [128, 0, 128, 255]),
        "the container is 200 px wide"
    );
    v.pump(t0 + ms(1400));
    let status = v.pump(t0 + ms(1500));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
    assert_eq!(status.next_wakeup, None);
}

#[test]
fn a_style_that_the_container_takes_back_starts_no_transition() {
    // The class makes the child blue, and what it does to the container's width makes it red
    // again in the same update: it never was blue. The other way round it goes from red to blue
    // once, from the start.
    let page = |on: &str, narrow: &str| {
        format!(
            "<style>body{{margin:0}}#c{{container-type:inline-size;width:200px}}\
             #k{{height:50px;background:rgb(255,0,0);transition:background-color 1s linear}}\
             .on{{width:100px!important}}.on #k{{background:{on}}}\
             @container (max-width:150px){{.on #k{{background:{narrow}}}}}</style>\
             <div id=c><div id=k></div></div>"
        )
    };
    for (on, narrow, runs) in [
        ("rgb(0,0,255)", "rgb(255,0,0)", false),
        ("rgb(255,0,0)", "rgb(0,0,255)", true),
        ("rgb(0,255,0)", "rgb(0,0,255)", true),
    ] {
        let mut v = load(&page(on, narrow), false);
        let t0 = Instant::now();
        v.pump(t0);
        v.mutate(|d| {
            let el = d.element_by_id("c").unwrap();
            assert!(d.set_attribute(el, "class", "on"));
        });
        assert_eq!(v.pump(t0).next_wakeup.is_some(), runs, "{on} {narrow}");
        assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
        v.pump(t0 + ms(500));
        let half = if runs {
            [128, 0, 128, 255]
        } else {
            [255, 0, 0, 255]
        };
        assert!(
            near(px(&v.render(), 10, 10), half),
            "{on} {narrow} {:?}",
            px(&v.render(), 10, 10)
        );
        v.debug_check_incremental_layout().unwrap();
    }
}

#[test]
fn display_none_with_allow_discrete_waits_for_the_fade_out() {
    for allow in [true, false] {
        let behaviour = if allow { " allow-discrete" } else { "" };
        let style = |rest: &str| {
            format!(
                "height:50px;background:rgb(255,0,0);\
                 transition:opacity 1s linear, display 1s{behaviour};{rest}"
            )
        };
        let mut v = load(
            &format!(
                "<body style='margin:0'><div id=a style='{}'><div style='margin-left:100px;\
                 height:50px;background:rgb(0,255,0)'></div></div><div style='height:50px;\
                 background:rgb(0,0,255)'></div>",
                style("")
            ),
            false,
        );
        let t0 = Instant::now();
        v.pump(t0);
        set_style(&mut v, "a", &style("display:none;opacity:0"));
        let status = v.pump(t0);
        if !allow {
            // Hidden at once: the blue box moves up, nothing runs.
            assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
            assert_eq!(status.next_wakeup, None);
            continue;
        }
        assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
        v.pump(t0 + ms(500));
        // Half faded, still in the flow.
        assert!(
            near(px(&v.render(), 10, 10), [255, 128, 128, 255]),
            "{:?}",
            px(&v.render(), 10, 10)
        );
        assert!(near(px(&v.render(), 10, 60), [0, 0, 255, 255]));
        // The child fades with it.
        assert!(
            near(px(&v.render(), 150, 10), [128, 255, 128, 255]),
            "{:?}",
            px(&v.render(), 150, 10)
        );
        v.pump(t0 + ms(900));
        assert!(near(px(&v.render(), 10, 60), [0, 0, 255, 255]));
        let status = v.pump(t0 + ms(1000));
        assert!(
            near(px(&v.render(), 10, 10), [0, 0, 255, 255]),
            "gone at the end"
        );
        assert_eq!(status.next_wakeup, None);
        // Shown again: no transition from the hidden state.
        set_style(&mut v, "a", &style(""));
        assert_eq!(v.pump(t0 + ms(1100)).next_wakeup, None);
        assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    }
}

#[test]
fn showing_an_element_during_its_display_transition_reverses_to_shown() {
    let style = |rest: &str| {
        format!(
            "height:50px;background:rgb(255,0,0);\
             transition:opacity 1s linear, display 1s allow-discrete;{rest}"
        )
    };
    let mut v = load(
        &format!(
            "<body style='margin:0'><div id=a style='{}'></div>",
            style("")
        ),
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    set_style(&mut v, "a", &style("display:none;opacity:0"));
    v.pump(t0);
    v.pump(t0 + ms(500));
    set_style(&mut v, "a", &style(""));
    v.pump(t0 + ms(500));
    // The opacity goes back (shortened); the element never left the flow.
    v.pump(t0 + ms(750));
    assert!(
        near(px(&v.render(), 10, 10), [255, 64, 64, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    assert_eq!(status.next_wakeup, None);
}

#[test]
fn a_hide_reversed_half_way_with_a_resize_reverses_smoothly() {
    // Shown again half way: by a mutation, by a mutation and a resize (styled outside a pump),
    // or by the resize itself (a `@media` rule shows it in the full restyle). The opacity goes
    // back from where it was (shortened); the element never leaves the flow.
    for how in ["mutation", "mutation and resize", "resize"] {
        let mut v = load(
            "<style>body{margin:0}.x{height:50px;background:rgb(255,0,0);\
             transition:display 1s allow-discrete, opacity 1s linear}\
             .x.h{display:none;opacity:0}\
             @media (max-width:190px){.x.h.m{display:block;opacity:1}}</style>\
             <div id=a class=x></div><div style='height:50px;background:rgb(0,0,255)'></div>",
            false,
        );
        let t0 = Instant::now();
        v.pump(t0);
        set_class(&mut v, "a", if how == "resize" { "x h m" } else { "x h" });
        v.pump(t0);
        v.pump(t0 + ms(500));
        assert!(near(px(&v.render(), 10, 10), [255, 128, 128, 255]));
        if how != "resize" {
            set_class(&mut v, "a", "x");
        }
        if how != "mutation" {
            v.resize(ViewConfig {
                width: 180,
                height: 200,
                scale_factor: 1.0,
            });
        }
        v.pump(t0 + ms(500));
        assert!(
            near(px(&v.render(), 10, 10), [255, 128, 128, 255]),
            "{how}: {:?}",
            px(&v.render(), 10, 10)
        );
        v.pump(t0 + ms(750));
        assert!(
            near(px(&v.render(), 10, 10), [255, 64, 64, 255]),
            "{how}: {:?}",
            px(&v.render(), 10, 10)
        );
        assert!(near(px(&v.render(), 10, 60), [0, 0, 255, 255]));
        let status = v.pump(t0 + ms(1000));
        assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
        assert_eq!(status.next_wakeup, None);
    }
}

#[test]
fn a_display_transition_declared_only_by_the_hiding_style_fades() {
    let mut v = load(
        "<style>body{margin:0} .x{height:50px;background:rgb(255,0,0)}\
         .x.hide{display:none;opacity:0;transition:opacity 1s linear, display 1s allow-discrete}\
         </style><div id=a class=x></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        assert!(d.set_attribute(a, "class", "x hide"));
    });
    assert!(v.pump(t0).next_wakeup.is_some());
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [255, 128, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [255, 255, 255, 255]));
    assert_eq!(status.next_wakeup, None);
}

/// A frame whose iframe widens past 150 px gets its `.b` elements' colour transitions, with a
/// listener that logs `transitionrun`.
fn framed_listening(count: usize) -> View {
    load(
        &format!(
            "<body style='margin:0'><iframe id=f style='width:100px;height:100px;border:0;\
             display:block' srcdoc=\"<style>.b{{height:1px;background:rgb(255,0,0);\
             transition:background-color 10s linear}}\
             @media (min-width:150px){{.b{{background:rgb(0,0,255)}}}}</style>{}\
             <script>document.addEventListener('transitionrun', function () {{\
             console.log('run'); }});</script>\"></iframe>",
            "<div class=b></div>".repeat(count)
        ),
        true,
    )
}

fn widen(v: &mut View) {
    set_style(v, "f", "width:180px;height:100px;border:0;display:block");
}

#[test]
fn frame_transition_events_go_out_under_a_budget() {
    big_stack(|| {
        let mut v = framed_listening(300);
        let t0 = Instant::now();
        v.pump(t0);
        v.drain_events();
        widen(&mut v);
        v.pump(t0);
        v.drain_events();
        let mut per_pump = Vec::new();
        let mut total = 0;
        for i in 1..400u64 {
            let status = v.pump(t0 + ms(16 * i));
            let n = console(&v.drain_events()).len();
            per_pump.push(n);
            total += n;
            assert!(status.next_wakeup.is_some());
            if total >= 300 {
                break;
            }
        }
        assert_eq!(total, 300, "{per_pump:?}");
        // 600 events (run and start of each) never all go out in one pump.
        assert!(per_pump[0] < 300, "{per_pump:?}");
    });
}

#[test]
fn a_removed_or_navigated_frame_runs_no_more_listeners() {
    for removal in [true, false] {
        big_stack(move || {
            let mut v = framed_listening(1);
            let t0 = Instant::now();
            v.pump(t0);
            v.drain_events();
            widen(&mut v);
            v.pump(t0);
            v.drain_events();
            v.mutate(|d| {
                let f = d.element_by_id("f").unwrap();
                if removal {
                    d.detach(f);
                } else {
                    assert!(d.set_attribute(f, "srcdoc", "<p>other</p>"));
                }
            });
            v.pump(t0 + ms(16));
            assert_eq!(
                console(&v.drain_events()),
                [] as [String; 0],
                "removal: {removal}"
            );
            assert_eq!(v.pump(t0 + ms(32)).next_wakeup, None, "removal: {removal}");
        });
    }
}

// ---- pseudo-elements ----

const WHITE: [u8; 4] = [255, 255, 255, 255];

fn set_class(v: &mut View, id: &str, class: &str) {
    v.mutate(|d| {
        let el = d.element_by_id(id).unwrap();
        assert!(d.set_attribute(el, "class", class));
    });
}

#[test]
fn a_before_box_paints_its_half_way_background_and_width() {
    let mut v = load(
        "<style>body{margin:0}\
         #a::before{content:'';display:block;height:50px;width:100px;background:rgb(255,0,0);\
         transition:background-color 1s linear,width 1s linear}\
         #a.x::before{background:rgb(0,0,255);width:200px}</style><div id=a></div>",
        false,
    );
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "no transition yet");
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    set_class(&mut v, "a", "x");
    let status = v.pump(t0);
    assert!(status.next_wakeup.is_some(), "a frame is wanted");
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    assert!(near(px(&v.render(), 120, 10), WHITE), "not wider yet");
    v.pump(t0 + ms(500));
    let f = v.render();
    assert!(
        near(px(&f, 10, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&f, 10, 10)
    );
    // 150 px wide half way.
    assert!(
        near(px(&f, 140, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&f, 140, 10)
    );
    assert!(near(px(&f, 160, 10), WHITE), "{:?}", px(&f, 160, 10));
    let status = v.pump(t0 + ms(1000));
    let f = v.render();
    assert!(near(px(&f, 10, 10), [0, 0, 255, 255]));
    assert!(near(px(&f, 190, 10), [0, 0, 255, 255]));
    assert_eq!(status.next_wakeup, None, "finished: no more frames");
}

#[test]
fn an_after_box_and_a_marker_transition_with_their_events() {
    big_stack(|| {
        let mut v = load(
            &format!(
                "<style>#a{{opacity:0;transition:opacity 1s linear}}\
                 #a::after{{content:'x';opacity:0;transition:opacity 1s linear}}\
                 #a.x,#a.x::after{{opacity:1}}\
                 li::marker{{color:rgb(255,0,0);transition:color 1s linear}}\
                 li.x::marker{{color:rgb(0,0,255)}}</style>\
                 <div id=a></div><ul><li id=l>item</li></ul>\
                 <script>{LISTEN}\
                 var l = document.getElementById('l');\
                 l.addEventListener('transitionend', function (e) {{\
                   console.log('li ' + e.type + ' ' + e.propertyName + ' [' + e.pseudoElement + ']');\
                 }});\
                 setTimeout(function () {{ a.className = 'x'; l.className = 'x'; }}, 100);\
                 setTimeout(function () {{\
                   console.log('mid ' + getComputedStyle(a, '::after').opacity + ' '\
                     + getComputedStyle(l, '::marker').color);\
                 }}, 550);\
                 </script>"
            ),
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 100, 116, 350, 500, 600, 1200] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                // The element's events come before its generated box's.
                "transitionrun opacity 0 []",
                "transitionstart opacity 0 []",
                "transitionrun opacity 0 [::after]",
                "transitionstart opacity 0 [::after]",
                // Started at 100 ms: 0.4 at 500 ms, read at 600 ms before that frame's update.
                "mid 0.5 rgb(128, 0, 128)",
                "transitionend opacity 1 []",
                "transitionend opacity 1 [::after]",
                "li transitionend color [::marker]",
            ]
        );
        assert_eq!(v.pump(t0 + ms(1300)).next_wakeup, None);
    });
}

#[test]
fn a_before_box_that_stops_being_generated_cancels_its_transitions() {
    for removal in ["content:none", "display:none"] {
        let removal = removal.to_owned();
        big_stack(move || {
            let mut v = load(
                &format!(
                    "<style>#a::before{{content:'x';opacity:0;transition:opacity 1s linear}}\
                     #a.x::before{{opacity:1}} #a.x.y::before{{{removal}}}</style>\
                     <div id=a></div><script>{LISTEN}\
                     setTimeout(function () {{ a.className = 'x'; }}, 100);\
                     setTimeout(function () {{ a.className = 'x y'; }}, 600);\
                     </script>"
                ),
                true,
            );
            let t0 = Instant::now();
            let mut log = Vec::new();
            for t in [0, 100, 116, 600, 616, 2000] {
                let status = v.pump(t0 + ms(t));
                log.extend(console(&v.drain_events()));
                if t == 2000 {
                    assert_eq!(status.next_wakeup, None, "{removal}");
                }
            }
            assert_eq!(
                log,
                [
                    "transitionrun opacity 0 [::before]",
                    "transitionstart opacity 0 [::before]",
                    "transitioncancel opacity 0.5 [::before]",
                ],
                "{removal}"
            );
        });
    }
}

#[test]
fn a_before_box_set_to_display_none_stays_until_its_display_transition_ends() {
    // Hidden with `allow-discrete`: the box stays generated (and in the flow) while it fades;
    // without it, it goes at once; shown again half way, it fades back (shortened).
    for case in ["hide", "no allow-discrete", "reverse"] {
        let behaviour = if case == "no allow-discrete" {
            ""
        } else {
            " allow-discrete"
        };
        let mut v = load(
            &format!(
                "<style>body{{margin:0}}#a::before{{content:'';display:block;height:50px;\
                 background:rgb(255,0,0);transition:opacity 1s linear, display 1s{behaviour}}}\
                 #a.h::before{{display:none;opacity:0}}</style>\
                 <div id=a></div><div style='height:50px;background:rgb(0,0,255)'></div>"
            ),
            false,
        );
        let t0 = Instant::now();
        v.pump(t0);
        set_class(&mut v, "a", "h");
        let status = v.pump(t0);
        if case == "no allow-discrete" {
            assert!(
                near(px(&v.render(), 10, 10), [0, 0, 255, 255]),
                "gone at once"
            );
            assert_eq!(status.next_wakeup, None);
            continue;
        }
        assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]), "{case}");
        v.pump(t0 + ms(500));
        assert!(
            near(px(&v.render(), 10, 10), [255, 128, 128, 255]),
            "{case}: {:?}",
            px(&v.render(), 10, 10)
        );
        assert!(near(px(&v.render(), 10, 60), [0, 0, 255, 255]), "{case}");
        if case == "reverse" {
            set_class(&mut v, "a", "");
            v.pump(t0 + ms(500));
            v.pump(t0 + ms(750));
            assert!(
                near(px(&v.render(), 10, 10), [255, 64, 64, 255]),
                "{:?}",
                px(&v.render(), 10, 10)
            );
            let status = v.pump(t0 + ms(1000));
            assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
            assert_eq!(status.next_wakeup, None);
            continue;
        }
        v.pump(t0 + ms(900));
        assert!(near(px(&v.render(), 10, 60), [0, 0, 255, 255]));
        let status = v.pump(t0 + ms(1000));
        assert!(
            near(px(&v.render(), 10, 10), [0, 0, 255, 255]),
            "gone at the end: {:?}",
            px(&v.render(), 10, 10)
        );
        assert_eq!(status.next_wakeup, None);
        // Shown again: no transition from the hidden state.
        set_class(&mut v, "a", "");
        assert_eq!(v.pump(t0 + ms(1100)).next_wakeup, None);
        assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    }
}

#[test]
fn a_sheet_edit_hides_a_before_box_with_a_display_transition() {
    // The hiding rule, which alone declares the transitions, arrives in a full restyle.
    let mut v = load(
        "<style>body{margin:0}#a::before{content:'';display:block;height:50px;\
         background:rgb(255,0,0)}</style><style id=s>.u{}</style>\
         <div id=a></div><div style='height:50px;background:rgb(0,0,255)'></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    style_text(
        &mut v,
        "s",
        "#a::before{display:none;opacity:0;transition:opacity 1s linear,\
         display 1s allow-discrete}",
    );
    v.pump(t0);
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [255, 128, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
    assert_eq!(status.next_wakeup, None);
}

#[test]
fn a_hiding_before_box_ends_its_transitions_without_cancelling() {
    big_stack(|| {
        let mut v = load(
            &format!(
                "<style>#a::before{{content:'x';transition:opacity 1s linear,\
                 display 1s allow-discrete}} #a.h::before{{display:none;opacity:0}}</style>\
                 <div id=a></div><script>{LISTEN}\
                 setTimeout(function () {{ a.className = 'h'; }}, 100);</script>"
            ),
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 100, 116, 600, 1100, 1200] {
            let status = v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
            if t == 1200 {
                assert_eq!(status.next_wakeup, None);
            }
        }
        assert_eq!(
            log,
            [
                "transitionrun opacity 0 [::before]",
                "transitionstart opacity 0 [::before]",
                "transitionrun display 0 [::before]",
                "transitionstart display 0 [::before]",
                "transitionend opacity 1 [::before]",
                "transitionend display 1 [::before]",
            ]
        );
    });
}

#[test]
fn a_before_box_hiding_under_an_animating_element_keeps_its_inherited_transition() {
    // The box inherits a colour its element animates: hidden half way, its after-change colour
    // stays the element's after-change colour (no cancel, no second run).
    big_stack(|| {
        let mut v = load(
            &format!(
                "<style>#a{{color:rgb(255,0,0);transition:color 1s linear}}\
                 #a.blue{{color:rgb(0,0,255)}}\
                 #a::before{{content:'x';transition:color 1s linear,display 1s allow-discrete}}\
                 #a.blue.hide::before{{display:none}}</style>\
                 <div id=a></div><script>{LISTEN}\
                 setTimeout(function () {{ a.className = 'blue'; }}, 100);\
                 setTimeout(function () {{ a.className = 'blue hide'; }}, 600);</script>"
            ),
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 100, 116, 600, 616, 1100, 1200, 1700, 2200] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
        }
        let before: Vec<&str> = log
            .iter()
            .map(String::as_str)
            .filter(|l| l.contains("color") && l.ends_with("[::before]"))
            .collect();
        assert_eq!(
            before,
            [
                "transitionrun color 0 [::before]",
                "transitionstart color 0 [::before]",
                "transitionend color 1 [::before]",
            ],
            "{log:?}"
        );
    });
}

#[test]
fn a_before_box_in_a_frame_document_transitions() {
    let mut v = load(
        "<body style='margin:0'><iframe id=f style='width:100px;height:100px;border:0;display:block' \
         srcdoc=\"<style>body{margin:0}#b::before{content:'';display:block;height:50px;\
         background:rgb(255,0,0);transition:background-color 1s linear}\
         @media (min-width:150px){#b::before{background:rgb(0,0,255)}}</style><div id=b></div>\"></iframe>",
        false,
    );
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "no transition yet");
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    set_style(
        &mut v,
        "f",
        "width:180px;height:100px;border:0;display:block",
    );
    assert!(v.pump(t0).next_wakeup.is_some(), "a frame is wanted");
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 0, 128, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
    assert_eq!(status.next_wakeup, None, "finished: no more frames");
}

#[test]
fn a_before_box_inheriting_an_animated_colour_keeps_pace_with_its_element() {
    // As `a_child_inheriting_an_animated_colour_keeps_pace_with_its_parent`, for a generated
    // box: its after-change colour is its element's, so its own `color` transition is not
    // cancelled and restarted every frame.
    big_stack(|| {
        let mut v = load(
            "<style>#p::before{content:'x';transition:color 1s linear}</style>\
             <div id=p style='color:rgb(255,0,0);transition:color 1s linear'></div>\
             <script>\
             var p = document.getElementById('p');\
             p.addEventListener('transitioncancel', function (e) { console.log('cancel' + e.pseudoElement); });\
             p.addEventListener('transitionend', function (e) { console.log('end' + e.pseudoElement); });\
             setTimeout(function () { p.style.color = 'rgb(0, 0, 255)'; }, 100);\
             setTimeout(function () {\
               console.log(getComputedStyle(p).color + ' ' + getComputedStyle(p, '::before').color);\
             }, 600);\
             </script>",
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        let mut t = 0;
        while t <= 1200 {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
            t += if t < 100 { 100 } else { 16 };
        }
        // The element's transition and the box's own, each ending once (no cancel).
        assert_eq!(log.len(), 3, "{log:?}");
        let colours: Vec<&str> = log[0].split(") ").collect();
        assert_eq!(format!("{})", colours[0]), colours[1], "{log:?}");
        assert_eq!(log[1..], ["end", "end::before"]);
    });
}

#[test]
fn a_frame_dispatches_the_events_of_a_before_box_with_its_pseudo_element() {
    big_stack(|| {
        let mut v = load(
            "<iframe id=f srcdoc=\"<style>#a::before{content:'x';opacity:0;\
             transition:opacity 1s linear} #a.x::before{opacity:1}</style>\
             <div id=a></div><script>\
             var a = document.getElementById('a');\
             ['transitionrun','transitionend'].forEach(function (t) {\
               a.addEventListener(t, function (e) {\
                 console.log(e.type + ' ' + e.propertyName + ' ' + e.elapsedTime + ' [' + e.pseudoElement + ']');\
               });\
             });\
             setTimeout(function () { a.className = 'x'; }, 0);\
             </script>\"></iframe>",
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for t in [0, 16, 32, 500, 1100, 1200] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "transitionrun opacity 0 [::before]",
                "transitionend opacity 1 [::before]"
            ]
        );
        assert_eq!(v.pump(t0 + ms(1300)).next_wakeup, None);
    });
}

// ---- frame documents restyled incrementally ----

/// A page with one iframe (100 px wide, 100 px tall) whose document is `body`; the frame's
/// sheet `css` is followed by rules for `@media (min-width:150px)` given in `wide`.
fn framed_with(css: &str, wide: &str, body: &str) -> View {
    load(
        &format!(
            "<body style='margin:0'><iframe id=f style='width:100px;height:100px;border:0;display:block' \
             srcdoc=\"<style>body{{margin:0}}{css}@media (min-width:150px){{{wide}}}</style>{body}\"></iframe>"
        ),
        false,
    )
}

/// Widens the iframe of `v` at `t0` (its media query flips), then pumps every 100 ms up to
/// 1200 ms, checking the frame's kept styles and layout after each pump. Returns the pixel at
/// (`x`, `y`) after each pump from 100 ms on, and the frame restyles of the pumps after the
/// widening (full, incremental).
fn animate_frame(v: &mut View, (x, y): (u32, u32)) -> (Vec<[u8; 4]>, (u64, u64)) {
    let t0 = Instant::now();
    v.pump(t0);
    set_style(v, "f", "width:180px;height:100px;border:0;display:block");
    assert!(v.pump(t0).next_wakeup.is_some(), "a transition runs");
    v.render();
    v.debug_check_frames().unwrap();
    let start = v.debug_counters();
    let mut pixels = Vec::new();
    for t in (100..=1200).step_by(100) {
        v.pump(t0 + ms(t));
        pixels.push(px(&v.render(), x, y));
        v.debug_check_frames()
            .unwrap_or_else(|e| panic!("at {t} ms: {e}"));
    }
    let end = v.debug_counters();
    (
        pixels,
        (
            end.frame_restyles - start.frame_restyles,
            end.frame_incremental_restyles - start.frame_incremental_restyles,
        ),
    )
}

#[test]
fn an_animating_frame_is_restyled_incrementally() {
    // A colour (paint only), a height (layout), an inherited colour with children, and a
    // `::before` box: every tick restyles only the animated elements.
    let cases = [
        (
            "#b{height:50px;background:rgb(255,0,0);transition:background-color 1s linear}",
            "#b{background:rgb(0,0,255)}",
            "<div id=b></div>",
        ),
        (
            "#b{height:10px;background:rgb(0,0,255);transition:height 1s linear}",
            "#b{height:90px}",
            "<div id=b></div>",
        ),
        (
            "#p{color:rgb(255,0,0);transition:color 1s linear}#p p{margin:0;font-size:40px}",
            "#p{color:rgb(0,0,255)}",
            "<div id=p><p>XX</p><p><span>XX</span></p></div>",
        ),
        (
            "#b::before{content:'';display:block;height:50px;background:rgb(255,0,0);\
             transition:background-color 1s linear}",
            "#b::before{background:rgb(0,0,255)}",
            "<div id=b></div>",
        ),
    ];
    for (css, wide, body) in cases {
        let mut v = framed_with(css, wide, body);
        let (_, (full, incremental)) = animate_frame(&mut v, (10, 60));
        assert_eq!(full, 0, "{css}: no full restyle while it animates");
        assert!(incremental >= 9, "{css}: {incremental}");
    }
}

#[test]
fn an_incrementally_restyled_frame_shows_the_animated_values() {
    // The height transition, half way and at its end.
    let mut v = framed_with(
        "#b{height:10px;background:rgb(0,0,255);transition:height 1s linear}",
        "#b{height:90px}",
        "<div id=b></div>",
    );
    let (pixels, (full, _)) = animate_frame(&mut v, (10, 45));
    assert_eq!(full, 0, "no full restyle while it animates");
    // 10 + 80 * t: (10, 45) is inside from 500 ms on (50 px).
    assert!(near(pixels[3], [255, 255, 255, 255]), "{:?}", pixels[3]);
    assert!(near(pixels[4], [0, 0, 255, 255]), "{:?}", pixels[4]);
    assert!(near(pixels[11], [0, 0, 255, 255]), "{:?}", pixels[11]);
}

#[test]
fn a_frame_hide_and_a_starting_style_show_end_incrementally() {
    // `#h` hides with `display` and `allow-discrete`: it stays until the transition ends,
    // then its box goes. `#s` shows from `display: none` with a starting style, and so does
    // its child.
    let mut v = framed_with(
        "#h{height:20px;background:rgb(255,0,0);transition:opacity 1s linear,display 1s \
         allow-discrete}#s{display:none;height:20px;background:rgb(0,0,255);\
         transition:opacity 1s linear,display 1s allow-discrete}#c{height:10px;\
         background:rgb(0,255,0);transition:opacity 1s linear}\
         @starting-style{#s,#c{opacity:0}}",
        "#h{display:none;opacity:0}#s{display:block}",
        "<div id=h></div><div id=s><div id=c></div></div>",
    );
    let (pixels, (full, _)) = animate_frame(&mut v, (10, 25));
    // Half way `#h` still holds the top 20 px, so `#c` is at 20..30: green at half opacity
    // over the blue of `#s`, itself at half opacity over white. When the hide ends (1 s) `#h` is
    // gone: `#s` holds the top 20 px and (10, 25) is below everything.
    assert!(near(pixels[4], [128, 191, 191, 255]), "{:?}", pixels[4]);
    assert!(near(pixels[8], [25, 232, 48, 255]), "{:?}", pixels[8]);
    assert!(near(pixels[9], [255, 255, 255, 255]), "{:?}", pixels[9]);
    assert!(near(pixels[11], [255, 255, 255, 255]), "{:?}", pixels[11]);
    assert_eq!(full, 0);
}

#[test]
fn a_frame_script_change_restyles_the_frame_incrementally() {
    // A style change, a class change that starts a transition, an inserted element and a text
    // edit, each made by the frame's script.
    big_stack(|| {
        let mut v = load(
            "<body style='margin:0'><iframe id=f style='width:100px;height:100px;border:0;\
             display:block' srcdoc=\"<style>body{margin:0}div{height:20px}\
             #a{background:rgb(255,0,0)}#b{background:rgb(255,0,0);transition:background-color \
             1s linear}#b.on{background:rgb(0,0,255)}</style><div id=a></div><div id=b></div>\
             <p id=p>x</p><script>\
             var a = document.getElementById('a'), b = document.getElementById('b'),\
               p = document.getElementById('p');\
             setTimeout(function () { a.style.background = 'rgb(0, 255, 0)'; }, 100);\
             setTimeout(function () { b.className = 'on'; }, 200);\
             setTimeout(function () { var d = document.createElement('div');\
               d.style.background = 'rgb(0, 0, 0)'; document.body.insertBefore(d, a); }, 300);\
             setTimeout(function () { p.firstChild.data = 'y'; }, 400);\
             </script>\"></iframe>",
            true,
        );
        let t0 = Instant::now();
        v.pump(t0);
        v.render();
        let start = v.debug_counters();
        let mut pixels = Vec::new();
        for t in (100..=1400).step_by(100) {
            v.pump(t0 + ms(t));
            pixels.push((px(&v.render(), 10, 10), px(&v.render(), 10, 30)));
            v.debug_check_frames()
                .unwrap_or_else(|e| panic!("at {t} ms: {e}"));
        }
        let end = v.debug_counters();
        assert_eq!(end.frame_restyles, start.frame_restyles, "no full restyle");
        assert!(
            end.frame_incremental_restyles - start.frame_incremental_restyles >= 10,
            "{end:?}"
        );
        // `#a` turned green at 100 ms; `#b` is half way at 700 ms; the inserted black box
        // moved both down from 300 ms on.
        assert!(near(pixels[0].0, [0, 255, 0, 255]), "{pixels:?}");
        assert!(near(pixels[0].1, [255, 0, 0, 255]), "{pixels:?}");
        assert!(near(pixels[2].0, [0, 0, 0, 255]), "{pixels:?}");
        assert!(near(pixels[2].1, [0, 255, 0, 255]), "{pixels:?}");
        assert!(near(px(&v.render(), 10, 50), [0, 0, 255, 255]));
    });
}

#[test]
fn markers_hide_only_after_a_discrete_display_transition() {
    for position in ["inside", "outside"] {
        for discrete in [true, false] {
            let behavior = if discrete { " allow-discrete" } else { "" };
            let mut v = load(
                &format!(
                    "<style>li{{margin-left:60px;list-style-position:{position};font-size:30px}}li::marker{{color:red;transition:display 1s{behavior},color 1s linear}}li.hide::marker{{display:none;color:blue}}</style><li id=a>item</li>"
                ),
                false,
            );
            let start = Instant::now();
            let has_color = |v: &mut View, r: u8, b: u8| {
                v.render()
                    .rgba
                    .chunks_exact(4)
                    .any(|p| p[0].abs_diff(r) < 4 && p[1] < 4 && p[2].abs_diff(b) < 4)
            };
            v.pump(start);
            assert!(has_color(&mut v, 255, 0), "{position} initial");
            set_class(&mut v, "a", "hide");
            v.pump(start);
            let mid = v.pump(start + ms(500));
            assert_eq!(mid.next_wakeup.is_some(), discrete, "{position} wakeup");
            assert_eq!(has_color(&mut v, 128, 128), discrete, "{position} halfway");
            assert_eq!(v.pump(start + ms(1100)).next_wakeup, None);
            assert!(!has_color(&mut v, 0, 255), "{position} hidden");
        }
    }
}

#[test]
fn generated_text_on_the_first_line_uses_the_running_color() {
    for which in ["before", "after"] {
        let mut v = load(
            &format!(
                "<style>#a::first-line{{font-size:40px}}#a::{which}{{content:'MMMM';color:red;transition:color 1s linear}}#a.x::{which}{{color:blue}}</style><div id=a></div>"
            ),
            false,
        );
        let start = Instant::now();
        v.pump(start);
        set_class(&mut v, "a", "x");
        v.pump(start);
        v.pump(start + ms(500));
        assert!(
            v.render()
                .rgba
                .chunks_exact(4)
                .any(|p| p[0].abs_diff(128) < 4 && p[1] < 4 && p[2].abs_diff(128) < 4),
            "{which}"
        );
        assert_eq!(v.pump(start + ms(1100)).next_wakeup, None);
    }
}

// CSS Animations share the frame clock and style overlay with transitions.
#[test]
fn animation_drives_paint_delay_fractional_repetitions_and_sleep() {
    let mut v=load("<style>body{margin:0}div{height:50px;background:lime;animation:swatch 1s linear 250ms 2.5 alternate both}
 @keyframes swatch{from{background:red}to{background:blue}}</style><div></div>",false);
    let t = Instant::now();
    for (time, color) in [
        (0, [255, 0, 0, 255]),
        (750, [128, 0, 128, 255]),
        (1250, [0, 0, 255, 255]),
        (2000, [191, 0, 64, 255]),
        (2750, [128, 0, 128, 255]),
        (4000, [128, 0, 128, 255]),
    ] {
        let wake = v.pump(t + ms(time)).next_wakeup;
        let pixel = px(&v.render(), 12, 12);
        assert!(near(pixel, color), "{time}: {pixel:?}");
        assert_eq!(wake.is_some(), time < 2750, "{time}");
    }
}

#[test]
fn animation_pauses_resumes_and_cancels_without_moving_the_clock() {
    let mut v=load("<style>body{margin:0}div{height:50px;background:lime;animation:swatch 1s linear -250ms infinite paused}
 @keyframes swatch{from{background:red}to{background:blue}}</style><div id=a></div>",false);
    let t = Instant::now();
    for time in [0, 5000] {
        assert_eq!(v.pump(t + ms(time)).next_wakeup, None);
        assert!(near(px(&v.render(), 12, 12), [191, 0, 64, 255]));
    }
    set_style(&mut v, "a", "animation-play-state:running");
    v.pump(t + ms(5000));
    v.pump(t + ms(5500));
    assert!(near(px(&v.render(), 12, 12), [64, 0, 191, 255]));
    set_style(&mut v, "a", "animation-play-state:paused");
    v.pump(t + ms(5500));
    assert_eq!(v.pump(t + ms(9000)).next_wakeup, None);
    assert!(near(px(&v.render(), 12, 12), [64, 0, 191, 255]));
    set_style(&mut v, "a", "animation:none");
    v.pump(t + ms(9010));
    assert!(near(px(&v.render(), 12, 12), [0, 255, 0, 255]));
}

#[test]
fn animation_events_include_elapsed_pseudo_and_constructor() {
    big_stack(|| {
        let mut v = load(
            r#"<style>@keyframes fade{to{opacity:0}}
 #a::before{content:'a';animation:fade 1s linear -250ms 2}
 </style><div id=a></div><script>
 ['animationstart','animationiteration','animationend'].forEach(function(t){
 document.addEventListener(t,function(e){
 console.log([e instanceof AnimationEvent,e.type,e.animationName,e.elapsedTime,e.pseudoElement,e.target.id].join('/'));
 });
 });
 setTimeout(function(){var e=new AnimationEvent('test',{animationName:'ctor',elapsedTime:2,pseudoElement:'::after'});
 console.log([e.animationName,e.elapsedTime,e.pseudoElement].join('/'));},100);
 </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 150, 760, 1750, 2500] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "true/animationstart/fade/0.25/::before/a",
                "ctor/2/::after",
                "true/animationiteration/fade/1/::before/a",
                "true/animationend/fade/2/::before/a"
            ]
        );
    });
}

#[test]
fn transition_and_animation_events_carry_their_animation_objects() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}
            #a{width:20px;height:10px;transition:width 1s linear}
            #b{width:20px;height:10px;transition:height 1s linear}
            @keyframes k{to{opacity:0}}
            #c{animation:k 1s linear}
            </style><div id=a></div><div id=b></div><div id=c></div><script>
            setTimeout(function(){
              var a=document.getElementById('a');
              ['transitionrun','transitionstart','transitionend'].forEach(function(t){
                a.addEventListener(t,function(e){
                  console.log([t,e.animation instanceof CSSTransition,e.animation.transitionProperty,
                    e.animation===window.__tr].join('/'));
                });
              });
              a.style.width='120px';
              var an=a.getAnimations();window.__tr=an[0];
              console.log('tr/'+an.length+'/'+(an[0] instanceof CSSTransition)+'/'+an[0].transitionProperty);
              var b=document.getElementById('b');
              b.addEventListener('transitionrun',function(e){
                console.log(['b',e.animation instanceof CSSTransition,e.animation.transitionProperty,
                  e.animation.effect.getTiming().duration].join('/'));
              });
              b.style.height='80px';
              var c=document.getElementById('c');
              ['animationstart','animationend'].forEach(function(t){
                c.addEventListener(t,function(e){
                  console.log([t,e.animation instanceof CSSAnimation,e.animation.animationName,
                    e.animation===window.__ca].join('/'));
                });
              });
              var cn=c.getAnimations();window.__ca=cn[0];
              console.log('an/'+cn.length+'/'+(cn[0] instanceof CSSAnimation)+'/'+cn[0].animationName);
            },0);
            </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 100, 1500] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "tr/1/true/width",
                "an/1/true/k",
                "animationstart/true/k/true",
                "transitionrun/true/width/true",
                "transitionstart/true/width/true",
                "b/true/height/1000",
                "transitionend/true/width/true",
                "animationend/true/k/true",
            ]
        );
    });
}

#[test]
fn a_target_without_a_listener_for_the_end_of_an_animation_gets_it_under_its_old_name() {
    big_stack(|| {
        let mut v = load(
            r#"<style>@keyframes k{to{opacity:0}} #a{animation:k 1s}</style><div id=a></div><script>
 const log=e=>console.log([e.currentTarget.nodeName,e.type].join('/')),n='webkitAnimationEnd';
 a.addEventListener(n,log);document.addEventListener(n,log);
 document.body.addEventListener(n,log);document.body.addEventListener('animationend',log);
 document.onwebkitanimationstart=log;
 addEventListener('animationend',e=>{console.log(e.type);
  // Only a trusted event has the old name.
  a.dispatchEvent(new Event('animationend',{bubbles:true}));},{once:true});
 </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 500, 1500] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "#document/webkitAnimationStart",
                "DIV/webkitAnimationEnd",
                "BODY/animationend",
                "#document/webkitAnimationEnd",
                "animationend",
                "BODY/animationend"
            ]
        );
    });
}

#[test]
fn animation_lists_vars_important_and_duplicate_offsets() {
    big_stack(|| {
        let mut v = load(
            r#"<style>
 @keyframes f{from{width:0px}to{width:20px}}
 @media(min-width:100px){@keyframes f{0%,100%{width:0px;opacity:0;color:red}
 50%{width:4px}50%{width:var(--w);opacity:1;color:red !important}}}
 @keyframes g{to{opacity:0}}
 #a{--w:120px;color:blue!important;animation:f 1s linear -250ms paused,g 1s linear -250ms paused}
 </style><div id=a></div><script>
 setTimeout(function(){var s=getComputedStyle(document.getElementById('a'));
 console.log([s.animationName,s.animationDuration,s.width,s.opacity,s.color].join('/'));},0);
 </script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(50));
        assert_eq!(
            console(&v.drain_events()),
            ["f, g/1s, 1s/60px/0.375/rgb(0, 0, 255)"]
        );
    });
}

#[test]
fn animation_cancel_from_frame_has_the_local_time() {
    big_stack(|| {
        let mut v = load(
            r#"<iframe srcdoc="<style>@keyframes turn{to{opacity:0}}div{animation:turn 1s infinite}</style>
 <div id=a></div><script>
 document.addEventListener('animationcancel',function(e){console.log(e.animationName+' '+e.elapsedTime)});
 setTimeout(function(){document.getElementById('a').style.animationName='none'},500);
 </script>"></iframe>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 250, 500, 550, 1000] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["turn 0.5"]);
    });
}

#[test]
fn animation_live_rule_edits_retarget_a_paused_animation_without_restarting() {
    big_stack(|| {
        let mut v = load(
            r#"<style>@keyframes slide{from{width:0px}to{width:100px}}
        div{animation:slide 2s linear -1s paused}</style><div id=a></div>
        <script>
        var a=document.getElementById('a');
        a.onanimationstart=function(e){ console.log('start '+e.animationName); };
        setTimeout(function(){
          console.log(getComputedStyle(a).width);
          document.styleSheets[0].cssRules[0].findRule('to').style.width='180px';
        },50);
        setTimeout(function(){ console.log(getComputedStyle(a).width); },200);
        </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 50, 100, 200, 300] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["start slide", "50px", "90px"]);
    });
}

#[test]
fn animation_hiding_an_ancestor_cancels_then_starts_a_new_timeline() {
    let mut v = load(
        "<style>@keyframes grow{from{width:0px}to{width:100px}}
        body{margin:0}div{background:blue;height:30px;animation:grow 1s linear forwards}
        </style><section id=x><div></div></section>",
        false,
    );
    let t = Instant::now();
    v.pump(t);
    v.pump(t + ms(500));
    assert!(near(px(&v.render(), 30, 10), [0, 0, 255, 255]));
    set_style(&mut v, "x", "display:none");
    v.pump(t + ms(600));
    assert_eq!(v.pump(t + ms(700)).next_wakeup, None);
    set_style(&mut v, "x", "display:block");
    v.pump(t + ms(800));
    v.pump(t + ms(900));
    assert!(near(px(&v.render(), 5, 10), [0, 0, 255, 255]));
    assert!(!near(px(&v.render(), 30, 10), [0, 0, 255, 255]));
}

#[test]
fn animation_steps_before_start_and_exact_decimal_end() {
    let mut v = load(
        "<style>body{margin:0}div{height:20px;animation:swatch 100ms step-start 100ms 3 both}
 @keyframes swatch{from{background:red}to{background:blue}}</style><div></div>",
        false,
    );
    let t = Instant::now();
    v.pump(t);
    assert!(near(px(&v.render(), 10, 10), [255, 0, 0, 255]));
    v.pump(t + ms(100));
    assert!(near(px(&v.render(), 10, 10), [0, 0, 255, 255]));
    assert_eq!(v.pump(t + ms(400)).next_wakeup, None);
}

#[test]
fn animation_variables_interpolate_then_resolve_var_and_inherit() {
    big_stack(|| {
        let mut v = load(
            r#"<style>
 @property --w{syntax:'<length>';inherits:true;initial-value:10px}
 @property --c{syntax:'<color>';inherits:false;initial-value:red}
 @property --n{syntax:'<integer>';inherits:false;initial-value:0}
 @keyframes grow{from{--label:red}to{--w:110px;--c:blue;--label:lime;--n:5}}
 #a{animation:grow 1s linear -500ms paused;--size:var(--w);width:var(--size);background-color:var(--c);color:var(--label);z-index:var(--n)}
 #b{width:var(--w);background-color:var(--c)}
 #c{--w:21px!important;animation:grow 1s linear -500ms paused;width:var(--w)}
 </style><div id=a><div id=b></div></div><div id=c></div><script>
 setTimeout(function(){for(let id of ['a','b','c']){let s=getComputedStyle(document.getElementById(id));console.log([s.width,s.backgroundColor,s.color,s.zIndex].join('/'))}},0);
 </script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        let log = console(&v.drain_events());
        assert_eq!(log[0], "60px/rgb(128, 0, 128)/rgb(0, 255, 0)/3", "{log:?}");
        assert!(log[1].starts_with("60px/rgb(255, 0, 0)"), "{log:?}");
        assert!(log[2].starts_with("21px/"), "{log:?}");
    });
}

#[test]
fn animation_api_seeks_controls_and_cancels_without_inline_mutations() {
    big_stack(|| {
        let mut v = load(
            r#"<div id=a style="width:10px"></div><script>
 setTimeout(function(){
 const a=document.getElementById("a");
 let x=a.animate({width:["20px","100px"]},{duration:1000,fill:"both",id:"move"});
 x.pause();x.currentTime=250;
 console.log([x.id,x.playState,x.effect.getComputedTiming().progress,getComputedStyle(a).width,a.style.width].join("/"));
 console.log([a.getAnimations()[0]===x,document.getAnimations()[0]===x,x.timeline===document.timeline].join("/"));
 x.effect.setKeyframes([{width:"40px"},{width:"120px"}]);
 console.log(getComputedStyle(a).width);
 x.onfinish=e=>console.log(e.type);
 x.finished.then(y=>console.log(y===x?"resolved":"bad"));
 x.finish();
 console.log(getComputedStyle(a).width);
 setTimeout(function(){x.cancel();console.log([x.playState,a.getAnimations().length,getComputedStyle(a).width].join("/"));},50);
 },0);
 </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 20, 60, 120] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "move/paused/0.25/40px/10px",
                "true/true/true",
                "60px",
                "120px",
                "resolved",
                "finish",
                "idle/0/10px"
            ]
        );
    });
}

#[test]
fn an_animation_restyles_its_element_only() {
    big_stack(|| {
        let mut v = load(
            r#"<style>#a{width:5px} b{animation:none}</style><div id=a><p id=p style="width:50%"></p></div><i id=out></i>
 <script>
 const a=document.getElementById("a"),p=document.getElementById("p");let x,y;
 const w=e=>getComputedStyle(e).width;
 const late=document.createElement("div");
 const steps=[
  ()=>{x=a.animate({width:["20px","100px"]},{duration:1000,fill:"both"});x.pause();x.currentTime=250},
  ()=>{x.currentTime=500},
  ()=>{x.effect.setKeyframes([{width:"40px"},{width:"120px"}])},
  ()=>{y=late.animate({width:["7px","7px"]},{duration:1000,fill:"both"});y.pause()},
  ()=>{document.body.append(late)},
  ()=>{late.remove();y.cancel()},
  ()=>{document.body.append(late)},
  ()=>{x.cancel()},
 ];
 function next(){const s=steps.shift();if(!s)return;s();
  setTimeout(()=>{console.log([w(a),w(p),late.isConnected?w(late)!=="7px":""].join("/"));next()},20)}
 setTimeout(next,20);
 </script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        let before = v.debug_counters();
        let mut log = Vec::new();
        for i in 1..60 {
            v.pump(t + ms(i * 10));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "40px/20px/",
                "60px/30px/",
                "80px/40px/",
                "80px/40px/",
                "80px/40px/false",
                "80px/40px/",
                "80px/40px/true",
                "5px/2.5px/true",
            ]
        );
        let after = v.debug_counters();
        assert!(after.incremental_restyles > before.incremental_restyles);
        assert_eq!(after.restyles, before.restyles, "the whole page again");
    });
}

#[test]
fn a_shadow_root_gives_the_animations_of_its_own_tree() {
    big_stack(|| {
        let mut v = load(
            r#"<style>@keyframes g{to{width:9px}}#o{animation:g 1s}</style><div id=o></div><div id=h></div><script>
 const root=h.attachShadow({mode:"open"});
 root.innerHTML="<style>@keyframes k{to{width:9px}}b{animation:k 1s}</style><b></b><i></i><span></span>";
 setTimeout(function(){
 const inner=root.querySelector("span").attachShadow({mode:"open"});inner.innerHTML="<p></p>";
 const a=root.querySelector("i").animate({width:["1px","2px"]},1000),b=inner.firstChild.animate({width:["1px","2px"]},1000);
 const all=root.getAnimations();
 console.log([all.length,all.includes(a),all.includes(b),inner.getAnimations()[0]===b,inner.getAnimations().length].join("/"));
 try{ShadowRoot.prototype.getAnimations.call(document)}catch(e){console.log(e.name)}
 try{ShadowRoot.prototype.getAnimations.call({})}catch(e){console.log(e.name)}
 },0);</script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 20] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["2/true/false/true/1", "TypeError", "TypeError"]);
    });
}

#[test]
fn animation_api_controls_css_and_runs_on_the_pump() {
    big_stack(|| {
        let mut v = load(
            r#"<style>@keyframes grow{from{width:0px}to{width:100px}}div{animation:grow 1s linear both}</style><div id=a></div>
 <script>setTimeout(function(){let a=document.getElementById("a"),x=a.getAnimations()[0];
 x.pause();x.currentTime=750;console.log([x instanceof CSSAnimation,x.animationName,getComputedStyle(a).width].join('/'));
 x.reverse();setTimeout(function(){x.pause();console.log(getComputedStyle(a).width);},250);
 },0);</script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for time in [0, 125, 250, 375] {
            v.pump(t + ms(time));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["true/grow/75px", "50px"]);
    });
}

#[test]
fn registered_transition_case_priority_events_and_reversal() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}
        @property --Size { syntax:'<length>'; initial-value:20px; inherits:true }
        #a { transition:--Size 1s linear;--size:5px }
        #b { width:var(--Size);height:30px;background:red }
        </style><div id=a><div id=b></div></div><script>
        for (let k of ['run','start','cancel','end']) document.addEventListener('transition'+k,e=>console.log(k+e.propertyName));
        </script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        set_style(&mut v, "a", "--Size:120px!important");
        assert!(v.pump(t).next_wakeup.is_some());
        v.pump(t + ms(500));
        assert!(near(px(&v.render(), 65, 15), [255, 0, 0, 255]));
        assert!(!near(px(&v.render(), 75, 15), [255, 0, 0, 255]));
        set_style(&mut v, "a", "");
        v.pump(t + ms(500));
        v.pump(t + ms(750));
        assert!(near(px(&v.render(), 40, 15), [255, 0, 0, 255]));
        assert!(!near(px(&v.render(), 50, 15), [255, 0, 0, 255]));
        assert!(v.pump(t + ms(1000)).next_wakeup.is_none());
        assert_eq!(
            console(&v.drain_events()),
            [
                "run--Size",
                "start--Size",
                "cancel--Size",
                "run--Size",
                "start--Size",
                "end--Size"
            ]
        );
    });
}

#[test]
fn web_animations_control_css_transitions_and_edit_author_effects() {
    big_stack(|| {
        let mut v = load(
            r#"<style>
        #a {width:20px;transition:width 1s linear}
        #b {animation:move 1s linear both paused}
        @keyframes move {from{margin-left:10px}to{margin-left:30px}}
        </style><div id=a></div><div id=b></div><script>
        setTimeout(()=>{
            let a=document.getElementById("a"),b=document.getElementById("b");
            let x=b.getAnimations()[0];
            console.log(x.effect.getKeyframes().map(k=>k.marginLeft).join("/"));
            x.effect.setKeyframes({marginLeft:["0px","100px"]});x.currentTime=750;
            console.log(getComputedStyle(b).marginLeft);
            a.style.width="120px";
            setTimeout(()=>{
                let t=a.getAnimations()[0];
                console.log([t instanceof CSSTransition,t.transitionProperty,t.effect.getKeyframes()[1].width].join("/"));
                for (const [ctor,prop,obj] of [[CSSAnimation,"animationName",t],[CSSTransition,"transitionProperty",x]]) {
                    try {Object.getOwnPropertyDescriptor(ctor.prototype,prop).get.call(obj);}
                    catch(e){console.log(e.name);}
                }
                t.pause();t.currentTime=500;
                console.log(getComputedStyle(a).width);
                setTimeout(()=>{console.log(getComputedStyle(a).width);t.cancel();console.log(getComputedStyle(a).width);},200);
            },100);
        },0);
        </script>"#,
            true,
        );
        let mut log = Vec::new();
        let t = Instant::now();
        for n in [0, 20, 100, 120, 300, 320, 500] {
            v.pump(t + ms(n));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "10px/30px",
                "75px",
                "true/width/120px",
                "TypeError",
                "TypeError",
                "70px",
                "70px",
                "120px"
            ]
        );
    });
}

#[test]
fn web_animations_compose_endpoints_and_typed_variables() {
    big_stack(|| {
        let mut v = load(
            r#"<style>@property --distance{syntax:'<length>';initial-value:0px;inherits:false}
        #a {width:50px;height:var(--distance)}</style><div id=a></div>
        <script>setTimeout(()=>{
            const a=document.getElementById("a");
            const x=a.animate({width:["10px","30px"],"--distance":["5px","15px"]},{duration:1000,composite:"add",fill:"both"});
            x.pause();x.currentTime=500;
            console.log([getComputedStyle(a).width,getComputedStyle(a).height].join("/"));
            x.effect.composite="replace";
            console.log(getComputedStyle(a).width);
            x.effect.setKeyframes([{width:"10px",composite:"add"},{width:"30px"}]);
            console.log(getComputedStyle(a).width);
            x.commitStyles();x.cancel();console.log(a.style.width);
        },0);</script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        assert_eq!(
            console(&v.drain_events()),
            ["70px/10px", "20px", "45px", "45px"]
        );
    });
}

#[test]
fn web_animations_accumulate_complete_iterations_before_interpolation() {
    big_stack(|| {
        let mut v = load(
            r#"<div id=a></div><script>
        setTimeout(()=>{
            const a=document.getElementById("a");
            const x=a.animate({width:["10px","30px"]},{duration:1000,iterations:3,iterationComposite:"accumulate",fill:"both"});
            x.pause();x.currentTime=1500;
            console.log(getComputedStyle(a).width);
            const copy=new KeyframeEffect(x.effect);
            x.currentTime=3000;
            console.log(getComputedStyle(a).width);
            x.effect.iterationComposite="replace";
            console.log([getComputedStyle(a).width,copy.iterationComposite].join("/"));
            try { x.effect.iterationComposite="add"; } catch(e) {console.log(e.name);}
            try { new KeyframeEffect(a,[],{iterationComposite:null}); } catch(e) {console.log(e.name);}
            x.effect.iterationComposite="accumulate";x.currentTime=250;
            console.log(getComputedStyle(a).width);
        },0);</script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        assert_eq!(
            console(&v.drain_events()),
            [
                "50px",
                "90px",
                "30px/accumulate",
                "TypeError",
                "TypeError",
                "15px"
            ]
        );
    });
}

/// What an animated `display` generates comes and goes with it, and a `font-size: math` follows
/// an animated `math-depth`, though the frames of an animation write nothing but its values.
#[test]
fn animation_of_what_other_styles_come_from() {
    let mut v = load(
        "<style>@keyframes k{from{display:inline}to{display:block}}
         div{animation:k 1s linear both;font:30px sans-serif}
         div::first-letter{background:rgb(0,255,0);color:rgb(0,255,0)}</style>
         <body style='margin:0'><div id=a>MM</div>",
        false,
    );
    let mut green = |t0: Instant, t: u64| {
        v.pump(t0 + ms(t));
        let f = v.render();
        f.rgba.chunks(4).filter(|p| *p == [0, 255, 0, 255]).count() > 100
    };
    let t0 = Instant::now();
    let seen = [0, 100, 400, 600, 900, 1100].map(|t| green(t0, t));
    assert_eq!(seen, [false, false, false, true, true, true]);

    let mut v = load(
        "<style>@keyframes d{from{math-depth:0}to{math-depth:4}}
         mrow{font-size:math;animation:d 4s linear both}</style>
         <body style='font-size:20px'><math><mrow id=r><mi id=i>x</mi></mrow></math>",
        true,
    );
    let t0 = Instant::now();
    let sizes = [0, 100, 2000, 2100, 5000].map(|t| {
        v.pump(t0 + ms(t));
        ["r", "i"].map(|id| {
            v.evaluate_script_string(&format!(
                "getComputedStyle(document.getElementById('{id}')).fontSize"
            ))
            .unwrap()
        })
    });
    for [r, i] in &sizes {
        assert_eq!(r, i);
    }
    assert_eq!(sizes[0][0], "20px");
    assert_eq!(sizes[1], sizes[0]);
    assert_eq!(sizes[3], sizes[2]);
    assert_ne!(sizes[2], sizes[1], "{sizes:?}");
    assert_ne!(sizes[4], sizes[3], "{sizes:?}");
}

/// What `getComputedStyle` shows of `property` a quarter and half way from `from` to `to`.
const BETWEEN: &str = "function between(property, from, to) {\
    const a = document.getElementById('a');\
    const x = a.animate([{[property]: from}, {[property]: to}], {duration: 1000, fill: 'both'});\
    x.pause();\
    console.log([250, 500].map(t => { x.currentTime = t; return getComputedStyle(a)[property]; })\
        .join(' | '));\
    x.cancel();\
}";

fn animated_values(calls: &str) -> Vec<String> {
    let mut v = load(
        &format!(
            "<div id=a style='width:200px;height:100px'></div>\
             <script>{BETWEEN} setTimeout(()=>{{ {calls} }}, 0);</script>"
        ),
        true,
    );
    let t = Instant::now();
    v.pump(t);
    v.pump(t + ms(20));
    console(&v.drain_events())
}

#[test]
fn basic_shapes_of_one_kind_interpolate() {
    big_stack(|| {
        let log = animated_values(
            "between('clipPath', 'circle(10px at 0 0)', 'circle(50% at 50% 100px)');\
             between('clipPath', 'ellipse(10px 20px)', 'ellipse(30px 40% at 10px 10px)');\
             between('clipPath', 'polygon(0 0, 100% 0)', 'polygon(10px 10px, 50% 20%)');\
             between('shapeOutside', 'circle(10px)', 'circle(30px)');\
             between('clipPath', 'circle(closest-side)', 'circle(farthest-side)');\
             between('clipPath', 'polygon(0 0, 100% 0)', 'polygon(evenodd, 10px 10px, 50% 20%)');\
             between('shapeOutside', 'circle(10px) border-box', 'circle(30px)');",
        );
        assert_eq!(
            log,
            [
                "circle(calc(12.5% + 7.5px) at 12.5% 25px) | circle(calc(25% + 5px) at 25% 50px)",
                "ellipse(15px calc(10% + 15px) at calc(37.5% + 2.5px) calc(37.5% + 2.5px)) \
                 | ellipse(20px calc(20% + 10px) at calc(25% + 5px) calc(25% + 5px))",
                "polygon(2.5px 2.5px, 87.5% 5%) | polygon(5px 5px, 75% 10%)",
                "circle(15px at 50% 50%) | circle(20px at 50% 50%)",
                // A keyword, another fill rule or another box: one or the other.
                "circle(closest-side at 50% 50%) | circle(farthest-side at 50% 50%)",
                "polygon(0px 0px, 100% 0px) | polygon(evenodd, 10px 10px, 50% 20%)",
                "circle(10px at 50% 50%) border-box | circle(30px at 50% 50%)",
            ]
        );
    });
}

#[test]
fn animation_composition_combines_keyframes_with_the_underlying_value() {
    big_stack(|| {
        let mut v = load(
            "<style>\
             @keyframes k{from{width:10px;transform:translateX(10px)}\
                 to{width:30px;transform:translateX(30px)}}\
             @keyframes own{from{width:10px;animation-composition:add} 50%{width:20px}\
                 to{width:30px;animation-composition:accumulate}}\
             div{width:100px;transform:scale(2);animation:k 1s linear -0.5s paused}\
             #b{animation-composition:add} #c{animation-composition:accumulate}\
             #d{animation:own 1s linear -0.25s paused}\
             #e{animation:own 1s linear -0.25s paused;animation-composition:add}\
             </style><div id=a></div><div id=b></div><div id=c></div><div id=d></div>\
             <div id=e></div><script>setTimeout(()=>{\
             for (const id of 'abcde') {\
                 const s = getComputedStyle(document.getElementById(id));\
                 console.log(s.width + ' ' + s.transform + ' ' + s.animationComposition);\
             }\
             const e = document.getElementById('e'), x = e.getAnimations()[0];\
             console.log(x.effect.composite + ' ' +\
                 x.effect.getKeyframes().map(k => k.composite).join());\
             x.pause(); console.log(getComputedStyle(e).width);\
             const style = document.createElement('div').style;\
             style.animationComposition = 'add'; style.animation = 'k 1s';\
             console.log(style.animationComposition);\
             }, 0);</script>",
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        assert_eq!(
            console(&v.drain_events()),
            [
                "20px matrix(1, 0, 0, 1, 20, 0) replace",
                "120px matrix(2, 0, 0, 2, 40, 0) add",
                "120px matrix(2, 0, 0, 2, 20, 0) accumulate",
                "65px matrix(2, 0, 0, 2, 0, 0) replace",
                "115px matrix(2, 0, 0, 2, 0, 0) add",
                "add add,auto,accumulate",
                "115px",
                // The shorthand leaves it alone.
                "add",
            ]
        );
    });
}

#[test]
fn radii_fonts_gaps_backgrounds_and_svg_paint_interpolate() {
    big_stack(|| {
        let log = animated_values(
            "between('borderTopLeftRadius', '0px', '20px');\
             between('fontSize', '10px', '30px');\
             between('fontWeight', '100', '900');\
             between('lineHeight', '10px', '30px');\
             between('rowGap', '0px', '40px');\
             between('flexBasis', '0px', '100px');\
             between('backgroundPositionX', '0%', '100%');\
             between('transformOrigin', '0px 0px', '40px 100%');\
             between('fill', 'red', 'blue');\
             between('strokeDasharray', '0px 10px', '40px 30px');\
             between('strokeDashoffset', '0px', '40px');\
             between('textShadow', 'none', '4px 4px 8px red');\
             between('backdropFilter', 'none', 'blur(8px)');\
             between('pointerEvents', 'none', 'auto');\
             between('overflowX', 'visible', 'hidden');",
        );
        assert_eq!(
            log,
            [
                "5px | 10px",
                "15px | 20px",
                "300 | 500",
                "15px | 20px",
                "10px | 20px",
                "25px | 50px",
                "25% | 50%",
                "10px 25px | 20px 50px",
                "rgb(191, 0, 64) | rgb(128, 0, 128)",
                "10px, 15px | 20px, 20px",
                "10px | 20px",
                "rgba(255, 0, 0, 0.25) 1px 1px 2px | rgba(255, 0, 0, 0.5) 2px 2px 4px",
                "blur(2px) | blur(4px)",
                "none | auto",
                "visible | hidden",
            ]
        );
    });
}

#[test]
fn an_animated_gap_and_font_size_move_the_layout() {
    big_stack(|| {
        let mut v = load(
            "<style>body{margin:0}\
             @keyframes g{from{column-gap:0px;font-size:10px}to{column-gap:100px;font-size:30px}}\
             #f{display:flex;font-size:10px;animation:g 1s linear -0.5s paused}\
             #f div{width:10px}</style><div id=f><div></div><div id=b>x</div></div>\
             <script>setTimeout(()=>{const r=document.getElementById('b').getBoundingClientRect();\
             console.log(r.left + ' ' + getComputedStyle(document.getElementById('b')).fontSize)},0)</script>",
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        assert_eq!(console(&v.drain_events()), ["60 20px"]);
    });
}

#[test]
fn script_animation_reads_sample_at_the_frame_time() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}</style>
 <div id=a style="position:relative;width:10px;height:10px"></div><script>
 const el=document.getElementById("a");
 const a=el.animate([{left:"0px"},{left:"100px"}],{duration:1000});
 window.read=()=>{
   const r=el.getBoundingClientRect().left, rr=Math.round(r*100)/100;
   console.log([a.currentTime,getComputedStyle(el).left,rr,el.offsetLeft].join("/"));
 };
 setTimeout(read,0);
 setTimeout(read,250);
 setTimeout(read,500);
 </script>"#,
            true,
        );
        let t = Instant::now();
        for time in [0, 20, 270, 520] {
            v.pump(t + ms(time));
            let log = console(&v.drain_events());
            if !log.is_empty() {
                let expected = time as f64;
                assert_eq!(
                    log[0],
                    format!(
                        "{expected}/{}px/{}/{}",
                        expected / 10.0,
                        expected / 10.0,
                        expected / 10.0
                    ),
                    "t{time}"
                );
            }
        }
        // A read outside a pump sees the last frame's time too.
        assert!(v.evaluate_script("read()"));
        assert_eq!(console(&v.drain_events()), ["520/52px/52/52"]);
    });
}

#[test]
fn script_animation_changes_apply_in_the_same_task() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}</style>
 <div id=a style="width:10px;height:10px"></div><script>
 setTimeout(()=>{
  const el=document.getElementById("a");
  const a=el.animate([{width:"0px"},{width:"100px"}],{duration:1000,fill:"both"});
  a.pause();a.currentTime=250;
  console.log([getComputedStyle(el).width,el.getBoundingClientRect().width].join("/"));
  a.play();
  console.log(a.playState+"/"+getComputedStyle(el).width);
  a.pause();a.currentTime=500;
  console.log(getComputedStyle(el).width);
  a.effect.setKeyframes([{width:"10px"},{width:"30px"}]);
  console.log(getComputedStyle(el).width);
  a.effect=new KeyframeEffect(el,[{width:"0px"},{width:"80px"}],{duration:1000,fill:"both"});
  a.pause();a.currentTime=500;
  console.log(getComputedStyle(el).width);
 },0);
 </script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        let log = console(&v.drain_events());
        assert_eq!(log, ["25px/25", "running/25px", "50px", "20px", "40px"]);
    });
}

#[test]
fn parse_time_script_reads_see_web_animations() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}</style>
 <div id=a style="position:relative;width:10px;height:10px"></div><script>
 const el=document.getElementById("a");
 const a=el.animate([{width:"10px"},{width:"110px"}],{duration:100000});
 a.pause();a.currentTime=50000;
 window.r=[getComputedStyle(el).width,el.getBoundingClientRect().width].join("/");
 </script>"#,
            true,
        );
        assert!(v.evaluate_script("console.log(window.r)"));
        assert_eq!(console(&v.drain_events()), ["60px/60"]);
    });
}

#[test]
fn script_animation_easing_applies_once_and_extrapolates() {
    big_stack(|| {
        let mut v = load(
            r#"<style>.target{outline:4px solid orange;outline-offset:10px}</style>
 <div id=a class=target></div><script>
 setTimeout(()=>{
  const el=document.getElementById("a");
  function easing(y){
    if(y==0)return "steps(1, end)";
    if(y==1)return "steps(1, start)";
    if(y==0.5)return "linear";
    const b=(8*y-1)/6;
    return "cubic-bezier(0, "+b+", 1, "+b+")";
  }
  function run(kfs,at){
    const a=el.animate(kfs,{fill:"forwards",duration:100000,easing:easing(at)});
    a.pause();a.currentTime=50000;
    const v=getComputedStyle(el).outlineOffset;
    a.cancel();
    return v;
  }
  console.log([
    run([{offset:1,outlineOffset:"20px"}],-0.3),
    run([{offset:1,outlineOffset:"20px"}],0.3),
    run([{offset:1,outlineOffset:"20px"}],1.5),
    run([{offset:0,outlineOffset:"-5px"},{offset:1,outlineOffset:"5px"}],-0.3),
    run([{offset:0,outlineOffset:"-5px"},{offset:1,outlineOffset:"5px"}],1.5),
  ].join(","));
 },0);
 </script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        assert_eq!(console(&v.drain_events()), ["7px,13px,25px,-8px,10px"]);
    });
}

#[test]
fn css_animations_start_in_the_script_that_sets_them() {
    big_stack(|| {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view(
            ViewConfig {
                width: 200,
                height: 200,
                scale_factor: 1.0,
            },
            Box::new(AllowAll),
        );
        v.load_html(
            r#"<style>
@keyframes slide{from{left:0px}to{left:100px}}
div{position:relative;width:10px;height:10px}
#t::before{content:'';animation:slide 10s}
#t::after{content:'';animation:slide 10s}
</style>
<div id=a></div><div id=t></div><script>
const a=document.getElementById('a');
a.style.animation='slide 100s linear -50s';
const first=a.getAnimations();
const an=first[0];
console.log([first.length,an.animationName,an.pending,an.currentTime,getComputedStyle(a).left].join('/'));
an.ready.then(()=>console.log('ready/'+an.pending));
a.style.animationDuration='200s';
const again=a.getAnimations()[0];
console.log('same/'+(again===an)+'/'+again.effect.getTiming().duration);

const b=document.createElement('div');
b.style.animation='slide 100s linear -25s';
document.body.appendChild(b);
const bl=b.getAnimations()[0];
console.log('insert/'+b.getAnimations().length+'/'+bl.animationName+'/'+getComputedStyle(b).left);

const c=document.createElement('div');
document.body.appendChild(c);
c.style.animation='later 100s linear -50s';
console.log('before/'+c.getAnimations().length+'/'+getComputedStyle(c).left);
document.styleSheets[0].insertRule('@keyframes later{from{left:0px}to{left:80px}}',0);
const cl=c.getAnimations();
console.log('rule/'+cl.length+'/'+cl[0].animationName+'/'+getComputedStyle(c).left);

a.style.animationName='none';
console.log('none/'+a.getAnimations().length+'/'+an.playState+'/'+getComputedStyle(a).left);
b.style.display='none';
console.log('hidden/'+b.getAnimations().length+'/'+bl.playState+'/'+getComputedStyle(b).left);

const t=document.getElementById('t');
const p=t.getAnimations({subtree:true});
console.log('pseudo/'+t.getAnimations().length+'/'+p.length);
console.log('pseudoeffect/'+p[0].effect.pseudoElement+'/'+p[1].effect.pseudoElement+'/'+(p[0].effect.target===t));
</script>"#,
            Url::parse("https://a.test/").unwrap(),
        );
        let log = console(&v.drain_events());
        let expected = vec![
            "1/slide/true/0/50px",
            "same/true/200000",
            "insert/1/slide/25px",
            "before/0/0px",
            "rule/1/later/40px",
            "none/0/idle/0px",
            "hidden/0/idle/auto",
            "pseudo/0/2",
            "pseudoeffect/::before/::after/true",
            "ready/false",
        ];
        assert_eq!(log, expected);
    });
}

#[test]
fn css_animation_control_from_script_clears_and_pauses_the_style() {
    big_stack(|| {
        let mut v = load(
            r#"<style>
@keyframes m{from{margin-left:0px}to{margin-left:100px}}
</style><div id=a></div><script>
setTimeout(()=>{
  const a=document.getElementById('a');
  a.style.animation='m 100s linear';
  const an=a.getAnimations()[0];
  console.log(an.animationName+'/'+an.pending);
  an.cancel();
  console.log(a.getAnimations().length+'/'+getComputedStyle(a).marginLeft);
  an.currentTime=50000;
  console.log(getComputedStyle(a).marginLeft);
  an.cancel();
  a.style.animationDuration='200s';
  console.log(an.playState+'/'+getComputedStyle(a).marginLeft);

  const b=document.createElement('div');
  document.body.appendChild(b);
  b.style.animation='m 100s linear';
  const bn=b.getAnimations()[0];
  b.style.animationPlayState='paused';
  const bp=b.getAnimations()[0];
  console.log('pause/'+(bp===bn)+'/'+bp.playState+'/'+bn.playState);

  const p=document.createElement('div'), ch=document.createElement('div');
  p.appendChild(ch);
  document.body.appendChild(p);
  ch.style.animation='m 100s linear';
  const ca=ch.getAnimations()[0];
  p.style.display='none';
  console.log('ancestor/'+ch.getAnimations().length+'/'+ca.playState);
},0);
</script>"#,
            true,
        );
        let t = Instant::now();
        v.pump(t);
        v.pump(t + ms(20));
        assert_eq!(
            console(&v.drain_events()),
            [
                "m/true",
                "0/0px",
                "50px",
                "idle/0px",
                "pause/true/paused/paused",
                "ancestor/0/idle",
            ]
        );
    });
}

/// The style flush a script read causes is a style change event (CSS Transitions 1 §3): a style
/// change made just before the read starts a transition there, and the read returns its value.
#[test]
fn transitions_start_at_a_script_style_flush() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}
             .b{position:relative;width:10px;height:10px}
             #a,#c{transition:left 1s linear}
             #b{transition:left 1s linear -500ms}
             </style>
             <div id=a class=b style="left:0px"></div>
             <div id=b class=b style="left:0px"></div>
             <div id=c class=b style="left:0px"></div><script>
             setTimeout(()=>{
               const a=document.getElementById('a');
               console.log('a0/'+getComputedStyle(a).left+'/'+a.getAnimations().length);
               a.style.left='100px';
               console.log('a1/'+a.getAnimations().length+'/'+getComputedStyle(a).left+'/'+a.offsetLeft);
               const b=document.getElementById('b');
               getComputedStyle(b).left;
               b.style.left='100px';
               const bn=b.getAnimations();
               console.log('b1/'+bn.length+'/'+getComputedStyle(b).left+'/'+bn[0].currentTime
                 +'/'+b.offsetLeft);
             },0);
             setTimeout(()=>{
               const c=document.getElementById('c');
               getComputedStyle(c).left;
               c.style.left='100px';
               getComputedStyle(c).left;
             },0);
             setTimeout(()=>{
               const c=document.getElementById('c');
               console.log('c1/'+getComputedStyle(c).left);
               c.style.left='0px';
               console.log('c2/'+getComputedStyle(c).left+'/'+c.getAnimations().length);
             },500);
             setTimeout(()=>{
               const c=document.getElementById('c');
               console.log('c3/'+getComputedStyle(c).left);
             },750);
             </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for at in [0, 500, 750] {
            // Both zero-delay callbacks must run at time zero even when
            // the first style flush uses a whole pump's task budget.
            let (_, messages, errors) = super::script_timers::pump_all(&mut v, t + ms(at));
            assert!(errors.is_empty(), "{errors:?}");
            log.extend(messages);
        }
        assert_eq!(
            log,
            [
                "a0/0px/0",
                "a1/1/0px/0",
                "b1/1/50px/0/50",
                "c1/50px",
                "c2/50px/1",
                "c3/25px",
            ]
        );
    });
}

/// Transitions started by a script during the parse continue in the built page.
#[test]
fn parse_time_transitions_start_at_the_flush_and_continue() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}.b{position:relative;width:10px;height:10px;left:0px}
                #a{background:rgb(255,0,0);transition:left 1s linear, background-color 1s linear}
                #b{transition:left 1s linear -500ms}</style>
             <div id=a class=b></div><div id=b class=b></div><script>
             const el=document.getElementById('a');
             window.r=[];
             window.r.push('before/'+getComputedStyle(el).left);
             el.style.left='100px';
             el.style.background='rgb(0,0,255)';
             const a=el.getAnimations();
             window.r.push('after/'+a.length+'/'+getComputedStyle(el).left
               +'/'+getComputedStyle(el).backgroundColor);
             const mb=document.getElementById('b');
             getComputedStyle(mb).left;
             mb.style.left='100px';
             window.r.push('delay/'+getComputedStyle(mb).left+'/'+mb.getAnimations().length);
             </script>"#,
            true,
        );
        let t = Instant::now();
        assert!(v.evaluate_script(
            "console.log(window.r.join('|')+'|page/'+getComputedStyle(document.getElementById('a')).left+'/'+document.getElementById('a').getAnimations().length+'/d'+getComputedStyle(document.getElementById('b')).left)"
        ));
        assert_eq!(
            console(&v.drain_events()),
            ["before/0px|after/2/0px/rgb(255, 0, 0)|delay/50px/1|page/0px/2/d50px"]
        );
        v.pump(t);
        v.pump(t + ms(500));
        assert!(v.evaluate_script(
            "console.log('mid/'+getComputedStyle(document.getElementById('a')).left+'/'+document.getElementById('a').getAnimations()[0].currentTime+'/d'+getComputedStyle(document.getElementById('b')).left)"
        ));
        assert_eq!(console(&v.drain_events()), ["mid/50px/500/d100px"]);
        // The frame shows the transition value half way through.
        let f = v.render();
        assert!(
            near(px(&f, 55, 5), [128, 0, 128, 255]),
            "{:?}",
            px(&f, 55, 5)
        );
    });
}

/// An element inserted during the parse (removed and inserted again) has no before-change style
/// and starts no transition; `@starting-style` still applies where there is one.
#[test]
fn parse_time_insertions_and_starting_style_at_a_flush() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}#a{position:relative;width:10px;height:10px;transition:left 1s linear;
                left:0px}</style>
             <div id=a></div><script>
             const a=document.getElementById('a');
             let r=[];
             r.push('one/'+getComputedStyle(a).left);
             a.remove();
             document.body.appendChild(a);
             a.style.left='100px';
             r.push('two/'+a.getAnimations().length+'/'+getComputedStyle(a).left);
             const b=document.createElement('div');
             b.style.cssText='position:relative;width:10px;height:10px;left:0px;transition:left 1s linear';
             document.body.appendChild(b);
             r.push('three/'+getComputedStyle(b).left+'/'+b.getAnimations().length);
             b.style.left='100px';
             r.push('four/'+b.getAnimations().length+'/'+getComputedStyle(b).left);
             window.r=r.join('|');
             </script>"#,
            true,
        );
        assert!(v.evaluate_script("console.log(window.r)"));
        assert_eq!(
            console(&v.drain_events()),
            ["one/0px|two/0/100px|three/0px/0|four/1/0px"]
        );

        // `@starting-style` supplies the before-change style of a first flush.
        let mut v = load(
            r#"<style>body{margin:0}#a{position:relative;width:10px;height:10px;left:0px;
                transition:left 1s linear;@starting-style{left:50px}}</style>
             <div id=a></div><script>
             const el=document.getElementById('a');
             window.s=el.getAnimations().length+'/'+getComputedStyle(el).left;
             </script>"#,
            true,
        );
        assert!(v.evaluate_script("console.log(window.s)"));
        assert_eq!(console(&v.drain_events()), ["1/50px"]);
    });
}

/// A script flush on a generated box starts its transition too, and a shown element starts none.
#[test]
fn generated_boxes_and_shown_elements_at_a_script_flush() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}
             #a{position:relative;width:10px;height:10px}
             #a::before{content:'x';position:relative;transition:left 1s linear;left:0px}
             #a.go::before{left:100px}
             #b{position:relative;width:10px;height:10px;left:0px;transition:left 1s linear}
             </style>
             <div id=a></div><div id=b style="display:none"></div><script>
             setTimeout(()=>{
               const a=document.getElementById('a');
               getComputedStyle(a,'::before').left;
               a.className='go';
               console.log('pseudo/'+getComputedStyle(a,'::before').left);
               const b=document.getElementById('b');
               b.style.display='block';
               b.style.left='100px';
               console.log('shown/'+b.getAnimations().length+'/'+getComputedStyle(b).left);
             },0);
             setTimeout(()=>{
               console.log('pseudo-mid/'+getComputedStyle(document.getElementById('a'),'::before').left);
             },500);
             </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for at in [0, 500] {
            v.pump(t + ms(at));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["pseudo/0px", "shown/0/100px", "pseudo-mid/50px"]);
    });
}

/// A transition started by a script style flush queues `transitionrun` and `transitionstart`
/// when it starts (CSS Transitions 1 §6), so a cancel, retarget or removal before the next
/// frame keeps them before its `transitioncancel`, with the active time of a negative delay.
#[test]
fn flush_started_transition_events_come_before_a_flush_cancel() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}#a{position:relative;width:10px;height:10px;
               margin-left:0px;transition:margin-left 10s -5s linear}</style>
             <div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionstart','transitionend','transitioncancel'].forEach(function (t) {
                 a.addEventListener(t, function (e) {
                   console.log(e.type + ' ' + e.propertyName + ' ' + e.elapsedTime);
                 });
               });
               getComputedStyle(a).marginLeft;
               a.style.marginLeft = '100px';
               getComputedStyle(a).marginLeft;
               a.style.transitionProperty = 'none';
               getComputedStyle(a).marginLeft;
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in 0..4u64 {
            v.pump(t0 + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "transitionrun margin-left 5",
                "transitionstart margin-left 5",
                "transitioncancel margin-left 5",
            ]
        );

        // Retargeting in the same task: the old transition's cancel comes before the new
        // transition's run and start.
        let mut v = load(
            r#"<style>body{margin:0}#a{position:relative;width:10px;height:10px;
               left:0px;transition:left 1s linear}</style>
             <div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionstart','transitioncancel'].forEach(function (t) {
                 a.addEventListener(t, function (e) {
                   console.log(e.type + ' ' + e.elapsedTime);
                 });
               });
               getComputedStyle(a).left;
               a.style.left = '100px';
               getComputedStyle(a).left;
               a.style.left = '50px';
               getComputedStyle(a).left;
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in 0..4u64 {
            v.pump(t0 + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "transitionrun 0",
                "transitionstart 0",
                "transitioncancel 0",
                "transitionrun 0",
                "transitionstart 0",
            ]
        );
    });
}

/// `transitioncancel` reports the active time when the transition leaves `transition-property`,
/// the element is removed, or the element gets `display: none`, also without a frame time.
#[test]
fn flush_cancel_events_report_the_active_time() {
    big_stack(|| {
        for (mode, action) in [
            (
                "property",
                "a.style.transitionProperty = 'none'; getComputedStyle(a).marginLeft;",
            ),
            ("removal", "a.remove();"),
            (
                "display",
                "a.style.display = 'none'; getComputedStyle(a).marginLeft;",
            ),
        ] {
            let mut v = load(
                &format!(
                    r#"<style>body{{margin:0}}#a{{position:relative;width:10px;height:10px;
                       margin-left:0px;transition:margin-left 10s -5s linear}}</style>
                     <div id=a></div><script>
                     setTimeout(function () {{
                       var a = document.getElementById('a');
                       ['transitionrun','transitionstart','transitioncancel'].forEach(function (t) {{
                         a.addEventListener(t, function (e) {{
                           console.log(e.type + ' ' + e.elapsedTime);
                         }});
                       }});
                       getComputedStyle(a).marginLeft;
                       a.style.marginLeft = '100px';
                       getComputedStyle(a).marginLeft;
                       {action}
                     }}, 0);
                     </script>"#
                ),
                true,
            );
            let t0 = Instant::now();
            let mut log = Vec::new();
            for i in 0..5u64 {
                v.pump(t0 + ms(i * 16));
                log.extend(console(&v.drain_events()));
            }
            assert_eq!(
                log,
                ["transitionrun 5", "transitionstart 5", "transitioncancel 5",],
                "{mode}"
            );
        }
    });
}

/// A flushed transition controlled through Web Animations queues its events at the control
/// change (Web Animations 1 §5.5): a paused seek into the active phase starts it, and
/// `finish()` runs, starts and ends it with the boundaries' elapsed times.
#[test]
fn paused_and_finished_flush_transitions_fire_their_events() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}#a{width:10px;height:10px;margin-left:0px;
               transition:margin-left 100s 100s linear}</style><div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionstart','transitionend'].forEach(function (t) {
                 a.addEventListener(t, function (e) {
                   console.log(e.type + ' ' + e.elapsedTime);
                 });
               });
               getComputedStyle(a).marginLeft;
               a.style.marginLeft = '100px';
               var tr = a.getAnimations()[0];
               tr.currentTime = 100000;
               tr.pause();
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in 0..4u64 {
            v.pump(t0 + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["transitionrun 0", "transitionstart 0"]);

        let mut v = load(
            r#"<style>body{margin:0}#a{width:10px;height:10px;margin-left:0px;
               transition:margin-left 100s 100s linear}</style><div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionstart','transitionend'].forEach(function (t) {
                 a.addEventListener(t, function (e) {
                   console.log(e.type + ' ' + e.elapsedTime);
                 });
               });
               getComputedStyle(a).marginLeft;
               a.style.marginLeft = '100px';
               var tr = a.getAnimations()[0];
               tr.finish();
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in 0..4u64 {
            v.pump(t0 + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            ["transitionrun 0", "transitionstart 0", "transitionend 100"]
        );
    });
}

/// `transition: all` and the transition shorthands fire one event per longhand, and a repeated
/// `transition-property` list uses its last match (CSS Transitions 1 §2.1, §6).
#[test]
fn transition_all_and_repeated_lists_fire_one_event_per_longhand() {
    big_stack(|| {
        let mut v = load(
            r#"<style>#a{transition: all 125ms linear;padding:1px}</style>
             <div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionstart','transitionend'].forEach(function (t) {
                 a.addEventListener(t, function (e) {
                   console.log(e.type + ' ' + e.propertyName + ' ' + e.elapsedTime);
                 });
               });
               getComputedStyle(a).paddingLeft;
               a.style.padding = '10px';
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in [0, 16, 150] {
            v.pump(t0 + ms(i));
            log.extend(console(&v.drain_events()));
        }
        let mut ends: Vec<String> = log
            .into_iter()
            .filter(|l| l.starts_with("transitionend "))
            .collect();
        ends.sort();
        assert_eq!(
            ends,
            [
                "transitionend padding-bottom 0.125",
                "transitionend padding-left 0.125",
                "transitionend padding-right 0.125",
                "transitionend padding-top 0.125",
            ]
        );

        let mut v = load(
            r#"<style>#a{transition: padding-left 125ms, padding-left 250ms;
               padding-left:1px}</style><div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionend'].forEach(function (t) {
                 a.addEventListener(t, function (e) {
                   console.log(e.type + ' ' + e.propertyName + ' ' + e.elapsedTime);
                 });
               });
               getComputedStyle(a).paddingLeft;
               a.style.paddingLeft = '10px';
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in [0, 16, 150, 250] {
            v.pump(t0 + ms(i));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "transitionrun padding-left 0",
                "transitionend padding-left 0.25",
            ]
        );
    });
}

/// Clearing a transition's timeline cancels it at the flush, and a paused negative-delay
/// transition reports its active time when a flush cancels or hides it.
#[test]
fn cancelling_a_flush_transition_clears_its_timeline_or_hides_it() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}#a{width:10px;height:10px;margin-left:0px;
               transition:margin-left 100s 100s linear}</style><div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionstart','transitionend','transitioncancel'].forEach(function (t) {
                 a.addEventListener(t, function (e) { console.log(t + ' ' + e.elapsedTime); });
               });
               getComputedStyle(a).marginLeft;
               a.style.marginLeft = '100px';
               var tr = a.getAnimations()[0];
               setTimeout(function () { tr.timeline = null; }, 32);
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in 0..6u64 {
            v.pump(t0 + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(log, ["transitionrun 0", "transitioncancel 0"]);

        let mut v = load(
            r#"<style>body{margin:0}#a{width:10px;height:10px;margin-left:0px;
               transition:margin-left 100s -50s linear}</style><div id=a></div><script>
             setTimeout(function () {
               var a = document.getElementById('a');
               ['transitionrun','transitionstart','transitionend','transitioncancel'].forEach(function (t) {
                 a.addEventListener(t, function (e) { console.log(t + ' ' + e.elapsedTime); });
               });
               getComputedStyle(a).marginLeft;
               a.style.marginLeft = '100px';
               var tr = a.getAnimations()[0];
               tr.pause();
               setTimeout(function () {
                 a.style.display = 'none';
                 getComputedStyle(a).marginLeft;
               }, 50);
             }, 0);
             </script>"#,
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        for i in 0..8u64 {
            v.pump(t0 + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "transitionrun 50",
                "transitionstart 50",
                "transitioncancel 50",
            ]
        );
    });
}

#[test]
fn registered_custom_property_transitions_use_named_and_all_lists() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}
            @property --Size { syntax:'<length>'; initial-value:20px; inherits:true }
            #a{width:var(--Size);height:10px;background:red}
            #b{height:10px;background:red}
            </style><div id=a></div><div id=b></div><script>
            setTimeout(function () {
              var a = document.getElementById('a'), b = document.getElementById('b');
              a.addEventListener('transitionrun', function (e) { console.log('run/' + e.propertyName); });
              console.log('a0/' + getComputedStyle(a).getPropertyValue('--Size').trim()
                + '/' + a.getAnimations().length);
              a.style.transition = '--Size 1s -500ms linear';
              a.style.setProperty('--Size', '120px');
              var an = a.getAnimations();
              console.log('a1/' + an.length + '/' + (an[0] instanceof CSSTransition)
                + '/' + an[0].transitionProperty
                + '/' + getComputedStyle(a).getPropertyValue('--Size').trim()
                + '/' + getComputedStyle(a).width);
              an[0].pause();
              console.log('a2/' + getComputedStyle(a).getPropertyValue('--Size').trim());
              getComputedStyle(b).getPropertyValue('--Size');
              b.style.transition = 'all 1s -500ms linear';
              b.style.setProperty('--Size', '120px');
              var bn = b.getAnimations();
              console.log('b1/' + bn.length + '/' + bn[0].transitionProperty
                + '/' + getComputedStyle(b).getPropertyValue('--Size').trim());
            }, 0);
            </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for i in 0..3u64 {
            v.pump(t + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "a0/20px/0",
                "a1/1/true/--Size/70px/70px",
                "a2/70px",
                "b1/1/--Size/70px",
                "run/--Size",
            ]
        );
    });
}

#[test]
fn unregistered_custom_properties_transition_discretely_with_allow_discrete() {
    big_stack(|| {
        let mut v = load(
            r#"<style>body{margin:0}
            #u{height:10px;transition:--foo 1s linear;--foo:bar}
            #d{height:10px;transition:--foo 10s step-end;transition-behavior:allow-discrete;--foo:bar}
            #e{height:10px;--foo:bar}
            #all{height:10px;transition:all 1s allow-discrete;--only:one}
            </style><div id=u></div><div id=d></div><div id=e></div><div id=all></div><script>
            setTimeout(function () {
              var u = document.getElementById('u'), d = document.getElementById('d');
              console.log('u0/' + getComputedStyle(u).getPropertyValue('--foo').trim());
              u.style.setProperty('--foo', 'baz');
              console.log('u1/' + u.getAnimations().length + '/'
                + getComputedStyle(u).getPropertyValue('--foo').trim());
              console.log('d0/' + getComputedStyle(d).getPropertyValue('--foo').trim());
              d.style.setProperty('--foo', 'baz');
              var dn = d.getAnimations();
              console.log('d1/' + dn.length + '/' + dn[0].transitionProperty);
              var kf = dn[0].effect.getKeyframes();
              console.log('k/' + kf.length + '/' + kf[0]['--foo'].trim() + '/'
                + kf[1]['--foo'].trim());
              console.log('d2/' + getComputedStyle(d).getPropertyValue('--foo').trim());
              dn[0].finish();
              console.log('f/' + getComputedStyle(d).getPropertyValue('--foo').trim()
                + '/' + d.getAnimations().length);
              var e = document.getElementById('e');
              getComputedStyle(e).getPropertyValue('--foo');
              e.style.transition = '--foo 10s allow-discrete';
              e.style.setProperty('--foo', 'baz');
              var en = e.getAnimations();
              console.log('e/' + en.length + '/' + en[0].transitionProperty + '/'
                + getComputedStyle(e).getPropertyValue('--foo').trim());
              var all = document.getElementById('all');
              getComputedStyle(all).getPropertyValue('--only');
              all.style.setProperty('--only', 'two');
              var al = all.getAnimations();
              console.log('all/' + al.length + '/' + al[0].transitionProperty + '/'
                + getComputedStyle(all).getPropertyValue('--only').trim());
            }, 0);
            </script>"#,
            true,
        );
        let t = Instant::now();
        let mut log = Vec::new();
        for i in 0..3u64 {
            v.pump(t + ms(i * 16));
            log.extend(console(&v.drain_events()));
        }
        assert_eq!(
            log,
            [
                "u0/bar",
                "u1/0/baz",
                "d0/bar",
                "d1/1/--foo",
                "k/2/bar/baz",
                "d2/bar",
                "f/baz/0",
                "e/1/--foo/bar",
                "all/1/--only/one",
            ]
        );
    });
}

#[test]
fn a_custom_property_transition_overrides_important_and_its_var_uses_follow() {
    let mut v = load(
        r#"<style>body{margin:0}
        @property --w { syntax:'<length>'; inherits:true; initial-value:10px }
        #p{width:var(--w);height:20px;background:red;transition:--w 1s linear;--w:10px}
        #p.hot{--w:100px!important}
        #c{width:var(--w);height:10px;background:blue}
        </style><div id=p><div id=c></div></div>"#,
        false,
    );
    let t = Instant::now();
    v.pump(t);
    v.mutate(|d| {
        let el = d.element_by_id("p").unwrap();
        assert!(d.set_attribute(el, "class", "hot"));
    });
    v.pump(t);
    v.pump(t + ms(500));
    let f = v.render();
    // Half way from 10px to 100px: both the element that transitions --w and its child that
    // uses var(--w) are 55px wide; the !important declaration does not jump over the transition.
    assert!(near(px(&f, 50, 15), [255, 0, 0, 255]));
    assert!(!near(px(&f, 60, 15), [255, 0, 0, 255]));
    assert!(near(px(&f, 50, 5), [0, 0, 255, 255]));
    assert!(!near(px(&f, 60, 5), [0, 0, 255, 255]));
    v.pump(t + ms(1000));
    let f = v.render();
    assert!(
        near(px(&f, 95, 15), [255, 0, 0, 255]),
        "{:?} {:?} {:?} {:?}",
        px(&f, 50, 15),
        px(&f, 90, 15),
        px(&f, 95, 15),
        px(&f, 95, 5)
    );
    assert!(near(px(&f, 95, 5), [0, 0, 255, 255]));
}
