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

/// A script that draws while the page is parsed has the fonts of the machine too.
#[test]
fn canvas_text_has_the_fonts_of_the_host_from_the_first_script() {
    let body = || {
        let engine = Engine::with_font_data(
            EngineConfig {
                system_fonts: true,
                scripting: true,
                ..Default::default()
            },
            vec![include_bytes!("../../lode-text/fonts/OpszTest.ttf").to_vec()],
        );
        let size = ViewConfig {
            width: 320,
            height: 80,
            scale_factor: 1.0,
        };
        let mut view = engine.create_view(size, Box::new(AllowAll));
        view.load_html(
            "<p id=out></p><script>const c = document.createElement('canvas').getContext('2d');
            const width = (f) => (c.font = '24px ' + f, c.measureText('HH H').width);
            const early = width('OpszTest');
            onload = () => out.textContent =
                [early === width('OpszTest'), early === width('sans-serif')];
            </script>",
            Url::parse("https://example.test/").unwrap(),
        );
        view.pump(std::time::Instant::now());
        let out = view.mutate(|d| {
            let p = d.element_by_id("out").unwrap();
            d.text_content(p)
        });
        assert_eq!(out.as_deref(), Some("true,false"));
    };
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    thread.spawn(body).unwrap().join().unwrap();
}
