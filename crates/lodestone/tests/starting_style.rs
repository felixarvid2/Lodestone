//! `@starting-style` (CSS Transitions 2 §3.3) through the transition machinery: an element or
//! generated box without a before-change style (inserted, shown, or present at the document's
//! first style) transitions from its starting style. Driven through `View::pump(now)` with
//! explicit instants. Script tests run on a thread with a 256 MiB stack.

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

fn console(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const PURPLE: [u8; 4] = [128, 0, 128, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

/// Asserts the pixel at (10, 10) after pumps at 0 (the style change), 500 and 1000 ms: red,
/// purple, blue, and no frame wanted at the end.
fn red_to_blue(v: &mut View, t0: Instant) {
    let status = v.pump(t0);
    assert!(status.next_wakeup.is_some(), "a frame is wanted");
    assert!(
        near(px(&v.render(), 10, 10), RED),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), PURPLE),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), BLUE));
    assert_eq!(status.next_wakeup, None, "finished: no more frames");
}

/// A page whose `.f` boxes are blue, transition their background, and start red.
const FADE: &str = "<style>body{margin:0}.f{height:50px;background:rgb(0,0,255);\
                    transition:background-color 1s linear}\
                    @starting-style{.f{background:rgb(255,0,0)}}</style>";

#[test]
fn an_inserted_element_transitions_from_its_starting_style() {
    let mut v = load(&format!("{FADE}<div id=host></div>"), false);
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "nothing to transition yet");
    v.mutate(|d| {
        let host = d.element_by_id("host").unwrap();
        let div = d.create_element("div");
        d.set_attribute(div, "class", "f");
        assert!(d.append_child(host, div));
    });
    red_to_blue(&mut v, t0);
}

#[test]
fn an_inserted_element_without_a_starting_rule_does_not_transition() {
    let mut v = load(
        "<style>body{margin:0}.g{height:50px;background:rgb(0,0,255);\
         transition:background-color 1s linear}\
         @starting-style{.f{background:rgb(255,0,0)}}</style><div id=host></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let host = d.element_by_id("host").unwrap();
        let div = d.create_element("div");
        d.set_attribute(div, "class", "g");
        assert!(d.append_child(host, div));
    });
    assert_eq!(v.pump(t0).next_wakeup, None);
    assert!(near(px(&v.render(), 10, 10), BLUE));
}

#[test]
fn elements_present_at_the_first_style_transition_from_their_starting_style() {
    // CSS Transitions 2 §3.3: the previous style change event did not establish a
    // before-change style for them (there was none), so the starting style is used; the
    // spec's example transitions an `h1` "when it is initially rendered".
    let mut v = load(&format!("{FADE}<div class=f></div>"), false);
    // The load ran the rendering update the transitions need: nothing waits, and the layout
    // and display list are those of the start values.
    v.debug_check_incremental_layout().unwrap();
    // The first frame already shows the starting value (no flash of the final one).
    assert!(
        near(px(&v.render(), 10, 10), RED),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    red_to_blue(&mut v, Instant::now());
}

#[test]
fn a_restyled_element_transitions_from_its_old_style_not_the_starting_one() {
    let mut v = load(
        "<style>body{margin:0}.f{height:50px;background:rgb(255,0,0);\
         transition:background-color 1s linear}.f.x{background:rgb(0,0,255)}\
         @starting-style{.f{background:rgb(0,255,0)}}</style><div id=a class=f></div>",
        false,
    );
    let t0 = Instant::now();
    // The first style's own transition (green to red) runs to its end.
    v.pump(t0);
    v.pump(t0 + ms(1000));
    assert_eq!(v.pump(t0 + ms(1100)).next_wakeup, None);
    assert!(near(px(&v.render(), 10, 10), RED));
    v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        d.set_attribute(a, "class", "f x");
    });
    red_to_blue(&mut v, t0 + ms(2000));
}

#[test]
fn nested_starting_style_applies_to_the_parent_selector() {
    let mut v = load(
        "<style>body{margin:0}.f{height:50px;background:rgb(0,0,255);\
         transition:background-color 1s linear;\
         @starting-style{background:rgb(255,0,0)}}</style>\
         <div id=host></div>",
        false,
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let host = d.element_by_id("host").unwrap();
        let div = d.create_element("div");
        d.set_attribute(div, "class", "f");
        assert!(d.append_child(host, div));
    });
    red_to_blue(&mut v, t0);
}

#[test]
fn starting_style_inside_media_and_layer_blocks() {
    // The rules cascade with the others: layer `l` comes after layer `a`.
    for css in [
        "@media (min-width:100px){@starting-style{.f{background:rgb(255,0,0)}}}",
        "@starting-style{@layer l{.f{background:rgb(255,0,0)}}}",
    ] {
        let mut v = load(
            &format!(
                "<style>body{{margin:0}}@layer a{{.f{{height:50px;background:rgb(0,0,255);\
                 transition:background-color 1s linear}}}}{css}</style><div class=f></div>"
            ),
            false,
        );
        red_to_blue(&mut v, Instant::now());
    }
    // A media query that does not apply: no starting style.
    let mut v = load(
        "<style>body{margin:0}.f{height:50px;background:rgb(0,0,255);\
         transition:background-color 1s linear}\
         @media (min-width:1000px){@starting-style{.f{background:rgb(255,0,0)}}}</style>\
         <div class=f></div>",
        false,
    );
    assert_eq!(v.pump(Instant::now()).next_wakeup, None);
    assert!(near(px(&v.render(), 10, 10), BLUE));
    // A layered `@starting-style` rule loses to an unlayered rule: rules inside it "do not
    // necessarily win over those outside".
    let mut v = load(
        "<style>body{margin:0}.f{height:50px;background:rgb(0,0,255);\
         transition:background-color 1s linear}\
         @starting-style{@layer l{.f{background:rgb(255,0,0)}}}</style><div class=f></div>",
        false,
    );
    assert_eq!(v.pump(Instant::now()).next_wakeup, None);
    assert!(near(px(&v.render(), 10, 10), BLUE));
}

#[test]
fn starting_style_does_not_apply_to_the_after_change_style() {
    // An unlayered `@starting-style` rule wins over the plain rule in the cascade of the
    // starting style, but never shows once the transition ends.
    let mut v = load(&format!("{FADE}<div class=f></div>"), false);
    let t0 = Instant::now();
    v.pump(t0);
    v.pump(t0 + ms(2000));
    assert!(near(px(&v.render(), 10, 10), BLUE));
}

/// A box shown with `display` from `none`, fading its opacity in (the spec's `#target`
/// example), with or without a `display` transition.
fn shown(display_transition: bool) {
    let transition = if display_transition {
        "transition:opacity 1s linear,display 1s allow-discrete"
    } else {
        "transition:opacity 1s linear"
    };
    let mut v = load(
        &format!(
            "<style>body{{margin:0}}#t{{height:50px;background:rgb(0,0,255);{transition};\
             opacity:1;@starting-style{{opacity:0}}}}#t.hidden{{display:none;opacity:0}}\
             </style><div id=t class=hidden></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "hidden: nothing runs");
    assert!(near(px(&v.render(), 10, 10), WHITE));
    v.mutate(|d| {
        let t = d.element_by_id("t").unwrap();
        d.set_attribute(t, "class", "");
    });
    let status = v.pump(t0);
    assert!(status.next_wakeup.is_some(), "the fade-in runs");
    assert!(near(px(&v.render(), 10, 10), WHITE), "starts transparent");
    v.pump(t0 + ms(500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 128, 255, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t0 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), BLUE));
    assert_eq!(status.next_wakeup, None);
    if !display_transition {
        return;
    }
    // Hidden again: it fades out while still rendered (the hiding direction), then shown
    // half way: the fade-out reverses from where it got, not from the starting style.
    v.mutate(|d| {
        let t = d.element_by_id("t").unwrap();
        d.set_attribute(t, "class", "hidden");
    });
    v.pump(t0 + ms(2000));
    v.pump(t0 + ms(2500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 128, 255, 255]),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.mutate(|d| {
        let t = d.element_by_id("t").unwrap();
        d.set_attribute(t, "class", "");
    });
    v.pump(t0 + ms(2500));
    assert!(
        near(px(&v.render(), 10, 10), [128, 128, 255, 255]),
        "reverses from half way: {:?}",
        px(&v.render(), 10, 10)
    );
    // Shortened to half the duration (the reversing shortening factor).
    let status = v.pump(t0 + ms(3000));
    assert!(near(px(&v.render(), 10, 10), BLUE));
    assert_eq!(status.next_wakeup, None);
}

#[test]
fn an_element_shown_from_display_none_fades_in_from_its_starting_style() {
    shown(false);
}

#[test]
fn display_with_allow_discrete_fades_in_and_out() {
    shown(true);
}

#[test]
fn a_newly_generated_before_box_transitions_from_its_starting_style() {
    let mut v = load(
        "<style>body{margin:0}\
         #a.x::before{content:'';display:block;height:50px;background:rgb(0,0,255);\
         transition:background-color 1s linear}\
         @starting-style{#a.x::before{background:rgb(255,0,0)}}</style><div id=a></div>",
        false,
    );
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "no box yet");
    v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        d.set_attribute(a, "class", "x");
    });
    red_to_blue(&mut v, t0);
}

#[test]
fn a_frame_document_uses_starting_styles_at_load_and_on_insertion() {
    big_stack(|| {
        let mut v = load(
            "<body style='margin:0'><iframe id=f style='width:100px;height:120px;border:0;\
             display:block' srcdoc=\"<style>body{margin:0}.f{height:50px;\
             background:rgb(0,0,255);transition:background-color 1s linear}\
             @starting-style{.f{background:rgb(255,0,0)}}</style><div class=f></div>\
             <script>setTimeout(function () {\
               var d = document.createElement('div'); d.className = 'f';\
               d.addEventListener('transitionrun', function () { console.log('runs'); });\
               document.body.appendChild(d);\
             }, 600);</script>\"></iframe>",
            true,
        );
        let t0 = Instant::now();
        let mut log = Vec::new();
        v.pump(t0);
        log.extend(console(&v.drain_events()));
        assert!(
            near(px(&v.render(), 10, 10), RED),
            "{:?}",
            px(&v.render(), 10, 10)
        );
        v.pump(t0 + ms(500));
        assert!(
            near(px(&v.render(), 10, 10), PURPLE),
            "{:?}",
            px(&v.render(), 10, 10)
        );
        // The inserted box (at y 50) starts red once the timer ran.
        let mut seen_red = false;
        for t in [600, 616, 632, 700] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
            seen_red |= near(px(&v.render(), 10, 60), RED);
        }
        assert!(seen_red, "{:?}", px(&v.render(), 10, 60));
        for t in [1000, 1700, 1800, 1900] {
            v.pump(t0 + ms(t));
            log.extend(console(&v.drain_events()));
        }
        assert!(near(px(&v.render(), 10, 10), BLUE));
        assert!(near(px(&v.render(), 10, 60), BLUE));
        assert_eq!(log, ["runs"]);
    });
}

#[test]
fn css_starting_style_rule_in_the_cssom() {
    big_stack(|| {
        let mut v = load(
            "<style>@starting-style { .a { opacity: 0 } }</style><script>\
             setTimeout(function () {\
             var r = document.styleSheets[0].cssRules[0];\
             console.log(r instanceof CSSStartingStyleRule, r instanceof CSSGroupingRule,\
               r.cssRules.length, r.cssRules[0].selectorText);\
             r.insertRule('.b { opacity: 0 }', 1);\
             console.log(r.cssRules.length, typeof CSSStartingStyleRule);\
             }, 0);</script>",
            true,
        );
        v.pump(Instant::now());
        let log = console(&v.drain_events());
        assert_eq!(log, ["true true 1 .a", "2 function"]);
    });
}

#[test]
fn content_visibility_with_allow_discrete_keeps_the_contents_until_the_end() {
    for allow in [true, false] {
        let behaviour = if allow { " allow-discrete" } else { "" };
        let mut v = load(
            &format!(
                "<style>body{{margin:0}}#a{{height:50px;transition:content-visibility 1s{behaviour}}}\
                 #a.h{{content-visibility:hidden}}</style><div id=a><div style='height:50px;\
                 background:rgb(0,0,255)'></div></div>"
            ),
            false,
        );
        let t0 = Instant::now();
        assert_eq!(v.pump(t0).next_wakeup, None);
        assert!(near(px(&v.render(), 10, 10), BLUE));
        v.mutate(|d| {
            let a = d.element_by_id("a").unwrap();
            d.set_attribute(a, "class", "h");
        });
        let status = v.pump(t0);
        if !allow {
            assert_eq!(status.next_wakeup, None);
            assert!(near(px(&v.render(), 10, 10), WHITE), "hidden at once");
            continue;
        }
        assert!(status.next_wakeup.is_some());
        v.pump(t0 + ms(900));
        assert!(near(px(&v.render(), 10, 10), BLUE), "still shown");
        let status = v.pump(t0 + ms(1000));
        assert!(near(px(&v.render(), 10, 10), WHITE), "hidden at the end");
        assert_eq!(status.next_wakeup, None);
        // Back to `visible`: shown as soon as its transition has progressed (at progress 0
        // the value is still the start one).
        v.mutate(|d| {
            let a = d.element_by_id("a").unwrap();
            d.set_attribute(a, "class", "");
        });
        assert!(v.pump(t0 + ms(1100)).next_wakeup.is_some());
        v.pump(t0 + ms(1116));
        assert!(near(px(&v.render(), 10, 10), BLUE), "shown");
        v.pump(t0 + ms(2100));
        assert!(near(px(&v.render(), 10, 10), BLUE));
    }
}

#[test]
fn an_element_under_a_hidden_parent_does_not_start_from_its_starting_style() {
    let mut v = load(
        &format!("{FADE}<div id=p style='display:none'><div class=f></div></div>"),
        false,
    );
    assert_eq!(
        v.pump(Instant::now()).next_wakeup,
        None,
        "nothing animates unseen"
    );
}

#[test]
fn a_navigation_to_a_page_with_starting_styles_reports_the_new_url_first() {
    let mut v = load("<p>first page</p>", false);
    v.load_html(
        &format!("{FADE}<div class=f></div>"),
        Url::parse("https://b.test/").unwrap(),
    );
    let events = v.drain_events();
    let first = events
        .iter()
        .find(|e| !matches!(e, ViewEvent::NavigationStarted { .. }));
    assert!(
        matches!(first, Some(ViewEvent::UrlChanged { url, .. }) if url.as_str() == "https://b.test/"),
        "{events:?}"
    );
    v.debug_check_incremental_layout().unwrap();
    red_to_blue(&mut v, Instant::now());
}

/// Shows `#p` (`display: none` through its class) and returns the pump time.
fn show(v: &mut View, id: &str) -> Instant {
    let t0 = Instant::now();
    assert_eq!(v.pump(t0).next_wakeup, None, "hidden: nothing runs");
    let id = id.to_owned();
    v.mutate(move |d| {
        let p = d.element_by_id(&id).unwrap();
        d.set_attribute(p, "class", "");
    });
    t0
}

/// Asserts the pixels at (10, y) for each `y` after pumps at 0, 500 and 1000 ms from `t0`: red,
/// purple, blue, and no frame wanted at the end.
fn fades_at(v: &mut View, t0: Instant, ys: &[u32]) {
    for (t, want) in [(0, RED), (500, PURPLE), (1000, BLUE)] {
        let status = v.pump(t0 + ms(t));
        let frame = v.render();
        for &y in ys {
            assert!(
                near(px(&frame, 10, y), want),
                "at {t} ms, y {y}: {:?}",
                px(&frame, 10, y)
            );
        }
        assert_eq!(status.next_wakeup.is_none(), t == 1000, "at {t} ms");
    }
}

#[test]
fn the_descendants_of_an_element_shown_from_display_none_fade_in() {
    // CSS Transitions 2 §3.3: they had no style while their ancestor was `display: none`, so
    // they have no before-change style. A child (restyled because its parent changed) and a
    // grandchild behind a wrapper that does not change.
    let mut v = load(
        &format!(
            "{FADE}<style>.h{{display:none}}</style><div id=p class=h><div class=f></div>\
             <div><div class=f></div></div></div>"
        ),
        false,
    );
    let t0 = show(&mut v, "p");
    fades_at(&mut v, t0, &[10, 60]);
}

#[test]
fn the_descendants_of_an_element_that_an_animation_shows_fade_in() {
    let mut v = load(
        &format!(
            "{FADE}<style>@keyframes reveal{{from{{display:none}}to{{display:block}}}}\
             #p{{animation:reveal 100ms 1s linear backwards}}</style>\
             <div id=p><div class=f></div></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    for (t, want) in [
        (0, WHITE),
        (500, WHITE),
        (1010, RED),
        (1510, PURPLE),
        (2010, BLUE),
    ] {
        v.pump(t0 + ms(t));
        let got = px(&v.render(), 10, 10);
        assert!(near(got, want), "at {t} ms: {got:?}");
    }
}

#[test]
fn a_display_none_subtree_inside_a_shown_element_stays_put() {
    let mut v = load(
        &format!(
            "{FADE}<style>.h{{display:none}}</style><div id=p class=h><div class=f></div>\
             <div id=q class=h><div class=f></div></div></div>"
        ),
        false,
    );
    let t0 = show(&mut v, "p");
    // Only the first box fades in; the one under `#q` does not start (nothing runs at the end).
    fades_at(&mut v, t0, &[10]);
    assert!(near(px(&v.render(), 10, 60), WHITE));
    // Shown in its turn, it fades in.
    let t1 = t0 + ms(2000);
    v.mutate(|d| {
        let q = d.element_by_id("q").unwrap();
        d.set_attribute(q, "class", "");
    });
    fades_at(&mut v, t1, &[60]);
    assert!(near(px(&v.render(), 10, 10), BLUE));
}

#[test]
fn a_before_box_of_a_descendant_fades_in_when_its_ancestor_is_shown() {
    let mut v = load(
        "<style>body{margin:0}.h{display:none}\
         .b::before{content:'';display:block;height:50px;background:rgb(0,0,255);\
         transition:background-color 1s linear}\
         @starting-style{.b::before{background:rgb(255,0,0)}}</style>\
         <div id=p class=h><div><div class=b></div></div></div>",
        false,
    );
    let t0 = show(&mut v, "p");
    fades_at(&mut v, t0, &[10]);
}

#[test]
fn descendants_of_an_element_hiding_with_allow_discrete_do_not_restart_when_shown_again() {
    // While `#p` hides with a `display` transition it is still rendered: shown again half way,
    // its descendants had a style all along and do not start from their starting styles.
    let mut v = load(
        &format!(
            "{FADE}<style>#p{{transition:display 1s allow-discrete}}.h{{display:none}}</style>\
             <div id=p><div><div class=f></div></div></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    // The first style fades the box in.
    fades_at(&mut v, t0, &[10]);
    v.mutate(|d| {
        let p = d.element_by_id("p").unwrap();
        d.set_attribute(p, "class", "h");
    });
    v.pump(t0 + ms(2000));
    v.pump(t0 + ms(2500));
    assert!(near(px(&v.render(), 10, 10), BLUE), "still rendered");
    v.mutate(|d| {
        let p = d.element_by_id("p").unwrap();
        d.set_attribute(p, "class", "");
    });
    v.pump(t0 + ms(2500));
    assert!(
        near(px(&v.render(), 10, 10), BLUE),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t0 + ms(2600));
    assert!(near(px(&v.render(), 10, 10), BLUE));
}

#[test]
fn a_frame_documents_descendants_fade_in_when_their_ancestor_is_shown() {
    big_stack(|| {
        let mut v = load(
            "<body style='margin:0'><iframe id=f style='width:100px;height:120px;border:0;\
             display:block' srcdoc=\"<style>body{margin:0}.h{display:none}.f{height:50px;\
             background:rgb(0,0,255);transition:background-color 1s linear}\
             @starting-style{.f{background:rgb(255,0,0)}}</style>\
             <div id=p class=h><div><div class=f></div></div></div>\
             <script>setTimeout(function () {\
               document.getElementById('p').className = '';\
             }, 600);</script>\"></iframe>",
            true,
        );
        let t0 = Instant::now();
        v.pump(t0);
        assert!(near(px(&v.render(), 10, 10), WHITE));
        let mut seen_red = false;
        for t in [600, 616, 632, 700] {
            v.pump(t0 + ms(t));
            seen_red |= near(px(&v.render(), 10, 10), RED);
        }
        assert!(seen_red, "{:?}", px(&v.render(), 10, 10));
        for t in [1000, 1700, 1800, 1900] {
            v.pump(t0 + ms(t));
        }
        assert!(near(px(&v.render(), 10, 10), BLUE));
    });
}

#[test]
fn an_element_hiding_with_allow_discrete_keeps_its_descendants_when_something_else_changes() {
    // While `#p` hides, an unrelated change restyles only `#o`: `#p` is not taken for shown
    // from `display: none` (its `display` transition keeps running, and `.f` does not restart).
    let mut v = load(
        &format!(
            "{FADE}<style>#p{{transition:display 1s allow-discrete}}.h{{display:none}}</style>\
             <div id=p><div><div class=f></div></div></div><div id=o></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    fades_at(&mut v, t0, &[10]);
    v.mutate(|d| {
        let p = d.element_by_id("p").unwrap();
        d.set_attribute(p, "class", "h");
    });
    let t1 = t0 + ms(2000);
    v.pump(t1);
    v.mutate(|d| {
        let o = d.element_by_id("o").unwrap();
        d.set_attribute(o, "style", "height:1px");
    });
    v.pump(t1);
    assert!(
        near(px(&v.render(), 10, 10), BLUE),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    v.pump(t1 + ms(100));
    assert!(
        near(px(&v.render(), 10, 10), BLUE),
        "{:?}",
        px(&v.render(), 10, 10)
    );
    let status = v.pump(t1 + ms(1000));
    assert!(near(px(&v.render(), 10, 10), WHITE), "hidden at the end");
    assert_eq!(status.next_wakeup, None);
}

#[test]
fn a_descendant_without_a_starting_rule_does_not_transition_when_its_ancestor_is_shown() {
    // Shown and changed in the same update: it had no before-change style, and no starting
    // rule matches it, so it takes its new value at once.
    let mut v = load(
        "<style>body{margin:0}.h{display:none}.g{height:50px;background:rgb(255,0,0);\
         transition:background-color 1s linear}.g.x{background:rgb(0,0,255)}\
         @starting-style{.f{opacity:0}}</style>\
         <div id=p class=h><div><div id=g class=g></div></div></div>",
        false,
    );
    let t0 = show(&mut v, "p");
    v.mutate(|d| {
        let g = d.element_by_id("g").unwrap();
        d.set_attribute(g, "class", "g x");
    });
    assert_eq!(v.pump(t0).next_wakeup, None);
    assert!(near(px(&v.render(), 10, 10), BLUE));
}

/// Hides `#p` with a `display` transition, then shows it again in the same frame, in an update
/// that `full` makes a full restyle: `#p` was rendered all along, so neither it nor its
/// descendants are taken for shown from `display: none` (the box inside does not restart from
/// its starting style). The animated restyle that started the hide noted a `display: none`
/// before-change style for `#p` that was never rendered.
fn reversed_hide(full: impl FnOnce(&mut View)) {
    let mut v = load(
        &format!(
            "{FADE}<style>#p{{transition:display 1s allow-discrete}}.h{{display:none}}</style>\
             <style id=s></style><div id=p><div class=f></div></div>"
        ),
        false,
    );
    let t0 = Instant::now();
    fades_at(&mut v, t0, &[10]);
    let t1 = t0 + ms(2000);
    v.mutate(|d| {
        let p = d.element_by_id("p").unwrap();
        d.set_attribute(p, "class", "h");
    });
    v.pump(t1);
    assert!(
        near(px(&v.render(), 10, 10), BLUE),
        "hiding, still rendered"
    );
    v.mutate(|d| {
        let p = d.element_by_id("p").unwrap();
        d.set_attribute(p, "class", "");
    });
    full(&mut v);
    for t in [0, 100, 600] {
        v.pump(t1 + ms(t));
        assert!(
            near(px(&v.render(), 10, 10), BLUE),
            "at {t} ms: {:?}",
            px(&v.render(), 10, 10)
        );
    }
}

#[test]
fn a_hide_reversed_by_a_sheet_change_reverses() {
    reversed_hide(|v| {
        v.mutate(|d| {
            let style = d.element_by_id("s").unwrap();
            let text = d.create_text(".unused{color:red}");
            assert!(d.append_child(style, text));
        });
    });
}

#[test]
fn a_hide_reversed_with_a_resize_reverses() {
    reversed_hide(|v| {
        v.resize(ViewConfig {
            width: 180,
            height: 200,
            scale_factor: 1.0,
        });
    });
}
