//! Painting a part again must give what painting everything gives: `Page::repaint` checks that
//! itself in a build with debug assertions, for the display list and for the hit map.

use std::time::Instant;

use crate::{AllowAll, Engine, EngineConfig, Url, View, ViewConfig};

fn loaded(html: &str) -> View {
    let mut v = Engine::new(EngineConfig::default()).create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v.pump(Instant::now());
    v
}

/// How many paints of a part followed the last whole one.
fn parts(v: &View) -> u32 {
    let page = v.page.as_ref().unwrap();
    page.painted.as_ref().map_or(0, |p| p.parts)
}

/// Whether the layout is that of the styles.
fn layout_holds(v: &View) -> bool {
    let page = v.page.as_ref().unwrap();
    let doc = (&page.document, &page.styles, &*page.fonts.ctx);
    let images = &page.images.by_node;
    let size = v.viewport.css_size();
    let made = lode_layout::layout_with_images(doc.0, doc.1, doc.2, size, None, images);
    made.0 == page.layout
}

/// Sets the attribute `name` of the element with the id `id` and paints.
fn set(v: &mut View, id: &str, name: &str, value: &str) {
    v.mutate(|d| {
        let el = d.element_by_id(id).unwrap();
        d.set_attribute(el, name, value);
    });
    v.pump(Instant::now());
}

#[test]
fn a_box_that_fades_is_painted_alone() {
    let mut v = loaded(
        "<p>before</p><div id=a style='opacity:.5'><b>x</b></div><p>after</p>\
         <div id=b style='position:relative;z-index:1'><i id=c style='display:block'>y</i></div>",
    );
    set(&mut v, "a", "style", "opacity:.6");
    assert_eq!(parts(&v), 1);
    // A box in a context, and one that gets an item more.
    set(&mut v, "c", "style", "display:block;background-color:red");
    assert_eq!(parts(&v), 2);
    set(&mut v, "a", "style", "opacity:.7;background-color:blue");
    assert_eq!(parts(&v), 3);
    // The effects of the box changed, and with them what is around it.
    set(&mut v, "a", "style", "");
    assert_eq!(parts(&v), 0);
}

#[test]
fn the_background_of_a_box_in_no_context_is_painted_alone() {
    let mut v = loaded(
        "<p>before</p><p id=a style='background-color:red'>x</p>\
         <div style='overflow:hidden;height:20px'><svg width=40 height=40>\
         <rect id=r width=10 height=10 /></svg></div>",
    );
    // The first time tells which boxes to have an eye on.
    set(&mut v, "a", "style", "background-color:blue");
    set(&mut v, "r", "width", "20");
    assert_eq!(parts(&v), 0);
    for i in 1..4 {
        let color = format!("background-color:rgb({i},2,3)");
        set(&mut v, "a", "style", &color);
        set(&mut v, "r", "width", &format!("{}", 20 + i));
        assert_eq!(parts(&v), 2 * i);
    }
}

#[test]
fn inline_boxes_and_flex_items_are_painted_without_a_layout() {
    let mut v = loaded(
        "<p>a <b id=b style='border:1px solid red'>b</b></p>\
         <p>c <i id=i style='border-color:red'>d</i></p>\
         <div style='display:flex'><span id=s style='scale:1.1'>e</span></div>",
    );
    let laid_out = v.debug_counters().relayouts;
    let mut last = v.render().rgba;
    for (id, style, seen) in [
        ("b", "border:1px solid blue", true),
        ("i", "border-color:blue", false),
        ("s", "scale:1.5", true),
    ] {
        set(&mut v, id, "style", style);
        assert!(layout_holds(&v), "{id}");
        assert_eq!(v.debug_counters().relayouts, laid_out, "{id}");
        let now = v.render().rgba;
        assert_eq!(now != last, seen, "{id}");
        last = now;
    }
    // Nothing shows a border that is not there.
    let painted = v.page.as_ref().unwrap().painted.as_ref().unwrap().parts;
    set(&mut v, "i", "style", "border-color:green");
    assert!(layout_holds(&v));
    assert_eq!((parts(&v), v.render().rgba), (painted + 1, last));
    // With a background it gets a box.
    set(&mut v, "i", "style", "background-color:blue");
    assert_eq!(v.debug_counters().relayouts, laid_out + 1);
    assert!(layout_holds(&v));
}

#[test]
fn a_box_in_one_that_is_transparent_is_painted_alone() {
    let mut v = loaded(
        "<p>before</p><div style='opacity:0'><p>x</p><div id=a style='transform:scale(1.1);\
         width:50px'>y</div></div><p>after</p>",
    );
    let shown = v.render().rgba;
    for i in 1..4 {
        set(
            &mut v,
            "a",
            "style",
            &format!("transform:scale({i});width:50px"),
        );
        assert_eq!(parts(&v), i);
        assert_eq!(v.render().rgba, shown);
    }
    // It can be hit where it is now.
    let hit = v.hit_test(100.0, 93.0).unwrap();
    assert_eq!(hit.id.as_deref(), Some("a"));
}

#[test]
fn a_drawing_that_changes_is_painted_alone() {
    let mut v = loaded(
        "<p>before</p><div style='position:relative;z-index:0'><svg width=40 height=40>\
         <rect id=r width=10 height=10 /></svg></div><p>after</p>",
    );
    let before = v.render();
    set(&mut v, "r", "width", "30");
    assert_eq!(parts(&v), 1);
    assert_ne!(v.render().rgba, before.rgba);
}

#[test]
fn a_frame_with_an_animation_is_painted_alone() {
    let mut v = loaded(
        "<p>before</p><iframe id=f width=200 height=100 srcdoc=\"<style>\
         @keyframes k { from { opacity:0; width:10px } to { opacity:1; width:90px } }\
         div { animation:k 10s linear infinite; background:green; height:20px }</style>\
         <div></div>\"></iframe><iframe srcdoc='<p>still'></iframe>",
    );
    let start = Instant::now();
    let mut last = None;
    for i in 0..4 {
        v.pump(start + std::time::Duration::from_millis(400 + 200 * i));
        let shown = v.render().rgba;
        assert_ne!(Some(&shown), last.as_ref());
        last = Some(shown);
    }
    // The first time tells that the frame is to have an eye on.
    assert!(parts(&v) >= 2, "{} parts", parts(&v));
}

#[test]
fn a_transform_that_makes_a_box_scroll_further_lets_its_sticky_boxes_go_further() {
    for class in [
        "overflow:auto",
        "overflow:hidden",
        "overflow:scroll;position:relative",
    ] {
        let mut v = loaded(&format!(
            "<div style='{class};height:60px'><div style='position:sticky;top:1px'>s</div>\
             <div id=a style='height:80px;transform:scale(1)'>x</div></div>\
             <div style='position:sticky;top:0'>t</div><p id=b style='transform:scale(1)'>y</p>"
        ));
        set(&mut v, "a", "style", "height:80px;transform:scale(3)");
        v.debug_check_incremental_layout().unwrap();
        // The other sticky box is in nothing that scrolls but the page.
        set(&mut v, "b", "style", "transform:scale(3)");
        v.debug_check_incremental_layout().unwrap();
        assert_eq!(parts(&v), 1, "{class}");
    }
}

#[test]
fn a_transform_that_grows_the_document_paints_the_canvas_background_again() {
    let mut v = loaded(
        "<body style='background:linear-gradient(red,blue)'>\
         <div id=a style='height:100px;transform:scale(1)'>x</div>",
    );
    let before = v.document_height();
    set(&mut v, "a", "style", "height:100px;transform:scale(10)");
    assert!(v.document_height() > before + 100.0);
    v.debug_check_incremental_layout().unwrap();
    assert!(layout_holds(&v));
}

#[test]
fn a_part_of_a_page_with_scrolled_boxes_is_painted() {
    let mut v = loaded(
        "<style>.s{overflow:auto;height:50px}.t{height:900px}</style><div class=s id=s>\
         <div class=t>in</div></div><div id=a style='transform:scale(2)'><p>x</p></div>\
         <div style='position:sticky;top:0'>sticky</div><div class=t>",
    );
    for (i, scale) in ["1.5", "1.6", "1.7"].into_iter().enumerate() {
        set(&mut v, "a", "style", &format!("transform:scale({scale})"));
        assert_eq!(parts(&v), i as u32 + 1);
    }
}

/// Numbers that look random.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % sides
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.roll(of.len())]
    }
}

/// What makes a box paint in another place or in a group.
const KINDS: &[&str] = &[
    "",
    "",
    "",
    "position:relative",
    "position:relative;z-index:1",
    "position:relative;z-index:-1",
    "position:absolute;top:5px;left:9px",
    "position:absolute;z-index:2",
    "position:fixed;top:20px",
    "position:sticky;top:0",
    "float:left",
    "display:flex",
    "display:inline",
    "display:inline",
    "display:inline;border:1px solid red;padding:2px",
    "display:inline;border:1px solid;position:relative",
    "display:inline-block;z-index:3",
    "overflow:hidden;height:20px",
    "overflow:auto;height:20px;position:relative",
    "clip-path:inset(1px)",
    "filter:blur(1px)",
    "outline:2px solid green",
    "transform-style:preserve-3d;transform:rotateY(20deg)",
    "perspective:100px",
    "contain:layout",
    "contain:paint",
    "mix-blend-mode:multiply",
    "isolation:isolate",
    "will-change:transform",
    "will-change:opacity",
    "visibility:hidden",
    "backdrop-filter:blur(2px)",
    "z-index:1",
];

/// What the edits change: the looks of one box are of one of these.
const LOOKS: &[&[&str]] = &[
    &["opacity:0", "opacity:.3", "opacity:.8", "opacity:.99"],
    &["opacity:1", "opacity:.3"],
    &[
        "transform:translate(5px,3px)",
        "transform:translate(9px,300px)",
        "transform:rotate(10deg)",
        "transform:scale(0)",
        "transform:translateX(0)",
        "transform:rotateY(170deg)",
    ],
    &[
        "backface-visibility:hidden;transform:rotateY(170deg)",
        "backface-visibility:hidden;transform:rotateY(10deg)",
    ],
    &[
        "background-color:red",
        "background-color:blue",
        "background-color:transparent",
    ],
    &["border-color:red", "border-color:blue"],
    &[
        "background-color:red;border-color:red",
        "background-color:blue;border-color:blue",
    ],
    &["scale:1.2", "scale:1.4", "scale:.5"],
    &[
        "background:linear-gradient(red,blue)",
        "background:linear-gradient(blue,red)",
    ],
    &[
        "outline:1px solid blue",
        "outline:3px solid red",
        "outline:none",
    ],
    &[
        "box-shadow:0 0 5px black",
        "box-shadow:0 0 9px red,inset 0 0 3px blue",
    ],
    &[
        "opacity:.5;transform:scale(1.1)",
        "opacity:.6;transform:scale(1.2)",
        "opacity:1;transform:scale(1.3)",
    ],
    &["filter:blur(1px)", "filter:blur(3px)"],
    &["clip-path:inset(1px)", "clip-path:inset(4px)"],
];

#[test]
fn random_pages_are_painted_in_parts() {
    let mut painted = 0;
    for seed in 1..=60 {
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let mut html = String::new();
        let mut kinds = Vec::new();
        let mut depth = 0;
        for i in 0..14 {
            let kind = [dice.pick(KINDS), dice.pick(KINDS)].join(";");
            let looks = LOOKS[dice.roll(LOOKS.len())];
            let look = dice.pick(looks);
            html += &format!("<div id=e{i} style='{kind};{look}'>text {i}");
            kinds.push((kind, looks));
            depth += 1;
            while depth > 0 && dice.roll(3) == 0 {
                html += "</div>";
                depth -= 1;
            }
        }
        // Shown when the test fails.
        println!("seed {seed}: {html}");
        let mut v = loaded(&html);
        for step in 0..25 {
            let i = dice.roll(kinds.len());
            let (kind, looks) = &kinds[i];
            let style = format!("{kind};{}", dice.pick(looks));
            println!("step {step}: e{i} {style}");
            set(&mut v, &format!("e{i}"), "style", &style);
            painted += usize::from(parts(&v) > 0);
            assert!(layout_holds(&v), "seed {seed}, step {step}: another layout");
            if step % 8 == 7 {
                v.scroll_page_to(v.scroll_y() + 30.0);
            }
        }
    }
    assert!(painted > 300, "{painted} paints of a part");
}
