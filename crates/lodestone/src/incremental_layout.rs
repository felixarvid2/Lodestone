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

/// A `uppercase` paragraph under `<div lang={lang}>`, then a sibling paragraph.
fn greek_uppercase(lang: &str) -> View {
    loaded(&format!(
        "<div lang={lang}><p style='text-transform:uppercase'>άλφα έψιλον</p><p>two</p></div>\
         <div lang=en></div>"
    ))
}

/// Upper-casing Greek drops the tonos, and the language is the `lang` of the nearest ancestor:
/// a `lang` change restyles to the same styles but must lay the text out again.
#[test]
fn a_lang_change_alone_recases_uppercase_text() {
    for (from, to) in [("el", "en"), ("en", "el")] {
        let mut v = greek_uppercase(from);
        v.mutate(|d| d.set_attribute(d.elements_by_tag("div")[0], "lang", to));
        v.pump(Instant::now());
        verify(&v, 0);
    }
}

/// The same with an edit elsewhere that needs a layout anyway: the uppercase block must not be
/// reused from the cache.
#[test]
fn a_cached_uppercase_block_is_not_reused_across_a_lang_change() {
    for (from, to) in [("el", "en"), ("en", "el")] {
        let mut v = greek_uppercase(from);
        v.mutate(|d| {
            d.set_attribute(d.elements_by_tag("div")[0], "lang", to);
            let second = d.elements_by_tag("p")[1];
            assert!(d.set_text(d.children(second)[0], "three"));
        });
        v.pump(Instant::now());
        verify(&v, 0);
    }
}

/// Moving the uppercase paragraph from a Greek to an English container of the same shape.
#[test]
fn an_uppercase_block_moved_to_another_language_is_recased() {
    let mut v = greek_uppercase("el");
    v.mutate(|d| {
        let [greek, english] = d.elements_by_tag("div")[..] else {
            unreachable!()
        };
        for p in d.elements_by_tag("p") {
            assert!(d.append_child(english, p));
        }
        let body = d.elements_by_tag("body")[0];
        assert!(d.insert_before(body, english, Some(greek)));
    });
    v.pump(Instant::now());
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

/// The differential harness of incremental layout: seeded random mutations over nested blocks,
/// lists, floats, out-of-flow boxes, a table, a flex row, mixed inline content and percentage
/// heights; after every flush the kept layout and display list must equal a full layout's, bit
/// for bit. `seed` picks the sequence.
fn nested_edits(seed: u64, steps: usize) -> (u64, u64) {
    let mut html = String::from(
        "<style>
        body { margin: 2px; line-height: 1.37 }
        section { margin: 3px 1px; padding: 2px }
        p { margin: 1.1px 0 -0.3px }
        li { margin: 1px 0 }
        .pad { padding: 3.5px 1px }
        .wide { width: 60% }
        .tall { height: 23.5px }
        .pct { height: 40% }
        .flt { float: right; width: 31px }
        .abs { position: absolute; top: 4px; left: 9px }
        .rel { position: relative; top: 1.5px }
        .flex { display: flex; gap: 2px }
        .none { display: none }
        .big { font-size: 19px }
        .inl { display: inline-block; width: 40px }
        .mb { margin-bottom: 6.5px }
        .base { display: flex; align-items: baseline }
        .clamp { line-clamp: 3 }
        .cols { column-count: 2; column-gap: 3.3px }
        .ell { white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
        td { vertical-align: baseline }
        </style><body>",
    );
    for s in 0..6 {
        html.push_str(&format!("<section id=s{s}><h3>Head {s}</h3>"));
        for p in 0..4 {
            html.push_str(&format!(
                "<p>Text {p} in section {s} that wraps when narrow</p>"
            ));
        }
        html.push_str("<div><p>nested one</p><p>nested two</p></div>");
        html.push_str("<ul><li>first</li><li>second item</li></ul>");
        if s % 2 == 0 {
            html.push_str("<p>mixed <b>bold</b> and <i>italic</i> words</p>");
        }
        if s == 3 {
            html.push_str(
                "<table><tr><td>cell a</td><td>cell b</td></tr><tr><td>c</td><td>d</td></tr></table>",
            );
        }
        if s == 4 {
            html.push_str("<div class=flex><p>flex a</p><p>flex b</p></div>");
        }
        if s == 2 {
            html.push_str(
                "<div class=cols><p>col one</p><p>col two text</p><p>col three</p></div>",
            );
            html.push_str(
                "<div class=clamp><p>clamped one</p><p>clamped two</p><p>three</p><p>four</p></div>",
            );
        }
        if s % 2 == 1 {
            // Baselines of text blocks feed baseline alignment around them.
            html.push_str("<div class=base><p>base a</p><p class=big>base b</p></div>");
            html.push_str("<div>line <span class=inl><p>in block</p></span> after</div>");
            html.push_str("<table><tr><td><p>cell p</p></td><td class=big>x</td></tr></table>");
        }
        html.push_str("</section>");
    }
    let mut v = loaded(&html);
    let mut state = seed;
    let mut next = |n: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as usize) % n
    };
    let classes = [
        "",
        "pad",
        "wide",
        "tall",
        "pct",
        "flt",
        "abs",
        "rel",
        "flex",
        "none",
        "big",
        "inl",
        "pad big",
        "wide tall",
        "mb",
        "mb pad",
        "clamp",
        "cols",
        "ell",
    ];
    let texts = [
        "x",
        "",
        "a much longer replacement text that wraps onto several lines here",
        "same",
        "שלום world",
    ];
    let (mut reused, mut laid_out) = (0, 0);
    for step in 0..steps {
        if next(23) == 0 {
            v.resize(ViewConfig {
                width: 160 + next(260) as u32,
                height: 150 + next(100) as u32,
                scale_factor: 1.0,
            });
            verify(&v, step);
            continue;
        }
        let before = v.debug_counters().reused_text_blocks;
        v.mutate(|d| {
            let kinds = ["p", "li", "div", "section", "h3", "ul", "td"];
            let pick = |d: &crate::DomEditor<'_>, tag: &str, i: usize| {
                let all = d.elements_by_tag(tag);
                (!all.is_empty()).then(|| all[i % all.len()])
            };
            let Some(el) = pick(d, kinds[next(kinds.len())], next(1000)) else {
                return;
            };
            match next(8) {
                0 | 1 => {
                    let class = classes[next(classes.len())];
                    d.set_attribute(el, "class", class);
                }
                2 | 3 => {
                    // Fails harmlessly when the first child is an element.
                    if let Some(&t) = d.children(el).first() {
                        d.set_text(t, texts[next(texts.len())]);
                    }
                }
                4 => {
                    // Move an element to another section (never into itself).
                    if let Some(target) = pick(d, "section", next(1000))
                        && target != el
                    {
                        d.append_child(target, el);
                    }
                }
                5 => {
                    d.detach(el);
                }
                6 => {
                    if let Some(target) = pick(d, "section", next(1000)) {
                        let p = d.create_element("p");
                        let t = d.create_text(texts[next(texts.len())]);
                        d.append_child(p, t);
                        let kids = d.children(target);
                        let reference = kids.get(next(kids.len() + 1)).copied();
                        d.insert_before(target, p, reference);
                    }
                }
                _ => {
                    d.set_attribute(
                        el,
                        "style",
                        ["", "margin-top: 7px", "width: 50%", "margin-bottom: 0"][next(4)],
                    );
                }
            }
        });
        v.pump(Instant::now());
        verify(&v, step);
        reused += v.debug_counters().reused_text_blocks - before;
        laid_out += v.debug_counters().last_laid_out_blocks;
    }
    (reused, laid_out)
}

/// The document y of the first line's baseline of the box generated by the element `id`.
fn first_baseline(tree: &lode_layout::LayoutTree, doc: &lode_dom::Document, id: &str) -> f32 {
    let node = lode_dom::forms::find_by_id(doc, doc.root(), id).unwrap();
    let mut stack: Vec<&lode_layout::LayoutBox> = tree.root.iter().collect();
    while let Some(b) = stack.pop() {
        if b.node == Some(node) {
            return b.lines[0].baseline;
        }
        for line in &b.lines {
            stack.extend(line.atomics.iter().map(|a| &a.layout));
        }
        stack.extend(&b.children);
    }
    panic!("no box for #{id}");
}

#[test]
fn text_blocks_in_their_own_frame_keep_their_baselines() {
    // Text blocks are laid out at y = 0 and moved down; their baselines must move with them,
    // here below a spacer whose height is not a binary fraction.
    let html = "<style>td { vertical-align: baseline } .big { font-size: 30px }</style>
        <div style='height: 37.3px'></div>
        <table><tr><td><p id=c>cell</p></td><td id=x class=big>x</td></tr></table>
        <div id=o>line <span style='display: inline-block; padding-top: 5.3px'><p id=i>in</p></span> after</div>
        <div style='display: flex; align-items: baseline'><p id=a>a</p><p id=b class=big>b</p></div>";
    for reuse in [false, true] {
        let v = loaded(html);
        let page = v.page.as_ref().unwrap();
        let cache = if reuse {
            lode_layout::LayoutCache::with_block_reuse()
        } else {
            lode_layout::LayoutCache::new()
        };
        for _ in 0..2 {
            let tree = lode_layout::layout_with_images(
                &page.document,
                &page.styles,
                &page.fonts.ctx,
                page.layout.viewport,
                Some(&cache),
                &page.images.by_node,
            )
            .0
            .into_absolute();
            let at = |id| first_baseline(&tree, &page.document, id);
            for (a, b) in [("c", "x"), ("i", "o"), ("a", "b")] {
                assert!(
                    (at(a) - at(b)).abs() < 0.01,
                    "#{a} {} vs #{b} {}",
                    at(a),
                    at(b)
                );
            }
            assert!(at("c") > 37.3);
        }
    }
}

#[test]
fn a_paragraph_that_grows_relays_out_only_its_ancestors() {
    let mut html = String::from("<style>section { margin: 3.3px; padding: 1.7px }</style>");
    for s in 0..10 {
        html.push_str(&format!("<section><h2>Head {s}</h2>"));
        for p in 0..5 {
            html.push_str(&format!("<p>Paragraph {p} of section {s}</p>"));
        }
        html.push_str("</section>");
    }
    let mut v = loaded(&html);
    let grow = |v: &mut View, text: &str| {
        let before = v.debug_counters().reused_text_blocks;
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[12];
            let t = d.children(p)[0];
            d.set_text(t, text);
        });
        v.pump(Instant::now());
        verify(v, 0);
        (
            v.debug_counters().reused_text_blocks - before,
            v.debug_counters().last_laid_out_blocks,
        )
    };
    let long = "a much longer text that wraps onto several lines at this width, with more words \
        to break, and more, and still more of them, until it is several lines tall";
    for text in [long, "short", long] {
        let (reused, laid_out) = grow(&mut v, text);
        // Everything after the paragraph moved; only it and its ancestors (the root, the body,
        // the ten sections) are laid out again.
        assert_eq!(reused, 59, "{text}");
        assert!(laid_out <= 13, "{laid_out} blocks laid out");
    }
}

#[test]
fn nested_random_edits_match_a_full_layout() {
    for seed in [1, 2, 3, 0xdecaf] {
        let (reused, laid_out) = nested_edits(seed, 120);
        // The harness must exercise reuse, or it proves nothing.
        assert!(reused > 500, "seed {seed}: only {reused} reused blocks");
        assert!(laid_out > 0);
    }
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

/// [`relayout_once`] for the passes that fill the caches, which a profile leaves out.
#[inline(never)]
fn warm_up_relayout(
    page: &crate::Page,
    cache: &lode_layout::LayoutCache,
) -> (lode_layout::LayoutTimings, std::time::Duration) {
    relayout_once(page, cache)
}

/// [`relayout_once`] for a measured pass: a function of its own so a profiler can select it.
/// The `black_box` keeps its body different from [`warm_up_relayout`]'s, or the two are merged
/// into one symbol and the profiler sees the warm-up passes too.
#[inline(never)]
fn measured_relayout(
    page: &crate::Page,
    cache: &lode_layout::LayoutCache,
) -> (lode_layout::LayoutTimings, std::time::Duration) {
    std::hint::black_box("measured");
    relayout_once(page, cache)
}

/// One relayout and display list of `page`.
#[inline(never)]
fn relayout_once(
    page: &crate::Page,
    cache: &lode_layout::LayoutCache,
) -> (lode_layout::LayoutTimings, std::time::Duration) {
    let (tree, t) = lode_layout::layout_with_images(
        &page.document,
        &page.styles,
        &page.fonts.ctx,
        page.layout.viewport,
        Some(cache),
        &page.images.by_node,
    );
    let start = Instant::now();
    let list = lode_paint::build_display_list(&tree);
    let p = start.elapsed();
    std::hint::black_box(list);
    (t, p)
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_nested_page() {
    // A hundred sections of a heading and eight paragraphs: one paragraph's text changes between
    // passes, first keeping its height, then between one line and several.
    let mut html = String::from("<style>section{margin:8px;padding:4px}</style>");
    for s in 0..100 {
        html.push_str(&format!("<section><h2>Section {s}</h2>"));
        for p in 0..8 {
            html.push_str(&format!(
                "<p>Paragraph {p} of section {s} with enough words to wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    let passes: usize = std::env::var("LODE_MEASURE_PASSES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20);
    let long = "a much longer replacement text that wraps onto several lines at this width, \
        on and on, with more words to break and to shape";
    for (name, a, b) in [
        ("same height", "one", "two"),
        ("new height", "one", long),
        ("insert/remove", "", ""),
    ] {
        let mut v = loaded(&html);
        let page = v.page.as_mut().unwrap();
        let paragraph = page
            .document
            .descendants(page.document.root())
            .filter(|&n| page.document.is_element(n, "p"))
            .nth(400)
            .unwrap();
        let text = page.document.node(paragraph).first_child().unwrap();
        let parent = page.document.node(paragraph).parent().unwrap();
        let cache = lode_layout::LayoutCache::with_block_reuse();
        let mut sum = lode_layout::LayoutTimings::default();
        let mut paint = std::time::Duration::ZERO;
        let mut laid_out = 0;
        for i in 0..passes + 2 {
            match (name, i % 2) {
                // Removing and re-inserting the paragraph shifts every later tree-order key.
                ("insert/remove", 0) => page.document.detach(paragraph),
                ("insert/remove", _) => page.document.append_child(parent, paragraph).unwrap(),
                (_, 0) => _ = page.document.set_text(text, a),
                _ => _ = page.document.set_text(text, b),
            }
            // The first two passes fill the caches; a profiler selects only the measured ones.
            let (t, p) = if i < 2 {
                warm_up_relayout(page, &cache)
            } else {
                measured_relayout(page, &cache)
            };
            if i >= 2 {
                sum.box_gen += t.box_gen;
                sum.whitespace += t.whitespace;
                sum.shaping += t.shaping;
                sum.line_breaking += t.line_breaking;
                sum.layout += t.layout;
                sum.total += t.total;
                paint += p;
                laid_out += cache.laid_out_blocks();
            }
        }
        println!(
            "{name}: {passes} passes, {} reused, {laid_out} laid out: {sum:?}, display list {paint:?}",
            cache.reused_blocks()
        );
    }
}
