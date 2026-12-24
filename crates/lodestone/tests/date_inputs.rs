//! Date and time inputs: what they show, their size, and editing them field by field. The sizes
//! and values are those of Chromium for the same pages.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, PointerButton, Url, View,
    ViewConfig, ViewEvent,
};

/// Runs `f` with a page of `html`, whose scripts log what they see.
fn with_view<R: Send + 'static>(html: &str, f: impl FnOnce(&mut View) -> R + Send + 'static) -> R {
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0}}input{{display:block;margin:0}}</style>{html}\
         <script>const i = document.querySelector('input'), log = [];\
         for (const t of ['input', 'change']) i.addEventListener(t, () => log.push(t + ':' + i.value));\
         function tell() {{ console.log(log.join(' ')); log.length = 0; }}</script>"
    );
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(
                ViewConfig {
                    width: 600,
                    height: 400,
                    scale_factor: 1.0,
                },
                Box::new(AllowAll),
            );
            v.load_html(&html, Url::parse("https://a.test/").unwrap());
            f(&mut v)
        })
        .expect("spawn")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn logged(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

fn run(v: &mut View, script: &str) -> String {
    assert!(v.evaluate_script(script));
    logged(v).join("|")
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

fn click(v: &mut View, x: f32, y: f32) {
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

fn type_text(v: &mut View, t: &str) {
    v.send_input(InputEvent::Text { text: t.into() });
}

#[test]
fn a_date_input_has_the_size_of_its_fields_and_sign() {
    let expected = [
        ("type=date", "125.3 21.3"),
        ("type=date value=2026-12-24", "125.3 21.3"),
        ("type=time value=13:05", "104 24"),
        ("type=time value=13:05:30", "130 24"),
        ("type=datetime-local", "211.3 21.3"),
        ("type=month value=2026-12", "155.3 21.3"),
        ("type=week", "147.3 21.3"),
        ("type=date disabled value=2026-12-24", "125.3 21.3"),
        (
            "type=date style='border:1px solid;appearance:none'",
            "123.3 19.3",
        ),
        ("type=date style='width:200px;height:40px'", "205 44"),
    ];
    let html: String = expected
        .iter()
        .map(|(a, _)| format!("<input {a}>"))
        .collect();
    let got = with_view(&html, |v| {
        run(
            v,
            "for (const e of document.querySelectorAll('input')) {\
               const r = e.getBoundingClientRect();\
               console.log([r.width, r.height].map(x => +x.toFixed(1)).join(' '));\
             }",
        )
    });
    let expected: Vec<_> = expected.iter().map(|e| e.1).collect();
    assert_eq!(got, expected.join("|"));
}

#[test]
fn digits_fill_the_fields_one_after_the_other() {
    with_view("<input type=date required>", |v| {
        click(v, 8.0, 10.0);
        type_text(v, "1");
        type_text(v, "2");
        type_text(v, "24");
        // Not all of it yet: no value, and no event for it.
        assert_eq!(
            run(
                v,
                "tell(); console.log(i.value, i.validity.badInput, i.validity.valueMissing)"
            ),
            "| true true"
        );
        for d in ["2", "0", "2", "6"] {
            type_text(v, d);
        }
        assert_eq!(
            run(v, "tell(); console.log(i.validity.valid)"),
            "input:0002-12-24 input:0020-12-24 input:0202-12-24 input:2026-12-24|true"
        );
        // The active field is the year. The others keep their numbers.
        key(v, Key::ArrowUp);
        key(v, Key::ArrowLeft);
        key(v, Key::ArrowDown);
        assert_eq!(
            run(v, "tell()"),
            "input:2027-12-24 change:2027-12-24 input:2027-12-23 change:2027-12-23"
        );
        // Without a day it is no date.
        key(v, Key::Backspace);
        assert_eq!(run(v, "tell()"), "input:");
        type_text(v, "5");
        assert_eq!(run(v, "tell()"), "input:2027-12-05");
        // The end of typing is told when the field is left.
        assert_eq!(run(v, "i.blur(); tell()"), "change:2027-12-05");
    });
}

#[test]
fn a_press_picks_the_field_and_a_script_replaces_all() {
    with_view("<input type=date value=2026-02-28>", |v| {
        // On the day: 29 is one more than the month has that year.
        click(v, 40.0, 10.0);
        key(v, Key::ArrowUp);
        assert_eq!(run(v, "tell()"), "input: change:");
        // On the year: 2028 has the day.
        click(v, 70.0, 10.0);
        type_text(v, "2028");
        assert!(run(v, "tell()").ends_with("input:2028-02-29"));
        assert_eq!(
            run(v, "i.value = ''; tell(); console.log(i.validity.badInput)"),
            "|false"
        );
        type_text(v, "2026-12-24");
        assert_eq!(run(v, "tell()"), "input:2026-12-24");
        assert_eq!(
            run(v, "i.type = 'text'; console.log(i.value)"),
            "2026-12-24"
        );
    });
}

#[test]
fn times_have_a_half_of_the_day() {
    with_view("<input type=time value=09:30>", |v| {
        click(v, 65.0, 12.0);
        type_text(v, "p");
        assert_eq!(run(v, "tell()"), "input:21:30");
        key(v, Key::Home);
        type_text(v, "12");
        assert!(run(v, "tell()").ends_with("input:12:30"));
        // A step past the end of the day changes nothing.
        assert_eq!(
            run(v, "i.value = '23:59'; i.stepUp(); console.log(i.value)"),
            "23:59"
        );
    });
}

#[test]
fn a_read_only_date_keeps_its_value() {
    with_view("<input type=date readonly value=2026-12-24>", |v| {
        click(v, 40.0, 10.0);
        key(v, Key::ArrowUp);
        type_text(v, "1");
        assert_eq!(run(v, "tell(); console.log(i.value)"), "|2026-12-24");
    });
}
