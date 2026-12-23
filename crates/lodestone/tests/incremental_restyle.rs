//! The incremental restyle and the paint-only update of the rendering update, see
//! `docs/design/INVALIDATION_AND_NODE_IDS.md` step 6.

use std::time::Instant;

use lodestone::{AllowAll, DebugCounters, Engine, EngineConfig, Frame, Url, View, ViewConfig};

fn engine() -> Engine {
    Engine::new(EngineConfig::default())
}

fn view(e: &Engine) -> View {
    e.create_view(
        ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    )
}

fn url() -> Url {
    Url::parse("https://example.test/").unwrap()
}

fn loaded(e: &Engine, html: &str) -> View {
    let mut v = view(e);
    v.load_html(html, url());
    v.drain_events();
    v
}

fn fresh(e: &Engine, html: &str) -> Frame {
    loaded(e, html).render()
}

fn pixel(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i..i + 4].try_into().unwrap()
}

/// The counters that changed since `before`: (full restyles, incremental restyles, relayouts,
/// paint-only updates, display list builds).
fn since(v: &View, before: DebugCounters) -> (u64, u64, u64, u64, u64) {
    let n = v.debug_counters();
    (
        n.restyles - before.restyles,
        n.incremental_restyles - before.incremental_restyles,
        n.relayouts - before.relayouts,
        n.paint_only_updates - before.paint_only_updates,
        n.display_list_builds - before.display_list_builds,
    )
}

const PAGE: &str = "<style>.on{background:#00f}.wide{width:120px}.red{color:#f00}.unused{}</style>\
    <body style='margin:0'><div id=box style='height:50px'></div>\
    <p id=p style='margin:0;font-size:30px'>ab</p>";

fn apply(v: &mut View, id: &str, name: &str, value: &str) {
    v.mutate(|d| {
        let n = d.element_by_id(id).unwrap();
        assert!(d.set_attribute(n, name, value));
    });
    v.pump(Instant::now());
}

#[test]
fn empty_restyles_after_text_and_child_changes() {
    let e = engine();
    for selector in ["aside:empty + main", "section:has(aside:empty) main"] {
        let start = format!(
            "<style>body{{margin:0}}aside{{display:none}}main{{height:20px;background:red}}\
             {selector}{{background:blue}}</style><section><aside id=a>x</aside><main></main></section>"
        );
        let mut v = loaded(&e, &start);
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        assert_eq!(pixel(&v.render(), 2, 2), red);
        for (value, expected) in [("", blue), (" ", red), ("", blue)] {
            v.mutate(|d| {
                let a = d.element_by_id("a").unwrap();
                assert!(d.set_text(d.children(a)[0], value));
            });
            v.pump(Instant::now());
            assert_eq!(pixel(&v.render(), 2, 2), expected, "{selector} {value:?}");
        }
        v.mutate(|d| {
            let a = d.element_by_id("a").unwrap();
            let child = d.create_element("i");
            d.append_child(a, child);
        });
        v.pump(Instant::now());
        assert_eq!(pixel(&v.render(), 2, 2), red);
    }
}

#[test]
fn a_background_colour_change_is_paint_only_and_equals_a_fresh_load() {
    let e = engine();
    let mut v = loaded(&e, PAGE);
    assert_eq!(pixel(&v.render(), 10, 10), [255, 255, 255, 255]);
    let before = v.debug_counters();
    apply(&mut v, "box", "class", "on");
    assert_eq!(
        since(&v, before),
        (0, 1, 0, 1, 1),
        "one incremental restyle, no relayout, one paint-only update"
    );
    let f = v.render();
    assert_eq!(pixel(&f, 10, 10), [0, 0, 255, 255]);
    let html = PAGE.replace("<div id=box", "<div id=box class=on");
    assert_eq!(f, fresh(&e, &html), "pixel-identical to a fresh load");
    // And back, through the style attribute this time.
    let before = v.debug_counters();
    apply(&mut v, "box", "class", "");
    apply(&mut v, "box", "style", "height:50px;background-color:#0f0");
    let (full, inc, relayouts, paint, _) = since(&v, before);
    assert_eq!((full, relayouts), (0, 0));
    assert_eq!((inc, paint), (2, 2));
    let html = PAGE.replace(
        "style='height:50px'",
        "style='height:50px;background-color:#0f0'",
    );
    assert_eq!(v.render(), fresh(&e, &html));
}

#[test]
fn a_width_change_relayouts() {
    let e = engine();
    let mut v = loaded(
        &e,
        "<style>.wide{width:120px}</style><body style='margin:0'><div id=box style='height:50px;background:#00f'></div>",
    );
    let before = v.debug_counters();
    apply(&mut v, "box", "class", "wide");
    assert_eq!(since(&v, before), (0, 1, 1, 0, 1));
    let f = v.render();
    assert_eq!(pixel(&f, 100, 10), [0, 0, 255, 255]);
    assert_eq!(pixel(&f, 150, 10), [255, 255, 255, 255]);
    let html = "<style>.wide{width:120px}</style><body style='margin:0'><div id=box class=wide style='height:50px;background:#00f'></div>";
    assert_eq!(f, fresh(&e, html));
}

#[test]
fn a_text_colour_change_relayouts_but_stays_incremental() {
    let e = engine();
    let mut v = loaded(&e, PAGE);
    let before = v.debug_counters();
    apply(&mut v, "p", "class", "red");
    // `color` is paint-only in the classification, but text fragments carry their colour, so
    // the layout is redone (the patch only covers a block's own background).
    assert_eq!(since(&v, before), (0, 1, 1, 0, 1));
    let html = PAGE.replace("<p id=p", "<p id=p class=red");
    assert_eq!(v.render(), fresh(&e, &html));
}

#[test]
fn a_change_that_leaves_every_style_alone_does_nothing() {
    let e = engine();
    let mut v = loaded(&e, PAGE);
    let before = v.debug_counters();
    apply(&mut v, "box", "data-whatever", "1");
    apply(&mut v, "box", "class", "unused");
    assert_eq!(since(&v, before), (0, 2, 0, 0, 0));
}

#[test]
fn a_stylesheet_change_restyles_what_its_rules_can_match() {
    let e = engine();
    // A sheet that does more than match elements restyles everything.
    for (sheet, counts) in [
        (".on{background:#f00}", (0, 1, 1, 0)),
        ("@layer x{.on{background:#f00}}", (0, 1, 1, 0)),
        (
            "@counter-style x{system:cyclic;symbols:a}.on{background:#f00}",
            (1, 0, 1, 0),
        ),
    ] {
        let mut v = loaded(&e, PAGE);
        let before = v.debug_counters();
        v.mutate(|d| {
            let s = d.elements_by_tag("style")[0];
            let t = d.children(s)[0];
            assert!(d.set_text(t, sheet));
        });
        v.pump(Instant::now());
        let (full, inc, relayouts, paint, _) = since(&v, before);
        assert_eq!((full, inc, relayouts, paint), counts, "{sheet}");
        let start = PAGE.find("</style>").unwrap();
        let html = format!("<style>{sheet}{}", &PAGE[start..]);
        assert_eq!(v.render(), fresh(&e, &html), "{sheet}");
    }
}

#[test]
fn inserting_an_element_restyles_incrementally_and_relayouts() {
    let e = engine();
    let mut v = loaded(&e, PAGE);
    let before = v.debug_counters();
    v.mutate(|d| {
        let body = d.elements_by_tag("body")[0];
        let div = d.create_element("div");
        assert!(d.set_attribute(div, "style", "height:20px;background:#f00"));
        assert!(d.append_child(body, div));
    });
    v.pump(Instant::now());
    let (full, inc, relayouts, paint, _) = since(&v, before);
    assert_eq!((full, inc, relayouts, paint), (0, 1, 1, 0));
    let html = "<style>.on{background:#00f}.wide{width:120px}.red{color:#f00}.unused{}</style>\
        <body style='margin:0'><div id=box style='height:50px'></div>\
        <p id=p style='margin:0;font-size:30px'>ab</p><div style='height:20px;background:#f00'></div>";
    assert_eq!(v.render(), fresh(&e, html));
}

#[test]
fn a_font_size_change_on_the_root_is_a_full_restyle_because_of_rem() {
    let e = engine();
    let mut v = loaded(
        &e,
        "<style>p{font-size:2rem}</style><body style='margin:0'><p id=p>ab</p>",
    );
    let before = v.debug_counters();
    v.mutate(|d| {
        let html = d.elements_by_tag("html")[0];
        assert!(d.set_attribute(html, "style", "font-size:10px"));
    });
    v.pump(Instant::now());
    let (full, inc, relayouts, ..) = since(&v, before);
    assert_eq!((full, inc, relayouts), (1, 0, 1));
    let html = "<style>p{font-size:2rem}</style><body style='margin:0'><p id=p>ab</p>";
    let mut f = loaded(&e, html);
    f.mutate(|d| {
        let h = d.elements_by_tag("html")[0];
        d.set_attribute(h, "style", "font-size:10px");
    });
    assert_eq!(v.render(), f.render());
}

#[test]
fn a_container_that_is_resized_restyles_what_is_in_it() {
    let e = engine();
    let html = "<style>p{margin:0}.c{container-type:inline-size}\
        @container (min-width:100px){.x{height:900px;width:50cqw}}</style>\
        <body style='margin:0'><div id=c class=c><div id=i class=x></div><p id=p></div>";
    let mut v = loaded(&e, html);
    // How often everything was restyled, and how many of the two `.x` are 900px high.
    let mut step = |id: &str, name: &str, value: &str| {
        let before = v.debug_counters();
        apply(&mut v, id, name, value);
        v.debug_check_incremental_layout().unwrap();
        let (full, ..) = since(&v, before);
        (full, (v.document_height() / 900.0) as u32)
    };
    assert_eq!(step("i", "data-a", "1"), (0, 1));
    assert_eq!(step("p", "class", "x"), (0, 2));
    // The container is not wide enough any more, in the same rendering update.
    assert_eq!(step("c", "style", "width:90px"), (0, 0));
    assert_eq!(step("c", "data-a", "1"), (0, 0));
    assert_eq!(step("c", "style", ""), (0, 2));
    // It stops being one, and is one again.
    assert_eq!(step("c", "style", "container-type:normal").1, 0);
    assert_eq!(step("c", "style", "").1, 2);
}

#[test]
fn containers_in_containers_come_to_rest_in_one_update() {
    let e = engine();
    // The size of each container follows from a query of the one around it.
    let html = "<style>div{container-type:inline-size}p{margin:0;height:100px}\
        @container (min-width:150px){#b{width:80px}}\
        @container (max-width:100px){#c{width:40px}}\
        @container (max-width:50px){p{height:700px;margin-left:10cqw}}</style>\
        <body style='margin:0'><div id=a style='width:120px'><div id=b><div id=c><p id=p></p>\
        </div></div></div><p id=q></p>";
    let mut v = loaded(&e, html);
    assert_eq!(v.document_height(), 200.0);
    for (style, height) in [
        ("width:160px", 800.0),
        ("width:120px", 200.0),
        ("width:160px;color:red", 800.0),
        ("width:30px", 800.0),
    ] {
        let before = v.debug_counters();
        apply(&mut v, "a", "style", style);
        v.debug_check_incremental_layout().unwrap();
        assert_eq!(v.document_height(), height, "{style}");
        assert_eq!(since(&v, before).0, 0, "{style}");
        let page = html.replace("width:120px", style);
        assert_eq!(v.render(), fresh(&e, &page), "{style}");
    }
}

#[test]
fn animated_frames_restyle_the_animated_elements_only_whatever_the_selectors_are() {
    let e = engine();
    let html = "<style>@keyframes k{to{opacity:0}} #a{animation:k 1s linear}\
        body:has(.z) p{height:3px} input:checked + p{color:red} div:has(+ p){margin:1px}</style>\
        <body><div id=a></div><p id=p>x</p><input type=checkbox>";
    let mut v = loaded(&e, html);
    let t0 = Instant::now();
    v.pump(t0);
    v.pump(t0 + std::time::Duration::from_millis(100));
    let before = v.debug_counters();
    for i in 2..7 {
        v.pump(t0 + std::time::Duration::from_millis(100 * i));
        v.debug_check_incremental_layout().unwrap();
    }
    let (full, inc, ..) = since(&v, before);
    assert_eq!((full, inc), (0, 5));
}

// ---- differential: incremental view against a view that restyles everything ----

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n as u64) as usize
    }
}

const SHEET: &str = "<style id=s>\
    .a{background:#f00;--k:30px}.b{background-color:#00f;height:var(--k)}.c{width:80px;margin-left:5px}\
    .a .b{background-color:#0a0}.a + .b{margin-top:4px}.b ~ .c{height:12px}\
    li:first-child{color:#f00}li:nth-child(2){background:#ff0}[data-x]{background-color:#aaf}\
    [data-x] > span{padding:3px}#i1{height:20px}p{color:#333}\
    </style>";
const TAGS: [&str; 5] = ["div", "span", "p", "ul", "li"];
const CLASSES: [&str; 3] = ["a", "b", "c"];
const STYLES: [&str; 5] = [
    "background-color:#123456",
    "height:30px",
    "color:#f0f;background:#0ff",
    "width:60px;float:left",
    "",
];

fn class_list(rng: &mut Rng) -> String {
    CLASSES
        .iter()
        .filter(|_| rng.below(2) == 0)
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

/// One random edit through the public mutation API, applied to every view in `views` in the
/// same way (same arena, so the same handles).
fn step(rng: &mut Rng, views: &mut [&mut View]) {
    let op = rng.below(9);
    let pick = (rng.below(1000), rng.below(1000), rng.below(1000));
    let class = class_list(rng);
    let style = STYLES[rng.below(STYLES.len())];
    let tag = TAGS[rng.below(TAGS.len())];
    let on = rng.below(2) == 0;
    for v in views.iter_mut() {
        v.mutate(|d| {
            let mut all = Vec::new();
            for t in TAGS {
                all.extend(d.elements_by_tag(t));
            }
            all.sort_by_key(|h| h.index());
            if all.is_empty() {
                return;
            }
            let n = all[pick.0 % all.len()];
            let other = all[pick.1 % all.len()];
            match op {
                0 | 1 => {
                    d.set_attribute(n, "class", &class);
                }
                2 => {
                    d.set_attribute(n, "id", ["i1", "i2", "i3"][pick.2 % 3]);
                }
                3 => {
                    if on {
                        d.set_attribute(n, "data-x", "1");
                    } else {
                        d.remove_attribute(n, "data-x");
                    }
                }
                4 => {
                    d.set_attribute(n, "style", style);
                }
                5 => {
                    let kids = d.children(n);
                    let text = kids.iter().copied().find(|k| !all.contains(k));
                    match text {
                        Some(t) => {
                            d.set_text(t, ["ab", "a longer text", ""][pick.2 % 3]);
                        }
                        None => {
                            let t = d.create_text("xy");
                            d.insert_before(n, t, kids.first().copied());
                        }
                    }
                }
                6 | 7 => {
                    let e = d.create_element(tag);
                    d.set_attribute(e, "style", style);
                    let kids = d.children(n);
                    let before = pick
                        .2
                        .is_multiple_of(2)
                        .then(|| kids.first().copied())
                        .flatten();
                    d.insert_before(n, e, before);
                }
                _ => {
                    if pick.2.is_multiple_of(3) {
                        d.append_child(other, n);
                    } else if n.index() > 4 {
                        d.detach(n);
                    }
                }
            }
        });
    }
}

#[test]
fn views_with_incremental_restyle_render_like_views_that_restyle_everything() {
    let e = engine();
    let html = format!(
        "{SHEET}<body style='margin:0'><div id=i1 class=a style='height:20px'><span class=b>ab</span>\
         <p class='b c'>cd</p></div><ul><li>1</li><li class=a>2</li><li>3</li></ul>\
         <div class=c data-x=1><span>x</span></div>"
    );
    let mut incremental_total = 0;
    let mut paint_total = 0;
    for seed in 1..=12u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut a = loaded(&e, &html);
        let mut b = loaded(&e, &html);
        for i in 0..30 {
            step(&mut rng, &mut [&mut a, &mut b]);
            // `b` restyles everything: its sheet, which has a counter style, changes with every step.
            b.mutate(|d| {
                let s = d.elements_by_tag("style")[0];
                let t = d.children(s)[0];
                let text = d.text_content(s);
                d.set_text(
                    t,
                    &format!("{text}@counter-style x{{system:cyclic;symbols:a}}"),
                );
            });
            a.pump(Instant::now());
            b.pump(Instant::now());
            assert_eq!(a.render(), b.render(), "seed {seed}, step {i}");
        }
        let c = a.debug_counters();
        assert_eq!(c.restyles, 1, "only the initial restyle was a full one");
        incremental_total += c.incremental_restyles;
        paint_total += c.paint_only_updates;
        assert_eq!(b.debug_counters().incremental_restyles, 0);
    }
    assert!(incremental_total > 100, "{incremental_total}");
    assert!(paint_total > 0, "no step took the paint-only path");
}

#[test]
fn a_background_shorthand_edit_keeps_the_layout_of_a_fresh_one() {
    // `background: <colour>` adds the one `none` image layer that keeps a paragraph's text from
    // being laid out in place, whose rounding can differ from the general layout in the last
    // bit (here with fractional margins): a paint-only update must not keep the old layout then.
    // `background-color` changes no list and stays paint only.
    for (style, paint_only) in [
        ("background:rgb(255,0,0)", 0),
        ("background-color:rgb(255,0,0)", 1),
    ] {
        let mut v = loaded(
            &engine(),
            "<style>p{margin:1.1px 0 -0.4px}</style><div>a<p>b</p></div>",
        );
        v.render();
        v.debug_check_incremental_layout().unwrap();
        let before = v.debug_counters();
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[0];
            d.set_attribute(p, "style", style);
        });
        v.pump(Instant::now());
        v.debug_check_incremental_layout()
            .unwrap_or_else(|e| panic!("{style}: {e}"));
        assert_eq!(since(&v, before).3, paint_only, "{style}");
    }
}

#[test]
fn a_background_shorthand_edit_preserves_nested_block_rounding() {
    // A block without lines of its own can still give its children a local origin.
    // Moving three 18.2px lines from that origin rounds differently than laying
    // them out directly below the spacer (frames seed 10689, iteration 214).
    let mut v = loaded(
        &engine(),
        "<style>body{margin:2px;line-height:1.3;font-size:14px}</style>\
         <div style='height:27.3px'></div><div id=box><div>a<br>b<br>c</div></div>",
    );
    v.render();
    for (style, paint_only) in [
        ("background:red", 0),
        ("background:blue", 1),
        ("background-color:green", 0),
        ("background-color:red", 1),
    ] {
        let before = v.debug_counters();
        apply(&mut v, "box", "style", style);
        v.debug_check_incremental_layout()
            .unwrap_or_else(|e| panic!("{style}: {e}"));
        assert_eq!(since(&v, before).3, paint_only, "{style}");
    }
}

#[test]
fn product_badge_mutation_matches_a_fresh_grid_without_relayout() {
    let e = engine();
    let page = |class: &str| {
        format!(
        "<style>main{{display:grid;grid-template-columns:repeat(4,1fr)}}article{{height:20px}}
         .selected{{background-color:blue}}</style><main><article id=item class='{class}'>1</article>{}</main>",
        "<article>Text</article>".repeat(255))
    };
    let mut v = loaded(&e, &page(""));
    v.render();
    let before = v.debug_counters();
    apply(&mut v, "item", "class", "selected");
    let actual = v.render();
    let (full, incremental, layout, paint, _) = since(&v, before);
    assert_eq!((full, incremental, layout, paint), (0, 1, 0, 1));
    assert_eq!(actual.rgba, fresh(&e, &page("selected")).rgba);
}

/// A script does this for every script it loads: nothing on the page moves.
#[test]
fn elements_that_show_nothing_come_and_go_without_a_layout() {
    let e = engine();
    let mut v = loaded(
        &e,
        "<style>.b::before{content:'x';display:block;height:9px;background:red}\
         .c::before{background:blue}</style>\
         <body style='margin:0'><i id=i>a</i><div id=d class=b>text</div>",
    );
    let add = |v: &mut View, to: &str, name: &str| {
        let before = v.debug_counters();
        v.mutate(|d| {
            let to = d.element_by_id(to).unwrap();
            let el = d.create_element(name);
            d.set_attribute(el, "id", name);
            let text = d.create_text("x");
            d.append_child(el, text);
            d.append_child(to, el);
        });
        v.pump(Instant::now());
        v.debug_check_incremental_layout().unwrap();
        since(v, before)
    };
    for name in ["script", "meta", "template"] {
        assert_eq!(add(&mut v, "i", name), (0, 1, 0, 0, 0), "{name}");
    }
    assert_eq!(add(&mut v, "i", "b").2, 1);
    // The boxes are still known by their place: a generated one is found.
    let before = v.debug_counters();
    apply(&mut v, "d", "class", "b c");
    assert_eq!(since(&v, before), (0, 1, 0, 1, 1));
    v.debug_check_incremental_layout().unwrap();
    // It moves nothing when it goes either, as long as it is not shown.
    let remove = |v: &mut View, id: &str| {
        let before = v.debug_counters();
        v.mutate(|d| {
            let n = d.element_by_id(id).unwrap();
            d.detach(n);
        });
        v.pump(Instant::now());
        v.debug_check_incremental_layout().unwrap();
        since(v, before).2
    };
    assert_eq!(remove(&mut v, "script"), 0);
    apply(&mut v, "meta", "style", "display:block");
    v.debug_check_incremental_layout().unwrap();
    assert_eq!(remove(&mut v, "meta"), 1);
}

/// An `<svg>` is one picture: a colour in it changes that and no box.
#[test]
fn a_colour_in_an_inline_svg_is_paint_only() {
    let e = engine();
    let page = "<style>.on{fill:#00f;opacity:.5}</style><body style='margin:0'>\
        <svg id=s width=40 height=40 style='display:block'><g><path id=p d='M0 0H40V40H0z'/></g></svg>";
    let mut v = loaded(&e, page);
    assert_eq!(pixel(&v.render(), 9, 9), [0, 0, 0, 255]);
    let before = v.debug_counters();
    apply(&mut v, "p", "class", "on");
    assert_eq!(since(&v, before), (0, 1, 0, 1, 1));
    let html = page.replace("<path ", "<path class=on ");
    assert_eq!(v.render(), fresh(&e, &html));
    v.debug_check_incremental_layout().unwrap();
}

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// A view of `html` with scripts, painted once, and the counters after that.
fn scripted(html: &str) -> (View, DebugCounters) {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = loaded(&e, html);
    v.pump(Instant::now());
    v.render();
    let before = v.debug_counters();
    (v, before)
}

/// Runs `script` in the page and brings the page up to date.
fn run(v: &mut View, script: &str) {
    assert!(v.evaluate_script(script), "{script}");
    v.pump(Instant::now());
}

#[test]
fn drawing_on_a_canvas_only_paints() {
    big_stack(|| {
        let (mut v, before) = scripted(
            "<body style='margin:0'><p style='margin:0;height:20px'>text</p>\
             <canvas width=50 height=50 style='display:block'></canvas>\
             <script>const c = document.querySelector('canvas'), g = c.getContext('2d');\
             g.fillStyle = 'red'; g.fillRect(0, 0, 50, 50)</script>",
        );
        assert_eq!(pixel(&v.render(), 5, 30), [255, 0, 0, 255]);
        // More commands than the mutation log has room for.
        run(
            &mut v,
            "g.fillStyle = 'lime'; for (let i = 0; i < 9000; i++) g.fillRect(i % 40, 0, 10, 50)",
        );
        assert_eq!(since(&v, before), (0, 1, 0, 1, 1), "nothing is laid out");
        assert_eq!(pixel(&v.render(), 5, 30), [0, 255, 0, 255]);
        // Another size takes a layout.
        run(
            &mut v,
            "c.width = 20; g.fillStyle = 'blue'; g.fillRect(0, 0, 50, 50)",
        );
        let f = v.render();
        assert_eq!(pixel(&f, 5, 30), [0, 0, 255, 255]);
        assert_eq!(pixel(&f, 25, 30), [255, 255, 255, 255]);
        // One that is not shown.
        let before = v.debug_counters();
        run(
            &mut v,
            "document.createElement('canvas').getContext('2d').fillRect(0, 0, 9, 9)",
        );
        assert_eq!(since(&v, before), (0, 1, 0, 0, 0), "nothing is painted");
    });
}

#[test]
fn drawing_on_a_canvas_in_a_frame_only_paints() {
    big_stack(|| {
        let (mut v, before) = scripted(
            "<body style='margin:0'><iframe style='border:0;width:100px;height:60px' srcdoc=\"\
             <body style='margin:0'><canvas width=50 height=50 style='display:block'></canvas>\
             <script>const g = document.querySelector('canvas').getContext('2d');\
             g.fillStyle = 'red'; g.fillRect(0, 0, 50, 50);\
             onmessage = () => { g.fillStyle = 'lime'; g.fillRect(0, 0, 50, 50) }</script>\
             \"></iframe>",
        );
        assert_eq!(pixel(&v.render(), 5, 5), [255, 0, 0, 255]);
        run(
            &mut v,
            "document.querySelector('iframe').contentWindow.postMessage('', '*')",
        );
        for _ in 0..5 {
            v.pump(Instant::now());
        }
        assert_eq!(pixel(&v.render(), 5, 5), [0, 255, 0, 255]);
        let after = v.debug_counters();
        assert_eq!(after.frame_restyles, before.frame_restyles);
        assert_eq!(after.relayouts, before.relayouts);
    });
}

#[test]
fn moving_the_caret_of_an_editing_host_only_paints() {
    big_stack(|| {
        let (mut v, _) = scripted(
            "<body style='margin:0'><div id=a contenteditable style='font-size:30px'>abc</div>\
             <script>const a = document.getElementById('a'); a.focus();\
             getSelection().collapse(a.firstChild, 0)</script>",
        );
        let first = v.render();
        let before = v.debug_counters();
        run(&mut v, "getSelection().collapse(a.firstChild, 2)");
        let (restyles, _, relayouts, painted, _) = since(&v, before);
        assert_eq!((restyles, relayouts), (0, 0));
        assert!(painted > 0);
        assert_ne!(first.rgba, v.render().rgba, "the caret is in another place");
    });
}

#[test]
fn the_sheets_of_a_new_shadow_tree_restyle_only_that_tree() {
    big_stack(|| {
        let (mut v, _) = scripted(
            "<body style='margin:0'><p>1<p>2<p>3<div id=a></div><script>\
             const sheet = new CSSStyleSheet(); sheet.replaceSync('i { color: red }');\
             function add() {\
                 const host = document.createElement('div');\
                 const root = host.attachShadow({ mode: 'open' });\
                 root.innerHTML = '<i>x</i>'; root.adoptedStyleSheets = [sheet];\
                 document.getElementById('a').append(host);\
                 return getComputedStyle(root.firstChild).color;\
             }\
             add()</script>",
        );
        let before = v.debug_counters();
        run(
            &mut v,
            "document.title = add(); sheet.replaceSync('i { color: lime }');\
             document.title += getComputedStyle(document.getElementById('a').firstChild.shadowRoot.firstChild).color",
        );
        assert_eq!(v.title().as_deref(), Some("rgb(255, 0, 0)rgb(0, 255, 0)"));
        assert_eq!(since(&v, before).0, 0, "the whole document is not restyled");
    });
}

#[test]
fn a_list_that_is_written_again_and_again_is_restyled_in_part() {
    big_stack(|| {
        let (mut v, before) = scripted(
            "<style>li:nth-child(2n) { color: red }</style><ul id=a></ul><p>1<p>2<p>3\
             <script>const a = document.getElementById('a');\
             function add(n) { for (let i = 0; i < n; i++) {\
                 const rows = [...a.children, document.createElement('li')];\
                 a.replaceChildren(); for (const r of rows) a.append(r) } }</script>",
        );
        // About 20,000 changes.
        run(&mut v, "add(140)");
        let (restyles, incremental, ..) = since(&v, before);
        assert_eq!((restyles, incremental > 0), (0, true));
        run(
            &mut v,
            "document.title = getComputedStyle(a.children[139]).color + \
             getComputedStyle(a.children[138]).color",
        );
        assert_eq!(v.title().as_deref(), Some("rgb(255, 0, 0)rgb(0, 0, 0)"));
    });
}
