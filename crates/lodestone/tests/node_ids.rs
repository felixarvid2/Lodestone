//! Node ids with generations and the collection of detached nodes, end to end through `View`
//! (`docs/design/INVALIDATION_AND_NODE_IDS.md`, step 4): handles of freed nodes go stale, a reused
//! slot never shows its previous owner's style or image, and what the engine holds an id of
//! (focus, hover, find matches, the node being edited) survives a collection.

use std::time::Instant;

use lodestone::{
    AllowAll, EDITOR_KEEP, Engine, EngineConfig, FindOptions, Frame, InputEvent, Modifiers,
    NodeHandle, PointerButton, Url, View, ViewConfig,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn view(body: &str) -> (Engine, View) {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 200,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0;background:#fff}} \
             .hot:hover{{background:#0f0}}</style>{body}"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    v.drain_events();
    (engine, v)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn node(v: &mut View, id: &str) -> NodeHandle {
    v.mutate(|e| e.element_by_id(id)).unwrap().unwrap()
}

fn pump(v: &mut View) {
    v.pump(Instant::now());
}

/// Whether `h` still names a node (setting an attribute fails for a freed one).
fn alive(v: &mut View, h: NodeHandle) -> bool {
    v.mutate(|e| e.set_attribute(h, "data-probe", "1")).unwrap()
}

/// Creates enough detached nodes to push everything older out of the editor's keep list, and
/// pumps: the nodes it released are collected. Returns the handles it created (kept alive).
fn evict(v: &mut View) -> Vec<NodeHandle> {
    let made = v
        .mutate(|e| {
            (0..=EDITOR_KEEP)
                .map(|_| e.create_element("span"))
                .collect::<Vec<_>>()
        })
        .unwrap();
    pump(v);
    made
}

#[test]
fn a_detached_node_is_freed_once_nothing_keeps_it_and_its_handle_goes_stale() {
    let (_e, mut v) = view("<div id=a style='height:50px;background:#f00'><b id=kid>x</b></div>");
    let a = node(&mut v, "a");
    let kid = node(&mut v, "kid");
    assert_eq!(px(&v.render(), 5, 5), RED);
    v.mutate(|e| e.detach(a));
    pump(&mut v);
    assert_eq!(px(&v.render(), 5, 5), WHITE);
    // The editor keeps what it detached last: the handle works, the node can come back.
    assert!(alive(&mut v, a) && alive(&mut v, kid));
    evict(&mut v);
    assert!(!alive(&mut v, a), "the detached subtree was freed");
    assert!(!alive(&mut v, kid));
    assert_eq!(v.mutate(|e| e.text_content(kid)).unwrap(), "");
    assert!(v.mutate(|e| e.children(a)).unwrap().is_empty());
    let body = v.mutate(|e| e.elements_by_tag("body")[0]).unwrap();
    assert!(!v.mutate(|e| e.append_child(body, a)).unwrap());
    assert_eq!(px(&v.render(), 5, 5), WHITE);
}

#[test]
fn a_reused_slot_shows_its_own_style_and_never_the_old_one() {
    let (_e, mut v) = view("<div id=a style='height:50px;background:#f00'></div><p id=p>t</p>");
    let a = node(&mut v, "a");
    v.mutate(|e| e.detach(a));
    pump(&mut v);
    evict(&mut v);
    assert!(!alive(&mut v, a));
    // New nodes take the freed slots (the most recently freed first); one of them takes a's.
    let (fresh, all) = v
        .mutate(|e| {
            let all: Vec<NodeHandle> = (0..EDITOR_KEEP + 8)
                .map(|_| e.create_element("div"))
                .collect();
            let fresh = all.iter().copied().find(|h| h.index() == a.index());
            (fresh, all)
        })
        .unwrap();
    let fresh = fresh.expect("the freed slot is reused");
    assert_ne!(fresh, a, "same slot, other generation");
    assert!(!alive(&mut v, a), "the old handle still names nothing");
    assert!(alive(&mut v, fresh));
    let body = v.mutate(|e| e.elements_by_tag("body")[0]).unwrap();
    v.mutate(|e| {
        e.set_attribute(fresh, "style", "height:50px");
        let first = e.children(body)[0];
        e.insert_before(body, fresh, Some(first))
    });
    pump(&mut v);
    let f = v.render();
    assert_eq!(px(&f, 5, 5), WHITE, "not the old red");
    assert_eq!(px(&f, 5, 45), WHITE);
    drop(all);
}

#[test]
fn a_reused_slot_does_not_inherit_an_image() {
    fn data_url() -> String {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 255]).unwrap();
        }
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::from("data:image/png;base64,");
        for c in out.chunks(3) {
            let n = (u32::from(c[0]) << 16)
                | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
                | u32::from(*c.get(2).unwrap_or(&0));
            for i in 0..4 {
                s.push(if i <= c.len() {
                    T[(n >> (18 - 6 * i) & 63) as usize] as char
                } else {
                    '='
                });
            }
        }
        s
    }
    let (_e, mut v) = view(&format!(
        "<img id=i src=\"{}\" style='display:block;width:20px;height:20px'>",
        data_url()
    ));
    let i = node(&mut v, "i");
    assert_eq!(px(&v.render(), 5, 5), RED);
    assert_eq!(v.image_stats().elements, 1);
    v.mutate(|e| e.detach(i));
    pump(&mut v);
    assert_eq!(v.image_stats().elements, 0);
    evict(&mut v);
    assert!(!alive(&mut v, i));
    // An `<img>` without a source that reuses the slot has no image of the old one.
    let body = v.mutate(|e| e.elements_by_tag("body")[0]).unwrap();
    let fresh = v
        .mutate(|e| {
            let all: Vec<NodeHandle> = (0..EDITOR_KEEP + 8)
                .map(|_| e.create_element("img"))
                .collect();
            let fresh = all.into_iter().find(|h| h.index() == i.index()).unwrap();
            e.set_attribute(fresh, "style", "display:block;width:20px;height:20px");
            e.append_child(body, fresh);
            fresh
        })
        .unwrap();
    assert!(alive(&mut v, fresh));
    pump(&mut v);
    assert_eq!(
        px(&v.render(), 5, 5),
        WHITE,
        "no image of the previous owner"
    );
    assert_eq!(v.image_stats().elements, 0);
}

#[test]
fn focus_survives_a_collection_of_its_detached_element() {
    let (_e, mut v) = view("<input id=f style='width:100px'><p>t</p>");
    let f = node(&mut v, "f");
    let (x, y) = (10.0, 8.0);
    for pressed in [true, false] {
        v.send_input(if pressed {
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            }
        });
    }
    assert_eq!(v.focused_id().as_deref(), Some("f"));
    v.mutate(|e| e.detach(f));
    pump(&mut v);
    evict(&mut v);
    evict(&mut v);
    // The document keeps its focused element: it is still there, and can be put back.
    assert!(alive(&mut v, f));
    assert_eq!(v.focused_id().as_deref(), Some("f"));
    let body = v.mutate(|e| e.elements_by_tag("body")[0]).unwrap();
    assert!(v.mutate(|e| e.append_child(body, f)).unwrap());
    pump(&mut v);
    v.send_input(InputEvent::Text { text: "ab".into() });
    assert_eq!(v.form_value(f).as_deref(), Some("ab"));
}

#[test]
fn hover_survives_a_collection_of_its_detached_element() {
    let (_e, mut v) = view("<div id=h class=hot style='height:50px'></div>");
    let h = node(&mut v, "h");
    v.send_input(InputEvent::PointerMove { x: 5.0, y: 5.0 });
    pump(&mut v);
    assert_eq!(px(&v.render(), 5, 5), [0, 255, 0, 255]);
    v.mutate(|e| e.detach(h));
    pump(&mut v);
    evict(&mut v);
    evict(&mut v);
    assert!(alive(&mut v, h), "the hovered element is kept");
    let body = v.mutate(|e| e.elements_by_tag("body")[0]).unwrap();
    v.mutate(|e| e.append_child(body, h));
    pump(&mut v);
    assert_eq!(px(&v.render(), 5, 5), [0, 255, 0, 255]);
}

#[test]
fn find_state_is_dropped_cleanly_when_its_nodes_are_freed() {
    let (_e, mut v) = view("<p id=p>needle in a haystack</p>");
    let p = node(&mut v, "p");
    assert_eq!(v.find("needle", FindOptions::default()).matches, 1);
    v.mutate(|e| e.detach(p));
    pump(&mut v);
    // The matches are recomputed by the rendering update: the detached text is not found any
    // more, and nothing holds the freed nodes.
    assert_eq!(v.find_next().matches, 0);
    evict(&mut v);
    evict(&mut v);
    assert!(!alive(&mut v, p));
    assert_eq!(v.find_next().matches, 0);
    let body = v.mutate(|e| e.elements_by_tag("body")[0]).unwrap();
    v.mutate(|e| {
        let q = e.create_element("p");
        let t = e.create_text("a needle again");
        e.append_child(q, t);
        e.append_child(body, q);
    });
    pump(&mut v);
    assert_eq!(v.find("needle", FindOptions::default()).matches, 1);
    let _ = v.render();
}

#[test]
fn slots_stay_bounded_when_a_page_replaces_content_in_a_loop() {
    let (_e, mut v) = view("<div id=host></div>");
    let host = node(&mut v, "host");
    let mut max_index = 0;
    let mut last: Vec<NodeHandle> = Vec::new();
    for round in 0..2500 {
        let made = v
            .mutate(|e| {
                for old in last.drain(..) {
                    e.detach(old);
                }
                let mut made = Vec::new();
                for _ in 0..2 {
                    let d = e.create_element("div");
                    let t = e.create_text("x");
                    e.append_child(d, t);
                    e.set_attribute(d, "data-round", &round.to_string());
                    e.append_child(host, d);
                    made.push(d);
                }
                made
            })
            .unwrap();
        max_index = max_index.max(made.iter().map(|h| h.index()).max().unwrap());
        last = made;
        pump(&mut v);
    }
    // 2500 rounds create 10 000 nodes; their slots are reused once the editor lets go of them.
    assert!(
        max_index < 3 * EDITOR_KEEP,
        "slot indices grew to {max_index}"
    );
}
