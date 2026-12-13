//! Differential checks for block reuse. Compare all layout geometry and
//! painting commands before rasterization, including off-screen contents.

use std::time::Instant;

use super::{AllowAll, Engine, EngineConfig, Url, View, ViewConfig};

fn loaded(html: &str) -> View {
    let e = Engine::new(EngineConfig::default());
    let mut v = e.create_view(
        ViewConfig {
            width: 350,
            height: 150,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v
}

fn verify(view: &View, step: usize) {
    let page = view.page.as_ref().unwrap();
    let expected = lode_layout::layout_with_images(
        &page.document,
        &page.styles,
        &page.fonts.ctx,
        view.viewport.css_size(),
        None,
        &page.images.by_node,
    )
    .0;
    assert!(
        page.layout == expected,
        "different layout after edit {step}"
    );
    assert!(
        page.display_list == lode_paint::build_display_list(&expected),
        "different display list after edit {step}"
    );
}

#[test]
fn unchanged_text_blocks_survive_a_sibling_edit() {
    let mut v = loaded("<p>one</p><p>two</p><p>three</p>");
    v.mutate(|d| {
        let middle = d.elements_by_tag("p")[1];
        assert!(d.set_text(d.children(middle)[0], "six"));
    });
    v.pump(Instant::now());
    assert_eq!(v.debug_counters().reused_text_blocks, 2);
    verify(&v, 0);
}

#[test]
fn cached_text_is_checked_even_without_a_mutation_hint() {
    let mut v = loaded("<p>one</p><p>two</p>");
    let p = v.page.as_mut().unwrap();
    let id = p
        .document
        .descendants(p.document.root())
        .find(|&n| p.document.is_element(n, "p"))
        .unwrap();
    p.document
        .set_text(p.document.node(id).first_child().unwrap(), "new");
    let layout = |cache| {
        lode_layout::layout_with_images(
            &p.document,
            &p.styles,
            &p.fonts.ctx,
            p.layout.viewport,
            cache,
            &p.images.by_node,
        )
        .0
    };
    let updated = layout(Some(&p.layout_cache));
    assert!(updated == layout(None));
    assert_eq!(p.layout_cache.reused_blocks(), 1);
    p.layout_cache.clear();
    assert!(layout(Some(&p.layout_cache)) == updated);
    assert_eq!(p.layout_cache.reused_blocks(), 0);
}

#[test]
fn randomized_edits_match_uncached_layout_and_paint() {
    let mut html = "<style>
        body { margin: 3px }
        p { margin: 1.25px 0 -0.5px; font-size: 15px }
        p:nth-child(3n){ color:#246 }
        .narrow { width: 73px; padding: 3px }
        .red { color: red; font-size: 16.5px }
        .abs { position:absolute; top:10px; left:3px }
        .rel { position:relative; left:1.75px; top:3px }
        .float { float:left; width:45px }
        .hide { display:none }
        .columns { column-count:2 }
        </style><body><main>"
        .to_owned();
    for i in 0..12 {
        html.push_str(&format!(
            "<p>row {i} with text to wrap at narrow widths</p>"
        ));
    }
    html.push_str("</main><div><b>mixed</b> text</div>");
    let mut v = loaded(&html);
    let mut state = 0x5ca1_ab1e_c001_cafe_u64;
    let mut next = |n: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((state >> 32) as usize) % n
    };
    let classes = [
        "", "narrow", "red", "rel", "abs", "hide", "float", "columns",
    ];
    let samples = [
        "alpha",
        "bravo",
        "",
        "longer text that wraps onto multiple new lines",
        "A\u{301} 12",
        "שלום 123",
        "the same",
    ];
    for step in 0..160 {
        if step % 19 == 0 {
            v.resize(ViewConfig {
                width: 180 + next(320) as u32,
                height: 150,
                scale_factor: 1.0,
            });
        } else {
            v.mutate(|d| {
                let rows = d.elements_by_tag("p");
                let p = rows[next(rows.len())];
                match next(7) {
                    0 | 1 => {
                        d.set_text(d.children(p)[0], samples[next(samples.len())]);
                    }
                    2 | 3 => {
                        d.set_attribute(p, "class", classes[next(classes.len())]);
                    }
                    4 => {
                        let parent = d.elements_by_tag("main")[0];
                        d.append_child(parent, p);
                    }
                    5 => {
                        let parent = d.elements_by_tag("main")[0];
                        d.detach(p);
                        let fresh = d.create_element("p");
                        let text = d.create_text(samples[next(samples.len())]);
                        d.append_child(fresh, text);
                        d.append_child(parent, fresh);
                    }
                    _ => {
                        let parent = d.elements_by_tag("main")[0];
                        d.set_attribute(
                            parent,
                            "style",
                            ["", "display:flex", "display:grid", "direction:rtl"][next(4)],
                        );
                    }
                }
            });
            v.pump(Instant::now());
        }
        verify(&v, step);
    }
    assert!(v.debug_counters().reused_text_blocks > 50);
}

#[test]
#[ignore = "release-mode microbenchmark, see ENGINE_TESTING.md"]
fn measure_plain_block_reuse() {
    let html = "<p>Repeatable text with several words that need line breaking and shaping.</p>"
        .repeat(300);
    let mut v = loaded(&html);
    let page = v.page.as_mut().unwrap();
    let paragraph = page
        .document
        .descendants(page.document.root())
        .filter(|&n| page.document.is_element(n, "p"))
        .nth(149)
        .unwrap();
    let text = page.document.node(paragraph).first_child().unwrap();
    for reuse in [false, true, true, false] {
        let cache = if reuse {
            lode_layout::LayoutCache::with_block_reuse()
        } else {
            lode_layout::LayoutCache::new()
        };
        let mut elapsed = std::time::Duration::ZERO;
        for i in 0..52 {
            page.document
                .set_text(text, if i % 2 == 0 { "one" } else { "two" });
            let start = Instant::now();
            let result = lode_layout::layout_with_images(
                &page.document,
                &page.styles,
                &page.fonts.ctx,
                page.layout.viewport,
                Some(&cache),
                &page.images.by_node,
            )
            .0;
            std::hint::black_box(result);
            if i >= 2 {
                elapsed += start.elapsed();
            }
        }
        println!(
            "reuse={reuse} hits={} elapsed={elapsed:?} for 50 passes",
            cache.reused_blocks()
        );
    }
}

#[test]
fn a_script_geometry_read_flushes_only_changed_paragraphs() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
            v.load_html(
                "<p>first</p><p id=edit>old</p><p>last</p>",
                Url::parse("https://a.test/").unwrap(),
            );
            v.drain_events();
            assert!(v.evaluate_script(
                r#"
            const p=document.getElementById("edit");
            p.firstChild.textContent="new";
            console.log(p.getBoundingClientRect().width>0,p.textContent);
        "#
            ));
            assert!(
                v.drain_events().iter().any(
                    |e| matches!(e,super::ViewEvent::Console{message,..} if message=="true new")
                )
            );
            assert_eq!(v.debug_counters().reused_text_blocks, 2);
            verify(&v, 0);
        })
        .unwrap()
        .join()
        .unwrap();
}
