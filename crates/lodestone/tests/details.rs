//! `<details>` / `<summary>` end to end: a closed details renders only its summary, clicks and
//! Enter / Space toggle `open` through the DOM mutation path (restyle and relayout), the summary
//! is in the Tab order, a default summary is generated, `name` groups are exclusive.

use lodestone::{
    AllowAll, Engine, EngineConfig, FindOptions, InputEvent, Key, Modifiers, PointerButton, Url,
    View, ViewConfig, ViewEvent,
};

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 400,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://example.test/dir/page").unwrap());
    v.render();
    v.drain_events();
    v
}

const HEAD: &str = "<!DOCTYPE html><style>html,body{margin:0;background:#fff}\
    summary{height:30px;font-size:16px}.c{height:100px;background:#f00}</style>";

/// A point whose hit has this id.
fn point_of(v: &View, id: &str) -> Option<(f32, f32)> {
    (0..400)
        .flat_map(|y| (0..200).step_by(4).map(move |x| (x as f32, y as f32)))
        .find(|&(x, y)| v.hit_test(x, y).and_then(|r| r.id).as_deref() == Some(id))
}

fn shown(v: &View, id: &str) -> bool {
    point_of(v, id).is_some()
}

/// The laid-out height of the content: the top of the `#after` block that ends every page here
/// (`document_height` is at least the viewport height).
fn height(v: &mut View) -> f32 {
    v.render();
    (0..400)
        .find(|&y| v.hit_test(2.0, y as f32).and_then(|r| r.id).as_deref() == Some("after"))
        .expect("#after is visible") as f32
}

fn click_at(v: &mut View, x: f32, y: f32) {
    for down in [true, false] {
        let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            }
        });
    }
    v.render();
}

fn click(v: &mut View, id: &str) {
    let (x, y) = point_of(v, id).unwrap_or_else(|| panic!("{id} is not visible"));
    click_at(v, x, y);
}

fn key(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
    v.render();
}

fn red_pixels(v: &mut View) -> usize {
    let f = v.render();
    f.rgba
        .chunks(4)
        .filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
        .count()
}

const BASIC: &str = "<details id=d><summary id=s>Summary</summary><div class=c id=c>x</div></details>\
    <div id=after style='height:10px'></div>";

#[test]
fn closed_details_renders_only_the_summary() {
    let mut v = view(&format!("{HEAD}{BASIC}"));
    assert!(shown(&v, "s"));
    assert!(!shown(&v, "c"));
    assert_eq!(height(&mut v), 30.0);
    assert_eq!(red_pixels(&mut v), 0);
}

#[test]
fn closed_summary_bottom_margin_stays_inside_the_disclosure() {
    let mut v = view(&format!(
        "{HEAD}<style>summary{{margin-bottom:24px}}#after{{margin-top:16px}}</style>{BASIC}"
    ));
    assert_eq!(height(&mut v), 30.0 + 24.0 + 16.0);
}

#[test]
fn open_details_renders_everything() {
    let html = BASIC.replace("<details ", "<details open ");
    let mut v = view(&format!("{HEAD}{html}"));
    assert!(shown(&v, "s") && shown(&v, "c"));
    assert!(red_pixels(&mut v) >= 100 * 100);
}

#[test]
fn text_and_other_children_of_a_closed_details_are_not_rendered() {
    let mut v = view(&format!(
        "{HEAD}<details id=d>loose text<p id=p>para</p><summary id=s>S</summary><p id=q>more</p></details>"
    ));
    // The summary is not the first child but still the one rendered.
    assert!(shown(&v, "s"));
    assert!(!shown(&v, "p") && !shown(&v, "q"));
    click(&mut v, "s");
    assert!(shown(&v, "p") && shown(&v, "q"));
}

#[test]
fn click_on_the_summary_toggles_and_relayouts() {
    let mut v = view(&format!("{HEAD}{BASIC}"));
    let closed = height(&mut v);
    click(&mut v, "s");
    assert!(shown(&v, "c"));
    let open = height(&mut v);
    assert_eq!((closed, open), (30.0, 130.0));
    assert!(red_pixels(&mut v) >= 100 * 100);
    click(&mut v, "s");
    assert!(!shown(&v, "c"));
    assert_eq!(red_pixels(&mut v), 0);
}

#[test]
fn toggling_invalidates_the_frame() {
    let mut v = view(&format!("{HEAD}{BASIC}"));
    let (x, y) = point_of(&v, "s").unwrap();
    for down in [true, false] {
        let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            }
        });
    }
    assert!(
        v.drain_events()
            .iter()
            .any(|e| matches!(e, ViewEvent::FrameInvalidated))
    );
}

#[test]
fn press_and_release_on_different_places_does_not_toggle() {
    let mut v = view(&format!("{HEAD}{BASIC}<p id=o style='margin:0'>other</p>"));
    let (x, y) = point_of(&v, "s").unwrap();
    let (ox, oy) = point_of(&v, "o").unwrap();
    let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x: ox,
        y: oy,
        button,
        modifiers,
    });
    v.render();
    assert!(!shown(&v, "c"));
}

#[test]
fn secondary_button_does_not_toggle() {
    let mut v = view(&format!("{HEAD}{BASIC}"));
    let (x, y) = point_of(&v, "s").unwrap();
    let (button, modifiers) = (PointerButton::Secondary, Modifiers::default());
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button,
        modifiers,
    });
    v.render();
    assert!(!shown(&v, "c"));
}

#[test]
fn click_on_a_descendant_toggles_but_not_on_a_link_or_control() {
    let html = format!(
        "{HEAD}<details id=d><summary id=s><span id=sp>span</span> \
         <a id=a href='#frag'>link</a> <button id=b>btn</button></summary>\
         <div class=c id=c>x</div></details>"
    );
    let mut v = view(&html);
    click(&mut v, "a");
    assert!(!shown(&v, "c"), "a link click toggled");
    click(&mut v, "b");
    assert!(!shown(&v, "c"), "a button click toggled");
    click(&mut v, "sp");
    assert!(shown(&v, "c"), "a span click did not toggle");
}

#[test]
fn enter_and_space_on_the_focused_summary_toggle() {
    let mut v = view(&format!("{HEAD}{BASIC}"));
    key(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("s"));
    key(&mut v, Key::Enter);
    assert!(shown(&v, "c"));
    key(&mut v, Key::Enter);
    assert!(!shown(&v, "c"));
    key(&mut v, Key::Space);
    assert!(shown(&v, "c"));
    key(&mut v, Key::Space);
    assert!(!shown(&v, "c"));
}

#[test]
fn tab_reaches_each_summary_like_a_link() {
    let mut v = view(&format!(
        "{HEAD}<a id=l1 href='#a'>one</a>\
         <details><summary id=s1>S1</summary><a id=hidden href='#b'>hidden</a></details>\
         <details open><summary id=s2>S2</summary><a id=l2 href='#c'>two</a></details>"
    ));
    let mut seen = Vec::new();
    for _ in 0..4 {
        key(&mut v, Key::Tab);
        seen.push(v.focused_id().unwrap_or_default());
    }
    // The link inside the closed details has no box, so Tab skips it.
    assert_eq!(seen, ["l1", "s1", "s2", "l2"]);
}

#[test]
fn a_pointer_press_on_the_summary_focuses_it() {
    let mut v = view(&format!("{HEAD}{BASIC}"));
    click(&mut v, "s");
    assert_eq!(v.focused_id().as_deref(), Some("s"));
}

#[test]
fn a_missing_summary_gets_a_default_one() {
    let mut v = view(&format!(
        "{HEAD}<details id=d><div class=c id=c>x</div></details><div id=after style=\"height:10px\"></div>"
    ));
    // "Details" is painted (non-white ink) and the content is hidden.
    let f = v.render();
    let ink = f
        .rgba
        .chunks(4)
        .filter(|p| p[0] < 128 && p[1] < 128 && p[2] < 128)
        .count();
    assert!(ink > 20, "no default summary text: {ink}");
    assert!(!shown(&v, "c"));
    let closed = height(&mut v);
    assert!(closed > 5.0 && closed < 60.0, "{closed}");
    // A click on the generated line opens it.
    click_at(&mut v, 10.0, 5.0);
    assert!(shown(&v, "c"));
    assert_eq!(height(&mut v), closed + 100.0);
    // The content is not part of the summary: a click on it does not close.
    click(&mut v, "c");
    assert!(shown(&v, "c"));
    click_at(&mut v, 10.0, 5.0);
    assert!(!shown(&v, "c"));
}

#[test]
fn generated_summary_uses_one_tab_stop_and_respects_negative_tabindex() {
    let mut v = view(&format!(
        "{HEAD}<details tabindex=-1><p>x</p></details><details id=d><p id=c>x</p></details><a href='/' id=next>next</a>"
    ));
    key(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("d"));
    key(&mut v, Key::Enter);
    assert!(shown(&v, "c"));
    key(&mut v, Key::Space);
    assert!(!shown(&v, "c"));
    key(&mut v, Key::Tab);
    assert_eq!(v.focused_id().as_deref(), Some("next"));
}

#[test]
fn a_name_group_is_exclusive() {
    let d = |n: &str, open: bool| {
        format!(
            "<details name=g{} id=d{n}><summary id=s{n}>S{n}</summary><div id=c{n} style='height:20px'>c{n}</div></details>",
            if open { " open" } else { "" }
        )
    };
    let other = "<details name=h open><summary id=sh>H</summary><div id=ch style='height:20px'>h</div></details>";
    let html = format!(
        "{HEAD}{}{}{}{other}",
        d("1", false),
        d("2", true),
        d("3", true)
    );
    let mut v = view(&html);
    // At load only the first open details of the group stays open; other groups are independent.
    assert!(!shown(&v, "c1") && shown(&v, "c2") && !shown(&v, "c3"));
    assert!(shown(&v, "ch"));
    click(&mut v, "s1");
    assert!(shown(&v, "c1") && !shown(&v, "c2") && !shown(&v, "c3"));
    assert!(shown(&v, "ch"));
    click(&mut v, "s3");
    assert!(!shown(&v, "c1") && shown(&v, "c3"));
    // Closing one leaves the others alone.
    click(&mut v, "s3");
    assert!(!shown(&v, "c1") && !shown(&v, "c3"));
}

#[test]
fn details_without_a_name_are_independent() {
    let mut v = view(&format!(
        "{HEAD}<details open><summary id=s1>a</summary><div id=c1>x</div></details>\
         <details><summary id=s2>b</summary><div id=c2>y</div></details>"
    ));
    click(&mut v, "s2");
    assert!(shown(&v, "c1") && shown(&v, "c2"));
}

#[test]
fn the_marker_changes_between_closed_and_open() {
    let page =
        |open: &str| format!("{HEAD}<details{open}><summary id=s>Summary</summary></details>");
    let mut closed = view(&page(""));
    let mut open = view(&page(" open"));
    let (a, b) = (closed.render(), open.render());
    assert_eq!((a.width, a.height), (b.width, b.height));
    // The marker (first glyph of the line) differs, the rest is the same text.
    assert_ne!(a.rgba, b.rgba, "closed and open markers look the same");
    // Toggling by click turns the closed rendering into the open one.
    click(&mut closed, "s");
    assert_eq!(closed.render().rgba, b.rgba);
    // The marker is ink at the start of the summary line.
    let ink = a.rgba[..(30 * a.width as usize * 4)]
        .chunks(4)
        .take(a.width as usize * 30)
        .filter(|p| p[0] < 200)
        .count();
    assert!(ink > 0);
}

#[test]
fn author_styles_can_target_open_details() {
    let mut v = view(&format!(
        "{HEAD}<style>details[open]>summary{{background:#00f}}</style>{BASIC}"
    ));
    let blue = |v: &mut View| {
        v.render()
            .rgba
            .chunks(4)
            .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
            .count()
    };
    assert_eq!(blue(&mut v), 0);
    click(&mut v, "s");
    assert!(blue(&mut v) > 1000);
}

#[test]
fn mutating_open_through_the_dom_api_relayouts() {
    let mut v = view(&format!("{HEAD}{BASIC}"));
    let before = height(&mut v);
    v.mutate(|e| {
        let d = e.element_by_id("d").unwrap();
        e.set_attribute(d, "open", "");
    });
    let after = height(&mut v);
    assert!(after == before + 100.0, "{before} -> {after}");
    assert!(shown(&v, "c"));
}

fn blue_pixels(v: &mut View) -> usize {
    v.render()
        .rgba
        .chunks(4)
        .filter(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
        .count()
}

#[test]
fn details_content_background_paints_and_display_none_hides_its_children() {
    let styled = |css: &str, open: bool| {
        let details = if open {
            "<details open><summary id=s>Summary</summary><div class=c id=c>x</div></details>"
        } else {
            "<details><summary id=s>Summary</summary><div class=c id=c>x</div></details>"
        };
        format!("{HEAD}<style>{css}</style>{details}")
    };
    // The wrapper's own background and padding paint around the content.
    let mut v = view(&styled(
        "details::details-content { background: #00f; padding: 4px }",
        true,
    ));
    assert!(shown(&v, "c"));
    assert!(blue_pixels(&mut v) > 1000, "wrapper background not painted");
    assert!(red_pixels(&mut v) >= 9000);

    // `display: none` on the wrapper removes the content boxes and the wrapper box.
    let mut v = view(&styled(
        "details::details-content { display: none; background: #00f }",
        true,
    ));
    assert!(!shown(&v, "c"));
    assert_eq!(red_pixels(&mut v), 0);
    assert_eq!(blue_pixels(&mut v), 0);

    // A closed details still has the wrapper box; its UA content-visibility hides the
    // children while the wrapper's own background and size apply.
    let mut v = view(&styled(
        "details::details-content { background: #00f; height: 24px }",
        false,
    ));
    assert!(!shown(&v, "c"));
    assert_eq!(red_pixels(&mut v), 0);
    assert!(
        blue_pixels(&mut v) > 1000,
        "closed wrapper background not painted"
    );
}

#[test]
fn details_content_margins_move_its_children() {
    let plain = format!("{HEAD}{}", BASIC.replace("<details ", "<details open "));
    let v = view(&plain);
    assert_eq!(
        v.hit_test(3.0, 33.0).and_then(|r| r.id).as_deref(),
        Some("c")
    );

    let with_margin = format!(
        "{HEAD}<style>details::details-content {{ margin-left: 24px; margin-top: 12px }}</style>{}",
        BASIC.replace("<details ", "<details open ")
    );
    let v = view(&with_margin);
    // The old point is now inside the wrapper's left/top margin, not the content.
    assert_ne!(
        v.hit_test(3.0, 33.0).and_then(|r| r.id).as_deref(),
        Some("c")
    );
    // The content moved right by 24 px and down by 30 (summary) + 12 (margin).
    assert_eq!(
        v.hit_test(27.0, 45.0).and_then(|r| r.id).as_deref(),
        Some("c")
    );
}

#[test]
fn details_content_display_contents_hoists_children() {
    let html = format!(
        "{HEAD}<style>details::details-content {{ display: contents }}</style>{}",
        BASIC.replace("<details ", "<details open ")
    );
    let mut v = view(&html);
    assert!(shown(&v, "c"));
    assert!(red_pixels(&mut v) >= 9000);
    // Toggling still hides the content through the closed content slot.
    click(&mut v, "s");
    assert!(!shown(&v, "c"));
    assert_eq!(red_pixels(&mut v), 0);
}

#[test]
fn find_and_toggle_work_with_the_content_wrapper() {
    let mut v = view(&format!(
        "{HEAD}<style>details::details-content {{ background: #00f; padding: 2px }}</style>\
         <details><summary id=s>Head</summary><p id=c>needle in details</p></details>"
    ));
    assert_eq!(v.find("needle", FindOptions::default()).matches, 0);
    click(&mut v, "s");
    assert_eq!(v.find("needle", FindOptions::default()).matches, 1);
    click(&mut v, "s");
    assert_eq!(v.find("needle", FindOptions::default()).matches, 0);
}
