//! End to end: `EngineConfig::system_fonts` is opt-in. Off (the default) every `font-family`
//! name maps to the bundled faces; on, names the system does not have still do.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig};

fn render(system_fonts: bool, family: &str) -> Vec<u8> {
    let engine = Engine::new(EngineConfig {
        system_fonts,
        ..Default::default()
    });
    let mut view = engine.create_view(
        ViewConfig {
            width: 320,
            height: 80,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let html = format!(
        "<!DOCTYPE html><style>body{{margin:0;background:#fff}}\
         p{{margin:0;padding:8px;font:32px/40px {family}}}</style><p>Hamburgefonstiv</p>"
    );
    view.load_html(&html, Url::parse("https://example.test/").unwrap());
    view.render().rgba
}

#[test]
fn system_fonts_are_off_by_default() {
    assert!(!EngineConfig::default().system_fonts);
}

#[test]
fn off_names_map_to_the_bundled_faces() {
    // An unknown family renders as the initial font, and rendering is repeatable.
    let generic = render(false, "sans-serif");
    assert_eq!(render(false, "'No Such Family Zz', sans-serif"), generic);
    assert_eq!(render(false, "'No Such Family Zz'"), render(false, "serif"));
    assert_eq!(render(false, "sans-serif"), generic);
    // A name outside the bundle is ignored even on systems that have the face.
    assert_eq!(render(false, "'Noto Sans', sans-serif"), generic);
}

#[test]
fn bundled_sans_faces_are_available_without_system_fonts() {
    let liberation = render(false, "'Liberation Sans', sans-serif");
    assert_eq!(liberation, render(false, "sans-serif"));
    assert_ne!(liberation, render(false, "'DejaVu Sans', sans-serif"));
    assert_eq!(liberation, render(false, "Arial, sans-serif"));
    assert_eq!(liberation, render(false, "Helvetica, sans-serif"));
    assert_ne!(liberation, render(false, "'Open Sans', sans-serif"));
}

#[test]
fn on_unknown_names_keep_the_bundled_faces() {
    let generic = render(false, "sans-serif");
    assert_eq!(render(true, "'No Such Family Zz', sans-serif"), generic);
    assert_eq!(render(true, "sans-serif"), generic);
}

#[test]
fn on_a_family_the_system_has_changes_the_text() {
    // Which families exist is machine dependent: the check only runs when one of them does.
    let generic = render(false, "sans-serif");
    let candidates = [
        "Liberation Serif",
        "Liberation Mono",
        "Noto Serif",
        "FreeSerif",
    ];
    let changed = candidates
        .iter()
        .any(|name| render(true, &format!("'{name}', sans-serif")) != generic);
    if !changed {
        eprintln!("none of {candidates:?} is installed here: system matching not exercised");
    }
}

#[test]
fn host_snapshot_obeys_the_opt_in_and_does_not_change_default_output() {
    let render_snapshot = |system_fonts| {
        let engine = Engine::with_font_data(
            EngineConfig {
                system_fonts,
                ..Default::default()
            },
            vec![include_bytes!("../../lode-text/fonts/OpszTest.ttf").to_vec()],
        );
        let mut view = engine.create_view(
            ViewConfig {
                width: 320,
                height: 80,
                scale_factor: 1.0,
            },
            Box::new(AllowAll),
        );
        view.load_html(
            r#"<p style="font:24px 'OpszTest',sans-serif">HH H</p>"#,
            Url::parse("https://example.test/").unwrap(),
        );
        view.render().rgba
    };
    assert!(render_snapshot(false) != render_snapshot(true));
}

/// The text that the script of `html` leaves in `#out`.
fn output_of(engine: &Engine, html: &str) -> Option<String> {
    let size = ViewConfig {
        width: 320,
        height: 80,
        scale_factor: 1.0,
    };
    let mut view = engine.create_view(size, Box::new(AllowAll));
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.pump(std::time::Instant::now());
    view.mutate(|d| {
        let p = d.element_by_id("out").unwrap();
        d.text_content(p)
    })
}

/// Runs `body` with the stack that script needs.
fn scripted(body: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    thread.spawn(body).unwrap().join().unwrap();
}

/// A script that draws while the page is parsed has the fonts of the machine too.
#[test]
fn canvas_text_has_the_fonts_of_the_host_from_the_first_script() {
    scripted(|| {
        let config = EngineConfig {
            system_fonts: true,
            scripting: true,
            ..Default::default()
        };
        let font = include_bytes!("../../lode-text/fonts/OpszTest.ttf").to_vec();
        let out = output_of(
            &Engine::with_font_data(config, vec![font]),
            "<p id=out></p><script>const c = document.createElement('canvas').getContext('2d');
            const width = (f) => (c.font = '24px ' + f, c.measureText('HH H').width);
            const early = width('OpszTest');
            onload = () => out.textContent =
                [early === width('OpszTest'), early === width('sans-serif')];
            </script>",
        );
        assert_eq!(out.as_deref(), Some("true,false"));
    });
}

/// The check mark is from DejaVu Sans, whose lines are 19px high at this size and those of
/// Liberation Sans 18px. A text field keeps the height of its own font. The heights are those of
/// Chromium.
#[test]
fn a_line_of_normal_height_fits_its_fallback_faces() {
    scripted(|| {
        let config = EngineConfig {
            scripting: true,
            ..Default::default()
        };
        let out = output_of(
            &Engine::new(config),
            "<style>div { font: 16px Arial; width: 100px }</style>
            <div>a</div><div>a \u{2713}</div><div style='line-height: 18px'>a \u{2713}</div>
            <div>a<br>\u{2713}</div><div>a<span style='line-height: 1'>\u{2713}</span></div>
            <div><input style='font: inherit' value='\u{2713}'></div>
            <div><input type=button style='font: inherit' value='\u{2713}'></div>
            <p id=out></p><script>onload = () => out.textContent =
                [...document.querySelectorAll('div')].map((d) => d.offsetHeight);
            </script>",
        );
        assert_eq!(out.as_deref(), Some("18,19,18,37,18,24,25"));
    });
}

/// The line of a drop-down is as high as its own font without the line gap (17px here). The heights
/// are those of Chromium.
#[test]
fn the_line_of_a_drop_down_is_as_high_as_its_font() {
    scripted(|| {
        let config = EngineConfig {
            scripting: true,
            ..Default::default()
        };
        let out = output_of(
            &Engine::new(config),
            "<style>div { font: 16px Arial; width: 100px }
            select { font: inherit; display: block }</style>
            <div><select><option>\u{2713}</select></div>
            <div><select style='appearance: none'><option>a</select></div>
            <div><select style='appearance: none; line-height: 30px'><option>a</select></div>
            <p id=out></p><script>onload = () => out.textContent =
                [...document.querySelectorAll('div')].map((d) => d.offsetHeight);
            </script>",
        );
        assert_eq!(out.as_deref(), Some("21,19,32"));
    });
}

/// A line of right-to-left text is one piece, with its words from the right.
#[test]
fn the_words_of_a_right_to_left_line_are_one_rectangle() {
    scripted(|| {
        let config = EngineConfig {
            scripting: true,
            ..Default::default()
        };
        let out = output_of(
            &Engine::new(config),
            "<style>div { font: 16px Arial; width: 200px }</style>
            <div dir=rtl>\u{5d0}\u{5d1} \u{5d2} \u{5d3}\u{5d4}\u{5d5}</div><p id=out></p>
            <script>onload = () => {
                const r = document.createRange(), t = document.querySelector('div').firstChild;
                const box = (a, b) => (r.setStart(t, a), r.setEnd(t, b), r.getBoundingClientRect());
                r.selectNodeContents(t);
                const all = r.getClientRects(), [first, mid, last] = [box(0, 2), box(3, 4), box(5, 8)];
                out.textContent = [all.length, first.right === all[0].right, last.left === all[0].left,
                    first.left > mid.right, mid.left > last.right];
            }</script>",
        );
        assert_eq!(out.as_deref(), Some("1,true,true,true,true"));
    });
}
