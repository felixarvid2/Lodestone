//! DOM events through the public API (decision D16): input becomes trusted events for listeners
//! and `on*` attributes, `preventDefault` cancels the engine's default actions, `DOMContentLoaded`
//! and `load` come with the load, and a page without scripting is unchanged. Every test that turns
//! scripting on runs its body on a thread with a 256 MiB stack (the JavaScript parser and VM
//! recurse on the native stack).

use lodestone::{
    AllowAll, Destination, EmbedderDelegate, Engine, EngineConfig, Frame, InputEvent, Key,
    Modifiers, PointerButton, Url, View, ViewConfig, ViewEvent,
};

/// A delegate that allows every navigation and permission request, for tests with a host
/// permission handler; the handler still decides each request's detailed answer.
struct Permissions;

impl EmbedderDelegate for Permissions {
    fn permission_request(
        &self,
        _origin: &str,
        _request: &lodestone::WebRequest,
    ) -> lodestone::PermissionDecision {
        lodestone::PermissionDecision::Allow
    }
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Runs `body` on a thread with a 256 MiB stack and re-raises its panic.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn url() -> Url {
    Url::parse("https://a.test/").unwrap()
}

/// Loads `html` (a page with a zero margin; every element of the tests is a 50 px high block, so
/// the n-th one is at y = 50 * n) and returns the view and the events of the load.
fn load(scripting: bool, html: &str) -> (View, Vec<ViewEvent>) {
    load_on(0, scripting, html)
}

/// [`load`] on a screen with `touch_points` contacts.
fn load_on(touch_points: u8, scripting: bool, html: &str) -> (View, Vec<ViewEvent>) {
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.set_max_touch_points(touch_points);
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}} a,div,input,button,form{{display:block;\
             width:100%;height:50px;margin:0;padding:0;border:0;box-sizing:border-box}}</style>{html}"
        ),
        url(),
    );
    let events = settle(&mut v);
    (v, events)
}

/// Lets the view act on what the input queued (navigations start on the next pump), then returns
/// its events.
fn settle(v: &mut View) -> Vec<ViewEvent> {
    v.pump(std::time::Instant::now());
    v.drain_events()
}

fn click_at(v: &mut View, x: f32, y: f32) {
    let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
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
}

/// Clicks the n-th (0-based) 50 px row.
fn click_row(v: &mut View, n: u32) {
    click_at(v, 10.0, 50.0 * n as f32 + 25.0);
}

fn key(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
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

fn errors(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ScriptError { message } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn navigations(events: &[ViewEvent]) -> Vec<Url> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::NavigationStarted { url, .. } => Some(url.clone()),
            ViewEvent::LoadFailed { url, .. } => Url::parse(url).ok(),
            _ => None,
        })
        .collect()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn is(f: &Frame, x: u32, y: u32, want: [u8; 4]) -> bool {
    px(f, x, y)
        .iter()
        .zip(want)
        .all(|(a, b)| a.abs_diff(b) <= 2)
}

#[test]
fn script_colour_changes_the_swatch_until_a_form_reset() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            "<form><input type=color id=swatch value=#ff0000><button type=reset>Reset</button></form>\
             <script>document.getElementById('swatch').value = '#0000FF';</script>",
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        let swatch = v.mutate(|e| e.element_by_id("swatch")).unwrap().unwrap();
        assert_eq!(v.form_value(swatch).as_deref(), Some("#0000ff"));
        assert!(is(&v.render(), 25, 25, BLUE));
        click_row(&mut v, 1);
        assert!(errors(&settle(&mut v)).is_empty());
        assert_eq!(v.form_value(swatch).as_deref(), Some("#ff0000"));
        assert!(is(&v.render(), 25, 25, RED));
    });
}

#[test]
fn todo_page_add_edit_toggle_filter_and_delete_through_input() {
    fn type_text(v: &mut View, text: &str) {
        for ch in text.chars() {
            for pressed in [true, false] {
                v.send_input(InputEvent::Key {
                    key: Key::Char(ch),
                    modifiers: Modifiers::default(),
                    pressed,
                });
                if pressed {
                    v.send_input(InputEvent::Text {
                        text: ch.to_string(),
                    });
                }
            }
        }
        key(v, Key::Enter);
    }

    // Read the actual buttons from the live tree. Sample their background
    // clear of the text and check that removed rows no longer paint.
    fn check(v: &mut View, expected: &[(&str, [u8; 4])]) {
        let events = settle(v);
        assert!(errors(&events).is_empty(), "{events:?}");
        let names = v
            .mutate(|dom| {
                let list = dom.element_by_id("tasks").unwrap();
                dom.children(list)
                    .iter()
                    .map(|&row| dom.text_content(dom.children(row)[0]))
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert_eq!(names, expected.iter().map(|e| e.0).collect::<Vec<_>>());
        let frame = v.render();
        for row in 0..2 {
            let color = expected.get(row).map_or([255; 4], |e| e.1);
            let y = 110 + 50 * row as u32;
            assert!(
                is(&frame, 8, y, color),
                "row {row}: {:?} expected {color:?}",
                px(&frame, 8, y)
            );
        }
    }

    big_stack(|| {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view(
            ViewConfig {
                width: 200,
                height: 300,
                scale_factor: 1.0,
            },
            Box::new(AllowAll),
        );
        v.load_html(include_str!("pages/todos.html"), url());
        check(&mut v, &[]);
        let entry = v.mutate(|d| d.element_by_id("entry").unwrap()).unwrap();

        click_row(&mut v, 0);
        type_text(&mut v, "Milk");
        check(&mut v, &[("Milk", RED)]);
        assert_eq!(v.form_value(entry).as_deref(), Some(""));
        type_text(&mut v, "Te");
        check(&mut v, &[("Milk", RED), ("Te", RED)]);

        click_at(&mut v, 25.0, 125.0); // Toggle the first item.
        check(&mut v, &[("Milk", BLUE), ("Te", RED)]);
        click_at(&mut v, 95.0, 75.0); // Active
        check(&mut v, &[("Te", RED)]);
        click_at(&mut v, 165.0, 75.0); // Done
        check(&mut v, &[("Milk", BLUE)]);
        click_at(&mut v, 30.0, 75.0); // All
        check(&mut v, &[("Milk", BLUE), ("Te", RED)]);

        click_at(&mut v, 125.0, 175.0); // Edit the second item.
        check(&mut v, &[("Milk", BLUE), ("Te", RED)]);
        assert_eq!(v.form_value(entry).as_deref(), Some("Te"));
        click_at(&mut v, 180.0, 25.0);
        key(&mut v, Key::End);
        type_text(&mut v, "a");
        check(&mut v, &[("Milk", BLUE), ("Tea", RED)]);
        click_at(&mut v, 175.0, 125.0); // Delete.
        check(&mut v, &[("Tea", RED)]);
        click_at(&mut v, 175.0, 125.0);
        check(&mut v, &[]);
    });
}

#[test]
fn a_click_listener_that_changes_the_dom_shows_up_in_the_next_frame() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            "<div id=box style='background:red'></div>\
             <script>document.getElementById('box').addEventListener('click', function () {\
               this.setAttribute('style', 'background:blue'); });</script>",
        );
        let before = v.render();
        assert!(is(&before, 10, 10, RED));
        click_row(&mut v, 0);
        let after = v.render();
        assert!(is(&after, 10, 10, BLUE), "{:?}", px(&after, 10, 10));
    });
}

#[test]
fn prevent_default_on_a_link_click_stays_on_the_page() {
    big_stack(|| {
        let page = "<a id=stay href='https://a.test/next'>x</a>\
                    <a id=go href='https://a.test/other'>y</a>\
                    <script>document.getElementById('stay').addEventListener('click', \
                      function (e) { e.preventDefault(); console.log('clicked ' + e.isTrusted); });\
                    </script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["clicked true"]);
        assert!(navigations(&events).is_empty(), "{events:?}");
        // The other link has no listener: it still navigates.
        click_row(&mut v, 1);
        assert_eq!(
            navigations(&settle(&mut v)),
            [Url::parse("https://a.test/other").unwrap()]
        );
    });
}

#[test]
fn a_canceled_submit_sends_no_request() {
    big_stack(|| {
        let page = "<form id=f action='https://a.test/s'><button id=b>go</button></form>\
                    <script>document.getElementById('f').addEventListener('submit', \
                      function (e) { e.preventDefault(); console.log('submit ' + e.type); });\
                    </script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["submit submit"]);
        assert!(navigations(&events).is_empty(), "{events:?}");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ViewEvent::FormSubmissionBlocked { .. }))
        );
        // Without the cancel the same form submits (the listener only logs).
        let page = "<form id=f action='https://a.test/s'><button id=b>go</button></form>\
                    <script>document.getElementById('f').addEventListener('submit', \
                      function () { console.log('seen'); });</script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["seen"]);
        assert_eq!(navigations(&events).len(), 1, "{events:?}");
    });
}

#[test]
fn script_checkbox_activation_toggles_before_click_and_rolls_back_on_cancel() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<input type=checkbox checked id=box><fieldset disabled><input type=checkbox></fieldset>
            <script>
            const box=document.getElementById("box"), trace=[];
            for(const type of ["click","input","change"]){
                document.addEventListener(type,e=>{
                    trace.push(type+"="+e.target.checked);
                    if(type==="click")box.click();
                });
            }
            box.click();
            box.click();
            box.addEventListener("click",e=>e.preventDefault());
            box.click();
            document.querySelector("fieldset input").click();
            console.log(trace.join(","));
            console.log(box.checked,box.defaultChecked);
            </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            [
                "click=false,input=false,change=false,click=true,input=true,change=true,click=false",
                "true true",
            ]
        );
    });
}

/// What a page logs: the state of its controls and the events since the last step. The answers
/// are Chromium's.
#[test]
fn a_click_of_a_script_activates_as_one_of_the_user() {
    big_stack(|| {
        let (mut v, mut events) = load(
            true,
            r##"<form id=f><input type=radio name=r id=r1><input type=radio name=r id=r2>
            <input type=checkbox id=c><input type=submit id=s><input id=t></form>
            <label id=l1 for=c>x</label><label id=l2>y <input type=checkbox id=d><b id=in>z</b></label>
            <a id=a href="#frag">a <i id=ai>i</i></a>
            <details id=de><summary id=su>s <b id=sb>b</b></summary>x</details><div id=host></div>
            <script>
            const $ = i => document.getElementById(i);
            let log = [];
            for (const t of ["click", "input", "change", "focus", "submit"])
                addEventListener(t, e => {
                    log.push(t + "@" + e.target.id + (e.isTrusted ? "+" : "") + (e.composed ? "o" : ""));
                    if (t === "submit") e.preventDefault();
                }, true);
            const step = (name, f) => {
                log = [];
                const got = f();
                console.log(name, got ?? "", [r1, r2, c, d].map(x => +x.checked).join("") + de.open, log.join(" "));
            };
            const click = id => step(id, () => $(id).click());
            const sent = (id, e) => step("sent " + id, () => $(id).dispatchEvent(e));
            const mouse = () => new MouseEvent("click", {bubbles: true, cancelable: true});
            const pd = {once: true}, prevent = e => { log.push("in" + e.target.checked); e.preventDefault(); };
            click("r1"); click("r2"); click("r2"); click("l1"); click("in"); click("sb"); click("t");
            sent("r1", mouse()); sent("in", mouse()); sent("s", mouse()); sent("sb", mouse());
            sent("c", new Event("click", {bubbles: true}));
            sent("ai", new MouseEvent("click"));
            c.addEventListener("click", prevent, pd); click("c");
            r2.addEventListener("click", prevent, pd); click("r2");
            c.indeterminate = true; step("mixed", () => { c.click(); return c.indeterminate; });
            c.disabled = true; click("l1");
            const root = host.attachShadow({mode: "open"});
            root.innerHTML = "<button>x</button>";
            step("shadow", () => root.firstChild.click());
            step("loose", () => {
                const x = document.createElement("input"); x.type = "checkbox";
                x.onchange = () => log.push("never"); x.click(); return x.checked;
            });
            sent("ai", mouse()); step("hash", () => location.hash);
            </script>"##,
        );
        events.extend(settle(&mut v));
        assert!(errors(&events).is_empty(), "{events:?}");
        let expected = [
            "r1  1000false click@r1o input@r1+o change@r1+",
            "r2  0100false click@r2o input@r2+o change@r2+",
            "r2  0100false click@r2o",
            "l1  0110false click@l1o focus@c+o click@co input@c+o change@c+",
            "in  0111false click@ino focus@d+o click@do input@d+o change@d+",
            "sb  0111true click@sbo",
            "t  0111true click@to",
            "sent r1 true 1011true click@r1 input@r1+o change@r1+",
            "sent in true 1010true click@in click@do input@d+o change@d+",
            "sent s true 1010true click@s submit@f+",
            "sent sb true 1010false click@sb",
            "sent c true 1010false click@c",
            "sent ai true 1010false click@ai",
            "c  1010false click@co infalse",
            "r2  1010false click@r2o intrue",
            "mixed false 1000false click@co input@c+o change@c+",
            "l1  1000false click@l1o",
            "shadow  1000false click@hosto",
            "loose true 1000false ",
            "sent ai true 1000false click@ai",
            "hash #frag 1000false ",
        ];
        for (got, want) in messages(&events).iter().zip(expected) {
            assert_eq!(got, want);
        }
        assert_eq!(messages(&events).len(), expected.len());
    });
}

#[test]
fn a_dialog_and_a_popover_tell_later_that_they_toggled() {
    big_stack(|| {
        let (mut v, mut events) = load(
            true,
            r#"<dialog id=d>x</dialog><div id=p popover>y</div><script>
            for (const el of [d, p])
                for (const t of ["beforetoggle", "toggle", "close"])
                    el.addEventListener(t, e => console.log(t, el.id, e.oldState ?? "", e.newState ?? "", e.isTrusted));
            d.show(); d.close(); p.showPopover();
            console.log("script");
            Promise.resolve().then(() => console.log("microtask"));
            </script>"#,
        );
        events.extend(settle(&mut v));
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            [
                "beforetoggle d closed open true",
                "beforetoggle d open closed true",
                "beforetoggle p closed open true",
                "script",
                "microtask",
                // One event for both changes of the dialog.
                "toggle d closed closed true",
                "close d   true",
                "toggle p closed open true",
            ]
        );
    });
}

#[test]
fn script_input_activation_uses_the_input_form_owner() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<form id=f><input id=box type=checkbox><input type=reset></form>
            <input id=go type=submit form=f>
            <script>
            const box=document.getElementById("box");
            document.querySelector("form").onsubmit=e=>{
                e.preventDefault();
                console.log(e.submitter.id);
            };
            box.click();
            console.log(box.checked);
            document.querySelector("input[type=reset]").click();
            console.log(box.checked);
            document.getElementById("go").click();
            </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["true", "false", "go"]);
    });
}

#[test]
fn a_canceled_click_leaves_a_checkbox_unchecked() {
    big_stack(|| {
        let page = "<input type=checkbox id=a><input type=checkbox id=b>\
                    <script>document.getElementById('a').addEventListener('click', \
                      function (e) { e.preventDefault(); });</script>";
        let (mut v, _) = load(true, page);
        let a = v.mutate(|e| e.element_by_id("a")).unwrap().unwrap();
        let b = v.mutate(|e| e.element_by_id("b")).unwrap().unwrap();
        click_row(&mut v, 0);
        assert_eq!(v.is_checked(a), Some(false));
        click_row(&mut v, 1);
        assert_eq!(v.is_checked(b), Some(true));
    });
}

#[test]
fn keydown_prevent_default_inserts_no_text_in_a_field() {
    big_stack(|| {
        let page = "<form action='https://a.test/s'><input type=text name=q id=t></form>\
                    <script>document.getElementById('t').addEventListener('keydown', function (e) {\
                      console.log(e.key + '/' + e.code); if (e.key === 'a') e.preventDefault(); });\
                    </script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        v.drain_events();
        for (k, text) in [('a', "a"), ('b', "b")] {
            for pressed in [true, false] {
                v.send_input(InputEvent::Key {
                    key: Key::Char(k),
                    modifiers: Modifiers::default(),
                    pressed,
                });
                if pressed {
                    v.send_input(InputEvent::Text { text: text.into() });
                }
            }
        }
        key(&mut v, Key::Enter);
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["a/KeyA", "b/KeyB", "Enter/Enter"]);
        let started = navigations(&events);
        assert_eq!(started.len(), 1, "{events:?}");
        assert_eq!(started[0].query(), Some("q=b"));
    });
}

#[test]
fn keyup_and_modifiers_reach_listeners() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            "<script>document.addEventListener('keyup', function (e) {\
               console.log(e.type + ':' + e.key + ':' + e.shiftKey + ':' + e.target.nodeName); });\
             </script>",
        );
        v.send_input(InputEvent::Key {
            key: Key::ArrowDown,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            pressed: false,
        });
        assert_eq!(messages(&v.drain_events()), ["keyup:ArrowDown:true:BODY"]);
    });
}

#[test]
fn dom_content_loaded_comes_before_load_and_both_before_load_finished() {
    big_stack(|| {
        let (_v, events) = load(
            true,
            "<script>\
             document.addEventListener('DOMContentLoaded', function (e) {\
               console.log('dcl ' + e.target.nodeName + ' ' + e.isTrusted); });\
             window.addEventListener('load', function (e) {\
               console.log('load ' + (e.target === window)); });\
             console.log('script');\
             </script>",
        );
        assert_eq!(
            messages(&events),
            ["script", "dcl #document true", "load true"]
        );
        let last_console = events
            .iter()
            .rposition(|e| matches!(e, ViewEvent::Console { .. }))
            .unwrap();
        let finished = events
            .iter()
            .position(|e| matches!(e, ViewEvent::LoadFinished { .. }))
            .unwrap();
        assert!(last_console < finished, "{events:?}");
    });
}

#[test]
fn an_onclick_attribute_runs_and_return_false_cancels() {
    big_stack(|| {
        let page = "<a id=l href='https://a.test/next' onclick=\"console.log('attr ' + event.type); return false\">x</a>\
                    <div onclick=\"console.log('div ' + (this === event.currentTarget))\"></div>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["attr click"]);
        assert!(navigations(&events).is_empty(), "{events:?}");
        click_row(&mut v, 1);
        assert_eq!(messages(&v.drain_events()), ["div true"]);
    });
}

#[test]
fn onload_on_the_body_runs_with_load() {
    big_stack(|| {
        let (_v, events) = load(true, "<body onload=\"console.log('body load')\"></body>");
        assert_eq!(messages(&events), ["body load"]);
    });
}

#[test]
fn csp_blocks_an_inline_handler_and_reports_it_once() {
    big_stack(|| {
        let page = "<meta http-equiv='Content-Security-Policy' content=\"script-src 'self'\">\
                    <div onclick=\"console.log('must not run')\"></div>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert!(messages(&events).is_empty(), "{events:?}");
        assert!(errors(&events).is_empty(), "{events:?}");
        let blocked: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, ViewEvent::ResourceBlocked { .. }))
            .collect();
        assert_eq!(blocked.len(), 1, "{events:?}");
        match blocked[0] {
            ViewEvent::ResourceBlocked {
                url, destination, ..
            } => {
                assert_eq!(url, &url_of_page());
                assert_eq!(*destination, Destination::Script);
            }
            _ => unreachable!(),
        }
    });
}

fn url_of_page() -> Url {
    url()
}

#[test]
fn with_scripting_off_nothing_changes() {
    let page = "<a id=l href='https://a.test/next' onclick=\"return false\">x</a>\
                <script>document.getElementById('l').addEventListener('click', function (e) {\
                  e.preventDefault(); });</script>";
    let (mut v, events) = load(false, page);
    assert!(messages(&events).is_empty() && errors(&events).is_empty());
    click_row(&mut v, 0);
    // The handler attribute and the script are ignored: the link is followed.
    assert_eq!(
        navigations(&settle(&mut v)),
        [Url::parse("https://a.test/next").unwrap()]
    );
}

#[test]
fn a_canceled_mousedown_keeps_focus_where_it_was() {
    big_stack(|| {
        let page = "<input type=text id=a><input type=text id=b>\
                    <script>document.getElementById('b').addEventListener('mousedown', \
                      function (e) { e.preventDefault(); });</script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        assert_eq!(v.focused_id().as_deref(), Some("a"));
        click_row(&mut v, 1);
        // The press on `b` was canceled: focus did not move.
        assert_eq!(v.focused_id().as_deref(), Some("a"));
    });
}

#[test]
fn focus_and_blur_events_follow_the_focus() {
    big_stack(|| {
        let page = "<input type=text id=a><input type=text id=b>\
                    <script>['a', 'b'].forEach(function (id) {\
                      var el = document.getElementById(id);\
                      el.addEventListener('focus', function (e) { console.log('focus ' + id + ' ' + e.bubbles); });\
                      el.addEventListener('blur', function (e) { console.log('blur ' + id + ' ' + \
                        (e.relatedTarget && e.relatedTarget.getAttribute('id'))); });\
                    });</script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        click_row(&mut v, 1);
        assert_eq!(
            messages(&v.drain_events()),
            ["focus a false", "blur a b", "focus b false"]
        );
    });
}

#[test]
fn reset_and_mouse_events_reach_listeners() {
    big_stack(|| {
        let page = "<form id=f><button type=reset id=r>r</button></form>\
                    <div id=d></div>\
                    <script>\
                    document.getElementById('f').addEventListener('reset', function (e) { \
                      console.log('reset ' + e.cancelable); });\
                    ['mousedown', 'mouseup', 'click', 'mousemove'].forEach(function (t) {\
                      document.getElementById('d').addEventListener(t, function (e) {\
                        console.log(t + ' ' + e.clientX + ',' + e.clientY + ' ' + e.button); });\
                    });</script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        assert_eq!(messages(&v.drain_events()), ["reset true"]);
        v.send_input(InputEvent::PointerMove { x: 5.0, y: 75.0 });
        click_at(&mut v, 5.0, 75.0);
        assert_eq!(
            messages(&v.drain_events()),
            [
                "mousemove 5,75 0",
                "mousedown 5,75 0",
                "mouseup 5,75 0",
                "click 5,75 0"
            ]
        );
    });
}

#[test]
fn a_throwing_listener_is_a_script_error_and_the_default_action_still_runs() {
    big_stack(|| {
        let page = "<a href='https://a.test/next'>x</a>\
                    <script>document.querySelector('a').addEventListener('click', function () {\
                      throw new Error('boom'); });</script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert_eq!(errors(&events).len(), 1, "{events:?}");
        assert!(errors(&events)[0].contains("boom"));
        assert_eq!(navigations(&events).len(), 1);
    });
}

#[test]
fn a_runaway_listener_ends_scripting_but_not_the_page() {
    big_stack(|| {
        let page = "<a href='https://a.test/next'>x</a><div></div>\
                    <script>document.querySelector('a').addEventListener('click', function () {\
                      while (true) {} });\
                    document.querySelector('div').addEventListener('click', function () {\
                      console.log('div'); });</script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        let errs = errors(&events);
        assert_eq!(errs.len(), 1, "{events:?}");
        assert!(
            errs[0].contains("scripting is disabled for this page"),
            "{errs:?}"
        );
        // The link is still followed, and no listener runs afterwards.
        assert_eq!(navigations(&events).len(), 1);
    });
}

#[test]
fn offsets_count_from_the_padding_edge_of_the_target() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<style>body{margin:0;font:16px/20px sans-serif}
            div{position:absolute;box-sizing:border-box;border:5px solid;padding:10px}
            #a::after{content:"";position:absolute;right:0;bottom:0;width:20px;height:20px}
            </style><div id=a style="left:0;top:0;width:100px;height:60px">text</div>
            <div id=b style="left:100px;top:0;width:80px;height:80px;transform:scale(.5)">b</div>
            <div id=c style="left:0;top:100px;width:100px;height:60px;overflow:scroll">
            <p id=d style="margin:0;height:200px">long</p></div><script>
            c.scrollTop=30;
            onclick=e=>console.log(e.target.id+' '+[e.offsetX,e.offsetY]);
            a.onmouseleave=e=>console.log('left '+[e.offsetX,e.offsetY]);
            </script>"#,
        );
        for (x, y) in [(20., 20.), (2., 2.), (90., 50.), (140., 40.), (20., 120.)] {
            v.send_input(InputEvent::PointerMove { x, y });
            click_at(&mut v, x, y);
        }
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            [
                "a 15,15",
                "a -3,-3",
                "a 85,45",
                "left 135,35",
                "b 35,35",
                "d 5,35"
            ],
            "{:?}",
            errors(&events)
        );
    });
}

#[test]
fn trusted_pointer_clicks_and_cancelable_context_menu() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div></div><div id="box"></div><script>
          const box=document.getElementById('box');
          box.onpointermove=e=>console.log([e.button,e.offsetY,e.pageY,e.clientY].join('/'));
          box.onpointerdown=e=>console.log([e instanceof PointerEvent,e.isTrusted,e.pointerType,e.pressure,e.buttons].join('/'));
          box.onpointerup=e=>console.log('up '+e.pressure);
          box.ondblclick=e=>console.log('double '+e.detail+' '+e.composedPath()[0].id);
          box.oncontextmenu=e=>{console.log('menu '+e.button);e.preventDefault()};
        </script>"#,
        );
        v.send_input(InputEvent::PointerMove { x: 10., y: 75. });
        click_row(&mut v, 1);
        click_row(&mut v, 1);
        v.send_input(InputEvent::PointerDown {
            x: 10.,
            y: 75.,
            button: PointerButton::Secondary,
            modifiers: Modifiers::default(),
        });
        let events = settle(&mut v);
        assert!(errors(&events).is_empty());
        assert_eq!(
            messages(&events),
            [
                "-1/25/75/75",
                "true/true/mouse/0.5/1",
                "up 0",
                "true/true/mouse/0.5/1",
                "up 0",
                "double 2 box",
                "true/true/mouse/0.5/2",
                "menu 2"
            ]
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ViewEvent::ContextMenuRequested { .. }))
        );
    });
}

#[test]
fn wheel_cancelation_precedes_scroll_and_coordinates_follow_scroll() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div style="height:1000px"></div><script>
          document.onwheel=e=>{
             console.log([e instanceof WheelEvent,e.deltaX,e.deltaY,e.deltaMode].join('/'));
             if(e.deltaX) e.preventDefault();
          };
          document.onpointermove=e=>console.log([e.clientY,e.pageY].join('/'));
        </script>"#,
        );
        v.send_input(InputEvent::WheelAt {
            x: 5.,
            y: 20.,
            delta_x: 4.,
            delta_y: 60.,
        });
        assert_eq!(v.scroll_y(), 0.);
        v.send_input(InputEvent::Wheel { delta_y: 50. });
        assert_eq!(v.scroll_y(), 50.);
        v.send_input(InputEvent::PointerMove { x: 10., y: 20. });
        assert_eq!(
            messages(&settle(&mut v)),
            ["true/4/60/0", "true/0/50/0", "20/70"]
        );
    });
}

#[test]
fn a_wheel_the_compositor_scrolled_for_reaches_passive_listeners() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div id=d style="height:1000px"></div><script>
          document.getElementById("d").addEventListener('wheel', e => {
             e.preventDefault();
             console.log(['wheel', e.target.id, e.deltaY, e.defaultPrevented, scrollY].join('/'));
          }, {passive: true});
          addEventListener('scroll', () => console.log('scroll/' + scrollY));
        </script>"#,
        );
        assert!(v.paint_snapshot().expect("a page").scroll_limit.is_some());
        // The compositor scrolled; the view sees the wheel, then adopts the offset.
        v.wheel_scrolled_at(5., 20., 0., 70.);
        assert_eq!(v.scroll_y(), 0.);
        v.scroll_page_to(70.);
        assert_eq!(v.scroll_y(), 70.);
        assert_eq!(
            messages(&settle(&mut v)),
            ["wheel/d/70/false/0", "scroll/70"]
        );
    });
}

#[test]
fn a_listener_that_may_cancel_a_wheel_keeps_only_its_element_off_the_compositor() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<style>body{margin:0} div{position:absolute} p{height:1000px;margin:0}</style>
          <p>text</p>
          <div id=a style="left:50px;top:40px;width:100px;height:30px">
            <div style="left:120px;top:-5px;width:20px;height:10px"></div>
            <div style="left:300px;top:0;width:20px;height:10px;visibility:hidden"></div></div>
          <div id=b style="position:fixed;left:10px;top:200px;width:40px;height:20px"
            onwheel="return false"></div>
          <div id=c style="display:none">gone</div>
          <div id=d style="left:0;top:400px;width:60px;height:10px;transform:translate(5px,7px)">
          </div>
          <div id=s style="left:200px;top:500px;width:80px;height:50px;overflow:auto">
            <p id=e>scrolls</p></div>
          <script>for (const id of 'acde')
            document.getElementById(id).addEventListener('wheel', e => {}, {passive: false});
          </script>"#,
        );
        let s = v.paint_snapshot().expect("a page");
        assert!(s.scroll_limit.is_some());
        let sides = |r: &lodestone::Rect| [r.x, r.y, r.width, r.height].map(|v| v as i32);
        let mut regions: Vec<_> = s.wheel_regions.iter().map(sides).collect();
        regions.sort_by_key(|r| r[1]);
        regions.dedup();
        assert_eq!(
            regions,
            [[50, 35, 140, 35], [5, 407, 60, 10], [200, 500, 80, 50]]
        );
        let fixed: Vec<_> = s.viewport_wheel_regions.iter().map(sides).collect();
        assert_eq!(fixed, [[10, 200, 40, 20]]);
        // The box around a listener is no scroll layer: it would scroll before the listener.
        let layers = |s: &lodestone::PaintSnapshot| {
            let scroll = |i: &&lode_paint::DisplayItem| {
                matches!(i, lode_paint::DisplayItem::PushScroll { .. })
            };
            s.list.items.iter().filter(scroll).count()
        };
        assert_eq!(layers(&s), 0);
        // One the last paint does not know keeps the page on the view until the next paint.
        let add = "document.querySelector('p').addEventListener('wheel',e=>{},{passive:false})";
        v.evaluate_script(add);
        assert_eq!(v.paint_snapshot().expect("a page").scroll_limit, None);
        v.evaluate_script("document.getElementById('a').style.width='90px'");
        v.pump(std::time::Instant::now());
        let s = v.paint_snapshot().expect("a page");
        assert!(s.scroll_limit.is_some());
        assert!(s.wheel_regions.iter().any(|r| r.height == 1000.0));
        // One on the document element sees every wheel.
        v.evaluate_script(
            "document.documentElement.addEventListener('wheel',e=>{},{passive:false})",
        );
        assert_eq!(v.paint_snapshot().expect("a page").scroll_limit, None);
    });
}

#[test]
fn scroll_keys_may_go_to_the_compositor_without_focus_or_key_listeners() {
    big_stack(|| {
        let long = "<div style='height:1000px'></div>";
        let key_page = |scripting: bool, html: &str| {
            let (mut v, _) = load(scripting, &format!("{html}{long}"));
            v.paint_snapshot().expect("a page").key_page
        };
        // The page of PageDown: 90% of the 300 px viewport.
        assert_eq!(key_page(false, "<p>plain</p>"), Some(270.0));
        assert_eq!(
            key_page(true, "<script>addEventListener('keyup', e => {})</script>"),
            Some(270.0)
        );
        assert_eq!(
            key_page(
                true,
                "<script>addEventListener('keydown', e => {}, {passive: true})</script>"
            ),
            Some(270.0)
        );
        // A listener that may cancel the key, as a listener or a handler, keeps it on the view.
        assert_eq!(
            key_page(
                true,
                "<script>addEventListener('keydown', e => {})</script>"
            ),
            None
        );
        assert_eq!(
            key_page(true, "<script>document.onkeypress = e => {}</script>"),
            None
        );
        assert_eq!(
            key_page(true, "<p onkeydown='return false'>attribute</p>"),
            None
        );
        // A wheel listener that may cancel the wheel keeps every scroll on the view.
        assert_eq!(
            key_page(
                true,
                "<script>addEventListener('wheel', e => {}, {passive: false})</script>"
            ),
            None
        );
        // A focused field moves its caret with the arrows, Home and End and types Space: the
        // view takes those, PageUp and PageDown still scroll the page on the compositor.
        let (mut v, _) = load(false, &format!("<input>{long}"));
        let s = v.paint_snapshot().expect("a page");
        assert!(s.key_page.is_some());
        assert_eq!(s.keys_taken, lodestone::ScrollKeys::default());
        click_row(&mut v, 0);
        settle(&mut v);
        let s = v.paint_snapshot().expect("a page");
        assert_eq!(s.key_page, Some(270.0));
        let taken = lodestone::ScrollKeys {
            arrows: true,
            space: true,
            ends: true,
            pages: false,
        };
        assert_eq!(s.keys_taken, taken);
        // PageDown there scrolls the page in the view too.
        key(&mut v, Key::PageDown);
        settle(&mut v);
        assert_eq!(v.scroll_y(), 270.0);
        // A slider takes PageUp and PageDown too, a check box or a button only Space, a
        // drop-down the arrows.
        for (html, taken) in [
            (
                "<input type=range>",
                lodestone::ScrollKeys {
                    arrows: true,
                    pages: true,
                    ends: true,
                    space: false,
                },
            ),
            (
                "<input type=checkbox>",
                lodestone::ScrollKeys {
                    space: true,
                    ..Default::default()
                },
            ),
            (
                "<button>b</button>",
                lodestone::ScrollKeys {
                    space: true,
                    ..Default::default()
                },
            ),
            (
                "<select><option>a<option>b</select>",
                lodestone::ScrollKeys {
                    arrows: true,
                    ..Default::default()
                },
            ),
        ] {
            let (mut v, _) = load(true, &format!("{html}{long}"));
            v.evaluate_script("document.body.firstElementChild.focus()");
            settle(&mut v);
            let s = v.paint_snapshot().expect("a page");
            assert!(s.key_page.is_some(), "{html}");
            assert_eq!(s.keys_taken, taken, "{html}");
        }
        // A focused link, `tabindex` element or button lets them through to the page; a
        // `<summary>` or one in a box that scrolls does not.
        let row = "display:block;height:50px;margin:0";
        for (what, html, passes) in [
            (
                "a link",
                format!("<a href='#x' style='{row}'>link</a>"),
                true,
            ),
            (
                "an element with tabindex",
                format!("<div tabindex=0 style='{row}'>div</div>"),
                true,
            ),
            (
                "a button",
                format!("<button style='{row};width:100%'>button</button>"),
                true,
            ),
            (
                "a summary",
                format!("<details><summary style='{row}'>more</summary>x</details>"),
                false,
            ),
            (
                "a link in a box that scrolls",
                format!(
                    "<div style='overflow:auto;height:100px'><a href='#x' style='{row}'>link</a>\
                     <div style='height:300px'></div></div>"
                ),
                false,
            ),
        ] {
            let (mut v, _) = load(false, &format!("<body style='margin:0'>{html}{long}"));
            click_row(&mut v, 0);
            settle(&mut v);
            assert!(v.has_focus(), "{what}: focused");
            assert_eq!(
                v.paint_snapshot().expect("a page").key_page.is_some(),
                passes,
                "{what}"
            );
        }
        // A link in a box that scrolls lets them through to the box on the compositor, when
        // that box (and every box around it that scrolls) is a scroll layer: PageDown there is
        // 90% of the box. Not for a box that snaps (the view scrolls it).
        let boxed = |inner: &str, style: &str| {
            format!(
                "<body style='margin:0'><div style='overflow:auto;height:100px;{style}'>{inner}\
                 <div style='height:300px'></div></div>"
            )
        };
        for (what, html, layered) in [
            (
                "a link",
                boxed(&format!("<a href='#x' style='{row}'>link</a>"), ""),
                true,
            ),
            (
                "an element with tabindex",
                boxed(&format!("<div tabindex=0 style='{row}'>div</div>"), ""),
                true,
            ),
            (
                "a link in a box that snaps",
                boxed(
                    &format!("<a href='#x' style='{row}'>link</a>"),
                    "scroll-snap-type:y mandatory",
                ),
                false,
            ),
            (
                "a button (Space aside)",
                boxed(&format!("<button style='{row};width:100%'>b</button>"), ""),
                true,
            ),
        ] {
            let (mut v, _) = load(false, &format!("{html}{long}"));
            click_row(&mut v, 0);
            settle(&mut v);
            assert!(v.has_focus(), "{what}: focused");
            let s = v.paint_snapshot().expect("a page");
            assert_eq!(s.key_page, None, "{what}");
            let layer = s.list.items.iter().find_map(|i| match i {
                lode_paint::DisplayItem::PushScroll { scroll } => Some(scroll.node),
                _ => None,
            });
            match layered {
                true => assert_eq!(s.key_box, Some((layer.expect(what), 90.0)), "{what}"),
                false => assert_eq!(s.key_box, None, "{what}"),
            }
        }
        // So with a frame's field focused.
        let (mut v, _) = load(
            false,
            &format!(
                "<body style='margin:0'><iframe srcdoc='<body style=margin:0><input>'                  style='display:block;border:0;height:50px'></iframe>{long}"
            ),
        );
        settle(&mut v);
        assert!(v.paint_snapshot().expect("a page").key_page.is_some());
        click_at(&mut v, 10.0, 10.0);
        settle(&mut v);
        assert_eq!(v.paint_snapshot().expect("a page").key_page, None);
        // A frame's document focused by a press (or a link in it) sends them to the frame's
        // scroll layer: PageDown there is 90% of the frame; a field focused in it keeps its own
        // keys (`keys_taken`). Not when a listener of the frame's context may cancel them.
        let framed = |doc: &str| {
            format!(
                "<body style='margin:0'><iframe srcdoc=\"<body style='margin:0'>{doc}\
                 <div style='height:600px'></div>\" style='display:block;border:0;\
                 width:200px;height:100px'></iframe>{long}"
            )
        };
        for (what, scripting, doc, layered) in [
            (
                "the document",
                false,
                "<p style='margin:0;height:50px'>x</p>",
                true,
            ),
            (
                "a listener that may cancel keydown",
                true,
                "<p style='margin:0;height:50px'>x</p>\
                 <script>addEventListener('keydown', e => {})</script>",
                false,
            ),
            (
                "a field (its own keys aside)",
                false,
                "<input style='display:block;height:50px;border:0;padding:0'>",
                true,
            ),
        ] {
            let (mut v, _) = load(scripting, &framed(doc));
            settle(&mut v);
            click_at(&mut v, 10.0, 10.0);
            settle(&mut v);
            let s = v.paint_snapshot().expect("a page");
            assert_eq!(s.key_page, None, "{what}");
            let layer = s.list.items.iter().find_map(|i| match i {
                lode_paint::DisplayItem::PushScroll { scroll } => Some(scroll.node),
                _ => None,
            });
            match layered {
                true => assert_eq!(s.key_box, Some((layer.expect(what), 90.0)), "{what}"),
                false => assert_eq!(s.key_box, None, "{what}"),
            }
            assert_eq!(
                s.keys_taken,
                lodestone::ScrollKeys {
                    arrows: doc.contains("<input"),
                    space: doc.contains("<input"),
                    ends: doc.contains("<input"),
                    pages: false,
                },
                "{what}"
            );
        }
    });
}

#[test]
fn focus_events_bubble_and_key_repeat_resets_at_release() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<input id=a><input id=b><script>
            document.onfocusin=document.onfocusout=e=>console.log([e.type,e.target.id,e.relatedTarget?.id,e instanceof FocusEvent].join('/'));
            document.onkeydown=e=>console.log([e.key,e.repeat,e.getModifierState('Shift')].join('/'));
        </script>"#,
        );
        click_row(&mut v, 0);
        click_row(&mut v, 1);
        for pressed in [true, true, false, true, false] {
            v.send_input(InputEvent::Key {
                key: Key::Char('X'),
                modifiers: Modifiers {
                    shift: true,
                    ..Default::default()
                },
                pressed,
            });
        }
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "focusin/a//true",
                "focusout/a/b/true",
                "focusin/b/a/true",
                "X/false/true",
                "X/true/true",
                "X/false/true"
            ]
        );
    });
}

#[test]
fn canceled_pointerdown_suppresses_compatibility_mouse_until_release() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<button id=b></button><script>
            document.addEventListener('pointerdown',e=>e.preventDefault(),{once:true});
            document.onmousedown=document.onmouseup=e=>console.log(e.type);
        </script>"#,
        );
        click_row(&mut v, 0);
        assert!(v.focused_id().is_none());
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["mousedown", "mouseup"]);
    });
}

#[test]
fn live_form_lists_selection_and_cancelable_reset() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"
        <form id=f><label for=i>External</label><label>Wrap<input name=field id=i value=old></label>
        <select name=s><option value=a selected>one</option><optgroup><option value=b>two</option></optgroup></select>
        </form><textarea form=f>abc</textarea><script>
        var f=document.getElementById('f'), list=f.elements, i=list.namedItem('field'), s=list[1], o=s.options;
        console.log([list===f.elements && list.field===i && 'field' in list,list.length,list[2].form===f,i.labels.length,o.length,o[1].form===f,s.type].join(','));
        i.placeholder='hint';i.name='edited';i.readOnly=true;i.required=true;i.disabled=true;
        console.log([i.type,i.placeholder,i.hasAttribute('readonly'),i.required,i.disabled,i.name].join(','));
        i.value='new';o[1].selected=true;
        console.log([s.value,s.selectedIndex,o[0].defaultSelected,o[0].selected].join(','));
        f.onreset=e=>{f.reset();e.preventDefault()};f.reset();
        console.log(i.value+','+s.value);
        f.onreset=null;f.reset();console.log(i.value+','+s.value);
        s.value='missing';console.log(s.selectedIndex);
        s.selectedIndex=1;console.log(o[1].selected);
        s.multiple=true;o[0].selected=true;console.log([o[0].selected,o[1].selected].join(','));
        s.append(document.createElement('option'));i.remove();
        console.log([list.length,o.length].join(','));
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            [
                "true,3,true,2,2,true,select-one",
                "text,hint,true,true,true,edited",
                "b,1,true,false",
                "new,b",
                "old,a",
                "-1",
                "true",
                "true,true",
                "2,3"
            ]
        );
    })
}

#[test]
fn script_focus_selection_and_user_edits_share_the_editor() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<input id=a><input id=b><script>
        var a=document.getElementById('a'),b=document.getElementById('b');
        document.oninput=e=>console.log('input '+e.target.value);
        a.onchange=()=>console.log('change '+a.value);
        a.onblur=e=>console.log('blur '+e.relatedTarget.id);
        b.onfocus=e=>console.log('focus '+e.relatedTarget.id);
        a.focus();a.value='a😀b';a.setSelectionRange(1,3,'backward');
        console.log([document.activeElement===a,a.selectionStart,a.selectionEnd,a.selectionDirection].join(','));
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["true,1,3,backward"]);
        v.send_input(InputEvent::Text { text: "z".into() });
        assert_eq!(messages(&settle(&mut v)), ["input azb"]);
        v.evaluate_script("b.focus();b.blur();a.select();console.log(a.selectionEnd)");
        assert_eq!(
            messages(&settle(&mut v)),
            ["change azb", "blur b", "focus a", "3"]
        );
        assert!(!v.has_focus());
    })
}

#[test]
fn user_input_commits_on_blur_and_toggle_but_script_assignments_are_silent() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<input id=a><input type=checkbox id=b><script>
        document.addEventListener('input',e=>console.log('input '+e.target.id));
        document.addEventListener('change',e=>console.log('change '+e.target.id));
        document.getElementById('a').value='x';document.getElementById('b').checked=false;
        </script>"#,
        );
        assert!(messages(&events).is_empty());
        click_row(&mut v, 0);
        v.send_input(InputEvent::Text { text: "!".into() });
        click_row(&mut v, 1);
        assert_eq!(
            messages(&settle(&mut v)),
            ["input a", "change a", "input b", "change b"]
        );
    })
}

#[test]
fn routed_tasks_clone_templates_delegate_clicks_and_restore_filters() {
    fn check(v: &mut View, path: &str, rows: &[(&str, [u8; 4])]) {
        let events = settle(v);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(v.url().unwrap().as_str(), format!("https://a.test{path}"));
        let titles = v
            .mutate(|dom| {
                let list = dom.element_by_id("tasks").unwrap();
                dom.children(list)
                    .iter()
                    .map(|&row| dom.text_content(row))
                    .collect::<Vec<_>>()
            })
            .unwrap();
        assert_eq!(titles, rows.iter().map(|row| row.0).collect::<Vec<_>>());
        let frame = v.render();
        for row in 0..2 {
            let color = rows.get(row).map_or([255; 4], |r| r.1);
            let y = 110 + 50 * row as u32;
            assert!(
                is(&frame, 8, y, color),
                "{path} row {row}: {:?}",
                px(&frame, 8, y)
            );
        }
    }

    big_stack(|| {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view(
            ViewConfig {
                width: 200,
                height: 300,
                scale_factor: 1.,
            },
            Box::new(AllowAll),
        );
        v.load_html(include_str!("pages/routed-tasks.html"), url());
        check(&mut v, "/all", &[]);
        click_row(&mut v, 0);
        for title in ["Milk", "Tea"] {
            v.send_input(InputEvent::Text { text: title.into() });
            key(&mut v, Key::Enter);
        }
        check(&mut v, "/all", &[("Milk", RED), ("Tea", RED)]);
        click_at(&mut v, 100., 125.);
        check(&mut v, "/all", &[("Milk", BLUE), ("Tea", RED)]);
        click_at(&mut v, 90., 75.);
        check(&mut v, "/open", &[("Tea", RED)]);
        click_at(&mut v, 150., 75.);
        check(&mut v, "/open#done", &[("Milk", BLUE)]);
        v.go_back().unwrap();
        check(&mut v, "/open", &[("Tea", RED)]);
        v.go_back().unwrap();
        check(&mut v, "/all", &[("Milk", BLUE), ("Tea", RED)]);
        v.go_forward().unwrap();
        check(&mut v, "/open", &[("Tea", RED)]);
    });
}

#[test]
fn fixed_navigator_and_page_lifecycle() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<script>
            let n=navigator;
            console.log([n.userAgent,n.appName,n.appVersion,n.platform,n.vendor,n.language,n.languages.join('/'),n.onLine,n.cookieEnabled,n.hardwareConcurrency,n.maxTouchPoints,n.webdriver].join(','));
            onload=()=>console.log('load');
            onpageshow=e=>console.log(e.type,e.persisted,e.isTrusted);
            onpagehide=e=>console.log(e.type,e.persisted,e.isTrusted);
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        let ua = lode_net::DEFAULT_USER_AGENT;
        assert_eq!(
            messages(&events),
            [
                format!(
                    "{ua},Netscape,{},,,en-US,en-US/en,true,false,2,0,false",
                    &ua["Mozilla/".len()..]
                ),
                "load".into(),
                "pageshow false true".into()
            ]
        );
        v.evaluate_script("location.hash='same'");
        assert!(messages(&settle(&mut v)).is_empty());
        v.load_html("<p>new", url());
        assert_eq!(messages(&settle(&mut v)), ["pagehide false true"]);
    })
}

#[test]
fn modal_top_layer_backdrop_inert_focus_cancel_and_submission() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"
        <style>#cover{position:fixed;inset:0;background:red;z-index:9999;height:300px}
        dialog{background:lime;inset:20px auto auto 20px;width:90px;height:80px;padding:0;border:0;margin:0}
        dialog::backdrop{background:blue}</style>
        <div id=cover></div><button id=outside>Outside</button>
        <section style='overflow:hidden;transform:translateX(130px);height:0'>
        <dialog><form method=dialog><button value=ok>Done</button></form></dialog></section>
        <script>
        const d=document.querySelector('dialog'),out=document.querySelector('#outside');
        d.addEventListener('cancel',e=>{console.log('cancel');e.preventDefault()},{once:true});
        d.addEventListener('close',()=>console.log('closed',d.returnValue));
        out.focus();d.showModal();out.focus();
        console.log(d.open,d.matches(':modal'),document.activeElement===out,document.elementFromPoint(5,5)===d);
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["true true false true"]);
        let f = v.render();
        assert_eq!(px(&f, 5, 5), [0, 0, 255, 255]);
        assert_eq!(px(&f, 30, 90), [0, 255, 0, 255]);
        key(&mut v, Key::Escape);
        assert_eq!(messages(&settle(&mut v)), ["cancel"]);
        v.evaluate_script("d.querySelector('form').requestSubmit(d.querySelector('button'));console.log(d.open,document.activeElement===out)");
        let events = settle(&mut v);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["false true", "closed ok"]);
        assert!(navigations(&events).is_empty());
        assert_eq!(px(&v.render(), 5, 5), [255, 0, 0, 255]);
        v.evaluate_script("d.showModal()");
        key(&mut v, Key::Escape);
        assert_eq!(messages(&settle(&mut v)), ["closed ok"]);
    })
}

#[test]
fn popover_button_nested_light_dismiss_and_paint() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<style>
        [popover]{position:fixed;inset:100px auto auto 40px;background:lime;width:100px;height:60px;border:0;padding:0;margin:0}
        </style>
        <button popovertarget=p>Open</button>
        <div popover id=p><span id=n popover>Nested</span></div>
        <div id=other popover=manual></div>
        <script>
        const p=document.getElementById("p"),n=document.getElementById('n'),other=document.getElementById('other');
        p.addEventListener("beforetoggle",e=>console.log("will",e.newState));
        p.addEventListener("toggle",e=>console.log("now",e.newState));
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        click_row(&mut v, 0);
        let e = settle(&mut v);
        assert_eq!(messages(&e), ["will open", "now open"], "{e:?}");
        assert_eq!(px(&v.render(), 45, 115), [0, 255, 0, 255]);
        v.evaluate_script(
            "n.showPopover();console.log(document.querySelectorAll(':popover-open').length)",
        );
        key(&mut v, Key::Escape);
        v.evaluate_script("console.log(p.matches(':popover-open'),n.matches(':popover-open'));other.showPopover()");
        assert_eq!(messages(&settle(&mut v)), ["2", "true false"]);
        click_at(&mut v, 180., 255.);
        v.evaluate_script("console.log(other.matches(':popover-open'))");
        assert_eq!(
            messages(&settle(&mut v)),
            ["will closed", "true", "now closed"]
        );
    });
}

#[test]
fn canvas_paints_and_reads_pixels_across_state_changes() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<canvas></canvas><script>
        const c=document.querySelector("canvas"),g=c.getContext("2d");
        console.log(c.width,c.height,g===c.getContext("2d"));
        c.width=100;c.height=80;
        g.fillStyle="red";g.fillRect(0,0,100,60);
        g.save();g.translate(10,10);g.beginPath();g.rect(0,0,10,10);g.clip();
        g.fillStyle="blue";g.fillRect(0,0,40,40);g.restore();
        let grad=g.createLinearGradient(0,0,100,0);grad.addColorStop(0,'#fff');grad.addColorStop(1,"black");
        g.fillStyle=grad;g.fillRect(0,60,100,20);
        let b=g.createImageData(1,1);b.data.set([2,4,6,255]);g.putImageData(b,5,5);
        console.log(g.getImageData(5,5,1,1).data.join(),c.toDataURL().startsWith("data:image/png;base64,"));
        g.font="14px sans-serif";g.fillStyle="black";g.fillText("Text",50,20);
        console.log(g.measureText("Text").width>5);
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            ["300 150 true", "2,4,6,255 true", "true"]
        );
        let f = v.render();
        assert_eq!(px(&f, 15, 15), [0, 0, 255, 255]);
        assert_eq!(px(&f, 25, 25), [255, 0, 0, 255]);
        assert!(px(&f, 3, 70)[0] > px(&f, 95, 70)[0]);
        v.evaluate_script("g.fillStyle='lime';g.fillRect(0,0,10,10)");
        settle(&mut v);
        assert_eq!(px(&v.render(), 5, 5), [0, 255, 0, 255]);
        v.evaluate_script(
            "c.width=c.width;console.log(g.fillStyle,g.getImageData(1,1,1,1).data.join())",
        );
        assert_eq!(messages(&settle(&mut v)), ["#000000 0,0,0,0"]);
    });
}

#[test]
fn pointer_boundaries_rehit_after_layout_and_middle_activation() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<section id=s><div id=a></div><div id=b></div></section><script>
        for(const n of ["s","a","b"]) for(const t of ["mouseenter","mouseleave","pointerout","pointerover","auxclick"]){
            document.getElementById(n).addEventListener(t,e=>{if(e.target===e.currentTarget)
                console.log(n,t,e.relatedTarget?.id??"-",e.bubbles,e.button)});
        }</script>"#,
        );
        v.send_input(InputEvent::PointerMove { x: 10., y: 15. });
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "a pointerover - true -1",
                "s mouseenter - false 0",
                "a mouseenter - false 0"
            ]
        );
        assert!(v.evaluate_script("document.getElementById('a').style.display='none'"));
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "a pointerout b true -1",
                "a mouseleave b false 0",
                "b pointerover a true -1",
                "b mouseenter a false 0"
            ]
        );
        let (button, modifiers) = (PointerButton::Middle, Modifiers::default());
        v.send_input(InputEvent::PointerDown {
            x: 10.,
            y: 15.,
            button,
            modifiers,
        });
        v.send_input(InputEvent::PointerUp {
            x: 10.,
            y: 15.,
            button,
            modifiers,
        });
        assert_eq!(messages(&settle(&mut v)), ["b auxclick - true 1"]);
    });
}

#[test]
fn validation_blocks_submit_and_invalid_cancellation_suppresses_reporting() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<form><input id=x required><button>Send</button></form>
        <script>
        const f=document.forms[0],x=f.querySelector("input");
        x.oninvalid=e=>console.log(e.type,e.bubbles,e.cancelable);
        f.onsubmit=e=>{e.preventDefault();console.log("submit")};
        f.requestSubmit();
        </script>"#,
        );
        assert_eq!(messages(&events), ["invalid false true"]);
        click_row(&mut v, 1);
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["invalid false true"]);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::ValidationMessage { .. }))
        );
        assert_eq!(v.focused_id().as_deref(), Some("x"));
        assert!(v.evaluate_script("x.oninvalid=e=>e.preventDefault();f.requestSubmit();f.noValidate=true;f.requestSubmit()"));
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["submit"]);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ViewEvent::ValidationMessage { .. }))
        );
    });
}

#[test]
fn editable_selection_and_caret_paint_and_follow_trusted_input() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div id=e contenteditable>abcd</div><script>
        let e=document.getElementById("e");
        // A page may replace Array methods between two trusted key events.
        for(const name of ["push","pop","indexOf","find"]){
            const original=Array.prototype[name];
            Array.prototype[name]=function(...args){
                if(Object.getPrototypeOf(this)===null)console.log("private editor list",name);
                return Reflect.apply(original,this,args);
            };
        }
        e.onbeforeinput=ev=>{if(ev.data==="no")ev.preventDefault()};
        e.oninput=ev=>console.log(ev.inputType,ev.data);
        </script>"#,
        );
        let before = v.render();
        click_at(&mut v, 1., 7.);
        let caret = v.render();
        assert!(before.rgba != caret.rgba);
        v.send_input(InputEvent::Text { text: "no".into() });
        key(&mut v, Key::Home);
        key(&mut v, Key::ArrowRight);
        v.send_input(InputEvent::Text { text: "Z".into() });
        assert!(v.evaluate_script(
            "console.log(e.textContent,getSelection().anchorOffset,e.isContentEditable)"
        ));
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            ["insertText Z", "aZbcd 2 true"],
            "{events:?}"
        );
        key(&mut v, Key::Backspace);
        key(&mut v, Key::Delete);
        let unselected = v.render();
        assert!(v.evaluate_script(
            "document.execCommand('selectAll');console.log(getSelection().toString())"
        ));
        assert!(v.render().rgba != unselected.rgba);
        key(&mut v, Key::End);
        key(&mut v, Key::Enter);
        v.send_input(InputEvent::Text { text: "two".into() });
        assert!(v.evaluate_script(
            "console.log(e.querySelector('p')?.textContent,document.execCommand('bold'))"
        ));
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            [
                "deleteContentBackward null",
                "deleteContentForward null",
                "acd",
                "insertParagraph null",
                "insertText two",
                "two false"
            ],
            "{events:?}"
        );
    });
}
#[test]
fn editable_plaintext_and_design_mode() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<div id=a contenteditable=plaintext-only>ab<span contenteditable=false>q</span></div>
        <script>
        const a=document.getElementById('a');a.focus();
        getSelection().collapse(a.firstChild,1);
        document.execCommand('insertParagraph');
        console.log(a.contentEditable,a.firstChild.data.length,a.lastChild.isContentEditable);
        document.designMode='on';
        console.log(document.designMode,document.body.isContentEditable);
        </script>"#,
        );
        assert_eq!(
            messages(&events),
            ["plaintext-only 3 false", "on true"],
            "{events:?}"
        );
        assert!(v.evaluate_script("document.designMode='off'"));
    });
}

#[test]
fn drag_store_changes_access_on_each_dispatch() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<div id=a draggable=true>source</div><div id=b>target</div><script>
        let a=document.getElementById('a'),b=document.getElementById('b'),held;
        a.ondragstart=e=>{let t=e.dataTransfer; t.setData('text','payload'); t.effectAllowed='copy';console.log(e instanceof DragEvent,a.draggable)};
        a.ondrag=()=>console.log('drag');
        b.ondragenter=()=>console.log('enter');
        b.ondragover=e=>{held=e.dataTransfer;held.setData('text','wrong');console.log(held.types[0],held.getData('text')==='');e.preventDefault()};
        b.ondrop=e=>{console.log(e.dataTransfer.getData('text'),held.getData('text')==='');held=e.dataTransfer};
        a.ondragend=e=>console.log(e.dataTransfer.dropEffect,held.getData('text')==='');
        </script>"#,
        );
        assert!(messages(&events).is_empty(), "{events:?}");
        let button = PointerButton::Primary;
        let modifiers = Modifiers::default();
        v.send_input(InputEvent::PointerDown {
            x: 10.,
            y: 10.,
            button,
            modifiers,
        });
        v.send_input(InputEvent::PointerMove { x: 10., y: 70. });
        v.send_input(InputEvent::PointerUp {
            x: 10.,
            y: 70.,
            button,
            modifiers,
        });
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            [
                "true true",
                "drag",
                "enter",
                "text/plain true",
                "payload true",
                "copy true"
            ],
            "{events:?}"
        );
    })
}
#[test]
fn clipboard_text_and_cancelation_use_host_events() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div contenteditable>abc</div><script>
        let e=document.querySelector('div');
        const setText=Function.call.bind(DataTransfer.prototype.setData);
        const getText=Function.call.bind(DataTransfer.prototype.getData);
        DataTransfer.prototype.setData=DataTransfer.prototype.getData=()=>{throw Error("unexpected hook")};
        e.oncopy=ev=>{setText(ev.clipboardData,'text','custom');ev.preventDefault()};
        e.oncut=ev=>console.log(ev instanceof ClipboardEvent);
        e.onpaste=ev=>{let v=getText(ev.clipboardData,'text/plain');console.log(v);if(v==='stop')ev.preventDefault()};
        e.oninput=ev=>console.log(ev.inputType,e.textContent);
        </script>"#,
        );
        click_row(&mut v, 0);
        let ctrl = |v: &mut View, c| {
            v.send_input(InputEvent::Key {
                key: Key::Char(c),
                modifiers: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
                pressed: true,
            })
        };
        ctrl(&mut v, 'a');
        ctrl(&mut v, 'c');
        ctrl(&mut v, 'x');
        ctrl(&mut v, 'v');
        v.send_input(InputEvent::Text {
            text: "stop".into(),
        });
        v.send_input(InputEvent::Paste { text: "ok".into() });
        let events = settle(&mut v);
        let copy: Vec<_> = events
            .iter()
            .filter_map(|e| {
                if let ViewEvent::CopyRequested { text } = e {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(copy, ["custom", "abc"], "{events:?}");
        assert_eq!(
            messages(&events),
            ["true", "deleteByCut ", "stop", "ok", "insertFromPaste ok"],
            "{events:?}"
        );
    })
}

#[test]
fn permission_host_requires_real_input_and_fullscreen_is_a_layer() {
    big_stack(|| {
        use lodestone::{WebDecision, WebRequest};
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mock = std::sync::Arc::new(lode_net::MockFetcher::new());
        mock.respond(url().as_str(),200,&[("Content-Type","text/html")],(r#"<!doctype html><style>body{margin:0}div{height:50px;background:red}div:fullscreen{background:blue}</style>
        <div></div><script>
        let d=document.querySelector('div');
        document.onfullscreenchange=()=>console.log('changed',!!document.fullscreenElement);
        d.onfullscreenerror=()=>console.log('blocked');
        d.onclick=()=>d.requestFullscreen().catch(()=>{});
        d.click();
        navigator.clipboard.writeText('fake').catch(e=>console.log(e.name));
        navigator.clipboard.readText().then(s=>console.log(s));
        navigator.permissions.query({name:'geolocation'}).then(p=>console.log(p.state));
        </script>"#).as_bytes());
        let mut v = engine.create_view_with(
            ViewConfig {
                width: 200,
                height: 200,
                scale_factor: 1.,
            },
            lodestone::ViewServices {
                delegate: Box::new(Permissions),
                fetcher: Some(mock),
                policy: None,
            },
        );
        v.set_permission_handler(|event| match event {
            ViewEvent::WebPermission { origin, request } if origin == "https://a.test" => {
                match request {
                    WebRequest::ReadClipboard => WebDecision::Text("read".into()),
                    WebRequest::Query(_) => WebDecision::Prompt,
                    _ => WebDecision::Grant,
                }
            }
            _ => WebDecision::Deny,
        });
        v.set_load_mode(lodestone::LoadMode::Immediate);
        v.load_url(url().as_str());
        let events = settle(&mut v);
        let logs = messages(&events);
        for k in ["blocked", "NotAllowedError", "read", "prompt"] {
            assert!(logs.iter().any(|s| s == k), "{events:?}")
        }
        assert_eq!(px(&v.render(), 30, 30), RED);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert!(
            messages(&events).contains(&"changed true".to_owned()),
            "{events:?}"
        );
        assert_eq!(px(&v.render(), 100, 160), BLUE);
        key(&mut v, Key::Escape);
        let events = settle(&mut v);
        assert!(
            messages(&events).contains(&"changed false".to_owned()),
            "{events:?}"
        );
        assert_eq!(px(&v.render(), 30, 30), RED);
        v.evaluate_script("d.onclick=()=>navigator.clipboard.writeText('real')");
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert!(events.iter().any(|e|matches!(e,ViewEvent::WebPermission{request:WebRequest::WriteClipboard(t),..} if t=="real")),"{events:?}");
    })
}
#[test]
fn permission_headless_denies_every_access() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<script>
        navigator.permissions.query({name:'notifications'}).then(s=>console.log(s.state));
        navigator.permissions.query({name:'unknown'}).catch(e=>console.log(e.name));
        navigator.clipboard.readText().catch(e=>console.log(e.name));
        navigator.clipboard.read().catch(e=>console.log(e.name));
        console.log(document.fullscreenEnabled);
        </script>"#,
        );
        let logs = messages(&events);
        for k in ["denied", "TypeError", "NotAllowedError", "false"] {
            assert!(logs.iter().any(|s| s == k), "{events:?}")
        }
    })
}

#[test]
fn inline_svg_is_an_atomic_image_and_redraws() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<svg id=s viewBox="0 0 20 10" style="display:block;width:100px;height:50px"><rect id=r x="1" y="1" width="12" height="8" fill="red"/></svg>
        <script>
        let r=document.getElementById("r"), s=document.getElementById("s");
        r.className.baseVal="shape";r.dataset.n="1";
        let b=r.getBBox();
        console.log(r instanceof SVGElement,r.className.animVal,r.dataset.n,b.x,b.y,b.width,b.height, document.elementFromPoint(25,25)===s);
        </script>"#,
        );
        assert_eq!(
            messages(&events),
            ["true shape 1 1 1 12 8 true"],
            "{events:?}"
        );
        assert_eq!(px(&v.render(), 25, 25), RED);
        v.evaluate_script("r.setAttribute('fill','blue')");
        settle(&mut v);
        assert_eq!(px(&v.render(), 25, 25), BLUE);
        v.evaluate_script("r.setAttribute('style','fill:red')");
        settle(&mut v);
        assert_eq!(px(&v.render(), 25, 25), RED);
    })
}

/// Pages (python.org's menu, Modernizr) take the attributes for a touch screen. Checked against
/// Chromium without one.
#[test]
fn touch_handler_attributes_need_a_touch_screen() {
    big_stack(|| {
        for (points, expected) in [
            (0, "false false false false function NotSupportedError"),
            (1, "true true true true function TouchEvent"),
        ] {
            let (_, events) = load_on(
                points,
                true,
                r#"<div id=d></div><script>
                let made;
                try { made = document.createEvent("TouchEvent").constructor.name } catch (e) { made = e.name }
                console.log("ontouchstart" in window, "ontouchmove" in document, "ontouchend" in d,
                    "ontouchcancel" in SVGElement.prototype, typeof TouchEvent, made);
                </script>"#,
            );
            assert_eq!(messages(&events), [expected]);
        }
    });
}

#[test]
fn touches_preserve_target_cancel_defaults_and_replay_only_taps() {
    use lodestone::TouchPhase::*;
    big_stack(|| {
        let (mut v, events) = load_on(
            2,
            true,
            r#"<div id=d style="touch-action:none"></div><section style="height:1200px"></section>
        <script>
        console.log(navigator.maxTouchPoints);
        const d=document.getElementById("d");
        d.ontouchstart=e=>console.log(e instanceof TouchEvent,e.touches instanceof TouchList,e.changedTouches[0] instanceof Touch,
            e.touches.length,e.targetTouches.length,e.changedTouches.item(0).identifier,e.isTrusted);
        d.addEventListener("pointerdown",e=>console.log(e.pointerType,e.isPrimary));
        d.addEventListener("touchend",e=>console.log("end",e.touches.length));
        d.onclick=()=>console.log("clicked");
        </script>"#,
        );
        assert_eq!(messages(&events), ["2"], "{events:?}");
        v.evaluate_script("console.log(navigator.maxTouchPoints)");
        v.send_touch(Start, 7, 10., 35.);
        v.send_touch(End, 7, 10., 35.);
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            [
                "2",
                "touch true",
                "true true true 1 1 7 true",
                "end 0",
                "clicked"
            ],
            "{events:?}"
        );
        v.send_touch(Start, 2, 25., 35.);
        v.send_touch(Start, 3, 25., 35.);
        v.send_touch(Start, 4, 25., 35.);
        v.send_touch(Cancel, 3, 25., 35.);
        v.send_touch(Move, 2, 25., 5.);
        v.send_touch(End, 2, 25., 5.);
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            [
                "touch true",
                "true true true 1 1 2 true",
                "touch false",
                "true true true 2 2 3 true",
                "end 0"
            ]
        );
        assert_eq!(v.scroll_y(), 0.);
        v.evaluate_script("d.addEventListener('touchstart',e=>e.preventDefault())");
        v.send_touch(Start, 5, 25., 25.);
        v.send_touch(End, 5, 25., 25.);
        assert!(!messages(&settle(&mut v)).iter().any(|m| m == "clicked"));
        v.send_touch(Start, 5, 25., 200.);
        v.send_touch(Move, 5, 25., 100.);
        v.send_touch(End, 5, 25., 100.);
        assert!(v.scroll_y() > 0.);
    })
}

#[test]
fn hidden_view_pauses_frames_and_throttles_timers() {
    big_stack(|| {
        use std::time::{Duration, Instant};
        let (mut v, _) = load(true, "<div></div>");
        let now = Instant::now();
        v.evaluate_script("document.addEventListener('visibilitychange',()=>console.log(document.visibilityState,document.hidden));requestAnimationFrame(()=>console.log('raf'));setTimeout(()=>console.log('timer'),1)");
        v.set_visible(false);
        v.set_visible(false);
        v.pump(now);
        v.pump(now + Duration::from_millis(450));
        assert_eq!(messages(&v.drain_events()), ["hidden true"]);
        v.pump(now + Duration::from_millis(1050));
        assert_eq!(messages(&v.drain_events()), ["timer"]);
        v.set_visible(true);
        v.pump(now + Duration::from_millis(1100));
        let events = v.drain_events();
        assert_eq!(messages(&events), ["visible false", "raf"], "{events:?}");
    })
}

#[test]
fn visual_viewport_and_smooth_scrolling_finish_once() {
    big_stack(|| {
        use std::time::{Duration, Instant};
        let (mut v, events) = load(
            true,
            r#"<style>html{scroll-behavior:smooth}</style><section style="height:1300px"></section>
        <script>
        const vv=visualViewport;
        console.log(vv.width,vv.height,vv.scale,vv.offsetTop);
        vv.onresize=()=>console.log("resized",vv.width);
        vv.onscroll=()=>console.log("scroll");
        document.addEventListener("scrollend",()=>console.log("end",vv.pageTop));
        </script>"#,
        );
        assert_eq!(messages(&events), ["200 300 1 0"], "{events:?}");
        v.resize(ViewConfig {
            width: 240,
            height: 300,
            scale_factor: 1.,
        });
        v.evaluate_script("scrollTo(0,200)");
        let now = Instant::now();
        v.pump(now);
        assert_eq!(v.scroll_y(), 0.);
        v.pump(now + Duration::from_millis(125));
        assert!((v.scroll_y() - 100.).abs() < 1.);
        v.pump(now + Duration::from_millis(300));
        assert_eq!(v.scroll_y(), 200.);
        let events = v.drain_events();
        assert_eq!(
            messages(&events),
            ["resized 240", "scroll", "scroll", "end 200"],
            "{events:?}"
        );
        v.evaluate_script("scrollBy({top:100,behavior:'instant'})");
        assert_eq!(v.scroll_y(), 300.);
    })
}

/// With a compositor that glides the page, a smooth scroll script asks for is announced in the
/// snapshot rather than animated by the view; the view adopts the compositor's offsets and
/// fires `scrollend` once, at the target.
#[test]
fn a_smooth_scroll_of_the_page_is_left_to_a_compositor_that_glides() {
    big_stack(|| {
        use std::time::{Duration, Instant};
        let (mut v, _) = load(
            true,
            r#"<style>html{scroll-behavior:smooth}</style><section style="height:1300px"></section>
        <script>
        document.addEventListener("scrollend",()=>console.log("end",scrollY));
        </script>"#,
        );
        v.set_compositor_glides(true);
        assert_eq!(v.paint_snapshot().expect("a page").glide, None);
        v.evaluate_script("scrollTo(0,200)");
        let now = Instant::now();
        v.pump(now);
        v.pump(now + Duration::from_millis(300));
        assert_eq!(v.scroll_y(), 0., "the view does not move the page itself");
        assert_eq!(v.paint_snapshot().expect("a page").glide, Some((1, 200.)));
        // The compositor's offsets on the way: no scrollend until the target.
        v.scroll_page_to(120.);
        v.pump(now + Duration::from_millis(350));
        assert!(
            !messages(&v.drain_events())
                .iter()
                .any(|m| m.starts_with("end"))
        );
        v.scroll_page_to(200.);
        v.pump(now + Duration::from_millis(400));
        v.pump(now + Duration::from_millis(450));
        assert_eq!(messages(&v.drain_events()), ["end 200"]);
        // A second one is a new glide; an instant one still moves the page at once.
        v.evaluate_script("scrollTo(0,500)");
        assert_eq!(v.paint_snapshot().expect("a page").glide, Some((2, 500.)));
        v.evaluate_script("scrollBy({top:100,behavior:'instant'})");
        assert_eq!(v.scroll_y(), 300.);
        // A page that cannot scroll on the compositor (a wheel listener that may cancel)
        // animates its glides in the view as before.
        let (mut v, _) = load(
            true,
            r#"<style>html{scroll-behavior:smooth}</style><section style="height:1300px"></section>
        <script>addEventListener('wheel', e => {}, {passive: false})</script>"#,
        );
        v.set_compositor_glides(true);
        assert_eq!(v.paint_snapshot().expect("a page").scroll_limit, None);
        v.evaluate_script("scrollTo(0,200)");
        let now = Instant::now();
        v.pump(now);
        v.pump(now + Duration::from_millis(300));
        assert_eq!(v.scroll_y(), 200.);
        assert_eq!(v.paint_snapshot().expect("a page").glide, None);
        // A glide handed over before the page stopped scrolling on the compositor is taken
        // back by the view at the next paint.
        let (mut v, _) = load(
            true,
            r#"<style>html{scroll-behavior:smooth}</style><section style="height:1300px"></section>"#,
        );
        v.set_compositor_glides(true);
        v.paint_snapshot().expect("a page");
        v.evaluate_script("scrollTo(0,200)");
        v.evaluate_script("addEventListener('wheel', e => {}, {passive: false})");
        assert_eq!(v.paint_snapshot().expect("a page").scroll_limit, None);
        let now = Instant::now();
        v.pump(now);
        v.pump(now + Duration::from_millis(300));
        assert_eq!(v.scroll_y(), 200.);
    })
}

#[test]
fn a_smooth_scroll_of_a_box_is_left_to_a_compositor_that_glides() {
    big_stack(|| {
        use std::time::{Duration, Instant};
        const BOXES: &str = r#"<style>.b{height:100px;overflow:auto}.b div{height:600px}</style>
        <div class=b id=b><div></div></div>
        <div class=b id=c style="overflow-x:hidden;width:100px"><div style="width:400px"></div></div>
        <section style="height:1300px"></section>
        <script>
        var b=document.getElementById("b"), c=document.getElementById("c");
        b.addEventListener("scrollend",()=>console.log("end",b.scrollTop));
        </script>"#;
        let top = |v: &mut lodestone::View, id: &str| {
            v.evaluate_script_string(&format!("{id}.scrollLeft+','+{id}.scrollTop"))
                .unwrap_or_default()
        };
        let (mut v, _) = load(true, BOXES);
        v.set_compositor_glides(true);
        assert_eq!(v.paint_snapshot().expect("a page").box_glide, None);
        v.evaluate_script("b.scrollTo({top:200,behavior:'smooth'})");
        let now = Instant::now();
        v.pump(now);
        v.pump(now + Duration::from_millis(300));
        assert_eq!(top(&mut v, "b"), "0,0", "the view leaves the box");
        let (count, node, to) = v
            .paint_snapshot()
            .expect("a page")
            .box_glide
            .expect("handed");
        assert_eq!((count, to), (1, (0., 200.)));
        // The compositor's offsets on the way: no scrollend until the target.
        v.scroll_layer_to(node, 0., 120.);
        v.pump(now + Duration::from_millis(350));
        assert!(
            !messages(&v.drain_events())
                .iter()
                .any(|m| m.starts_with("end"))
        );
        v.scroll_layer_to(node, 0., 200.);
        v.pump(now + Duration::from_millis(400));
        v.pump(now + Duration::from_millis(450));
        assert_eq!(messages(&v.drain_events()), ["end 200"]);
        // A box the user cannot scroll sideways, scrolled sideways: the view glides it.
        v.evaluate_script("c.scrollTo({left:50,behavior:'smooth'})");
        let now = Instant::now();
        v.pump(now);
        v.pump(now + Duration::from_millis(300));
        assert_eq!(top(&mut v, "c"), "50,0");
        assert_eq!(
            v.paint_snapshot().expect("a page").box_glide.map(|g| g.0),
            Some(1)
        );
        // A glide the compositor does not start is taken back by the view.
        v.evaluate_script("b.scrollTo({top:50,behavior:'smooth'})");
        let now = Instant::now();
        v.pump(now);
        assert_eq!(
            v.paint_snapshot().expect("a page").box_glide.map(|g| g.0),
            Some(2)
        );
        v.pump(now + Duration::from_millis(550));
        v.pump(now + Duration::from_millis(900));
        assert_eq!(top(&mut v, "b"), "0,50");
    })
}

#[test]
fn custom_highlight_paints_live_and_static_ranges_in_priority_order() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<style>
            #words{font:24px/40px monospace}
            #words::highlight(ink){background-color:red;color:white;text-decoration:underline lime 2px;text-shadow:3px 1px black}
            ::highlight(note){background-color:blue}
            #words::selection{background-color:lime}
        </style>
        <div id=words>MMMMMMMMM</div>
        <script>
        const box=document.getElementById("words"), text=box.firstChild;
        const live=new Range();live.setStart(text,0);live.setEnd(text,4);
        const fixed=new StaticRange({startContainer:text,startOffset:0,endContainer:text,endOffset:2});
        const ink=new Highlight(live), note=new Highlight(fixed);
        note.type="spelling-error";
        CSS.highlights.set("ink",ink).set("note",note);
        console.log(CSS.highlights.size,ink.has(live),note.type,[...note][0]===fixed);
        </script>"#,
        );
        assert_eq!(
            messages(&events),
            ["2 true spelling-error true"],
            "{events:?}"
        );
        let frame = v.render();
        assert_eq!(px(&frame, 5, 2), BLUE);
        assert_eq!(px(&frame, 39, 2), RED);
        assert!(frame.rgba.chunks_exact(4).any(|p| p == [0, 255, 0, 255]));
        v.evaluate_script("ink.priority=2");
        settle(&mut v);
        assert_eq!(px(&v.render(), 5, 2), RED);
        v.evaluate_script("live.setStart(text,2)");
        settle(&mut v);
        assert_eq!(px(&v.render(), 5, 2), BLUE);
        v.evaluate_script("CSS.highlights.delete('note');live.selectNodeContents(box)");
        settle(&mut v);
        assert_eq!(px(&v.render(), 92, 2), RED);
        v.select_all();
        assert_eq!(px(&v.render(), 92, 2), [0, 255, 0, 255]);
        v.clear_selection();
        assert_eq!(px(&v.render(), 92, 2), RED);
        v.evaluate_script("live.setStart(text,2);live.setEnd(text,4);text.insertData(0,'MM');console.log(live.startOffset,fixed.startOffset)");
        let events = settle(&mut v);
        assert_eq!(messages(&events), ["4 0"], "{events:?}");
        assert_eq!(px(&v.render(), 68, 2), RED);
        assert_ne!(px(&v.render(), 39, 2), RED);
        v.evaluate_script("ink.clear()");
        settle(&mut v);
        assert_ne!(px(&v.render(), 68, 2), RED);
    })
}

#[test]
fn highlight_registry_checks_limits_without_losing_the_previous_state() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<script>
        let h=new Highlight();
        for(let i=0;i<64;i++)h.add(new Range());
        try{h.add(new Range())}catch(e){console.log(e.name,h.size)}
        for(let i=0;i<4;i++)CSS.highlights.set('m'+i,h);
        try{CSS.highlights.set('another',h)}catch(e){console.log(e.name,CSS.highlights.size)}
        CSS.highlights.clear();
        for(let i=0;i<32;i++)CSS.highlights.set('a'+i,new Highlight());
        try{CSS.highlights.set('b',new Highlight())}catch(e){console.log(e.name,CSS.highlights.size)}
        </script>"#,
        );
        assert_eq!(
            messages(&events),
            [
                "QuotaExceededError 64",
                "QuotaExceededError 4",
                "QuotaExceededError 32"
            ],
            "{events:?}"
        );
    })
}

#[test]
fn scripted_table_and_live_options_reach_layout() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<body><style>table{border-spacing:0}td{background:red;width:48px;height:20px}</style>
        <script>
        const t=document.createElement("table");document.body.append(t);t.insertRow().insertCell();
        const s=document.createElement("select");document.body.append(s);
        let changes=0;s.onchange=()=>changes++;
        s.add(new Option("old","a"));s.add(new Option("new","b"));s.selectedIndex=1;
        console.log(s.options[1].selected,s.value,changes);
        </script>"#,
        );
        assert_eq!(messages(&events), ["true b 0"]);
        assert_eq!(px(&v.render(), 12, 10), RED);
    })
}

#[test]
fn image_completion_follows_the_core_and_source_changes() {
    big_stack(|| {
        let (mut v, mut ev) = load(
            true,
            r#"<body><script>
        const img=new Image(20,30);
        const good="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
        img.onload=()=>console.log("loaded",img.currentSrc===good,img.complete,img.naturalWidth,img.naturalHeight);
        img.onerror=()=>console.log("broken");
        img.srcset=good+" 1x";img.src="bad.png";document.body.append(img);
        img.decode().then(()=>console.log("decoded"),e=>console.log(e.name));
        </script>"#,
        );
        ev.extend(settle(&mut v));
        assert_eq!(messages(&ev), ["loaded true true 1 1", "decoded"]);
        v.evaluate_script("img.decode().catch(e=>console.log(e.name)); img.srcset='';img.src='data:image/gif;base64,AAAA'");
        let mut ev = settle(&mut v);
        ev.extend(settle(&mut v));
        let m = messages(&ev);
        assert_eq!(m.iter().filter(|x| *x == "broken").count(), 1, "{m:?}");
        assert!(m.iter().any(|x| x == "EncodingError"), "{m:?}");
    })
}

#[test]
fn video_placeholder_uses_no_network() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<video src="https://blocked.test/a" style="background:red;display:block"></video>"#,
        );
        assert_eq!(px(&v.render(), 125, 145), RED);
        assert_ne!(px(&v.render(), 125, 155), RED);
        assert_eq!(v.image_stats().urls, 0);
    })
}

#[test]
fn connectivity_and_rounded_screen_follow_the_view() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<script>
        navigator.storage.estimate().catch(e=>console.log(e.name));
        console.log(navigator.onLine,screen.width,screen.height,screen.orientation.type);
        screen.orientation.onchange=()=>console.log(screen.orientation.type,screen.width);
        onoffline=()=>console.log("offline",navigator.onLine);ononline=()=>console.log("online");
        </script>"#,
        );
        assert!(messages(&ev).contains(&"SecurityError".into()), "{ev:?}");
        v.set_online(false);
        v.set_online(false);
        v.set_online(true);
        v.resize(ViewConfig {
            width: 534,
            height: 222,
            scale_factor: 1.,
        });
        assert_eq!(
            messages(&settle(&mut v)),
            ["offline false", "online", "landscape-primary 500"]
        );
    })
}

#[test]
fn transferred_canvas_is_visible_and_resizes() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<canvas width=60 height=60></canvas><script>
 const el=document.querySelector('canvas'),o=el.transferControlToOffscreen(),g=o.getContext("2d");
 g.fillStyle='red';g.fillRect(0,0,55,55);console.log(g.canvas===o);
 </script>"#,
        );
        assert_eq!(messages(&ev), ["true"]);
        assert_eq!(px(&v.render(), 25, 25), RED);
        v.evaluate_script("o.width=70");
        assert_ne!(px(&v.render(), 25, 25), RED);
    });
}

#[test]
fn captures_pointer_across_rows_and_releases_on_up_or_removal() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<div id=a></div><div id=b></div><script>
 const a=document.getElementById("a");
 try{a.setPointerCapture(77)}catch(e){console.log(e.name)}
 a.onpointerdown=e=>{a.setPointerCapture(e.pointerId);console.log(a.hasPointerCapture(e.pointerId))};
 a.ongotpointercapture=e=>console.log("got",e.pointerId);
 a.onpointermove=e=>console.log("move",e.movementY);
 a.onpointerup=e=>console.log("up");
 document.onlostpointercapture=e=>console.log("lost",a.hasPointerCapture(e.pointerId));
 document.onpointerlockerror=()=>console.log("denied");
 a.requestPointerLock().catch(()=>{});
 </script>"#,
        );
        assert_eq!(messages(&ev), ["NotFoundError", "denied"]);
        let down = || InputEvent::PointerDown {
            x: 15.,
            y: 10.,
            button: PointerButton::Primary,
            modifiers: Default::default(),
        };
        v.send_input(down());
        v.send_input(InputEvent::PointerMove { x: 15., y: 72. });
        v.send_input(InputEvent::PointerUp {
            x: 15.,
            y: 72.,
            button: PointerButton::Primary,
            modifiers: Default::default(),
        });
        assert_eq!(
            messages(&settle(&mut v)),
            ["true", "got 1", "move 62", "up", "lost false"]
        );
        v.send_input(down());
        v.evaluate_script("a.remove()");
        assert_eq!(messages(&settle(&mut v)), ["true", "got 1", "lost false"]);
    });
}

#[test]
fn composition_and_keypress_in_editors() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<input id=f><div id=e contenteditable>ab</div><button accesskey=z>go</button><script>
 const f=document.getElementById("f"),e=document.getElementById("e");f.focus();
 document.oncompositionstart=e=>console.log(e.type,e instanceof CompositionEvent);
 document.oncompositionend=e=>console.log("end",e.data);
 document.oncompositionupdate=e=>console.log(e.data);
 document.oninput=e=>console.log(e.inputType,e.data,e.isComposing);
 document.onkeydown=e=>console.log("down",e.keyCode,e.repeat,e.isComposing);
 document.onkeypress=e=>console.log("press",e.charCode,e.which);
 document.querySelector("button").onclick=()=>console.log("access");
 </script>"#,
        );
        v.ime_preedit("a");
        key(&mut v, Key::Char('a'));
        v.ime_commit("å");
        v.evaluate_script("console.log(f.value);e.focus()");
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "compositionstart true",
                "a",
                "insertCompositionText a true",
                "down 229 false true",
                "insertFromComposition å false",
                "end å",
                "å"
            ]
        );
        v.ime_commit("漢");
        v.evaluate_script("console.log(e.textContent)");
        key(&mut v, Key::Char('a'));
        v.send_input(InputEvent::Key {
            key: Key::Char('z'),
            pressed: true,
            modifiers: Modifiers {
                alt: true,
                ctrl: cfg!(target_os = "macos"),
                ..Default::default()
            },
        });
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "compositionstart true",
                "insertFromComposition 漢 false",
                "end 漢",
                "ab漢",
                "down 65 false false",
                "press 97 97",
                "down 90 false false",
                "access"
            ]
        );
        v.evaluate_script("f.focus()");
        v.ime_preedit("x");
        v.ime_cancel();
        v.evaluate_script("console.log(f.value)");
        assert_eq!(messages(&settle(&mut v)).last().unwrap(), "å");
    });
}

fn hosted_page(
    html: &str,
    handler: impl Fn(&lodestone::WebRequest) -> lodestone::WebDecision + 'static,
) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mock = std::sync::Arc::new(lode_net::MockFetcher::new());
    mock.respond(
        url().as_str(),
        200,
        &[("Content-Type", "text/html")],
        html.as_bytes(),
    );
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.,
        },
        lodestone::ViewServices {
            delegate: Box::new(Permissions),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_permission_handler(move |event| match event {
        ViewEvent::WebPermission { origin, request } if origin == "https://a.test" => {
            handler(request)
        }
        _ => lodestone::WebDecision::Deny,
    });
    v.set_load_mode(lodestone::LoadMode::Immediate);
    v.load_url(url().as_str());
    v
}
#[test]
fn pointer_lock_needs_a_real_click_and_permission() {
    big_stack(|| {
        use lodestone::{WebDecision, WebRequest};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}div{height:50px}</style><div></div><script>
 const t=document.querySelector('div');
 t.onclick=()=>t.requestPointerLock().catch(e=>console.log(e.name));
 document.onpointerlockchange=()=>console.log(document.pointerLockElement===t);
 t.click();
 </script>"#,
            |r| {
                if matches!(r, WebRequest::PointerLock | WebRequest::LeavePointerLock) {
                    WebDecision::Grant
                } else {
                    WebDecision::Deny
                }
            },
        );
        assert_eq!(messages(&settle(&mut v)), ["NotAllowedError"]);
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["true"]);
        v.evaluate_script("document.exitPointerLock()");
        assert_eq!(messages(&settle(&mut v)), ["false"]);
    });
}

#[test]
fn devices_are_hosted_and_activation_is_consumed() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}button{height:50px;width:180px}</style>
 <button>act</button><script>
 const t=document.querySelector("button");
 navigator.geolocation.getCurrentPosition(p=>console.log(p.coords.latitude,p.coords.longitude,p.coords.accuracy));
 navigator.permissions.query({name:"notifications"}).then(p=>console.log(p.state));
 Notification.requestPermission().then(x=>console.log("fake",x));
 let step=0;
 t.onclick=async()=>{
 if(!step++){
   console.log(await Notification.requestPermission());
   const n=new Notification("hello",{body:"body"});n.onshow=()=>console.log("show");
   n.onclick=()=>{console.log("click");n.close()};n.onclose=()=>console.log("close");
 }else if(step===2){
   console.log(navigator.canShare({text:"hi"}));await navigator.share({text:"hi"});console.log("shared")
 }else console.log(navigator.vibrate([5,2,1]),navigator.vibrate(4));
 };
 </script>"#,
            |r| match r {
                R::Query(_)
                | R::RequestNotifications
                | R::ShowNotification { .. }
                | R::CloseNotification(_)
                | R::Share { .. }
                | R::CanShare { .. }
                | R::Vibrate(_) => D::Grant,
                R::Position { .. } => D::Location {
                    latitude_e7: 123000000,
                    longitude_e7: 45000000,
                    accuracy_mm: 4000,
                },
                _ => D::Deny,
            },
        );
        let ev = settle(&mut v);
        let out = messages(&ev);
        for s in ["12.3 4.5 4", "granted", "fake denied"] {
            assert!(out.iter().any(|e| e == s), "{ev:?}")
        }
        click_row(&mut v, 0);
        let ev = settle(&mut v);
        assert_eq!(messages(&ev), ["granted", "show"]);
        let id = ev
            .iter()
            .find_map(|e| match e {
                ViewEvent::WebPermission {
                    request: R::ShowNotification { id, .. },
                    ..
                } => Some(*id),
                _ => None,
            })
            .unwrap();
        v.notification_clicked(id);
        assert_eq!(messages(&settle(&mut v)), ["click", "close"]);
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["true", "shared"]);
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["true false"]);
    });
}
#[test]
fn activated_files_reach_formdata_with_metadata_and_bytes() {
    big_stack(|| {
        use lodestone::{PickedFile, WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}input{width:160px;height:50px}</style>
 <form><input type=file name=picture multiple accept="image/png"><input type=color></form>
 <script>
 const [i,c]=document.querySelectorAll("input");
 try{i.showPicker()}catch(e){console.log(e.name)}
 i.oninput=()=>console.log("input");
 i.onchange=async()=>{
 const f=new FormData(i.form).get("picture");
 console.log(i.files instanceof FileList,i.files.item(0)===f,f.name,f.type,f.lastModified,(new Uint8Array(await f.arrayBuffer()))[1]);
 const req=new Request("/upload",{method:"POST",body:new FormData(i.form)});
 console.log(req.headers.get("content-type").startsWith("multipart/form-data"),new Uint8Array(await req.arrayBuffer()).includes(255));
 };
 c.onclick=()=>{c.showPicker();console.log(c.value)};
 </script>"#,
            |r| match r {
                R::Picker {
                    kind,
                    accept,
                    multiple: true,
                    ..
                } if kind == "file" && accept == "image/png" => D::Files(vec![PickedFile {
                    name: "a.png".into(),
                    content_type: "image/png".into(),
                    last_modified: 31,
                    bytes: vec![0, 255, 42],
                }]),
                R::Picker { kind, .. } if kind == "color" => D::Text("#ff1234".into()),
                _ => D::Deny,
            },
        );
        assert_eq!(messages(&settle(&mut v)), ["NotAllowedError"]);
        click_row(&mut v, 0);
        let ev = settle(&mut v);
        assert_eq!(
            messages(&ev),
            ["input", "true true a.png image/png 31 255", "true true"],
            "{ev:?}"
        );
        click_row(&mut v, 1);
        assert_eq!(messages(&settle(&mut v)), ["#ff1234"]);
    });
}

#[test]
fn picker_denial_cancel_reset_and_caps() {
    big_stack(|| {
        use lodestone::{PickedFile, WebDecision as D, WebRequest as R};
        let page = r#"<!doctype html><style>body{margin:0}button{width:140px;height:50px}</style>
 <button>act</button><form><input type=file required></form>
 <script>
 const t=document.querySelector('input');t.addEventListener('cancel',()=>console.log("cancel"));
 document.querySelector('button').onclick=()=>{try{t.showPicker()}catch(e){console.log(e.name)}};
 </script>"#;
        let mut v = hosted_page(page, |_| D::Deny);
        settle(&mut v);
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["NotSupportedError"]);
        let count = std::cell::Cell::new(0);
        let mut v = hosted_page(page, move |r| match r {
            R::Picker { .. } => {
                let n = count.get();
                count.set(n + 1);
                if n == 0 {
                    D::Cancel
                } else {
                    D::Files(vec![PickedFile {
                        name: "a".into(),
                        content_type: String::new(),
                        last_modified: 0,
                        bytes: vec![0; if n == 1 { 16777217 } else { 0 }],
                    }])
                }
            }
            _ => D::Deny,
        });
        settle(&mut v);
        for expected in ["cancel", "QuotaExceededError"] {
            click_row(&mut v, 0);
            assert_eq!(messages(&settle(&mut v)), [expected]);
        }
        click_row(&mut v, 0);
        settle(&mut v);
        v.evaluate_script("console.log(t.files.length,t.checkValidity()); t.form.reset();console.log(t.files.length,t.checkValidity())");
        assert_eq!(messages(&settle(&mut v)), ["1 true", "0 false"]);
    });
}

#[test]
fn picker_reflection_reaches_the_host_and_date_time_pickers_and_the_file_count_cap_apply() {
    big_stack(|| {
        use lodestone::{PickedFile, WebDecision as D, WebRequest as R};
        use std::{cell::RefCell, rc::Rc};
        let page = r#"<!doctype html><style>body{margin:0}button{display:block;width:160px;height:50px}</style>
 <button>file</button><button>date</button><button>time</button>
 <input type=file><input type=date><input type=time>
 <script>
 const [f,d,t]=document.querySelectorAll('input');
 f.webkitdirectory=true;f.multiple=true;f.accept="image/*";
 console.log(f.getAttribute("webkitdirectory"),f.hasAttribute("multiple"),f.getAttribute("accept"),f.webkitdirectory,f.multiple,f.accept);
 f.onchange=()=>console.log("change");
 const [a,b,c]=document.querySelectorAll('button');
 a.onclick=()=>{try{f.showPicker()}catch(e){console.log(e.name,f.files.length)}};
 b.onclick=()=>{d.showPicker();console.log(d.value)};
 c.onclick=()=>{t.showPicker();console.log(t.value)};
 </script>"#;
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let mut v = hosted_page(page, move |r| match r {
            R::Picker {
                kind,
                accept,
                multiple,
                directory,
            } => {
                log.borrow_mut()
                    .push(format!("{kind} {accept} {multiple} {directory}"));
                match kind.as_str() {
                    // One file more than a selection may hold.
                    "file" => D::Files(
                        (0..33)
                            .map(|i| PickedFile {
                                name: format!("f{i}"),
                                content_type: String::new(),
                                last_modified: 0,
                                bytes: vec![1],
                            })
                            .collect(),
                    ),
                    "date" => D::Text("2026-12-17".into()),
                    "time" => D::Text("13:45".into()),
                    _ => D::Deny,
                }
            }
            _ => D::Deny,
        });
        assert_eq!(
            messages(&settle(&mut v)),
            [" true image/* true true image/*"]
        );
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["QuotaExceededError 0"]);
        click_row(&mut v, 1);
        assert_eq!(messages(&settle(&mut v)), ["2026-12-17"]);
        click_row(&mut v, 2);
        assert_eq!(messages(&settle(&mut v)), ["13:45"]);
        assert_eq!(
            *seen.borrow(),
            [
                "file image/* true true",
                "date  false false",
                "time  false false"
            ]
        );
    });
}

#[test]
fn a_file_input_click_without_a_host_does_nothing() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<input type=file><script>
 const f=document.querySelector('input');
 for(const t of ["input","change","cancel"])f.addEventListener(t,()=>console.log(t));
 f.onclick=()=>console.log("click");
 </script>"#,
        );
        assert!(messages(&ev).is_empty(), "{ev:?}");
        click_row(&mut v, 0);
        let ev = settle(&mut v);
        assert_eq!(messages(&ev), ["click"], "{ev:?}");
        assert!(
            !ev.iter()
                .any(|e| matches!(e, ViewEvent::WebPermission { .. })),
            "{ev:?}"
        );
        v.evaluate_script("console.log(f.files.length,f.value===\"\")");
        assert_eq!(messages(&settle(&mut v)), ["0 true"]);
    });
}

#[test]
fn beforeunload_requires_activation_and_a_host_veto() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let body = r#"<!doctype html><button>ok</button><script>window.onbeforeunload=e=>{e.returnValue="stay"};</script>"#;
        let mut v = hosted_page(body, |_| D::Cancel);
        settle(&mut v);
        v.load_html("<p>other", Url::parse("https://a.test/other").unwrap());
        assert!(v.url().unwrap().as_str().ends_with("/other"));
        let mut v = hosted_page(body, |_| D::Cancel);
        settle(&mut v);
        click_at(&mut v, 13., 14.);
        v.load_html("<p>other", Url::parse("https://a.test/other").unwrap());
        let ev = settle(&mut v);
        assert!(
            ev.iter().any(|e| matches!(
                e,
                ViewEvent::WebPermission {
                    request: R::BeforeUnload,
                    ..
                }
            )),
            "{ev:?}"
        );
        assert_eq!(v.url(), Some(&url()));
    });
}

#[test]
fn keypad_location_repeat_and_invalid_image_status() {
    big_stack(|| {
        let (mut v, mut ev) = load(
            true,
            r#"<img src='http://['><script>
 const img=document.querySelector('img');img.onerror=()=>console.log(img.complete,img.currentSrc==="",img.naturalWidth);
 document.onkeydown=e=>console.log(e.code,e.location,e.keyCode,e.getModifierState("Shift"),e.repeat);
 document.onkeypress=e=>console.log("press",e.charCode,e.which);
 </script>"#,
        );
        ev.extend(settle(&mut v));
        assert_eq!(messages(&ev), ["true true 0"]);
        for pressed in [true, true, false] {
            v.send_key_at(
                Key::Char('2'),
                Modifiers {
                    shift: true,
                    ..Default::default()
                },
                pressed,
                3,
            )
        }
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "Numpad2 3 98 true false",
                "press 50 50",
                "Numpad2 3 98 true true",
                "press 50 50"
            ]
        );
    });
}

#[test]
fn view_text_edit_events_can_cancel_and_reverting_is_not_a_change() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<input autofocus><textarea></textarea><script>
 const t=document.querySelector("input");
 for(const n of ["beforeinput","input","change"])document.addEventListener(n,e=>{
 console.log(n,e.inputType??"-",String(e.data),e.cancelable,e.getTargetRanges?.().length??"-");
 if(e.data==="x")e.preventDefault();
 });
 </script>"#,
        );
        for t in ["x", "z"] {
            v.send_input(InputEvent::Text { text: t.into() });
        }
        key(&mut v, Key::Backspace);
        key(&mut v, Key::Tab);
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "beforeinput insertText x true 0",
                "beforeinput insertText z true 0",
                "input insertText z false 0",
                "beforeinput deleteContentBackward null true 0",
                "input deleteContentBackward null false 0"
            ]
        );
        v.send_input(InputEvent::Paste { text: "hi".into() });
        key(&mut v, Key::Tab);
        v.evaluate_script("t.value='silent'");
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "beforeinput insertFromPaste hi true 0",
                "input insertFromPaste hi false 0",
                "change - undefined false -"
            ]
        );
    });
}

#[test]
fn view_focus_filters_tab_stops_and_orders_related_events() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<input id=a autofocus><button tabindex=1 disabled></button><div inert><input tabindex=2></div>
 <input id=b tabindex=3><script>
 for(const n of ["focusin","focus","blur","focusout"])document.addEventListener(n,e=>console.log(n,e.target.id,e.relatedTarget?.id??"-",e.target.matches(":focus-visible")),true)
 </script>"#,
        );
        assert_eq!(messages(&ev), ["focus a - true", "focusin a - true"]);
        key(&mut v, Key::Tab);
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "blur a b false",
                "focusout a b false",
                "focus b a true",
                "focusin b a true"
            ]
        );
        v.evaluate_script("document.getElementById('a').focus({preventScroll:true})");
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "blur b a false",
                "focusout b a false",
                "focus a b true",
                "focusin a b true"
            ]
        );
    });
}

/// When the element with the focus matches `:focus-visible`, as in Chromium.
#[test]
fn focus_is_visible_unless_a_pointer_gave_it() {
    let page = |v: &mut View, script: &str| {
        v.evaluate_script(script);
        settle(v);
        v.evaluate_script(
            "{const a=document.activeElement;console.log(a.id,a.matches(':focus-visible'))}",
        );
        messages(&settle(v)).last().cloned().unwrap()
    };
    let start = || {
        load(
            true,
            "<style>body{margin:0}body>*{display:block;box-sizing:border-box;width:200px;height:50px;\
             margin:0}</style><button id=b></button><div></div><button id=t></button><input id=i>\
             <select id=s></select><script>const $=i=>document.getElementById(i)</script>",
        )
        .0
    };
    let focus = "$('t').focus()";
    big_stack(move || {
        // From a script on its own, and with what it asks for.
        let mut v = start();
        assert_eq!(page(&mut v, focus), "t true");
        assert_eq!(
            page(&mut v, "$('b').focus({focusVisible:false})"),
            "b false"
        );
        assert_eq!(
            page(&mut v, "$('i').focus({focusVisible:false})"),
            "i false"
        );
        // From a pointer: only what takes text.
        for (row, id) in [(0, "b false"), (2, "t false"), (3, "i true"), (4, "s true")] {
            let mut v = start();
            click_row(&mut v, row);
            assert_eq!(page(&mut v, ""), id);
        }
        // From a script after a pointer.
        let mut v = start();
        click_row(&mut v, 0);
        assert_eq!(page(&mut v, "$('b').focus({focusVisible:true})"), "b false");
        assert_eq!(page(&mut v, focus), "t false");
        assert_eq!(page(&mut v, "$('i').focus()"), "i true");
        assert_eq!(page(&mut v, "$('b').focus({focusVisible:true})"), "b true");
        click_row(&mut v, 1);
        assert_eq!(page(&mut v, focus), "t true");
        // A key shows it, but not one for a shortcut.
        let mut v = start();
        click_row(&mut v, 0);
        v.send_input(InputEvent::Key {
            key: Key::Char('q'),
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
            pressed: true,
        });
        assert_eq!(page(&mut v, ""), "b false");
        key(&mut v, Key::Char('x'));
        assert_eq!(page(&mut v, ""), "b true");
        assert_eq!(page(&mut v, focus), "t true");
        // The button that a handler of a click focuses.
        let mut v = start();
        page(&mut v, "$('b').onclick=()=>$('t').focus()");
        click_row(&mut v, 0);
        assert_eq!(page(&mut v, ""), "t false");
    });
}

#[test]
fn view_enter_and_leave_precede_move_at_each_boundary() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<section id=s><div id=a></div></section><div id=b></div><script>
 for(const name of ["pointerover","pointerenter","pointerout","pointerleave","mouseover","mouseenter","mouseout","mouseleave","mousemove","pointermove"])
 document.addEventListener(name,e=>{if(e.target.id)console.log(e.target.id,name,e.relatedTarget?.id??"-",e.bubbles)},true);
 </script>"#,
        );
        v.send_input(InputEvent::PointerMove { x: 10., y: 10. });
        settle(&mut v);
        v.send_input(InputEvent::PointerMove { x: 10., y: 75. });
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "a pointerout b true",
                "a pointerleave b false",
                "s pointerleave b false",
                "a mouseout b true",
                "a mouseleave b false",
                "s mouseleave b false",
                "b pointerover a true",
                "b pointerenter a false",
                "b mouseover a true",
                "b mouseenter a false",
                "b pointermove - true",
                "b mousemove - true"
            ]
        );
    });
}

#[test]
fn details_group_toggle_coalesces_and_keyboard_activates() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<details name=g><summary id=s>a</summary></details><details name=g><summary>b</summary></details>
 <script>
 const [a,b]=document.querySelectorAll("details");
 for(const el of [a,b])el.ontoggle=e=>console.log(el===a?"a":"b",e.oldState,e.newState);
 a.open=true;a.open=false;a.open=true;b.open=true;
 console.log(a.open,b.open,a instanceof HTMLDetailsElement);
 document.querySelector("summary").focus();
 </script>"#,
        );
        assert_eq!(
            messages(&ev),
            ["false true true", "a closed closed", "b closed open"]
        );
        key(&mut v, Key::Enter);
        assert_eq!(
            messages(&settle(&mut v)),
            ["a closed open", "b open closed"]
        );
    });
}

#[test]
fn dialog_closedby_and_hint_popover_dismissal() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<dialog closedby=none><div popover=auto></div><div popover=hint></div></dialog><script>
 const d=document.querySelector("dialog"),[a,b]=d.querySelectorAll("div");
 d.oncancel=()=>console.log("cancel");d.onclose=()=>console.log("close",d.returnValue);
 d.showModal();a.showPopover();b.showPopover();
 </script>"#,
        );
        key(&mut v, Key::Escape);
        v.evaluate_script("console.log(a.matches(':popover-open'),b.matches(':popover-open'))");
        key(&mut v, Key::Escape);
        key(&mut v, Key::Escape);
        v.evaluate_script("console.log(d.closedBy,d.open);d.requestClose('done')");
        assert_eq!(
            messages(&settle(&mut v)),
            ["true false", "none true", "cancel", "close done"]
        );
    });
}

#[test]
fn number_steps_use_the_same_scale_as_validation() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<input autofocus type=number min=.1 max=1 step=.2 value=.3><input type=range min=1 step=2 value=3><script>
 document.oninput=document.onchange=e=>console.log(e.type,e.target.value,e.target.validity.valid)
 </script>"#,
        );
        key(&mut v, Key::ArrowUp);
        key(&mut v, Key::Tab);
        key(&mut v, Key::ArrowLeft);
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "input 0.5 true",
                "change 0.5 true",
                "input 1 true",
                "change 1 true"
            ]
        );
    });
}

#[test]
fn rejected_drop_never_constructs_script_visible_files() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div></div><script>
          Object.defineProperty(File.prototype,"type",{get(){console.log("unexpected file");return "text/plain"}});
          document.ondragover=e=>console.log(e.dataTransfer.items[0].type,e.dataTransfer.files.length);
        </script>"#,
        );
        let file = lodestone::PickedFile {
            name: "example.txt".into(),
            content_type: "text/plain".into(),
            bytes: vec![65],
            last_modified: 0,
        };
        assert!(!v.drop_external(10., 10., "", vec![file]));
        assert_eq!(messages(&settle(&mut v)), ["text/plain 0"]);
    });
}
#[test]
fn external_drop_keeps_files_protected_until_accepted() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div></div><script>
 const t=document.querySelector("div"), f=document.createElement("form"), input=document.createElement("input");
 input.type="file";input.name="upload";f.append(input);
 let saved, transfer, file;
 Object.defineProperty(t,"isConnected",{value:false});
 globalThis.Symbol=null;
 t.ondragover=e=>{
     const d=e.dataTransfer;saved=d.items[1];
     input.files=d.files;
     console.log(d.types.join(),d.files.length,saved.getAsFile()===null,
         d.files instanceof FileList,input.files.length,d.items.add(new File([],"x"))===null);
     e.preventDefault();
 };
 t.ondrop=e=>{
     transfer=e.dataTransfer;file=transfer.files[0];input.files=transfer.files;
     console.log(transfer.getData("text"),file.name,transfer.items[1].getAsFile().size,
         saved.getAsFile()===null,transfer.items[1].getAsFile()===file);
 };
 </script>"#,
        );
        let file = lodestone::PickedFile {
            name: "a.txt".into(),
            content_type: "text/plain".into(),
            bytes: vec![65],
            last_modified: 0,
        };
        assert!(v.drop_external(10., 10., "hello", vec![file.clone()]));
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "text/plain,Files 0 true true 0 true",
                "hello a.txt 1 true true"
            ]
        );
        assert!(v.evaluate_script("console.log(transfer.files.length,transfer.items.length,input.files[0]===file,new FormData(f).get('upload')===file)"));
        assert_eq!(messages(&settle(&mut v)), ["0 0 true true"]);
        assert!(!v.drop_external(10., 10., "", vec![file; 33]));
        assert!(!v.drop_external(10., 10., &"x".repeat(524289), vec![]));
    });
}
#[test]
fn print_media_is_transient_and_reentrant_print_is_ignored() {
    big_stack(|| {
        let (_, ev) = load(
            true,
            r#"<script>
 const p=matchMedia("print"),s=matchMedia("screen");
 onbeforeprint=()=>{console.log("before",p.matches,s.matches);print()};
 onafterprint=()=>console.log("after",matchMedia("only print and (min-width:1px)").matches);
 print();console.log("screen",p.matches,s.matches)
 </script>"#,
        );
        assert_eq!(
            messages(&ev),
            ["before true false", "after true", "screen false true"]
        );
    });
}
#[test]
fn physical_activation_is_shared_and_consumed_once_for_clipboard_and_share() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}button{height:50px;width:180px}</style>
 <button>act</button><script>
 const t=document.querySelector("button"),a=navigator.userActivation;
 console.log(a.hasBeenActive,a.isActive,document.execCommand("copy"));
 document.oncopy=e=>{e.preventDefault();e.clipboardData.setData("text","copy")};
 t.onpointerdown=()=>console.log(a.hasBeenActive,a.isActive,document.execCommand("copy"),a.isActive);
 t.onclick=()=>navigator.share({text:"test"}).catch(e=>console.log("blocked",a.isActive));
 t.click();
 </script>"#,
            |r| match r {
                R::WriteClipboard(s) if s == "copy" => D::Grant,
                R::Share { .. } => D::Grant,
                _ => D::Deny,
            },
        );
        assert_eq!(
            messages(&settle(&mut v)),
            ["false false false", "blocked false"]
        );
        click_row(&mut v, 0);
        assert_eq!(
            messages(&settle(&mut v)),
            ["true true true false", "blocked false"]
        );
    });
}
#[test]
fn key_autorepeat_and_touch_start_are_not_new_gestures() {
    use lodestone::TouchPhase::*;
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}div{height:100px}</style><div></div><script>
 const a=navigator.userActivation,d=document.querySelector("div");
 document.oncopy=e=>{e.preventDefault();e.clipboardData.setData("text","copy")};
 // Spend the activation each time, so a later event must bring a new one.
 const use=t=>console.log(t,a.isActive,document.execCommand("copy"));
 document.onkeydown=e=>use("key "+e.repeat);
 d.addEventListener("pointerdown",()=>use("down"));
 d.addEventListener("pointerup",()=>use("up"));
 </script>"#,
            |r| match r {
                R::WriteClipboard(_) => D::Grant,
                _ => D::Deny,
            },
        );
        settle(&mut v);
        for pressed in [true, true, true, false, true] {
            v.send_input(InputEvent::Key {
                key: Key::Char('x'),
                modifiers: Modifiers::default(),
                pressed,
            });
        }
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "key false true true",
                "key true false false",
                "key true false false",
                "key false true true"
            ]
        );
        v.set_max_touch_points(2);
        v.send_touch(Start, 1, 10., 10.);
        v.send_touch(End, 1, 10., 10.);
        assert_eq!(
            messages(&settle(&mut v)),
            ["down false false", "up true true"]
        );
    });
}

#[test]
fn host_can_exchange_png_clipboard_items_only_with_explicit_grants() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}button{height:50px;width:180px}</style>
 <button>act</button><script>
 document.querySelector("button").onclick=async()=>{
 const [item]=await navigator.clipboard.read();
 const b=await item.getType("image/png");console.log(item instanceof ClipboardItem,b.type,b.size);
 await navigator.clipboard.write([item]);console.log("sent",navigator.userActivation.isActive);
 try{await navigator.clipboard.write([item])}catch(e){console.log(e.name)}
 };
 </script>"#,
            |r| match r {
                R::ReadClipboard => D::ClipboardPng(b"\x89PNG\r\n\x1a\n".to_vec()),
                R::WriteClipboardPng(bytes) if bytes.len() == 8 => D::Grant,
                _ => D::Deny,
            },
        );
        settle(&mut v);
        click_row(&mut v, 0);
        assert_eq!(
            messages(&settle(&mut v)),
            ["true image/png 8", "sent false", "NotAllowedError"]
        );
    });
}

#[test]
fn timeline_buffered_observation_take_records_and_disconnect() {
    big_stack(|| {
        let (mut v, _) = load(true, "<div>text</div><script>void 0</script>");
        let _ = v.render();
        v.evaluate_script(r#"
 const types=PerformanceObserver.supportedEntryTypes;
 const o=new PerformanceObserver(()=>console.log("unexpected"));
 o.observe({type:"paint",buffered:true});
 console.log(types.includes("resource"),types.includes("navigation"),o.takeRecords().map(e=>e.name).join(),o.takeRecords().length);
 o.disconnect();o.observe({entryTypes:["mark","measure"]});
 performance.mark("test");performance.measure("measure","test");console.log(o.takeRecords().length);o.disconnect()
 "#);
        assert_eq!(
            messages(&settle(&mut v)),
            ["true true first-paint,first-contentful-paint 0", "2"]
        );
    });
}

#[test]
fn invoker_buttons_handle_click_keys_and_cancel_submission() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<form><button commandfor="target" command="--Show">Go</button></form>
 <p id="target"></p><script>
 const t=document.querySelector("button");
 document.querySelector("p").oncommand=e=>console.log(e.command,e.source===t);
 document.onsubmit=e=>{e.preventDefault();console.log("unexpected submit")};
 document.open();console.log(!!document.body);
 </script>"#,
        );
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["--Show true"]);
        key(&mut v, Key::Enter);
        assert_eq!(messages(&settle(&mut v)), ["--Show true"]);
    });
}
#[test]
fn host_find_reveals_nested_details_and_beforematch_runs_first() {
    big_stack(|| {
        let html = r#"<details><summary>Open</summary><p hidden="until-found">Needle</p></details>
 <script>const item=document.querySelector("p");item.onbeforematch=()=>console.log(item.hidden);</script>"#;
        let (mut headless, _) = load(true, html);
        assert!(!headless.find_in_page("Needle"));
        let mut v = hosted_page(html, |r| {
            if matches!(r, lodestone::WebRequest::FindInPage) {
                lodestone::WebDecision::Grant
            } else {
                lodestone::WebDecision::Deny
            }
        });
        assert!(v.find_in_page("needle"));
        v.evaluate_script("console.log(item.hidden,item.parentElement.open)");
        assert_eq!(messages(&settle(&mut v)), ["until-found", "false true"]);
    });
}

#[test]
fn view_media_document_and_picture_lifecycle() {
    big_stack(|| {
        let (mut v, mut ev) = load(
            true,
            r#"<body>
        <video><source src="one"></video>
        <picture><source media="(min-width: 400px)" srcset="data:image/gif;wide=1;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==">
        <img src="data:image/gif;small=1;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="></picture>
        <script>
        const media=document.querySelector("video"),pic=document.querySelector("img");
        media.onloadstart=()=>console.log("start",media.currentSrc);
        media.onerror=()=>console.log("error",media.error.code);media.load();
        const inert=document.implementation.createHTMLDocument("inert");
        inert.body.innerHTML="<script>console.log('ran')<"+"/script><img src='/unused'>";
        document.open();console.log(document.body!==null);
        </script>"#,
        );
        ev.extend(settle(&mut v));
        assert_eq!(
            messages(&ev),
            ["start https://a.test/one", "error 4", "true"]
        );
        v.evaluate_script(
            "console.log(pic.complete,pic.currentSrc.includes('small=1'),pic.x>=0,pic.y>=0)",
        );
        assert_eq!(messages(&settle(&mut v)), ["true true true true"]);
        v.resize(ViewConfig {
            width: 534,
            height: 222,
            scale_factor: 1.,
        });
        settle(&mut v);
        v.evaluate_script("console.log(pic.complete,pic.currentSrc.includes('wide=1'))");
        assert_eq!(messages(&settle(&mut v)), ["true true"]);
    })
}

#[test]
fn policy_reports_use_actual_denials_and_brands_never_bypass_csp() {
    big_stack(|| {
        let (mut v, mut ev) = load(
            true,
            r#"<meta http-equiv="Content-Security-Policy" content="script-src 'nonce-abc'; style-src 'none'; img-src 'none'">
        <script nonce=abc>
        const policy=trustedTypes.createPolicy("default",{createHTML:s=>s,createScript:s=>s,createScriptURL:s=>s});
        const markup=policy.createHTML("<b>safe</b>"),source=policy.createScript("console.log('ran')");
        console.log(trustedTypes.isHTML(markup),trustedTypes.isHTML(Object.create(TrustedHTML.prototype)),
          trustedTypes.isScript(source),policy===trustedTypes.defaultPolicy,trustedTypes.isScriptURL(policy.createScriptURL("/a")));
        const box=document.createElement("div");box.innerHTML=markup;console.log(box.textContent);
        const records=[];
        document.addEventListener("securitypolicyviolation",e=>console.log(e.effectiveDirective,e.blockedURI,e.sample===""));
        const observer=new ReportingObserver(a=>records.push(...a),{types:["csp-violation"]});observer.observe();
        try{eval(String(source))}catch(e){console.log(e.name)}
        </script>
        <style>body{color:red}</style><script>console.log("ran")</script>
        <img src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==">"#,
        );
        ev.extend(settle(&mut v));
        v.evaluate_script("console.log(records.length>=4,records[0].type);observer.disconnect()");
        ev.extend(settle(&mut v));
        let m = messages(&ev);
        for expected in [
            "true false true true true",
            "safe",
            "EvalError",
            "script-src eval true",
            "script-src-elem inline true",
            "style-src-elem inline true",
            "img-src data true",
            "true csp-violation",
        ] {
            assert!(m.iter().any(|s| s == expected), "{expected} in {m:?}");
        }
        assert!(!m.iter().any(|s| s == "ran"));
    })
}

#[test]
fn registered_property_initial_and_cascade_paint() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<div style="background:var(--ink);--ink:wrong"></div><script>
        CSS.registerProperty({name:"--ink",syntax:"<color>",inherits:false,initialValue:"red"});
        const box=document.querySelector("div");console.log(!!getComputedStyle(box).getPropertyValue("--ink"));
        </script>"#,
        );
        assert_eq!(messages(&ev), ["true"]);
        assert_eq!(px(&v.render(), 10, 10), RED);
        v.evaluate_script("box.attributeStyleMap.set('--ink','blue')");
        settle(&mut v);
        assert_eq!(px(&v.render(), 10, 10), BLUE);
    })
}

#[test]
fn gamepads_require_secure_host_input_and_snapshot_limits() {
    big_stack(|| {
        use lodestone::{GamepadSnapshot, WebDecision as D, WebRequest as R};
        let body = r#"<script>
        addEventListener("gamepadconnected",e=>console.log("connected",e.gamepad.index));
        addEventListener("gamepaddisconnected",e=>console.log("gone",e.gamepad.connected));
        console.log(navigator.getGamepads().length);
        </script>"#;
        let step = std::rc::Rc::new(std::cell::Cell::new(0));
        let stage = step.clone();
        let mut v = hosted_page(body, move |r| match r {
            R::Gamepads => D::Gamepads(if stage.get() == 2 {
                vec![]
            } else {
                vec![
                    GamepadSnapshot {
                        id: "pad".into(),
                        standard: true,
                        index: 0,
                        buttons: vec![800],
                        axes: vec![-1500, 500],
                        vibration: true,
                        button_press: stage.get() == 1,
                        ..Default::default()
                    },
                    GamepadSnapshot {
                        index: 1,
                        buttons: vec![1000; 33],
                        button_press: true,
                        ..Default::default()
                    },
                ]
            }),
            R::GamepadPulse {
                index: 0,
                duration_ms: 5000,
                strong: 1000,
                ..
            } => D::Grant,
            _ => D::Deny,
        });
        assert_eq!(messages(&settle(&mut v)), ["0"]);
        step.set(1);
        v.gamepads_changed();
        v.evaluate_script("const pads=navigator.getGamepads(),pad=pads[0];console.log(pads.length,pad.mapping,pad.axes[0],pad.buttons[0].pressed);pad.vibrationActuator.playEffect('dual-rumble',{duration:9000,strongMagnitude:2}).then(x=>console.log(x))");
        assert_eq!(
            messages(&settle(&mut v)),
            ["connected 0", "1 standard -1 true", "complete"]
        );
        step.set(2);
        v.gamepads_changed();
        assert_eq!(messages(&settle(&mut v)), ["gone false"]);
    })
}
#[test]
fn speech_needs_real_activation_and_aria_notifications_are_rate_limited() {
    big_stack(|| {
        use lodestone::{SpeechVoice, WebDecision as D, WebRequest as R};
        let body = r#"<style>body{margin:0}button{display:block;width:120px;height:50px}</style><button>Speak</button><script>
        const s=speechSynthesis,u=new SpeechSynthesisUtterance("Hi");
        s.onvoiceschanged=()=>console.log("changed");
        console.log(s.getVoices().length);
        u.onstart=()=>console.log("start",s.speaking);u.onend=e=>console.log(e.type,e.charIndex,s.speaking);
        u.onerror=e=>console.log(e.error);
        document.querySelector("button").onclick=()=>s.speak(u);
        document.querySelector("button").click();
        for(let i=0;i<10;i++)document.ariaNotify("hello",{priority:"high"});
        </script>"#;
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = count.clone();
        let mut v = hosted_page(body, move |r| match r {
            R::SpeechVoices => D::Voices(vec![SpeechVoice {
                name: "voice".into(),
                lang: "en".into(),
                uri: "local".into(),
                local: true,
                default: true,
            }]),
            R::Speak { text, .. } if text == "Hi" => D::Grant,
            R::AriaNotify { text, high: true } if text == "hello" => {
                seen.set(seen.get() + 1);
                D::Grant
            }
            _ => D::Deny,
        });
        assert_eq!(messages(&settle(&mut v)), ["1", "changed", "not-allowed"]);
        assert_eq!(count.get(), 8);
        click_at(&mut v, 5., 5.);
        assert_eq!(messages(&settle(&mut v)), ["start true", "end 2 false"]);
        let mut no = hosted_page(body, |_| D::Deny);
        settle(&mut no);
        click_at(&mut no, 5., 5.);
        assert_eq!(messages(&settle(&mut no)), ["not-allowed"]);
    })
}

#[test]
fn deprecations_are_local_buffered_and_separate_from_csp_reports() {
    big_stack(|| {
        let (mut v, mut ev) = load(
            true,
            r#"<body><script>
        const observer=new ReportingObserver(r=>console.log(r[0].type,r[0].body.id),{types:["deprecation"]});
        observer.observe();document.execCommand("unsupported");
        </script>"#,
        );
        ev.extend(settle(&mut v));
        assert_eq!(messages(&ev), ["deprecation DocumentExecCommand"]);
        v.evaluate_script("observer.disconnect();const late=new ReportingObserver(()=>{}, {buffered:true,types:['deprecation']});late.observe();console.log(late.takeRecords().length,late.takeRecords().length)");
        assert_eq!(messages(&settle(&mut v)), ["1 0"]);
    })
}

#[test]
fn content_visibility_retains_until_found_box_and_reveals_split_text() {
    big_stack(|| {
        let html = r#"<!doctype html><style>
          body {margin:0} section{border:3px solid red;padding:5px;width:120px}
          #inside{display:block;height:47px} #skipped{content-visibility:hidden}
          </style>
          <div hidden>needle</div><div style="display:none">needle</div>
          <div id=skipped>needle</div>
          <section hidden=UnTiL-FoUnD id=outer><span id=inside>Nee<!-- join --><b>dl</b>e</span></section>
          <script>
            const a=document.getElementById('outer'),b=document.getElementById('inside');
            function state(){
              console.log(a.hidden,getComputedStyle(a).contentVisibility,a.offsetHeight,b.offsetHeight,b.checkVisibility())
            }
            a.onbeforematch=()=>{console.log('before');state()};
          </script>"#;
        let mut v = hosted_page(html, |r| {
            if matches!(r, lodestone::WebRequest::FindInPage) {
                lodestone::WebDecision::Grant
            } else {
                lodestone::WebDecision::Deny
            }
        });
        assert!(v.evaluate_script("state()"));
        assert_eq!(messages(&settle(&mut v)), ["until-found hidden 16 0 false"]);
        assert!(v.find_in_page("nEEdle"));
        assert!(v.evaluate_script("state()"));
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "before",
                "until-found hidden 16 0 false",
                "false visible 63 47 true"
            ]
        );
        assert!(!v.find_in_page("needlefunction"));
        assert!(!v.find_in_page(&"a".repeat(1025)));
    });
}

#[test]
fn content_visibility_hidden_invalidates_the_box_tree_on_each_toggle() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<section id=box><div>text</div><div style="position:absolute">abs</div></section>
          <script>const box=document.querySelector("section");
          function readBox(){
             console.log(box.offsetHeight,box.firstChild.getClientRects().length,box.lastChild.getClientRects().length)
          }</script>"#,
        );
        for value in [
            "visible", "hidden", "hidden", "visible", "hidden", "visible",
        ] {
            assert!(v.evaluate_script(&format!("box.style.contentVisibility='{value}';readBox()")));
            let want = if value == "hidden" { "0 0 0" } else { "50 1 1" };
            assert_eq!(messages(&settle(&mut v)), [want], "{value}");
        }
    });
}

#[test]
fn content_visibility_hidden_uses_contain_intrinsic_size() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<style>body{margin:0} section{content-visibility:hidden}
            #a{contain-intrinsic-size:auto 90px 40px}
            #b{contain-intrinsic-block-size:25px}
            #c{display:inline-block;contain-intrinsic-inline-size:60px;contain-intrinsic-height:10px}</style>
            <section id=a><div style="height:500px">x</div></section>
            <section id=b><div style="height:500px">x</div></section>
            <section id=c><div style="height:500px">x</div></section>
            <script>
            const ids=['a','b','c'].map(i=>document.getElementById(i));
            function read(){
              console.log(ids.map(e=>e.offsetWidth+'x'+e.offsetHeight).join(' '),
                getComputedStyle(ids[0]).containIntrinsicWidth,
                getComputedStyle(ids[0]).containIntrinsicHeight,
                getComputedStyle(ids[1]).containIntrinsicHeight)
            }</script>"#,
        );
        assert!(v.evaluate_script("read()"));
        assert_eq!(
            messages(&settle(&mut v)),
            ["200x40 200x25 60x10 auto 90px 40px 25px"]
        );
        // A style change relays out the box; making it visible shows the real contents.
        assert!(v.evaluate_script(
            "ids[1].style.containIntrinsicHeight='7px';ids[0].style.contentVisibility='visible';read()"
        ));
        assert_eq!(
            messages(&settle(&mut v)),
            ["200x500 200x7 60x10 auto 90px 40px 7px"]
        );
    });
}

#[test]
fn content_visibility_auto_uses_the_scrolled_viewport() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<div style="height:1400px"></div>
            <section id=auto style="content-visibility:auto"><div id=child style="background:red"></div></section>
            <script>
            const child=document.getElementById("child"),options={contentVisibilityAuto:true};
            function report(){console.log(child.checkVisibility(),child.checkVisibility(options),child.offsetHeight)}
            </script>"#,
        );
        assert!(v.evaluate_script("report();scrollTo(0,1400);report()"));
        assert_eq!(messages(&settle(&mut v)), ["true false 50", "true true 50"]);
        assert!(v.evaluate_script(
            "console.log(document.elementFromPoint(10,280)===child);scrollTo(0,0);report()"
        ));
        assert_eq!(messages(&settle(&mut v)), ["true", "true false 50"]);
    });
}

#[test]
fn content_visibility_reveals_fragment_and_repaints_the_child() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"
          <section id=box hidden=until-found style="height:50px;background:red">
            <div id=inner style="background:blue"></div>
          </section>
          <script>
            const sec=document.querySelector("section");
            sec.onbeforematch=()=>console.log(sec.hidden,sec.firstElementChild.offsetHeight)
          </script>"#,
        );
        let first = v.render();
        assert_eq!(first.rgba[..4], [255, 0, 0, 255]);
        let mut next = url();
        next.set_fragment(Some("inner"));
        v.load_url(next.as_str());
        assert_eq!(messages(&settle(&mut v)), ["until-found 0"]);
        assert_eq!(v.render().rgba[..4], [0, 0, 255, 255]);
        assert!(v.evaluate_script("console.log(sec.hidden,sec.firstElementChild.offsetHeight)"));
        assert_eq!(messages(&settle(&mut v)), ["false 50"]);
    });
}

#[test]
fn content_visibility_find_respects_boundaries_and_revalidates_the_target() {
    big_stack(|| {
        let mut v = hosted_page(
            r#"
          <section hidden=until-found id=box><p>alpha</p><p>beta</p>
          <span>xy<br>ze</span><p>aaba<b>aba</b>ä</p></section>
          <script>const sec=document.querySelector("section");sec.onbeforematch=()=>{console.log("detached");sec.remove()}</script>"#,
            |_| lodestone::WebDecision::Grant,
        );
        assert!(!v.find_in_page("alphabeta"));
        assert!(!v.find_in_page("xyze"));
        assert!(!v.find_in_page("ABAABAÄ"));
        assert_eq!(messages(&settle(&mut v)), ["detached"]);
    });
}

#[test]
fn detached_images_select_and_decode_before_insertion_and_keep_their_load() {
    big_stack(|| {
        let (mut v, mut events) = load(
            true,
            r#"<body><script>
          const good="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
          const img=new Image(30,20);
          img.onload=()=>console.log("load",img.isConnected,img.currentSrc===good,img.width,img.naturalWidth);
          img.onerror=()=>console.log("broken");
          img.srcset=good+" 1x";img.src="bogus.png";
          img.decode().then(()=>console.log("decode",img.isConnected,img.complete),e=>console.log(e.name));
        </script>"#,
        );
        for _ in 0..3 {
            events.extend(settle(&mut v));
        }
        let lines = messages(&events);
        assert_eq!(lines, ["load false true 30 1", "decode false true"]);
        assert!(v.evaluate_script("document.body.append(img);console.log(document.images.length,img.currentSrc===good,img.complete)"));
        let mut events = settle(&mut v);
        events.extend(settle(&mut v));
        assert_eq!(messages(&events), ["1 true true"]);
    });
}

#[test]
fn detached_images_obey_csp_and_reject_a_replaced_decode() {
    big_stack(|| {
        let (mut v, mut events) = load(
            true,
            r#"<meta http-equiv=Content-Security-Policy content="img-src 'none'"><script>
           const d=document.createElement("img");
           d.onerror=()=>console.log("error",d.complete,d.naturalWidth);
           d.onload=()=>console.log("unexpected");
           d.src="about:blank";
           d.decode().catch(e=>console.log("old",e.name));
           d.src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
           d.decode().catch(e=>console.log("new",e.name));
        </script>"#,
        );
        for _ in 0..3 {
            events.extend(settle(&mut v));
        }
        let mut out = messages(&events);
        out.sort();
        assert_eq!(
            out,
            ["error true 0", "new EncodingError", "old EncodingError"]
        );
    });
}

#[test]
fn editing_uses_the_original_lazy_selection_factory() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<div id=a contenteditable>abc</div>
        <script>
        const el=document.getElementById('a');
        const initial=typeof Object.getOwnPropertyDescriptor(window,'Range').get;
        const read=Document.prototype.getSelection;
        Document.prototype.getSelection=()=>{throw Error("page callback")};
        window.getSelection=()=>{throw Error("page callback")};
        el.focus();
        document.execCommand('selectAll');
        console.log(initial,String(read.call(document)),typeof Range);
        document.execCommand('insertText',false,'x');
        console.log(el.textContent,read.call(document).isCollapsed);
        </script>"#,
        );
        assert_eq!(
            messages(&events),
            ["function abc function", "x true"],
            "{events:?}"
        );
    });
}

#[test]
fn device_notifications_use_private_methods_and_retire_replaced_actuators() {
    big_stack(|| {
        use lodestone::{GamepadSnapshot, WebDecision as D, WebRequest as R};
        use std::{cell::Cell, rc::Rc};
        let id = Rc::new(Cell::new("first"));
        let next = id.clone();
        let pulses = Rc::new(Cell::new(0));
        let count = pulses.clone();
        let mut v = hosted_page(
            r#"<script>
            let traps=0,oldPad,pad;
            function trap(){traps++;throw Error("page hook")}
            const poll=navigator.getGamepads.bind(navigator);
            for(const [C,k] of [[Gamepad,"index"],[Gamepad,"vibrationActuator"],
                [GamepadEvent,"gamepad"],[GamepadButton,"value"],[GamepadHapticActuator,"type"]])
                Object.defineProperty(C.prototype,k,{set:trap});
            Object.setPrototypeOf(GamepadEvent,trap);
            navigator.getGamepads=trap;
            addEventListener("gamepadconnected",e=>{
                pad=e.gamepad;
                console.log("on",pad.id,e instanceof GamepadEvent,pad.index,pad.buttons[0].value,traps);
            });
            addEventListener("gamepaddisconnected",e=>{
                console.log("off",e.gamepad.id,e.gamepad.connected,e.gamepad.vibrationActuator===null);
                oldPad.vibrationActuator.reset().then(()=>console.log("bad"),e=>console.log(e.name));
            });
        </script>"#,
            move |r| match r {
                R::Gamepads => D::Gamepads(vec![GamepadSnapshot {
                    id: next.get().into(),
                    index: 1,
                    button_press: true,
                    buttons: vec![900],
                    vibration: true,
                    ..Default::default()
                }]),
                R::GamepadPulse { index: 1, .. } => {
                    count.set(count.get() + 1);
                    D::Grant
                }
                _ => D::Deny,
            },
        );
        settle(&mut v);
        v.gamepads_changed();
        assert_eq!(messages(&settle(&mut v)), ["on first true 1 0.9 0"]);
        assert!(v.evaluate_script("oldPad=pad;const pads=poll();console.log(pads[0]===null,pads[1].vibrationActuator===pad.vibrationActuator)"));
        assert_eq!(messages(&settle(&mut v)), ["true true"]);
        id.set("second");
        v.gamepads_changed();
        assert_eq!(
            messages(&settle(&mut v)),
            [
                "off first false true",
                "on second true 1 0.9 0",
                "NotAllowedError"
            ]
        );
        assert_eq!(pulses.get(), 0);
        assert!(v.evaluate_script("pad.vibrationActuator.reset().then(v=>console.log(v,traps))"));
        assert_eq!(messages(&settle(&mut v)), ["complete 0"]);
        assert_eq!(pulses.get(), 1);
    });
}

#[test]
fn speech_notifications_do_not_use_swapped_parents_or_re_read_utterance_text() {
    big_stack(|| {
        use lodestone::{SpeechVoice, WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<style>body{margin:0}button{display:block;width:140px;height:50px}</style><button>Speak</button><script>
            let traps=0;
            const s=speechSynthesis,u=new SpeechSynthesisUtterance("Hi");
            function trap(){traps++;throw Error("page hook")}
            s.getVoices=trap;
            for(const [C,k] of [[SpeechSynthesisVoice,"name"],[SpeechSynthesisEvent,"charIndex"],
                [SpeechSynthesisErrorEvent,"error"]])Object.defineProperty(C.prototype,k,{set:trap});
            Object.setPrototypeOf(SpeechSynthesisEvent,trap);
            Object.setPrototypeOf(SpeechSynthesisErrorEvent,trap);
            s.onvoiceschanged=e=>console.log(e.type,traps);
            u.onerror=e=>console.log(e.error,e instanceof SpeechSynthesisErrorEvent,e.utterance===u,traps);
            u.onstart=e=>{u.text="changed";console.log(e.type,e instanceof SpeechSynthesisEvent)};
            u.onend=e=>console.log(e.type,e.charIndex,s.speaking,traps);
            const b=document.querySelector("button");b.onclick=()=>s.speak(u);
            try{s.speak(Object.create(SpeechSynthesisUtterance.prototype))}catch(e){console.log(e.name)}
            try{s.getVoices=SpeechSynthesis.prototype.getVoices;s.getVoices.call({})}catch(e){console.log(e.name)}
            s.getVoices=trap;b.click();
        </script>"#,
            |r| match r {
                R::SpeechVoices => D::Voices(vec![SpeechVoice {
                    name: "voice".into(),
                    lang: "en".into(),
                    uri: "local".into(),
                    local: true,
                    default: true,
                }]),
                R::Speak { text, .. } if text == "Hi" => D::Grant,
                _ => D::Deny,
            },
        );
        assert_eq!(
            messages(&settle(&mut v)),
            ["TypeError", "TypeError", "not-allowed true true 0"]
        );
        v.speech_voices_changed();
        assert_eq!(messages(&settle(&mut v)), ["voiceschanged 0"]);
        click_at(&mut v, 5., 5.);
        assert_eq!(messages(&settle(&mut v)), ["start true", "end 2 false 0"]);
    });
}

#[test]
fn native_edits_and_script_notifications_share_control_direction() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"<textarea id=t>abc</textarea><script>
        var t=document.getElementById("t");
        t.focus();
        t.onselect=()=>console.log("select");
        t.onselectionchange=()=>console.log(t.selectionDirection);
        t.setSelectionRange(2,2,"backward");
        t.setSelectionRange(3,3,"backward");
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["select", "backward"]);
        v.evaluate_script("t.setSelectionRange(3,3,'backward')");
        assert!(messages(&settle(&mut v)).is_empty());
        v.evaluate_script("t.value='abc';t.setSelectionRange(1,2,'backward')");
        assert_eq!(messages(&settle(&mut v)), ["select", "backward"]);
        v.send_input(InputEvent::Text { text: "x".into() });
        let edited = settle(&mut v);
        assert!(errors(&edited).is_empty(), "{edited:?}");
        assert_eq!(messages(&edited), ["none"]);
        v.evaluate_script(
            "console.log([t.value,t.selectionStart,t.selectionEnd,t.selectionDirection].join(','))",
        );
        assert_eq!(messages(&settle(&mut v)), ["axc,2,2,none"]);
    })
}

#[test]
fn invoker_targets_and_disabled_state_ignore_replaced_page_properties() {
    big_stack(|| {
        let (mut v, ev) = load(
            true,
            r#"<button commandfor=t command=--go>Go</button><p id=t>here</p>
        <fieldset disabled><button commandfor=t command=--disabled>No</button></fieldset>
        <script>
        const opener=document.querySelector("button"),target=document.getElementById("t");
        const trap=()=>{throw Error("page hook")};
        target.oncommand=e=>console.log(e.command,e.source===opener);
        for(const [object,key] of [[opener,"ownerDocument"],[opener,"disabled"],[target,"isConnected"],
             [target,"localName"],[document,"getElementById"]])Object.defineProperty(object,key,{get:trap});
        document.querySelector("fieldset button").click();
        </script>"#,
        );
        assert!(errors(&ev).is_empty() && messages(&ev).is_empty(), "{ev:?}");
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["--go true"]);
        v.evaluate_script("opener.commandForElement=target;opener.setAttribute('commandfor','');opener.click();console.log(opener.commandForElement===null)");
        assert_eq!(messages(&settle(&mut v)), ["true"]);
    });
}

#[test]
fn invoker_dialog_source_and_state_survive_move_before() {
    big_stack(|| {
        let (mut v, _) = load(true, "<main></main>");
        assert!(v.evaluate_script(r###"
 const d=document,m=d.querySelector("main");
 function ok(value,message){if(!value)throw Error(message)}

 m.innerHTML='<section></section><aside></aside><button command="SHOW-MODAL" commandfor="dlg">Open</button>'+
    '<dialog id=dlg><details open><summary>More</summary><input value="hello"></details>'+
    '<button command="request-close" commandfor="dlg" value="done">OK</button></dialog>';
 const opener=m.querySelector("button"),dlg=m.querySelector("dialog"),closer=dlg.querySelector("button");
 const field=dlg.querySelector("input"),details=dlg.querySelector("details");
 const events=[];
 dlg.ontoggle=e=>events.push(e.newState+":"+(e.source===opener?"open":e.source===closer?"close":"other"));
 opener.click();
 ok(dlg.open&&dlg.matches(":modal"),"show");
        "###));
        assert!(errors(&settle(&mut v)).is_empty());
        assert!(v.evaluate_script(r###"
 field.focus();field.setSelectionRange(1,4,"backward");
 m.firstChild.moveBefore(dlg,null);
 ok(dlg.open&&dlg.matches(":modal")&&details.open&&d.activeElement===field,"state");
 ok(field.selectionStart===1&&field.selectionEnd===4&&field.selectionDirection==="backward","selection");
 dlg.oncancel=e=>e.preventDefault();closer.click();ok(dlg.open,"cancel");
 dlg.oncancel=null;closer.click();
 ok(!dlg.open&&dlg.returnValue==="done","closed");
 dlg.onclose=()=>console.log(events.join());

 console.log("preserved");
        "###));
        let events = settle(&mut v);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["preserved", "open:open,closed:close"]);
    })
}

#[test]
fn command_copy_uses_the_same_closed_transfer_and_selection_as_host_copy() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}button{height:50px;width:180px}</style>
            <button>act</button><p>selected</p><script>
            let saved, custom=true;
            const fail=()=>{throw new Error("changed public entry")};
            const data=Function.call.bind(DataTransfer.prototype.getData);
            const put=Function.call.bind(DataTransfer.prototype.setData);
            const C=ClipboardEvent;
            Object.setPrototypeOf(C,fail);
            window.DataTransfer=window.ClipboardEvent=fail;
            document.oncopy=e=>{
                console.log(e instanceof C,e.bubbles,e.cancelable);
                saved=e.clipboardData;
                if(custom){put(saved,"text","chosen");e.preventDefault()}
            };
            const text=document.querySelector("p").firstChild;
            const selection=getSelection();
            selection.toString=fail;
            document.getSelection=fail;
            document.querySelector("button").onpointerdown=()=>{
                selection.setBaseAndExtent(text,0,text,8);
                console.log(document.execCommand("COPY"),data(saved,"text").length);
                console.log(document.execCommand("copy"));
                custom=false;
            };
            </script>"#,
            |r| match r {
                R::WriteClipboard(s) if s == "chosen" || s == "selected" => D::Grant,
                _ => D::Deny,
            },
        );
        settle(&mut v);
        for _ in 0..2 {
            click_row(&mut v, 0);
            let events = settle(&mut v);
            assert_eq!(
                messages(&events),
                ["true true true", "true 0", "false"],
                "{events:?}"
            );
        }
    });
}

#[test]
fn clipboard_and_permission_results_are_built_with_original_operations() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}button{height:50px;width:180px}</style>
            <button>act</button><script>
            const fail=()=>{throw new Error("changed public operation")};
            const button=document.querySelector("button");
            const bytes=Function.call.bind(Blob.prototype.arrayBuffer);
            Blob.prototype.text=Blob.prototype.arrayBuffer=fail;
            window.Blob=window.EventTarget=fail;
            const S=PermissionStatus;
            Object.setPrototypeOf(S,fail);
            navigator.permissions.query({name:"clipboard-read"}).then(p=>console.log(p instanceof S,p.name,p.state));
            button.onclick=async()=>{
                const items=await navigator.clipboard.read();
                const image=await items[0].getType("image/png");
                console.log((await bytes(image)).byteLength);
                Object.defineProperty(image,"type",{get:fail});
                Object.defineProperty(image,"size",{get:fail});
                await navigator.clipboard.write(items);
                console.log("sent",navigator.userActivation.isActive);
            };
            </script>"#,
            |r| match r {
                R::Query(n) if n == "clipboard-read" => D::Grant,
                R::ReadClipboard => D::ClipboardPng(b"\x89PNG\r\n\x1a\n".to_vec()),
                R::WriteClipboardPng(bytes) if bytes == b"\x89PNG\r\n\x1a\n" => D::Grant,
                _ => D::Deny,
            },
        );
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            ["true clipboard-read granted"],
            "{events:?}"
        );
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["8", "sent false"]);
    });
}

#[test]
fn picked_files_do_not_invoke_public_iterators_or_a_replaced_file_parent() {
    big_stack(|| {
        use lodestone::{PickedFile, WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}button{width:140px;height:50px}</style>
            <button>pick</button><form><input type=file name=picture></form>
            <script>
                const input=document.querySelector("input");
                const name=Object.getOwnPropertyDescriptor(File.prototype,"name").get;
                const read=Blob.prototype.arrayBuffer;
                let traps=0;
                Object.setPrototypeOf(File,class extends Blob{constructor(...a){traps++;super(...a)}});
                Object.defineProperty(File.prototype,"name",{get(){traps++;return "fake"}});
                document.querySelector("button").onclick=async()=>{
                    const prior=Array.prototype[Symbol.iterator];
                    Array.prototype[Symbol.iterator]=function(){traps++;throw Error("picker used page iterator")};
                    try{input.showPicker()}catch(e){console.log(e.name);return}
                    finally{Array.prototype[Symbol.iterator]=prior}
                    const list=input.files, file=list.item(0), bytes=new Uint8Array(await read.call(file));
                    const trap=()=>{traps++;throw new Error("public entry")};
                    Object.defineProperty(list,"length",{get:trap});
                    list[Symbol.iterator]=trap;
                    Object.defineProperty(input,"files",{get:trap});
                    const body=new FormData(input.form);
                    console.log(name.call(file),input.value,bytes[1],body.get("picture")===file,traps);
                };
            </script>"#,
            |r| match r {
                R::Picker { .. } => D::Files(vec![PickedFile {
                    name: "private.txt".into(),
                    content_type: "text/plain".into(),
                    last_modified: 31,
                    bytes: vec![0, 255, 42],
                }]),
                _ => D::Deny,
            },
        );
        settle(&mut v);
        click_row(&mut v, 0);
        assert_eq!(
            messages(&settle(&mut v)),
            [r"private.txt C:\fakepath\private.txt 255 true 0"]
        );
    });
}

#[test]
fn geolocation_clear_watch_reads_an_id_once_and_cancels_the_right_watch() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<script>
            let reads=0;
            const a=navigator.geolocation.watchPosition(()=>console.log("wrong"));
            const b=navigator.geolocation.watchPosition(p=>{
                navigator.geolocation.clearWatch(b);
                console.log("right",reads,p.coords.latitude);
            });
            navigator.geolocation.clearWatch({valueOf(){return ++reads===1?a:b}});
        </script>"#,
            |r| match r {
                R::Position { .. } => D::Location {
                    latitude_e7: 20000000,
                    longitude_e7: 0,
                    accuracy_mm: 0,
                },
                _ => D::Deny,
            },
        );
        assert_eq!(messages(&settle(&mut v)), ["right 1 2"]);
    });
}

#[test]
fn sharing_uses_the_original_document_url_and_url_getter() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let want = url().join("share").unwrap();
        let mut v = hosted_page(
            r#"<script>
            const hit=()=>{throw Error("unexpected lookup")};
            Object.defineProperty(document,"URL",{get:hit});
            Object.defineProperty(URL.prototype,"href",{get:hit});
            console.log(navigator.canShare({url:"share"}),navigator.canShare({url:"file:///blocked"}));
        </script>"#,
            move |r| match r {
                R::CanShare { url, .. } if url == want.as_str() => D::Grant,
                _ => D::Deny,
            },
        );
        assert_eq!(messages(&settle(&mut v)), ["true false"]);
    });
}

#[test]
fn freezing_transfer_items_does_not_break_copy_or_reopen_a_closed_item() {
    big_stack(|| {
        use lodestone::{WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html><style>body{margin:0}button{height:50px;width:180px}</style>
            <button>act</button><script>
            let saved,item;
            document.oncopy=e=>{
                e.clipboardData.setData("text","safe");
                saved=e.clipboardData.items;
                item=saved[0];
                Object.freeze(saved);
                e.preventDefault();
            };
            document.querySelector("button").onpointerdown=()=>{
                console.log(document.execCommand("copy"),saved.length,saved[0]===undefined);
                item.getAsString(()=>console.log("unexpected text"));
            };
            </script>"#,
            |r| match r {
                R::WriteClipboard(s) if s == "safe" => D::Grant,
                _ => D::Deny,
            },
        );
        settle(&mut v);
        click_row(&mut v, 0);
        assert_eq!(messages(&settle(&mut v)), ["true 0 true"]);
    });
}

#[test]
fn physical_touches_keep_their_coordinates_and_identity_after_page_replacements() {
    use lodestone::TouchPhase::*;
    big_stack(|| {
        let (mut v, events) = load_on(
            2,
            true,
            r#"<div id=d style="touch-action:none"></div>
        <script>
        const d=document.getElementById("d");
        let hits=0;
        d.ontouchstart=e=>{
            const p=e.changedTouches.item(0);
            console.log(e.isTrusted,p.target===d,p.clientX,p.clientY,p.identifier,
                e.touches.length,e.targetTouches.length,e.touches.item(e.touches.length-1)===p,
                e.targetTouches.item(e.targetTouches.length-1)===p,hits);
        };
        function trap(){hits++;throw Error("unexpected touch hook")}
        Array.prototype[Symbol.iterator]=Array.prototype.push=Number=UIEvent=trap;
        Object.defineProperty(Object.prototype,"force",{set:trap,configurable:true});
        </script>"#,
        );
        assert!(messages(&events).is_empty(), "{events:?}");
        v.send_touch(Start, 7, 10., 35.);
        v.send_touch(Start, 8, 15., 36.);
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            [
                "true true 10 35 7 1 1 true true 0",
                "true true 15 36 8 2 2 true true 0"
            ],
            "{events:?}"
        );
    });
}

#[test]
fn dialog_controls_use_original_form_and_focus_operations_after_page_changes() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"
        <button id=out>out</button><dialog><form method=dialog><button value=done>ok</button></form></dialog>
        <script>
        const dlg=document.querySelector("dialog"), f=dlg.querySelector("form"), b=f.querySelector("button");
        const out=document.getElementById("out");
        out.focus();
        const active=Object.getOwnPropertyDescriptor(Document.prototype,"activeElement").get;
        let hits=0;
        function trap(){hits++;throw Error("unexpected lookup")}
        for(const [target,key] of [[document,"activeElement"],[b,"form"],[b,"type"]])
            Object.defineProperty(target,key,{get:trap});
        f.requestSubmit=trap;
        window.HTMLInputElement=window.HTMLButtonElement=trap;
        f.onsubmit=e=>console.log(e instanceof SubmitEvent,e.submitter===b);
        dlg.showModal();
        b.click();
        console.log(dlg.open,dlg.returnValue,active.call(document)===out,hits);
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["true true", "false done true 0"]);
        assert_eq!(navigations(&events), [url()], "only the initial load");
    })
}

#[test]
fn summary_click_uses_the_native_parent_and_open_attribute() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<details><summary>show</summary></details><script>
            const details=document.querySelector("details"),s=details.firstElementChild;
            let hits=0;
            function trap(){hits++;throw Error("page getter")}
            for(const [target,key] of [[s,"localName"],[s,"parentElement"],[details,"open"]])
                Object.defineProperty(target,key,{get:trap,set:trap});
            details.ontoggle=e=>console.log(e instanceof ToggleEvent,e.oldState,e.newState,hits);
            s.click();console.log(details.hasAttribute("open"));
        </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["true", "true closed open 0"]);
    });
}

#[test]
fn the_first_command_click_uses_private_layer_delivery() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"
            <button command="show-popover" commandfor="p">Show</button>
            <div id=p popover>ok</div>
            <script>
            function pending(){return typeof Object.getOwnPropertyDescriptor(window,"ToggleEvent").get}
            addEventListener("load",()=>console.log("load",pending()));
            document.getElementById("p").ontoggle=e=>console.log(e.newState,e.source===document.querySelector("button"));
            delete window.CommandEvent;
            </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["load function"]);
        assert!(
            v.evaluate_script("console.log(pending());document.querySelector('button').click()")
        );
        let events = settle(&mut v);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["function", "open true"]);
        assert!(v.evaluate_script("console.log(pending(),typeof window.CommandEvent)"));
        assert_eq!(messages(&settle(&mut v)), ["undefined undefined"]);
    })
}

#[test]
fn trusted_edits_and_copy_follow_private_live_selection_boundaries() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            r#"
            <div contenteditable>ab😀d</div><script>
            const e=document.querySelector("div"),s=getSelection(),t=e.firstChild;
            e.focus();s.collapse(t,4);
            let hits=0;
            const trap=()=>{hits++;throw Error("unexpected page method")};
            s.getRangeAt=s.setBaseAndExtent=s.extend=s.toString=trap;
            Range.prototype.deleteContents=CharacterData.prototype.insertData=Node.prototype.contains=trap;
            Object.defineProperty(s,"anchorNode",{get:trap});
            Object.defineProperty(t,"data",{get:trap});
            e.oninput=ev=>console.log(ev.inputType,e.textContent);
            </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        key(&mut v, Key::Backspace);
        v.send_input(InputEvent::Text { text: "Z".into() });
        for key in ['a', 'c', 'x'] {
            v.send_input(InputEvent::Key {
                key: Key::Char(key),
                pressed: true,
                modifiers: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            });
        }
        assert!(v.evaluate_script("console.log(hits)"));
        let events = settle(&mut v);
        let copied: Vec<_> = events
            .iter()
            .filter_map(|e| {
                if let ViewEvent::CopyRequested { text } = e {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(copied, ["abZd", "abZd"], "{events:?}");
        assert_eq!(
            messages(&events),
            [
                "deleteContentBackward abd",
                "insertText abZd",
                "deleteByCut ",
                "0"
            ],
            "{events:?}"
        );
        assert!(errors(&events).is_empty(), "{events:?}");
    });
}

#[test]
fn insert_paragraph_and_plaintext_ignore_replaced_dom_methods() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<div contenteditable>abcd</div><div contenteditable=plaintext-only>ef</div>
            <script>
            const [a,b]=document.querySelectorAll("div"),s=getSelection();
            const trap=()=>{throw Error("unexpected editor hook")};
            a.focus();s.collapse(a.firstChild,2);
            Element.prototype.append=Element.prototype.closest=Document.prototype.createTextNode=trap;
            Range.prototype.extractContents=Range.prototype.setStart=trap;
            Object.defineProperty(b,"contentEditable",{get:trap});
            console.log(document.execCommand("insertParagraph"),a.firstChild.data,a.lastChild.localName,a.lastChild.textContent);
            b.focus();s.collapse(b.firstChild,1);
            console.log(document.execCommand("insertParagraph"),b.textContent==="e\nf");
            </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["true ab p cd", "true true"]);
    })
}

#[test]
fn composing_text_never_iterates_private_event_names_through_the_page() {
    big_stack(|| {
        let (mut v, _) = load(
            true,
            r#"<input><script>
            document.querySelector("input").focus();
            document.oncompositionupdate=e=>console.log(e.data,e instanceof CompositionEvent);
            document.onbeforeinput=e=>console.log(e.type,e.inputType,e.isComposing);
            document.oninput=e=>console.log(e.type,e.inputType,e.isComposing);
            Array.prototype[Symbol.iterator]=()=>{throw Error("unexpected iterator")};
            </script>"#,
        );
        v.ime_preedit("å");
        let events = settle(&mut v);
        assert_eq!(
            messages(&events),
            [
                "å true",
                "beforeinput insertCompositionText true",
                "input insertCompositionText true"
            ],
            "{events:?}"
        );
        assert!(errors(&events).is_empty(), "{events:?}");
    });
}

#[test]
fn beforeinput_can_move_the_live_selection_but_cannot_redirect_the_edit_outside_its_host() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"
            <div contenteditable>one</div><div contenteditable>two</div>
            <script>
            const [a,b]=document.querySelectorAll("div"),s=getSelection();
            a.focus();s.collapse(a.firstChild,0);
            let count=0;a.oninput=()=>count++;
            a.onbeforeinput=()=>s.collapse(a.firstChild,2);
            console.log(document.execCommand("insertText",false,"!"),a.textContent);
            a.onbeforeinput=()=>s.collapse(b.firstChild,1);
            console.log(document.execCommand("insertText",false,"?"),a.textContent,b.textContent,count);
            s.collapse(a.firstChild,0);
            a.onbeforeinput=()=>s.removeAllRanges();
            console.log(document.execCommand("delete"),count);
            </script>"#,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            ["true on!e", "false on!e two 1", "false 1"]
        );
    });
}

#[test]
fn picked_files_restyle_controls_and_owners_without_attribute_records() {
    big_stack(|| {
        use lodestone::{PickedFile, WebDecision as D, WebRequest as R};
        let mut v = hosted_page(
            r#"<!doctype html>
            <style>
                body{margin:0} input{display:block;height:50px}
                input:invalid{width:111px} input:valid{width:141px}
                form:invalid{width:161px} form:valid{width:191px}
            </style>
            <form><input type=file name=a required><input type=file name=b required></form>
            <script>
                const [a,b]=document.querySelectorAll("input"), form=a.form;
                const read=()=>console.log(getComputedStyle(b).width,
                    getComputedStyle(form).width, b.validity.valueMissing);
                new MutationObserver(()=>console.log("unexpected attribute"))
                    .observe(form,{attributes:true,subtree:true});
            </script>"#,
            |r| match r {
                R::Picker { .. } => D::Files(vec![PickedFile {
                    name: "x".into(),
                    content_type: "text/plain".into(),
                    last_modified: 17,
                    bytes: vec![97],
                }]),
                _ => D::Deny,
            },
        );
        settle(&mut v);
        click_row(&mut v, 0);
        settle(&mut v);
        for (code, expected) in [
            ("read()", "111px 161px true"),
            ("b.files=a.files;read()", "141px 191px false"),
            ("b.value='';read()", "111px 161px true"),
            ("b.files=a.files;read()", "141px 191px false"),
            ("form.reset();read()", "111px 161px true"),
        ] {
            v.evaluate_script(code);
            let events = settle(&mut v);
            assert_eq!(messages(&events), [expected], "{code}: {events:?}");
        }
    });
}

#[test]
fn errors_of_a_clicked_handler_attribute_have_its_place_in_the_document() {
    big_stack(|| {
        // The handler's error carries the document's URL and the line and column of the
        // attribute value in `ErrorEvent` and `stack`; a value script set counts as before: it
        // is compiled by `Function`, whose text has the body on its third line.
        let page = "<script>onerror = function (m, f, l, c, e) {\
                    console.log(m.split(' (')[0], f, l, c, e.stack.split('\\n')[1]); return true; };\
                    </script>\n\
                    <div onclick=\"null.x\"></div>\n\
                    <div id=s onclick=\"null.y\"></div>\
                    <script>document.getElementById('s').setAttribute('onclick', 'null.y')</script>";
        let (mut v, _) = load(true, page);
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            [
                "TypeError: cannot read property 'x' of null https://a.test/ 2 19     \
              at anonymous (https://a.test/:2:19)"
            ]
        );
        click_row(&mut v, 1);
        let events = settle(&mut v);
        let got = messages(&events);
        assert_eq!(got.len(), 1, "{events:?}");
        assert!(
            got[0].ends_with("at anonymous (unknown at :3:5)"),
            "{got:?}"
        );
    });
}

/// Heights, positions and margins are Chromium's.
#[test]
fn auto_margins_centre_a_box_whose_height_is_its_contents() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<style>.w{position:relative;height:200px;width:200px}
            .w>*{position:absolute;inset:0;margin:auto;width:50px;height:fit-content}
            i{display:block;height:40px}</style>
            <section class=w><p><i></i></section>
            <section class=w><p style="margin-top:10px"><i></i></section>
            <section class=w><p style="margin-bottom:10px"><i></i></section>
            <section class=w><p style="top:30px;padding:5px"><i></i></section>
            <section class=w><p style="max-height:20px"><i></i></section>
            <section class=w><p><i style="height:300px"></i></section>
            <section class=w><p style="align-self:end"><i></i></section>
            <section class=w><p style="height:max-content;bottom:auto"><i></i></section>
            <section class=w><p style="height:auto;max-height:50px"><i></i></section>
            <section class=w><p style="height:auto"><i></i></section>
            <section class=w><p style="height:auto;aspect-ratio:1"><i></i></section>
            <section class=w><p style="height:auto;width:auto;aspect-ratio:2;margin:0"><i></i></section>
            <section class=w><p style="height:50px;width:auto;aspect-ratio:1;margin:0"><i></i></section>
            <section class=w><p style="height:auto;width:auto;aspect-ratio:2;margin:0;right:auto"><i></i></section>
            <section class=w><p><i></i><b style="position:absolute;bottom:0;right:0;height:9px"></b></section>
            <script>console.log([...document.querySelectorAll(".w>*")].map(e => {
                const r = e.getBoundingClientRect(), p = e.parentNode.getBoundingClientRect();
                const c = getComputedStyle(e), b = e.querySelector("b");
                return [r.y - p.y, r.height, r.width, parseInt(c.marginTop), parseInt(c.bottom)]
                    .concat(b ? b.getBoundingClientRect().bottom - p.y : []).join()}).join(" "))</script>"#,
        );
        assert_eq!(
            messages(&events),
            [
                "80,40,50,80,0 10,40,50,10,0 150,40,50,150,0 90,50,60,60,0 90,20,50,90,0 \
                 -50,300,50,-50,0 80,40,50,80,0 0,40,50,0,160 75,50,50,75,0 0,200,50,0,0 \
                 75,50,50,75,0 0,100,200,0,100 0,50,50,0,150 0,200,400,0,0 80,40,50,80,0,120"
            ]
        );
    });
}

#[test]
fn a_modal_dialog_and_a_popover_are_centred_and_stay_in_the_view() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<dialog id=a>a</dialog><dialog id=b><p style="width:900px;height:900px"></dialog>
            <section id=c popover>c</section><script>
            const show = e => { const r = e.getBoundingClientRect(), c = getComputedStyle(e);
                console.log(innerWidth - r.width - 2 * r.x, innerHeight - r.height - 2 * r.y, r.y > 16,
                    c.maxHeight, c.overflow, innerWidth - r.width) };
            a.showModal(); show(a); a.close(); b.showModal(); show(b); b.close();
            c.showPopover(); show(c)</script>"#,
        );
        assert!(
            messages(&events)
                .iter()
                .map(|m| m.rsplit_once(' ').unwrap().0)
                .eq([
                    "0 0 true calc(100% - 38px) auto",
                    "0 0 false calc(100% - 38px) auto",
                    "0 0 true none auto"
                ]),
            "{events:?}"
        );
    });
}
