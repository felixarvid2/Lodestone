//! Named access on the window: elements by their id or name, frames by their name. What each case
//! gives was checked against Chromium.

use lodestone::{AllowAll, Engine, EngineConfig, View, ViewConfig, ViewEvent};

fn log(html: &str) -> Vec<String> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view: View = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
    view.load_html(html, "https://example.test/".parse().unwrap());
    let mut lines = Vec::new();
    for _ in 0..200 {
        view.pump(std::time::Instant::now());
        for event in view.drain_events() {
            if let ViewEvent::Console { message, .. } | ViewEvent::ScriptError { message } = event {
                lines.push(message);
            }
        }
        if lines.last().is_some_and(|l| l == "done") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    lines
}

#[test]
fn elements_are_globals_by_id_and_some_by_name() {
    assert_eq!(
        log(
            "<div id=menu></div><form name=login id=form1></form><img name=pic>\
             <a name=anchor></a><input name=field><p id=dup></p><p id=dup></p><p id=7></p>\
             <script>const say = f => { try { const v = f(); \
             console.log(v?.nodeType ? v.localName : v instanceof HTMLCollection ? v.length : \
             String(v)) } catch (e) { console.log(e.name) } };\
             say(() => menu); say(() => window.login); say(() => form1); say(() => pic);\
             say(() => window.anchor); say(() => window.field); say(() => dup);\
             say(() => window[7]); say(() => nothing); say(() => typeof nothing);\
             console.log('done')</script>"
        ),
        [
            "div",
            "form",
            "form",
            "img",
            "undefined",
            "undefined",
            "2",
            "p",
            "ReferenceError",
            "undefined",
            "done",
        ]
    );
}

#[test]
fn everything_else_wins_over_a_named_element() {
    assert_eq!(
        log(
            "<p id=location></p><p id=addEventListener></p><p id=toString></p><p id=mine></p>\
             <p id=lexical></p><p id=assigned></p>\
             <script>var mine; let lexical = 1; assigned = 2;\
             console.log(location.href, typeof addEventListener, typeof window.toString);\
             console.log(mine, lexical, window.lexical.id, assigned);\
             console.log(window.hasOwnProperty('assigned'), 'menu' in window);\
             console.log('done')</script>"
        ),
        [
            "https://example.test/ function function",
            "undefined 1 lexical 2",
            "true false",
            "done",
        ]
    );
}

#[test]
fn names_follow_the_document() {
    assert_eq!(
        log("<p id=old></p><script>const p = old; p.id = 'fresh';\
             console.log(window.old, fresh === p); p.remove(); console.log(window.fresh);\
             const made = document.createElement('i'); made.id = 'made';\
             console.log(window.made); document.body.append(made); console.log(window.made === made);\
             console.log('done')</script>"),
        ["undefined true", "undefined", "undefined", "true", "done",]
    );
}

#[test]
fn the_named_properties_object_cannot_be_changed() {
    assert_eq!(
        log(
            "<p id=menu></p><script>const names = Object.getPrototypeOf(Window.prototype);\
             console.log(String(names), Object.getPrototypeOf(names) === EventTarget.prototype,\
             window instanceof EventTarget);\
             const d = Object.getOwnPropertyDescriptor(names, 'menu');\
             console.log(d.value === menu, d.writable, d.enumerable, d.configurable);\
             console.log(Reflect.deleteProperty(names, 'menu'),\
             Reflect.defineProperty(names, 'x', {value: 1, configurable: true}),\
             Reflect.preventExtensions(names), Reflect.setPrototypeOf(names, null));\
             console.log(Object.keys(window).includes('menu')); console.log('done')</script>"
        ),
        [
            "[object WindowProperties] true true",
            "true true false true",
            "false false false false",
            "false",
            "done",
        ]
    );
}

#[test]
fn a_frame_name_is_its_window() {
    assert_eq!(
        log(
            "<iframe name=user id=frame srcdoc=x></iframe><p id=user></p>\
             <script>onload = () => {\
             console.log(user === document.querySelector('iframe').contentWindow, frame.localName);\
             console.log('done') }</script>"
        ),
        ["true iframe", "done"]
    );
}
