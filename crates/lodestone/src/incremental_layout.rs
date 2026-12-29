//! Differential checks for block reuse. Compare all layout geometry and
//! painting commands before rasterization, including off-screen contents.

use std::time::{Duration, Instant};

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
    if let Err(e) = view.debug_check_incremental_layout() {
        panic!("after edit {step}: {e}");
    }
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

/// Kept boxes of plain text blocks (`lode_layout` box reuse): edits that change what a block's box
/// would be, mostly without changing the block's own style (pseudo-elements, a parent's
/// `::first-letter`, counters, a run-in, element and text children), each followed by the
/// full-layout oracle. Where `::first-line` rules match, the whole document is restyled on every
/// edit, so those rules get their own document, where the styles are all new after a restyle.
#[test]
fn kept_text_block_boxes_follow_edits_around_them() {
    for first_line in ["", ".fn::first-line{color:blue}"] {
        let mut v = loaded(&format!(
            "<style>.b::before{{content:'B'}} .a::after{{content:'A'}} \
             .fl::first-letter{{color:red}} .c{{counter-increment:n}} \
             .c::before{{content:counter(n)}} .ri{{display:run-in}} .op{{opacity:.5}} \
             .li{{display:list-item}} .red{{color:red}} {first_line}</style>\
             <div><p>one</p><p>two</p><p>three</p><span>in</span><p>four</p><p>five</p></div>"
        ));
        let reused = |v: &View| v.page.as_ref().map_or(0, |p| p.layout_cache.reused_boxes());
        let before = reused(&v);
        for (step, edit) in kept_box_edits().iter().enumerate() {
            v.mutate(|d| edit(d));
            v.pump(Instant::now());
            verify(&v, step);
        }
        assert!(reused(&v) > before);
    }
}

type Edit = Box<dyn Fn(&mut super::DomEditor<'_>)>;

/// The edits of [`kept_text_block_boxes_follow_edits_around_them`].
fn kept_box_edits() -> Vec<Edit> {
    fn class(tag: &'static str, i: usize, class: &'static str) -> Edit {
        Box::new(move |d| {
            let el = d.elements_by_tag(tag)[i];
            d.set_attribute(el, "class", class);
        })
    }
    fn text(i: usize, text: &'static str) -> Edit {
        Box::new(move |d| {
            let p = d.elements_by_tag("p")[i];
            assert!(d.set_text(d.children(p)[0], text));
        })
    }
    vec![
        text(4, "five again"),
        class("p", 0, "b"),
        text(4, "five"),
        class("p", 1, "a"),
        text(4, "five again"),
        class("div", 0, "fl"),
        text(4, "five"),
        class("p", 3, "fl"),
        text(4, "five again"),
        class("p", 3, "red"),
        text(4, "five"),
        class("p", 3, ""),
        class("div", 0, "fn"),
        text(4, "five again"),
        class("div", 0, ""),
        class("p", 0, "c"),
        class("p", 2, "c"),
        text(4, "five"),
        class("p", 0, ""),
        class("span", 0, "ri"),
        text(4, "five again"),
        class("span", 0, ""),
        class("p", 1, "li"),
        text(4, "five"),
        class("p", 1, ""),
        text(2, "  "),
        Box::new(|d| {
            let p = d.elements_by_tag("p")[2];
            let b = d.create_element("b");
            let t = d.create_text("bold");
            assert!(d.append_child(b, t));
            assert!(d.append_child(p, b));
        }),
        Box::new(|d| {
            let b = d.elements_by_tag("b")[0];
            d.detach(b);
        }),
        Box::new(|d| {
            let p = d.elements_by_tag("p")[3];
            let t = d.create_text(" more");
            assert!(d.append_child(p, t));
        }),
        Box::new(|d| {
            let p = d.elements_by_tag("p")[3];
            let first = d.children(p)[0];
            d.detach(first);
        }),
        Box::new(|d| {
            let [div] = d.elements_by_tag("div")[..] else {
                unreachable!()
            };
            let p = d.elements_by_tag("p")[1];
            d.detach(p);
            assert!(d.append_child(div, p));
        }),
        Box::new(|d| {
            let span = d.elements_by_tag("span")[0];
            let p = d.elements_by_tag("p")[0];
            d.set_attribute(span, "class", "op");
            assert!(d.append_child(span, p));
        }),
    ]
}

#[test]
fn unchanged_containers_are_reused_whole() {
    let mut v = loaded(
        "<style>.red{color:red}</style>\
         <section><p>a</p> <p>b</p></section><section><p>c</p><p>d</p></section>\
         <section><div><p>e</p></div><p>f</p></section><p id=x>x</p>",
    );
    let reused = |v: &View| v.page.as_ref().map_or(0, |p| p.layout_cache.reused_boxes());
    for (step, (el, kept)) in [(6, 10), (2, 9)].into_iter().enumerate() {
        let before = reused(&v);
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[el];
            d.set_attribute(p, "class", "red");
        });
        v.pump(Instant::now());
        verify(&v, step);
        // The body fails its check and is split. First the 3 sections (with 1 div and 6
        // paragraphs) are reused whole, then all but the second section and its paragraph `c`.
        assert_eq!(reused(&v) - before, kept);
    }
}

/// List items (`lode_layout` box reuse keeps their boxes without the marker, which box
/// generation makes anew at the item's place) and floats in block formatting contexts: items
/// inserted, removed and moved (the later items are renumbered), counter styles, marker
/// positions and `::marker` styles changed, numbering attributes, and a float that moves, grows,
/// or escapes its container when the container stops being a block formatting context. Every
/// pass is checked against a layout from scratch.
#[test]
fn list_items_and_floats_in_block_formatting_contexts_follow_edits() {
    let mut v = loaded(
        "<style>.in{list-style-position:inside} .ur{list-style-type:upper-roman} \
         .sq{list-style:square} .none{list-style-type:none} .red::marker{color:red} \
         .bfc{display:flow-root} .clip{overflow:hidden} .f{float:left;width:40px;height:30px} \
         .wide{width:90px} li{margin:1px 0}</style>\
         <ol id=o><li>one <em>em</em></li><li>two</li><li>three</li><li>four</li></ol>\
         <ul class=in><li>a</li><li>b <em>em</em></li><li>c</li></ul>\
         <div id=b1 class=bfc><div class=f></div><p>beside the float</p></div><p>after one</p>\
         <div id=b2 class=clip><p>first</p><div class=f></div><p>beside</p></div>\
         <p>after two with enough words to wrap a couple of lines here</p>",
    );
    type Edit = fn(&mut super::DomEditor<'_>);
    let edits: [Edit; 16] = [
        |d| {
            let li = d.elements_by_tag("li")[0];
            d.detach(li);
        },
        |d| {
            let ol = d.elements_by_tag("ol")[0];
            let li = d.create_element("li");
            let t = d.create_text("new first");
            d.append_child(li, t);
            let first = d.children(ol)[0];
            assert!(d.insert_before(ol, li, Some(first)));
        },
        |d| {
            let li = d.elements_by_tag("li")[2];
            d.set_attribute(li, "class", "ur");
        },
        |d| {
            let li = d.elements_by_tag("li")[1];
            d.set_attribute(li, "class", "in");
        },
        |d| {
            let li = d.elements_by_tag("li")[3];
            d.set_attribute(li, "class", "red");
        },
        |d| {
            let ol = d.elements_by_tag("ol")[0];
            d.set_attribute(ol, "start", "9");
        },
        |d| {
            let ol = d.elements_by_tag("ol")[0];
            d.set_attribute(ol, "reversed", "");
        },
        |d| {
            let li = d.elements_by_tag("li")[1];
            d.set_attribute(li, "value", "40");
        },
        |d| {
            // An item moved from the ordered list to the unordered one.
            let li = d.elements_by_tag("li")[0];
            let ul = d.elements_by_tag("ul")[0];
            assert!(d.append_child(ul, li));
        },
        |d| {
            let ul = d.elements_by_tag("ul")[0];
            d.set_attribute(ul, "class", "sq");
        },
        |d| {
            let li = d.elements_by_tag("li")[2];
            d.set_attribute(li, "class", "none");
        },
        |d| {
            // The float grows.
            let f = d.elements_by_tag("div")[1];
            d.set_attribute(f, "class", "f wide");
        },
        |d| {
            // The float moves after the paragraph.
            let b2 = d.elements_by_tag("div")[2];
            let f = d.elements_by_tag("div")[3];
            assert!(d.append_child(b2, f));
        },
        |d| {
            // The first container stops being a block formatting context: its float reaches
            // the paragraph after it.
            let b1 = d.elements_by_tag("div")[0];
            d.remove_attribute(b1, "class");
        },
        |d| {
            let b2 = d.elements_by_tag("div")[2];
            d.remove_attribute(b2, "class");
        },
        |d| {
            let b1 = d.elements_by_tag("div")[0];
            d.set_attribute(b1, "class", "clip");
        },
    ];
    for (step, edit) in edits.into_iter().enumerate() {
        v.mutate(edit);
        v.pump(Instant::now());
        verify(&v, step);
        // A pass with nothing changed but a text far away, which reuses what is kept.
        v.mutate(|d| {
            let p = *d.elements_by_tag("p").last().unwrap();
            let t = d.children(p)[0];
            assert!(d.set_text(
                t,
                if step % 2 == 0 {
                    "after two"
                } else {
                    "after 2"
                }
            ));
        });
        v.pump(Instant::now());
        verify(&v, step);
    }
    assert!(v.page.as_ref().unwrap().layout_cache.reused_boxes() > 0);
}

/// Lists in containers reused whole (`lode_layout` container cache: a list item's outside marker
/// and inside marker text are keys of the entry): edits before and inside the lists renumber the
/// items of a later container without changing its boxes (one counter runs through every
/// section), change `start`, `value`, `::marker` content and the marker position, and every
/// pass is checked against a layout from scratch. A quiet pass after each edit reuses the
/// unchanged sections whole.
#[test]
fn lists_in_reused_containers_follow_renumbering_edits() {
    let mut html = String::from(
        "<style>body{counter-reset:list-item} .in{list-style-position:inside}\
         .lr{list-style-type:lower-roman} .m::marker{content:counter(list-item) \") \"}\
         .sq{list-style-type:square} div.l{margin:2px 0}</style>",
    );
    for s in 0..4 {
        let class = ["", "in", "lr", "m"][s];
        html.push_str(&format!("<section><h2>Part {s}</h2><div class=l>"));
        for i in 0..3 {
            html.push_str(&format!(
                "<li class=\"{class}\">Item {i} of part {s} with <em>emphasis</em></li>"
            ));
        }
        html.push_str("</div><ol>");
        for i in 0..2 {
            html.push_str(&format!("<li>Step {i} of part {s}</li>"));
        }
        html.push_str("</ol></section>");
    }
    html.push_str("<p>last</p>");
    let mut v = loaded(&html);
    type Edit = fn(&mut super::DomEditor<'_>);
    let edits: [Edit; 9] = [
        |d| {
            // An item in front: every item of a loose list after it is one more.
            let div = d.elements_by_tag("div")[0];
            let li = d.create_element("li");
            let t = d.create_text("new first");
            d.append_child(li, t);
            let first = d.children(div)[0];
            assert!(d.insert_before(div, li, Some(first)));
        },
        |d| {
            let li = d.elements_by_tag("li")[0];
            d.detach(li);
        },
        |d| {
            let li = d.elements_by_tag("li")[1];
            d.set_attribute(li, "value", "40");
        },
        |d| {
            let ol = d.elements_by_tag("ol")[0];
            d.set_attribute(ol, "start", "7");
        },
        |d| {
            let li = d.elements_by_tag("li")[2];
            d.set_attribute(li, "class", "in");
        },
        |d| {
            let li = d.elements_by_tag("li")[4];
            d.set_attribute(li, "class", "m");
        },
        |d| {
            let body = d.elements_by_tag("body")[0];
            d.set_attribute(body, "style", "counter-reset:list-item 20");
        },
        |d| {
            let li = d.elements_by_tag("li")[0];
            d.set_attribute(li, "class", "sq");
        },
        |d| {
            // A whole section moved to the end.
            let body = d.elements_by_tag("body")[0];
            let s = d.elements_by_tag("section")[0];
            assert!(d.append_child(body, s));
        },
    ];
    for (step, edit) in edits.into_iter().enumerate() {
        v.mutate(edit);
        v.pump(Instant::now());
        verify(&v, step);
        let before = reused_containers(&v);
        v.mutate(|d| {
            let p = *d.elements_by_tag("p").last().unwrap();
            let t = d.children(p)[0];
            // Another text each time: the page of an earlier step is kept as a whole.
            assert!(d.set_text(t, &format!("last {step}")));
        });
        v.pump(Instant::now());
        verify(&v, step);
        // The four sections, whole.
        assert!(
            reused_containers(&v) - before >= 4,
            "after edit {step}: {} containers reused",
            reused_containers(&v) - before
        );
    }
}

/// The handle of the element with id `id` in the page of `v`.
fn handle(v: &View, id: &str) -> crate::NodeHandle {
    let doc = &v.page.as_ref().unwrap().document;
    let n = doc
        .descendants(doc.root())
        .find(|&n| doc.element(n).and_then(|e| e.id()) == Some(id))
        .unwrap();
    crate::NodeHandle::of(n)
}

/// `overflow: auto` and `scroll` boxes reused whole by the `lode_layout` container cache while
/// the user and script scroll them: a view with the cache and one laid out from scratch on every
/// pass get the same input and edits (the content of a scrolled box shrinks, so its offset is
/// clamped; a box stops and starts scrolling; text changes inside and around), and after each
/// their layouts, scroll offsets, scrollbars and display lists (scrolled content, scrollbars)
/// are equal.
#[test]
fn scrolled_auto_and_scroll_containers_follow_edits() {
    let mut html = String::from(
        "<style>body{margin:0} .a{overflow:auto;height:40px} .s{overflow:scroll;height:30px}\
         .h{overflow:hidden;height:30px} p{margin:2px 0}</style>",
    );
    for s in 0..4 {
        html.push_str(&format!("<div id=a{s} class=a>"));
        for p in 0..4 {
            html.push_str(&format!(
                "<p>Paragraph {p} of box {s} with a few words.</p>"
            ));
        }
        html.push_str(&format!("</div><div id=s{s} class=s>"));
        for p in 0..3 {
            html.push_str(&format!("<p>Line {p} of the scrolling box {s}.</p>"));
        }
        html.push_str("</div>");
    }
    html.push_str("<p id=last>last</p>");
    let mut views = [loaded(&html), loaded(&html)];
    views[1].page.as_mut().unwrap().layout_cache = lode_layout::LayoutCache::new();
    let same = |views: &[View; 2], step: usize| {
        let [a, b] = views;
        // Each against a layout from scratch, painted with its scroll offsets.
        verify(a, step);
        verify(b, step);
        let (pa, pb) = (a.page.as_ref().unwrap(), b.page.as_ref().unwrap());
        assert!(pa.layout == pb.layout, "after edit {step}: layouts differ");
        assert_eq!(pa.offsets, pb.offsets, "after edit {step}");
        assert_eq!(
            format!("{:?}", a.scrollbars()),
            format!("{:?}", b.scrollbars()),
            "after edit {step}"
        );
        assert!(
            pa.display_list == pb.display_list,
            "after edit {step}: {}",
            super::first_debug_difference(&pa.display_list, &pb.display_list)
        );
    };
    for v in &mut views {
        v.pump(Instant::now());
        // The user scrolls the first `auto` box (at the top of the page) with the wheel, and
        // script scrolls the second `scroll` box.
        v.send_input(super::InputEvent::WheelAt {
            x: 20.0,
            y: 20.0,
            delta_x: 0.0,
            delta_y: 25.0,
        });
        let s1 = handle(v, "s1");
        assert!(v.set_scroll_offset_of(s1, 0.0, 12.0).is_some());
        v.pump(Instant::now());
    }
    let a0 = handle(&views[0], "a0");
    assert!(views[0].scroll_offset_of(a0).unwrap().1 > 0.0);
    same(&views, 0);
    type Edit = fn(&mut super::DomEditor<'_>);
    let edits: [Edit; 7] = [
        |d| {
            let p = d.element_by_id("last").unwrap();
            let t = d.children(p)[0];
            assert!(d.set_text(t, "last again"));
        },
        |d| {
            // A text edit in the scrolled `auto` box.
            let a = d.element_by_id("a0").unwrap();
            let p = d.children(a)[1];
            let t = d.children(p)[0];
            assert!(d.set_text(
                t,
                "a longer paragraph that wraps onto more lines than before"
            ));
        },
        |d| {
            // Its content shrinks: the offset is clamped.
            let a = d.element_by_id("a0").unwrap();
            for p in d.children(a).into_iter().skip(1) {
                d.detach(p);
            }
        },
        |d| {
            let s = d.element_by_id("s1").unwrap();
            d.set_attribute(s, "class", "h");
        },
        |d| {
            let s = d.element_by_id("s1").unwrap();
            d.set_attribute(s, "class", "a");
        },
        |d| {
            let s = d.element_by_id("s2").unwrap();
            d.remove_attribute(s, "class");
        },
        |d| {
            let p = d.element_by_id("last").unwrap();
            let t = d.children(p)[0];
            assert!(d.set_text(t, "last"));
        },
    ];
    for (step, edit) in edits.into_iter().enumerate() {
        for v in &mut views {
            v.mutate(edit);
            v.pump(Instant::now());
            // More wheel input after the edit.
            v.send_input(super::InputEvent::WheelAt {
                x: 20.0,
                y: 20.0,
                delta_x: 0.0,
                delta_y: if step % 2 == 0 { 7.0 } else { -4.0 },
            });
            v.pump(Instant::now());
        }
        same(&views, step + 1);
    }
    assert!(reused_containers(&views[0]) >= 6);
    assert_eq!(reused_containers(&views[1]), 0);
}

/// Containers with their own `::before` and `::after` (`lode_layout` box reuse keeps them with
/// the container and computes their text again; the container cache keys generated text by
/// value): sections numbered by their `::before`, notes with an `attr()` `::after`, edits that
/// renumber, change attributes, make the generated text blank or empty and move sections, every
/// pass checked against a layout from scratch, and a quiet pass after each reusing boxes.
#[test]
fn containers_with_their_own_pseudo_elements_follow_edits() {
    let mut html = String::from(
        "<style>body{counter-reset:sec}section{counter-increment:sec}\
         section::before{content:\"Part \" counter(sec)}\
         .box::before{content:attr(title)}.box::after{content:\" [\" attr(data-k) \"]\"}\
         .q::before{content:open-quote}.q::after{content:close-quote}</style>",
    );
    for s in 0..4 {
        html.push_str(&format!(
            "<section><h2>Section {s}</h2><div class=box title=T{s} data-k=k{s}>"
        ));
        for p in 0..2 {
            html.push_str(&format!("<p>Paragraph {p} of the box in section {s}.</p>"));
        }
        html.push_str(&format!(
            "</div><p>After the box of section {s}.</p></section>"
        ));
    }
    html.push_str("<p>last</p>");
    let mut v = loaded(&html);
    type Edit = fn(&mut super::DomEditor<'_>);
    let edits: [Edit; 9] = [
        |d| {
            let s = d.elements_by_tag("section")[0];
            d.detach(s);
        },
        |d| {
            let div = d.elements_by_tag("div")[1];
            d.set_attribute(div, "data-k", "a longer key");
        },
        |d| {
            let div = d.elements_by_tag("div")[0];
            d.set_attribute(div, "title", " ");
        },
        |d| {
            let div = d.elements_by_tag("div")[0];
            d.remove_attribute(div, "title");
        },
        |d| {
            let div = d.elements_by_tag("div")[0];
            d.set_attribute(div, "title", "Back");
        },
        |d| {
            let div = d.elements_by_tag("div")[2];
            d.set_attribute(div, "class", "box q");
        },
        |d| {
            let body = d.elements_by_tag("body")[0];
            let s = d.elements_by_tag("section")[0];
            assert!(d.append_child(body, s));
        },
        |d| {
            let body = d.elements_by_tag("body")[0];
            d.set_attribute(body, "style", "counter-reset:sec 10");
        },
        |d| {
            let div = d.elements_by_tag("div")[1];
            d.remove_attribute(div, "data-k");
        },
    ];
    for (step, edit) in edits.into_iter().enumerate() {
        v.mutate(edit);
        v.pump(Instant::now());
        verify(&v, step);
        let before = v.page.as_ref().unwrap().layout_cache.reused_boxes();
        v.mutate(|d| {
            let p = *d.elements_by_tag("p").last().unwrap();
            let t = d.children(p)[0];
            assert!(d.set_text(t, if step % 2 == 0 { "last again" } else { "last" }));
        });
        v.pump(Instant::now());
        verify(&v, step);
        let kept = v.page.as_ref().unwrap().layout_cache.reused_boxes() - before;
        assert!(kept >= 12, "after edit {step}: {kept} boxes reused");
    }
}

/// Generated text that reads counters, quotes and attributes (`lode_layout` box reuse keeps
/// such boxes and computes the text again at the box's place): headings numbered with
/// `counter()` and `counters()`, quotes in paragraphs and in `q` elements, `attr()` text. The
/// edits renumber, requote and change attributes before and inside kept blocks; every pass is
/// checked against a layout from scratch, and kept boxes are reused.
#[test]
fn generated_counters_quotes_and_attributes_follow_edits() {
    let mut v = loaded(
        "<style>body{counter-reset:h} section{counter-reset:s} h2{counter-increment:h} \
         h2::before{content:counter(h) \". \"} h3{counter-increment:s} \
         h3::before{content:counters(h, \"-\") \".\" counter(s, lower-alpha) \" \"} \
         .say::before{content:open-quote} .say::after{content:close-quote} \
         .open::before{content:open-quote} \
         q.t::after{content:\" (\" attr(title) \")\"} .note::after{content:\" [\" attr(data-n) \"]\"}\
         </style>\
         <section><h2>One</h2><h3>Alpha</h3><p class=say>said <q>inner</q></p>\
         <h3>Beta</h3><p class=note data-n=1>a note</p></section>\
         <section><h2>Two</h2><h3>Gamma</h3><p class=open>left open</p>\
         <p class=say>quoted <q class=t title=x>with title</q></p><p>plain</p></section>\
         <p id=last>after</p>",
    );
    type Edit = fn(&mut super::DomEditor<'_>);
    let edits: [Edit; 10] = [
        |d| {
            // A heading removed: the later headings are renumbered.
            let h2 = d.elements_by_tag("h2")[0];
            d.detach(h2);
        },
        |d| {
            let section = d.elements_by_tag("section")[0];
            let h2 = d.create_element("h2");
            let t = d.create_text("New");
            d.append_child(h2, t);
            let first = d.children(section)[0];
            assert!(d.insert_before(section, h2, Some(first)));
        },
        |d| {
            // A subheading inserted in front of the others.
            let section = d.elements_by_tag("section")[1];
            let h3 = d.create_element("h3");
            let t = d.create_text("Pre");
            d.append_child(h3, t);
            let first = d.children(section)[1];
            assert!(d.insert_before(section, h3, Some(first)));
        },
        |d| {
            let q = d.elements_by_tag("q")[1];
            d.set_attribute(q, "title", "a longer title");
        },
        |d| {
            let p = d.elements_by_tag("p")[1];
            d.set_attribute(p, "data-n", "22");
        },
        |d| {
            // A quote left open before the quoted paragraphs: they nest one deeper.
            let p = d.elements_by_tag("p")[0];
            d.set_attribute(p, "class", "open");
        },
        |d| {
            // A quoted paragraph moved into the other section.
            let p = d.elements_by_tag("p")[3];
            let section = d.elements_by_tag("section")[0];
            assert!(d.append_child(section, p));
        },
        |d| {
            let p = d.elements_by_tag("p")[2];
            d.remove_attribute(p, "class");
        },
        |d| {
            let q = d.elements_by_tag("q")[1];
            d.remove_attribute(q, "title");
        },
        |d| {
            let section = d.elements_by_tag("section")[1];
            d.set_attribute(section, "style", "counter-reset:s 4");
        },
    ];
    let reused = |v: &View| v.page.as_ref().map_or(0, |p| p.layout_cache.reused_boxes());
    for (step, edit) in edits.into_iter().enumerate() {
        v.mutate(edit);
        v.pump(Instant::now());
        verify(&v, step);
        // A pass with nothing changed but a text far away, which reuses what is kept: the
        // headings, quoted paragraphs and notes among them.
        let before = reused(&v);
        v.mutate(|d| {
            let p = *d.elements_by_tag("p").last().unwrap();
            let t = d.children(p)[0];
            assert!(d.set_text(t, if step % 2 == 0 { "after 1" } else { "after 2" }));
        });
        v.pump(Instant::now());
        verify(&v, step);
        assert!(reused(&v) - before >= 8, "step {step}");
    }
}

/// Headings numbered by the counter properties of their own `::before` (`lode_layout` box reuse
/// applies them again, with the text, at the box's place): sections and subheadings, a
/// `counter-set` and a `counter-reset` on pseudo-elements. The edits renumber (headings removed,
/// inserted and moved, a section moved, classes that set or reset counters); every pass is
/// checked against a layout from scratch, and a pass after each reuses kept boxes.
#[test]
fn headings_numbered_by_their_pseudo_elements_follow_edits() {
    let mut v = loaded(
        "<style>body{counter-reset:h} section{counter-reset:s} \
         h2::before{counter-increment:h;content:counter(h) \". \"} \
         h3::before{counter-increment:s;content:counter(h) \".\" counter(s) \" \"} \
         .set::after{counter-set:h 20;content:\" #\" counter(h)} \
         .r::before{counter-reset:x 4;counter-increment:x;content:counter(x) \") \"} \
         .r::after{content:\" \" counters(x, \"-\")}</style>\
         <section><h2>One</h2><h3>Alpha</h3><p>a</p><h3>Beta <em>b</em></h3><p>b</p></section>\
         <section><h2>Two</h2><h3>Gamma</h3><p>c</p><p>d</p></section>\
         <section><h2>Three</h2><p>e</p></section><p id=last>after</p>",
    );
    type Edit = fn(&mut super::DomEditor<'_>);
    let edits: [Edit; 9] = [
        |d| {
            let h2 = d.elements_by_tag("h2")[0];
            d.detach(h2);
        },
        |d| {
            let section = d.elements_by_tag("section")[1];
            let h3 = d.create_element("h3");
            let t = d.create_text("Pre");
            d.append_child(h3, t);
            let first = d.children(section)[1];
            assert!(d.insert_before(section, h3, Some(first)));
        },
        |d| {
            let h2 = d.elements_by_tag("h2")[0];
            d.set_attribute(h2, "class", "set");
        },
        |d| {
            let p = d.elements_by_tag("p")[1];
            d.set_attribute(p, "class", "r");
        },
        |d| {
            // The first section moved to the end: every heading is renumbered.
            let section = d.elements_by_tag("section")[0];
            let body = d.elements_by_tag("body")[0];
            let last = *d.elements_by_tag("p").last().unwrap();
            assert!(d.insert_before(body, section, Some(last)));
        },
        |d| {
            let section = d.elements_by_tag("section")[0];
            let h2 = d.create_element("h2");
            let t = d.create_text("Zero");
            d.append_child(h2, t);
            let first = d.children(section)[0];
            assert!(d.insert_before(section, h2, Some(first)));
        },
        |d| {
            let h2 = d.elements_by_tag("h2")[1];
            d.remove_attribute(h2, "class");
        },
        |d| {
            let h3 = d.elements_by_tag("h3")[0];
            d.set_attribute(h3, "class", "r");
        },
        |d| {
            let section = d.elements_by_tag("section")[1];
            d.set_attribute(section, "style", "counter-reset:s 7");
        },
    ];
    let reused = |v: &View| v.page.as_ref().map_or(0, |p| p.layout_cache.reused_boxes());
    for (step, edit) in edits.into_iter().enumerate() {
        v.mutate(edit);
        v.pump(Instant::now());
        verify(&v, step);
        let before = reused(&v);
        v.mutate(|d| {
            let p = *d.elements_by_tag("p").last().unwrap();
            let t = d.children(p)[0];
            assert!(d.set_text(t, if step % 2 == 0 { "after 1" } else { "after 2" }));
        });
        v.pump(Instant::now());
        verify(&v, step);
        assert!(reused(&v) - before >= 8, "step {step}");
    }
}

/// A `flow-root` container with floats (an empty one with a background color, and one of text)
/// is reused whole by the layout cache when an edit after it leaves it in place; a float that
/// changes is laid out again. Each pass equals a layout from scratch. (A box whose style has the
/// `none` image layer of the `background` shorthand is not taken into the cache, float or not.)
#[test]
fn flow_root_containers_with_floats_are_reused_whole() {
    let mut v = loaded(
        "<style>.bfc{display:flow-root} .f{float:left;width:40px;height:30px;\
         margin:0 8px 4px 0;background-color:#ddd} .g{float:right} .w{width:60px}</style>\
         <div class=bfc><div class=f></div><p>beside the float with enough words to wrap \
         around it</p><span class=g>right</span><p>another paragraph</p></div><p>x</p>",
    );
    let mut hits = Vec::new();
    for step in 0..4 {
        let before = reused_containers(&v);
        v.mutate(|d| {
            if step == 2
                && let Some(&f) = d.elements_by_tag("div").get(1)
            {
                d.set_attribute(f, "class", "f w");
            }
            let p = *d.elements_by_tag("p").last().unwrap();
            let t = d.children(p)[0];
            assert!(d.set_text(t, if step % 2 == 0 { "y" } else { "x" }));
        });
        v.pump(Instant::now());
        verify(&v, step);
        hits.push(reused_containers(&v) - before);
    }
    assert!(hits[0] >= 1 && hits[1] >= 1 && hits[3] >= 1, "{hits:?}");
    assert_eq!(hits[2], 0);
}

/// Kept boxes of whole containers (`lode_layout` box reuse): edits inside a kept subtree and
/// around it that change what its boxes would be, mostly without changing the styles of the
/// elements on the way (pseudo-elements, `::first-letter`, counters and list numbers read after
/// the subtree, quotes, run-ins, white space between blocks, `display` changes, moves), each
/// followed by a pass of its own and by an unrelated edit that lets the next pass reuse what is
/// kept, both checked against a layout from scratch.
#[test]
fn kept_container_boxes_follow_edits_inside_and_around_them() {
    for first_line in ["", ".fn::first-line{color:blue}"] {
        let mut v = loaded(&format!(
            "<style>.b::before{{content:'B'}} .a::after{{content:'A'}} \
             .fl::first-letter{{color:red}} .c{{counter-increment:n}} \
             .show::before{{content:counter(n) ' ' counter(list-item)}} \
             .q::before{{content:open-quote}} .ri{{display:run-in}} .li{{display:list-item}} \
             .red{{color:red}} .abs{{position:absolute}} .contents{{display:contents}} \
             .cell{{display:table-cell}} .pre{{white-space:pre}} .none{{display:none}} \
             .flex{{display:flex}} {first_line}</style>\
             <main><div id=outer><section id=s1><h2>T</h2> <p>one</p>\n<p>two</p></section>\
             <section id=s2><p class=c>three</p><div id=inner><p>four</p> <p>five</p></div>\
             </section></div><p class=show>end</p>\
             <ol><li>x</li><div id=lis><li style=display:block value=7>y</li></div><li>z</li></ol>\
             <div id=far><p>far</p><p class=show>count</p></div></main>"
        ));
        let reused = |v: &View| v.page.as_ref().map_or(0, |p| p.layout_cache.reused_boxes());
        let before = reused(&v);
        for (step, edit) in kept_container_edits().iter().enumerate() {
            v.mutate(|d| edit(d));
            v.pump(Instant::now());
            verify(&v, 2 * step);
            v.mutate(|d| {
                let far = d.element_by_id("far").unwrap();
                let p = d.children(far)[0];
                let t = d.children(p)[0];
                assert!(d.set_text(t, ["far away", "far"][step % 2]));
            });
            v.pump(Instant::now());
            verify(&v, 2 * step + 1);
        }
        assert!(reused(&v) > before);
    }
}

/// The edits of [`kept_container_boxes_follow_edits_inside_and_around_them`].
fn kept_container_edits() -> Vec<Edit> {
    fn class(id: &'static str, child: Option<usize>, class: &'static str) -> Edit {
        Box::new(move |d| {
            let mut el = d.element_by_id(id).unwrap();
            if let Some(i) = child {
                el = d
                    .children(el)
                    .into_iter()
                    .filter(|&c| !d.children(c).is_empty())
                    .nth(i)
                    .unwrap();
            }
            d.set_attribute(el, "class", class);
        })
    }
    /// Sets the text of the `i`-th child node of `id`.
    fn text(id: &'static str, i: usize, text: &'static str) -> Edit {
        Box::new(move |d| {
            let el = d.element_by_id(id).unwrap();
            let t = d.children(el)[i];
            assert!(d.set_text(t, text));
        })
    }
    let mut edits = Vec::new();
    for (id, child) in [
        ("s1", Some(1)),
        ("inner", None),
        ("inner", Some(0)),
        ("s2", None),
        ("outer", None),
    ] {
        for c in [
            "b", "a", "fl", "q", "c", "red", "abs", "contents", "cell", "pre", "none", "ri", "li",
            "flex", "fn",
        ] {
            edits.push(class(id, child, c));
            edits.push(class(id, child, ""));
        }
    }
    edits.extend([
        // White space between blocks that becomes text, and back.
        text("s1", 1, "x"),
        text("s1", 1, " "),
        text("inner", 1, "\n"),
        text("inner", 1, "y"),
        text("inner", 1, " "),
        Box::new(|d| {
            let inner = d.element_by_id("inner").unwrap();
            let first = d.children(inner)[0];
            let t = d.create_text("  ");
            assert!(d.insert_before(inner, t, Some(first)));
        }),
        Box::new(|d| {
            let inner = d.element_by_id("inner").unwrap();
            let t = d.create_text("z");
            assert!(d.append_child(inner, t));
        }),
        Box::new(|d| {
            let inner = d.element_by_id("inner").unwrap();
            let last = *d.children(inner).last().unwrap();
            d.detach(last);
        }),
        // An element that generates no box, then one that does.
        Box::new(|d| {
            let inner = d.element_by_id("inner").unwrap();
            let p = d.create_element("p");
            d.set_attribute(p, "class", "none");
            let t = d.create_text("hidden");
            assert!(d.append_child(p, t));
            assert!(d.append_child(inner, p));
        }),
        class("inner", Some(2), ""),
        // Two empty blocks with equal styles, then swapped.
        Box::new(|d| {
            let inner = d.element_by_id("inner").unwrap();
            for _ in 0..2 {
                let e = d.create_element("div");
                assert!(d.append_child(inner, e));
            }
        }),
        Box::new(|d| {
            let inner = d.element_by_id("inner").unwrap();
            let kids = d.children(inner);
            let [.., a, b] = kids[..] else { unreachable!() };
            assert!(d.insert_before(inner, b, Some(a)));
        }),
        // Moves of a container and of a block between containers.
        Box::new(|d| {
            let inner = d.element_by_id("inner").unwrap();
            let s1 = d.element_by_id("s1").unwrap();
            assert!(d.append_child(s1, inner));
        }),
        Box::new(|d| {
            let s1 = d.element_by_id("s1").unwrap();
            let s2 = d.element_by_id("s2").unwrap();
            let h2 = d.elements_by_tag("h2")[0];
            assert!(d.append_child(s2, h2));
            let outer = d.element_by_id("outer").unwrap();
            assert!(d.insert_before(outer, s2, Some(s1)));
        }),
        // A counter change inside a container, read after it.
        Box::new(|d| {
            let p = d.elements_by_tag("p")[1];
            d.set_attribute(p, "class", "c");
        }),
        // List numbers read after a container holding an `li`.
        Box::new(|d| {
            let li = d.elements_by_tag("li")[1];
            d.set_attribute(li, "value", "3");
        }),
        Box::new(|d| {
            let lis = d.element_by_id("lis").unwrap();
            let li = d.create_element("li");
            d.set_attribute(li, "style", "display:block");
            let t = d.create_text("w");
            assert!(d.append_child(li, t));
            assert!(d.append_child(lis, li));
        }),
        // A restyle through an attribute.
        Box::new(|d| {
            let p = d.elements_by_tag("p")[2];
            d.set_attribute(p, "style", "margin:3px");
        }),
        // A run-in before a kept container.
        Box::new(|d| {
            let outer = d.element_by_id("outer").unwrap();
            let s = d.create_element("span");
            d.set_attribute(s, "class", "ri");
            let t = d.create_text("run");
            assert!(d.append_child(s, t));
            let first = d.children(outer)[0];
            assert!(d.insert_before(outer, s, Some(first)));
        }),
        Box::new(|d| {
            let s = d.elements_by_tag("span")[0];
            d.detach(s);
        }),
    ]);
    edits
}

/// Kept containers whose generation changes without a new style allocation: white space
/// inserted between the blocks of a container that preserves it (an anonymous block), and a
/// `details` element closed inside a kept subtree.
#[test]
fn kept_containers_follow_new_white_space_and_closed_details() {
    let mut v = loaded(
        "<style>summary{display:block}</style>\
         <main><div id=pre style=white-space:pre><p>a</p><p>b</p></div>\
         <section><details open><summary>s</summary><p>x</p></details><p>y</p></section>\
         <p id=far>far</p></main>",
    );
    let touch = |v: &mut View, step: usize| {
        v.mutate(|d| {
            let far = d.element_by_id("far").unwrap();
            let t = d.children(far)[0];
            assert!(d.set_text(t, ["far away", "far"][step % 2]));
        });
        v.pump(Instant::now());
        verify(v, step);
    };
    touch(&mut v, 0);
    let edits: Vec<Edit> = vec![
        Box::new(|d| {
            let pre = d.element_by_id("pre").unwrap();
            let second = d.children(pre)[1];
            let t = d.create_text(" ");
            assert!(d.insert_before(pre, t, Some(second)));
        }),
        Box::new(|d| {
            let details = d.elements_by_tag("details")[0];
            assert!(d.remove_attribute(details, "open"));
        }),
        Box::new(|d| {
            let details = d.elements_by_tag("details")[0];
            d.set_attribute(details, "open", "");
        }),
    ];
    for (step, edit) in edits.iter().enumerate() {
        v.mutate(|d| edit(d));
        v.pump(Instant::now());
        verify(&v, 10 + step);
        touch(&mut v, 20 + step);
    }
}

/// A kept container moved to where its blocks are nested too deep for box generation
/// ([`lode_layout::MAX_DEPTH`]) is not reused whole.
#[test]
fn a_kept_container_moved_too_deep_is_cut_off() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            for n in 248..=254 {
                let mut v = loaded(
                    "<div id=deep></div><section id=mv><div><p>a</p><p>b</p></div>\
                     <p>c</p></section>",
                );
                v.mutate(|d| {
                    let mut at = d.element_by_id("deep").unwrap();
                    for _ in 0..n {
                        let div = d.create_element("div");
                        assert!(d.append_child(at, div));
                        at = div;
                    }
                });
                v.pump(Instant::now());
                verify(&v, n);
                v.mutate(|d| {
                    // `#deep`, then the `n` nested ones: the last of those is the deepest.
                    let deep = d.elements_by_tag("div")[n];
                    let mv = d.element_by_id("mv").unwrap();
                    assert!(d.append_child(deep, mv));
                });
                v.pump(Instant::now());
                verify(&v, n);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

/// Paragraphs with inline elements (links, emphasis, code with a background, an empty span) are
/// reused whole while nothing they generate from changes.
#[test]
fn blocks_with_inline_elements_are_reused_whole() {
    let mut v = loaded(
        "<style>code{background:#eee}.red{color:red}</style>\
         <section><p>a <a href=#x><em>link</em></a> and <code><i>f()</i></code>.</p>\
         <p>b <span></span><strong>c</strong></p></section><p id=far>far</p>",
    );
    let reused = |v: &View| v.page.as_ref().map_or(0, |p| p.layout_cache.reused_boxes());
    for step in 0..2 {
        let before = reused(&v);
        v.mutate(|d| {
            let far = d.element_by_id("far").unwrap();
            let t = d.children(far)[0];
            assert!(d.set_text(t, ["far away", "far"][step]));
        });
        v.pump(Instant::now());
        verify(&v, step);
        // The section and its paragraphs.
        assert_eq!(reused(&v) - before, 3);
    }
    // A new style for the `em`: the first paragraph and what is around it are generated again, the
    // second paragraph and `#far` are reused.
    let before = reused(&v);
    v.mutate(|d| {
        let em = d.elements_by_tag("em")[0];
        d.set_attribute(em, "class", "red");
    });
    v.pump(Instant::now());
    verify(&v, 2);
    assert_eq!(reused(&v) - before, 2);
}

/// Containers of article text with inline boxes (`lode_layout` block cache): a link with its
/// underline, emphasis, strong text and `code` with a background, laid out in place and reused
/// with their sections while an edit elsewhere keeps or changes the height of one paragraph, or
/// removes and puts it back. Each pass is compared with a full layout.
#[test]
fn containers_with_inline_boxes_are_reused_whole() {
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px}code{background:#eee;padding:0 2px}\
         a{color:#06c}</style>",
    );
    for s in 0..4 {
        html.push_str(&format!("<section><h2>Section <em>{s}</em></h2>"));
        for p in 0..3 {
            html.push_str(&format!(
                "<p>Paragraph {p} of section {s} with <a href=\"#s{s}\">a link</a>, some \
                 <em>emphasis</em>, <strong>strong words</strong> and <code>code()</code> \
                 to wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    let mut v = loaded(&html);
    verify(&v, 0);
    let long = "a much longer replacement text that wraps onto several lines at this width";
    let mut reused = Vec::new();
    let longer = "another much longer replacement text that wraps onto several lines here";
    // Another text every time: a layout seen before is reused as one.
    for (step, text) in ["one", "two", long, "six", longer, "ten"]
        .into_iter()
        .enumerate()
    {
        let before = reused_containers(&v);
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[4];
            assert!(d.set_text(d.children(p)[0], text));
        });
        v.pump(Instant::now());
        verify(&v, step);
        reused.push(reused_containers(&v) - before);
    }
    for step in 0..4 {
        let before = reused_containers(&v);
        v.mutate(|d| {
            let section = d.elements_by_tag("section")[1];
            let p = d.elements_by_tag("p")[4];
            if step % 2 == 0 {
                d.detach(p);
            } else {
                assert!(d.append_child(section, p));
            }
        });
        v.pump(Instant::now());
        verify(&v, 6 + step);
        reused.push(reused_containers(&v) - before);
    }
    // The later sections move when the paragraph first grows. Their
    // local layout is reusable immediately, even at a new position.
    // Three whole sections plus the unchanged heading and two sibling paragraphs, or a kept
    // version of all of section 1 from two edits ago.
    assert!(reused[..6].iter().all(|&n| n >= 4), "{reused:?}");
    assert!(reused[9] >= 2, "{reused:?}");
}

/// Containers whose paragraphs hold line breaks, images of a known size and `inline-block`s
/// (`lode_layout` block cache): reused with their sections while an edit elsewhere keeps or
/// changes the height of one paragraph, and laid out again after edits of their atomic inlines
/// and breaks (an image's size, an `inline-block`'s style and text, a moved break), then reused.
/// Each pass is compared with a full layout, layout and display list.
#[test]
fn containers_with_breaks_and_atomic_inlines_are_reused_whole() {
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px}.tag{display:inline-block;padding:0 4px;\
         border:1px solid #ccc}.wide{padding:0 9px}</style>",
    );
    for s in 0..4 {
        html.push_str(&format!("<section><h2>Section {s}</h2>"));
        for p in 0..3 {
            html.push_str(&format!(
                "<p>Paragraph {p} of section {s}<br>with <img width=16 height=16> an icon and \
                 <span class=tag>a tag<br>{p}</span> to wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    let mut v = loaded(&html);
    verify(&v, 0);
    // The first text of the fifth paragraph (section 1), and the reused containers per pass.
    let mut reused = Vec::new();
    let long = "a much longer replacement text that wraps onto several lines at this width";
    let longer = "another much longer replacement text that wraps onto several lines here";
    // Another text every time: a layout seen before is reused as one.
    for (step, text) in ["one", "two", long, "six", longer, "ten"]
        .into_iter()
        .enumerate()
    {
        let before = reused_containers(&v);
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[4];
            assert!(d.set_text(d.children(p)[0], text));
        });
        v.pump(Instant::now());
        verify(&v, step);
        reused.push(reused_containers(&v) - before);
    }
    // Three whole sections and the untouched mixed paragraphs in section 1, or a kept version of
    // all of section 1 from two edits ago.
    assert!(reused.iter().all(|&n| n >= 4), "{reused:?}");
    // Edits inside section 2 (its third paragraph): each is laid out again with its section, then
    // the section is reused when the first paragraph's text changes again.
    for step in 0..7 {
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[8];
            let img = d.elements_by_tag("img")[8];
            let tag = d.elements_by_tag("span")[8];
            match step {
                0 => _ = d.set_attribute(img, "width", "40"),
                1 => _ = d.set_attribute(img, "height", "30"),
                2 => _ = d.set_attribute(tag, "class", "tag wide"),
                3 => assert!(d.set_text(d.children(tag)[0], "another tag")),
                4 => {
                    // The paragraph's break moves after the image.
                    let br = d.elements_by_tag("br")[16];
                    let kids = d.children(p);
                    assert!(d.insert_before(p, br, Some(kids[4])));
                }
                5 => {
                    // The break inside the tag goes.
                    let br = d.elements_by_tag("br")[17];
                    d.detach(br);
                }
                _ => {
                    let br = d.create_element("br");
                    assert!(d.insert_before(p, br, Some(img)));
                }
            }
        });
        v.pump(Instant::now());
        verify(&v, 10 + 2 * step);
        let before = reused_containers(&v);
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[4];
            assert!(d.set_text(d.children(p)[0], ["one", "two"][step % 2]));
        });
        v.pump(Instant::now());
        verify(&v, 11 + 2 * step);
        // Section 1's paragraph keeps its height: the other three sections are reused, the edited
        // one with its new atomic inlines and breaks.
        assert!(reused_containers(&v) - before >= 3, "edit {step}");
    }
}

/// Containers with anonymous block children (`lode_layout` block cache): text next to block
/// siblings and an inline element split around a block, reused with their sections while an
/// edit elsewhere keeps the height of one paragraph, and laid out again after edits of the loose
/// text and inside the split element. Each pass is compared with a full layout.
#[test]
fn containers_with_anonymous_blocks_are_reused_whole() {
    let mut html = String::from("<style>section{margin:8px;padding:4px}</style>");
    for s in 0..4 {
        html.push_str(&format!(
            "<section>Loose text of section {s}<p>Paragraph of section {s}.</p>more loose \
             text<div>Before <em>a split <p>block {s}</p> element</em> after.</div></section>"
        ));
    }
    let mut v = loaded(&html);
    verify(&v, 0);
    let mut reused = Vec::new();
    for step in 0..8 {
        let before = reused_containers(&v);
        v.mutate(|d| match step {
            // The first paragraph's text, keeping its height.
            0 | 2 | 4 | 6 => {
                let p = d.elements_by_tag("p")[0];
                assert!(d.set_text(d.children(p)[0], ["one", "two"][step / 2 % 2]));
            }
            // Loose text of section 1.
            1 => {
                let section = d.elements_by_tag("section")[1];
                assert!(d.set_text(d.children(section)[0], "Other loose text"));
            }
            // Text inside the split element of section 2.
            3 => {
                let p = d.elements_by_tag("p")[5];
                assert!(d.set_text(d.children(p)[0], "another block"));
            }
            // The split element of section 3 gets a class.
            _ => {
                let em = d.elements_by_tag("em")[3];
                d.set_attribute(em, "class", ["x", "y"][step % 3 % 2]);
            }
        });
        v.pump(Instant::now());
        verify(&v, step);
        reused.push(reused_containers(&v) - before);
    }
    // On each text edit of the first paragraph, the three other sections are reused, and the
    // `div` of the edited section (a container of its own, with the split `em`).
    assert_eq!(reused[2], 4, "{reused:?}");
    assert_eq!(reused[4], 4, "{reused:?}");
}

/// Kept boxes of blocks with inline elements: edits of the inline elements and around them that
/// change what the block generates, mostly without a new style allocation for the elements whose
/// text items would still match (pseudo-elements, counters and list numbers read after the
/// block, quotes, opacity and inline boxes of elements without text of their own, `display`,
/// `position`, bidi, `dir`, `white-space` and text-transform changes, `<br>`, replaced elements
/// and form controls, ruby, an empty element that gets content, moves), each followed by a pass
/// of its own and by an unrelated edit that lets the next pass reuse what is kept, both checked
/// against a layout from scratch (and, in builds with debug assertions, every reused box against
/// the box generated again).
#[test]
fn kept_inline_blocks_follow_edits_inside_and_around_them() {
    for first_line in ["", ".fn::first-line{color:blue}"] {
        let mut v = loaded(&format!(
            "<style>.b::before{{content:'B'}} .a::after{{content:'A'}} \
             .q::before{{content:open-quote}} .fl::first-letter{{color:red}} \
             .c{{counter-increment:n}} .show::before{{content:counter(n) ' ' counter(list-item)}} \
             .op{{opacity:.5}} .bg{{background:#eee}} .pad{{padding:0 2px}} \
             .ib{{display:inline-block}} .blk{{display:block}} .none{{display:none}} \
             .contents{{display:contents}} .rel{{position:relative}} .iso{{unicode-bidi:isolate}} \
             .up{{text-transform:uppercase}} .pre{{white-space:pre}} .red{{color:red}} \
             .big{{font-size:30px}} .abs{{position:absolute}} .flt{{float:left}} \
             .va{{vertical-align:super}} .ri{{display:run-in}} code{{background:#eee}} \
             main{{counter-reset:n list-item}} {first_line}</style>\
             <main><section id=s><p id=p1>one <a href=#x id=a1><em id=e1><b>link</b></em></a> \
             and <code id=c1><i>code()</i></code> end</p>\
             <p id=p2>two <span id=s2></span> <strong id=st>strong</strong></p>\
             <div id=p3>three <li value=5 style=display:inline>five</li></div></section>\
             <p class=show>end</p><div id=far><p>far</p></div></main>"
        ));
        let reused = |v: &View| v.page.as_ref().map_or(0, |p| p.layout_cache.reused_boxes());
        let before = reused(&v);
        for (step, edit) in kept_inline_edits().iter().enumerate() {
            v.mutate(|d| edit(d));
            v.pump(Instant::now());
            verify(&v, 2 * step);
            v.mutate(|d| {
                let far = d.element_by_id("far").unwrap();
                let p = d.children(far)[0];
                let t = d.children(p)[0];
                assert!(d.set_text(t, ["far away", "far"][step % 2]));
            });
            v.pump(Instant::now());
            verify(&v, 2 * step + 1);
        }
        assert!(reused(&v) > before);
    }
}

/// The edits of [`kept_inline_blocks_follow_edits_inside_and_around_them`].
fn kept_inline_edits() -> Vec<Edit> {
    fn class(id: &'static str, class: &'static str) -> Edit {
        Box::new(move |d| {
            let el = d.element_by_id(id).unwrap();
            d.set_attribute(el, "class", class);
        })
    }
    fn attr(id: &'static str, name: &'static str, value: Option<&'static str>) -> Edit {
        Box::new(move |d| {
            let el = d.element_by_id(id).unwrap();
            match value {
                Some(v) => assert!(d.set_attribute(el, name, v)),
                None => assert!(d.remove_attribute(el, name)),
            }
        })
    }
    /// Inserts an element `tag` (with the text `text` when given) as the first child of `id`.
    /// Replaced elements and form controls get `display: inline` (which they treat as atomic) and
    /// nothing that would give an inline element a box of its own.
    fn insert(id: &'static str, tag: &'static str, text: Option<&'static str>) -> Edit {
        Box::new(move |d| {
            let at = d.element_by_id(id).unwrap();
            let el = d.create_element(tag);
            if matches!(tag, "img" | "input" | "button") {
                let style = "display:inline;border:0;padding:0;margin:0;background:none;\
                             outline:none;vertical-align:baseline;font-size:inherit;\
                             line-height:inherit";
                assert!(d.set_attribute(el, "style", style));
            }
            if let Some(t) = text {
                let t = d.create_text(t);
                assert!(d.append_child(el, t));
            }
            let first = d.children(at).first().copied();
            assert!(d.insert_before(at, el, first));
        })
    }
    /// Removes the first child of `id`.
    fn remove_first(id: &'static str) -> Edit {
        Box::new(move |d| {
            let at = d.element_by_id(id).unwrap();
            let first = d.children(at)[0];
            d.detach(first);
        })
    }
    let mut edits = Vec::new();
    for id in ["e1", "a1", "c1", "s2", "st", "p1", "s"] {
        for c in [
            "b", "a", "q", "c", "op", "bg", "pad", "ib", "blk", "none", "contents", "rel", "iso",
            "up", "pre", "red", "big", "abs", "flt", "va", "ri", "fl", "fn",
        ] {
            edits.push(class(id, c));
            edits.push(class(id, ""));
        }
    }
    edits.extend([
        attr("e1", "dir", Some("rtl")),
        attr("e1", "dir", None),
        attr("p1", "dir", Some("rtl")),
        attr("p1", "dir", None),
        attr("e1", "lang", Some("tr")),
        attr("e1", "lang", None),
        attr("a1", "href", Some("#y")),
        attr("a1", "href", None),
        attr("c1", "style", Some("background:none")),
        attr("c1", "style", None),
        insert("e1", "br", None),
        remove_first("e1"),
        insert("a1", "img", None),
        remove_first("a1"),
        insert("e1", "input", None),
        remove_first("e1"),
        insert("e1", "button", Some("go")),
        remove_first("e1"),
        insert("s2", "ruby", Some("base")),
        remove_first("s2"),
        insert("s2", "wbr", None),
        remove_first("s2"),
        // The empty span gets content (and its line box no strut of its own), then loses it.
        Box::new(|d| {
            let s2 = d.element_by_id("s2").unwrap();
            let t = d.create_text("filled");
            assert!(d.append_child(s2, t));
        }),
        remove_first("s2"),
        // A text edit inside nested inline elements, then a move of an inline element.
        Box::new(|d| {
            let b = d.elements_by_tag("b")[0];
            let t = d.children(b)[0];
            assert!(d.set_text(t, "a much longer link text that wraps"));
        }),
        Box::new(|d| {
            let e1 = d.element_by_id("e1").unwrap();
            let p2 = d.element_by_id("p2").unwrap();
            assert!(d.append_child(p2, e1));
        }),
        Box::new(|d| {
            let e1 = d.element_by_id("e1").unwrap();
            let a1 = d.element_by_id("a1").unwrap();
            assert!(d.append_child(a1, e1));
        }),
    ]);
    edits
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
/// Containers and other subtrees reused as a whole by the layout cache of `v`'s page.
fn reused_containers(v: &View) -> u64 {
    v.page.as_ref().map_or(0, |p| {
        p.layout_cache.reused_containers() + p.layout_cache.reused_subtrees()
    })
}

/// Runs `steps` random edits on a nested page, checking each; returns the text blocks reused, the
/// blocks laid out and the containers reused as a whole.
fn nested_edits(seed: u64, steps: usize) -> (u64, u64, u64) {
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
    let (mut reused, mut laid_out, mut containers) = (0, 0, 0);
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
        let containers_before = reused_containers(&v);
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
        containers += reused_containers(&v).saturating_sub(containers_before);
    }
    (reused, laid_out, containers)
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
    // Not the same text again: that layout is kept whole.
    let longer = format!("{long} or more");
    for text in [long, "short", &longer] {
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
        let (reused, laid_out, containers) = nested_edits(seed, 120);
        // The harness must exercise reuse, or it proves nothing.
        assert!(reused > 500, "seed {seed}: only {reused} reused blocks");
        assert!(laid_out > 0);
        assert!(
            containers > 20,
            "seed {seed}: only {containers} reused containers"
        );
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
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_inline_elements() {
    // `measure_one_edit_in_a_nested_page` with `em` and `strong` in every paragraph and an empty
    // block in every section (the edited text is the paragraph's first text node).
    let mut html = String::from("<style>section{margin:8px;padding:4px}</style>");
    for s in 0..100 {
        html.push_str(&format!("<section><h2>Section {s}</h2><div></div>"));
        for p in 0..8 {
            html.push_str(&format!(
                "<p>Paragraph {p} of <em>section {s}</em> with <strong>enough</strong> words \
                 to wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_mixed_inline_page() {
    // As `measure_one_edit_in_a_nested_page`, but the paragraphs hold links, emphasis, strong
    // text and code with a background (an inline box of its own), as article text does.
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px}code{background:#eee;font-family:monospace}\
         a{color:#06c}</style>",
    );
    for s in 0..100 {
        html.push_str(&format!("<section><h2>Section <em>{s}</em></h2>"));
        for p in 0..8 {
            html.push_str(&format!(
                "<p>Paragraph {p} of section {s} with <a href=\"#s{s}\">a link</a>, some \
                 <em>emphasis</em>, <strong>strong words</strong> and <code>code()</code> \
                 to wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_breaks_and_atomic_inlines() {
    // As `measure_one_edit_in_a_nested_page`, but the paragraphs hold a line break, an image of
    // a known size and an `inline-block` with text, as forms, bylines and icons in text do.
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px}.tag{display:inline-block;padding:0 4px;\
         border:1px solid #ccc}</style>",
    );
    for s in 0..100 {
        html.push_str(&format!("<section><h2>Section {s}</h2>"));
        for p in 0..8 {
            html.push_str(&format!(
                "<p>Paragraph {p} of section {s}<br>with <img width=16 height=16> an icon and \
                 <span class=tag>a tag {p}</span> to wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_anonymous_blocks() {
    // As `measure_one_edit_in_a_nested_page`, but each section's paragraphs are in a `div` with
    // text and inline elements between them (anonymous blocks), and the paragraphs have
    // `::before` or `::after` text from a style rule.
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px}.n::before{content:\"Note: \"}\
         .e::after{content:\" (end)\"}</style>",
    );
    for s in 0..100 {
        html.push_str(&format!(
            "<section><h2>Section {s}</h2><div>Introduction to section {s} with \
             <em>emphasis</em> before the paragraphs."
        ));
        for p in 0..8 {
            let class = ["", " class=n", " class=e"][p % 3];
            html.push_str(&format!(
                "<p{class}>Paragraph {p} of section {s} with enough words to wrap a couple of \
                 lines.</p>"
            ));
            if p % 3 == 2 {
                html.push_str("Text between the paragraphs with <a href=\"#\">a link</a>.");
            }
        }
        html.push_str(" Closing words.</div></section>");
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_generated_counters_and_quotes() {
    // As `measure_one_edit_in_a_nested_page`, but the headings are numbered with `counter()`
    // and `counters()`, some paragraphs are quoted (`open-quote`, `close-quote`, and a `q`
    // element) and others end with `attr()` text.
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px;counter-reset:p}h2{counter-increment:h}\
         h2::before{content:counter(h) \". \"}p{counter-increment:p}\
         .n::before{content:counters(h, \".\") \".\" counter(p) \" \"}\
         .say::before{content:open-quote}.say::after{content:close-quote}\
         .at::after{content:\" [\" attr(title) \"]\"}</style><body style=\"counter-reset:h\">",
    );
    for s in 0..100 {
        html.push_str(&format!("<section><h2>Section {s}</h2>"));
        for p in 0..8 {
            let class = ["", " class=n", " class=say", " class=at title=t"][p % 4];
            let quote = if p % 4 == 2 { " <q>quoted</q>" } else { "" };
            html.push_str(&format!(
                "<p{class}>Paragraph {p} of section {s}{quote} with enough words to wrap a \
                 couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_numbered_headings() {
    // As `measure_one_edit_in_a_nested_page`, but the headings are numbered by their own
    // `::before` (`counter-increment` on the pseudo-element, the usual way): sections, and
    // subheadings numbered within their section, with every other paragraph numbered by an
    // `::after` that increments a counter by 2.
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px;counter-reset:s}\
         h2::before{counter-increment:h;content:counter(h) \". \"}\
         h3::before{counter-increment:s;content:counter(h) \".\" counter(s) \" \"}\
         .k::after{counter-increment:p 2;content:\" (\" counter(p) \")\"}</style>\
         <body style=\"counter-reset:h p\">",
    );
    for s in 0..100 {
        html.push_str(&format!("<section><h2>Section {s}</h2>"));
        for p in 0..8 {
            if p % 4 == 0 {
                html.push_str(&format!("<h3>Part {p}</h3>"));
            }
            let class = ["", " class=k"][p % 2];
            html.push_str(&format!(
                "<p{class}>Paragraph {p} of section {s} with enough words to wrap a couple of \
                 lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_lists_and_floats() {
    // As `measure_one_edit_in_a_nested_page`, but each section has an ordered and an unordered
    // list (outside and inside markers) and a `flow-root` box and an `overflow: hidden` box,
    // each with a float and paragraphs beside it.
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px}.in{list-style-position:inside}\
         .bfc{display:flow-root}.clip{overflow:hidden}\
         .f{float:left;width:60px;height:40px;margin:0 8px 4px 0;background-color:#ddd}</style>",
    );
    for s in 0..100 {
        html.push_str(&format!(
            "<section><h2>Section {s}</h2><p>Introduction to section {s} with enough words \
             to wrap a couple of lines.</p><ol>"
        ));
        for i in 0..4 {
            html.push_str(&format!(
                "<li>Step {i} of section {s} with <em>emphasis</em>.</li>"
            ));
        }
        html.push_str("</ol><ul class=in>");
        for i in 0..3 {
            html.push_str(&format!("<li>Point {i} of section {s}.</li>"));
        }
        html.push_str("</ul>");
        for class in ["bfc", "clip"] {
            html.push_str(&format!(
                "<div class={class}><div class=f></div><p>Paragraph beside the float in \
                 section {s}, with enough words to wrap around it.</p><p>Another paragraph \
                 of section {s}.</p></div>"
            ));
        }
        html.push_str("</section>");
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_scroll_containers() {
    // As `measure_one_edit_in_a_nested_page`, but each section holds an `overflow: auto` box of
    // a fixed height with three paragraphs (its content overflows it) and an `overflow: scroll`
    // box with two, as feeds, code samples and side panels do.
    let mut html = String::from(
        "<style>section{margin:8px;padding:4px}.auto{overflow:auto;height:60px}\
         .scroll{overflow:scroll;max-height:80px;border:1px solid #ccc}</style>",
    );
    for s in 0..100 {
        html.push_str(&format!(
            "<section><h2>Section {s}</h2><p>Introduction to section {s} with enough words \
             to wrap a couple of lines.</p><div class=auto>"
        ));
        for p in 0..3 {
            html.push_str(&format!(
                "<p>Paragraph {p} in the scrolled box of section {s}, with enough words to \
                 wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</div><div class=scroll>");
        for p in 0..2 {
            html.push_str(&format!(
                "<p>Line {p} of the <em>always scrolling</em> box of section {s}.</p>"
            ));
        }
        html.push_str(&format!(
            "</div><p>Closing paragraph of section {s}.</p><p>Another closing paragraph.</p>\
             </section>"
        ));
    }
    measure_one_edit(&html);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_edit_in_a_page_with_container_pseudo_elements() {
    // As `measure_one_edit_in_a_nested_page`, but each section is numbered by its own `::before`
    // (`counter()` of a counter the sections increment) and holds a box of three paragraphs with
    // a `::before` string and an `::after` of `attr()`, as notes, asides and callouts are marked.
    let mut html = String::from(
        "<style>body{counter-reset:sec}section{margin:8px;padding:4px;counter-increment:sec}\
         section::before{content:\"Part \" counter(sec)}.box{margin:4px;padding:2px}\
         .box::before{content:\"Note: \"}.box::after{content:\" [\" attr(data-k) \"]\"}</style>",
    );
    for s in 0..100 {
        html.push_str(&format!(
            "<section><h2>Section {s}</h2><div class=box data-k=n{s}>"
        ));
        for p in 0..3 {
            html.push_str(&format!(
                "<p>Paragraph {p} of the note in section {s}, with enough words to wrap a \
                 couple of lines.</p>"
            ));
        }
        html.push_str("</div>");
        for p in 0..5 {
            html.push_str(&format!(
                "<p>Paragraph {p} of section {s} with enough words to wrap a couple of lines.</p>"
            ));
        }
        html.push_str("</section>");
    }
    measure_one_edit(&html);
}

/// Times one edit of the first text of the 401st paragraph of `html` three ways (see
/// ENGINE_TESTING.md): a text change that keeps the height, one that changes it, and a removal
/// and re-insertion of the paragraph.
fn measure_one_edit(html: &str) {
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
        let mut v = loaded(html);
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

// ---- Style edits: shared styles, derived text styles and kept allocations ----
//
// The harness below changes what a text block renders through its styles rather than its
// text: inherited properties toggled on the block, an inline ancestor or a section (and back),
// opacity on an inline ancestor (the key of the derived text style), pseudo-elements, list
// markers, ellipsis and clamping, inline boxes appearing around the text and going away, and
// edits that recompute an equal style (the restyle keeps its allocation). After every flush the
// kept layout and display list must equal both an uncached layout of the kept styles and an
// uncached layout of styles computed from scratch (a stale kept style would pass the first
// comparison, since both sides would read it).

/// An element named by tag and index in tree order (the index wraps around the count).
#[derive(Clone, Copy, Debug)]
struct At(&'static str, usize);

#[derive(Clone, Copy, Debug)]
enum StyleEdit {
    Class(At, &'static str),
    Style(At, &'static str),
    /// Sets another attribute (`lang`, `dir`, ...).
    Attr(At, &'static str, &'static str),
    /// Replaces the first text node at or below the element.
    Text(At, &'static str),
    /// Moves the first text child of the element into a new `<span class=…>` at its place.
    Wrap(At, &'static str),
    /// Replaces a `<span>` with its children.
    Unwrap(usize),
    /// Inserts `<span class=…>ib</span>` before the first child of the element.
    Insert(At, &'static str),
    Detach(At),
    Resize(u32),
}

/// The style sheet of the style edit pages, with `::first-line` rules when `first_line`.
fn style_edit_sheet(first_line: bool) -> String {
    let mut html = String::from(
        "<style>
        body { margin: 2px; line-height: 1.3; font-size: 15px }
        section { margin: 2px 1px; padding: 1px }
        p { margin: 1px 0 }
        .c { color: #a40 }
        .c2 { color: rgb(170, 68, 0) }
        .fs { font-size: 18.5px }
        .ls { letter-spacing: 1.5px }
        .wsp { word-spacing: 4px }
        .op { opacity: 0.5 }
        .op2 { opacity: 0.25 }
        .vis { visibility: hidden }
        .up { text-transform: uppercase }
        .cap { text-transform: capitalize }
        .pre { white-space: pre }
        .nw { white-space: nowrap }
        .rtl { direction: rtl }
        .right { text-align: right }
        .ind { text-indent: 7px }
        .lh { line-height: 23px }
        .lhn { line-height: 1.6 }
        .sc { font-variant: small-caps }
        .wb { word-break: break-all }
        .it { font-style: italic }
        .bold { font-weight: bold }
        .mono { font-family: monospace }
        .pad { padding: 0 3px; background: #eee }
        .ib { display: inline-block; padding: 2px; width: 30px }
        .contents { display: contents }
        .ell { white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
        .clamp { line-clamp: 2 }
        .bg { background-color: #eef }
        .bg2 { background-color: rgb(238, 238, 255) }
        .u { text-decoration: underline }
        .sup { vertical-align: super }
        .relpos { position: relative; top: 2px }
        .shadow { text-shadow: 1px 1px red }
        .tab { tab-size: 3; white-space: pre-wrap }
        .bef::before { content: '» ' }
        .aft::after { content: ' «'; color: red }
        .on p::before { content: '*' }
        .on li::marker { color: green; font-size: 20px }
        .mk li::marker { content: '- ' }
        .mk2 li::marker { color: blue }
        .fl::first-letter { font-size: 25px; color: blue }
        .on p::first-letter { color: red }
        .var { --ls: 2px }
        .usevar p { letter-spacing: var(--ls, 0.5px) }
        div[data-ell] p { white-space: nowrap; overflow: hidden; text-overflow: ellipsis }
        div[data-clamp] p { line-clamp: 2 }",
    );
    if first_line {
        // An element that they match makes every restyle a full one.
        html.push_str(
            "
        .fline p::first-line { color: blue; font-size: 17px; letter-spacing: 1px }
        p.fline::first-line { text-transform: uppercase }",
        );
    }
    html.push_str("</style>");
    html
}

/// Four sections of text blocks of each kind the edits aim at.
fn style_edit_page(first_line: bool) -> String {
    let mut html = style_edit_sheet(first_line) + "<body>";
    for s in 0..4 {
        html.push_str(&format!(
            "<section>\
             <p>Plain text {s} that wraps when the view is narrow</p>\
             <p><span>Span text {s} inside a paragraph</span></p>\
             <p><span><span>Nested spans {s} here</span></span></p>\
             <p dir=rtl>שלום עולם {s} טקסט ארוך יותר</p>\
             <div data-ell><p>An ellipsis line {s} that is far too long to fit on one line</p></div>\
             <div data-ell dir=rtl><p>שלום עולם {s} ellipsis in a right-to-left block, long</p></div>\
             <div data-clamp><p>Clamped paragraph {s} with enough words to need several lines</p></div>\
             <ul><li>first {s}</li><li>second item {s}</li></ul>\
             <ol><li>one</li><li><span>two {s}</span></li></ol>\
             </section>"
        ));
    }
    html
}

/// A sequence of `steps` edits picked by `seed`.
fn style_edit_script(seed: u64, steps: usize, first_line: bool) -> Vec<StyleEdit> {
    let mut state = seed;
    let mut next = |n: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as usize) % n
    };
    // Class attribute values, separated by commas.
    let mut classes: Vec<&str> = "\
        ,c,c2,fs,ls,wsp,op,op2,vis,up,cap,pre,nw,rtl,right,ind,lh,lhn,sc,wb,it,bold,mono,pad,ib,\
        contents,noop,ell,clamp,bef,aft,on,mk,mk2,fl,var,usevar,c fs,op up,on mk,var usevar,\
        ell rtl,bg,bg2,bg c,u,sup,relpos,shadow,tab,contents op"
        .split(',')
        .collect();
    if first_line {
        classes.extend(["fline", "fline c", "on fline"]);
    }
    let styles = [
        "",
        "color: inherit",
        "opacity: 1",
        "opacity: 0.6",
        "font-size: 15px",
        "letter-spacing: normal",
        "text-transform: none",
        "margin: 1px 0",
        "white-space: normal",
        "letter-spacing: 0.5px",
        "color: #a40",
        "--ls: 3px",
    ];
    let texts = [
        "x",
        "",
        "a much longer replacement text that wraps onto several lines here",
        "שלום עולם, טקסט ארוך בעברית שצריך לחתוך",
        "mixed שלום and English text",
        "A\u{301}e\u{301} combining marks",
        "tab\tand  spaces\tagain",
        "ά έ ή ί ό ύ ώ greek",
        "same",
    ];
    let tags = ["p", "span", "li", "section", "div", "ul", "ol", "body"];
    (0..steps)
        .map(|_| {
            // Half of the edits go to a few elements, so values are toggled back and forth.
            let i = if next(2) == 0 { next(4) } else { next(1000) };
            let at = |tag| At(tag, i);
            let tag = tags[next(tags.len())];
            match next(16) {
                0..=4 => StyleEdit::Class(at(tag), classes[next(classes.len())]),
                5 | 6 => StyleEdit::Style(at(tag), styles[next(styles.len())]),
                7..=9 => StyleEdit::Text(at("p"), texts[next(texts.len())]),
                10 => StyleEdit::Wrap(
                    at(["p", "li"][next(2)]),
                    ["", "op", "c", "pad", "fs", "noop", "sup", "u"][next(8)],
                ),
                11 => StyleEdit::Unwrap(next(1000)),
                12 => StyleEdit::Insert(at("p"), ["ib", "pad", ""][next(3)]),
                13 => StyleEdit::Detach(at(["span", "li", "p"][next(3)])),
                14 if next(2) == 0 => StyleEdit::Resize(150 + next(300) as u32),
                // `dir=auto` takes its direction from the text, which other edits change.
                14 => StyleEdit::Attr(at(tag), "dir", ["", "rtl", "ltr", "auto"][next(4)]),
                _ => StyleEdit::Class(
                    at(["section", "body", "ul"][next(3)]),
                    classes[next(classes.len())],
                ),
            }
        })
        .collect()
}

fn apply_style_edit(v: &mut View, edit: StyleEdit) {
    use lode_dom::NodeData;
    if let StyleEdit::Resize(width) = edit {
        v.resize(ViewConfig {
            width,
            height: 150,
            scale_factor: 1.0,
        });
        return;
    }
    v.mutate(|d| {
        let find = |d: &crate::DomEditor<'_>, At(tag, i): At| {
            let all = d.elements_by_tag(tag);
            (!all.is_empty()).then(|| all[i % all.len()])
        };
        let is_text = |d: &crate::DomEditor<'_>, n: crate::NodeHandle| {
            matches!(d.doc.data(n.0), NodeData::Text(_))
        };
        match edit {
            StyleEdit::Class(at, value) | StyleEdit::Style(at, value) => {
                let name = match edit {
                    StyleEdit::Class(..) => "class",
                    _ => "style",
                };
                if let Some(el) = find(d, at) {
                    d.set_attribute(el, name, value);
                }
            }
            StyleEdit::Attr(at, name, value) => {
                if let Some(el) = find(d, at) {
                    d.set_attribute(el, name, value);
                }
            }
            StyleEdit::Text(at, text) => {
                let Some(el) = find(d, at) else { return };
                let first = d
                    .doc
                    .descendants(el.0)
                    .find(|&n| matches!(d.doc.data(n), NodeData::Text(_)));
                if let Some(t) = first {
                    d.set_text(crate::NodeHandle(t), text);
                }
            }
            StyleEdit::Wrap(at, class) => {
                let Some(el) = find(d, at) else { return };
                let Some(t) = d.children(el).into_iter().find(|&n| is_text(d, n)) else {
                    return;
                };
                let span = d.create_element("span");
                d.set_attribute(span, "class", class);
                d.insert_before(el, span, Some(t));
                d.append_child(span, t);
            }
            StyleEdit::Unwrap(i) => {
                let Some(span) = find(d, At("span", i)) else {
                    return;
                };
                let Some(parent) = d.doc.node(span.0).parent().map(crate::NodeHandle) else {
                    return;
                };
                for c in d.children(span) {
                    d.insert_before(parent, c, Some(span));
                }
                d.detach(span);
            }
            StyleEdit::Insert(at, class) => {
                let Some(el) = find(d, at) else { return };
                let span = d.create_element("span");
                d.set_attribute(span, "class", class);
                let t = d.create_text("ib");
                d.append_child(span, t);
                let first = d.children(el).first().copied();
                d.insert_before(el, span, first);
            }
            StyleEdit::Detach(at) => {
                if let Some(el) = find(d, at) {
                    d.detach(el);
                }
            }
            StyleEdit::Resize(_) => unreachable!(),
        }
    });
    v.pump(Instant::now());
}

/// The first line where the `{:#?}` forms of `a` and `b` differ, with some context.
fn first_difference(a: &impl std::fmt::Debug, b: &impl std::fmt::Debug) -> String {
    let (a, b) = (format!("{a:#?}"), format!("{b:#?}"));
    let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    let at = (0..a.len().max(b.len()))
        .find(|&i| a.get(i) != b.get(i))
        .unwrap_or(0);
    let window =
        |l: &[&str]| l[at.saturating_sub(12).min(l.len())..(at + 4).min(l.len())].join("\n");
    format!(
        "line {at}\n--- kept:\n{}\n--- expected:\n{}",
        window(&a),
        window(&b)
    )
}

/// [`verify`] against styles computed from scratch, returning what differs. On a difference it
/// also lays out the kept styles without a cache, to tell a stale kept style (the restyle) from a
/// stale reused block (the layout cache).
fn check_against_full(view: &View) -> Result<(), String> {
    let page = view.page.as_ref().unwrap();
    let layout = |styles: &lode_css::StyledDocument| {
        lode_layout::layout_with_images(
            &page.document,
            styles,
            &page.fonts.ctx,
            view.viewport.css_size(),
            None,
            &page.images.by_node,
        )
        .0
    };
    let mut sheets = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(page.author.iter());
    let fresh = lode_css::compute_styles_with_environment(
        &page.document,
        &sheets,
        view.viewport.style_viewport(),
        &lode_css::ContainerSizes::new(),
        &crate::fonts::FontUnits::new(&page.fonts.ctx),
        page.transitions.overrides(),
        &view.environment,
    );
    let full = layout(&fresh);
    if page.layout == full {
        let list = lode_paint::build_display_list(&full);
        if *page.display_list != list {
            return Err(format!(
                "display list differs from a full one at {}",
                first_difference(&page.display_list, &list)
            ));
        }
        return Ok(());
    }
    let uncached = layout(&page.styles);
    Err(if page.layout != uncached {
        format!(
            "layout differs from an uncached layout of the kept styles at {}",
            first_difference(&page.layout, &uncached)
        )
    } else {
        format!(
            "kept styles differ from a full restyle; layout at {}",
            first_difference(&page.layout, &full)
        )
    })
}

/// Counter deltas of one run of a style edit script.
#[derive(Debug, Default)]
struct StyleRun {
    reused: u64,
    incremental_restyles: u64,
    full_restyles: u64,
    paint_only: u64,
    /// Edits of the script that only replace text.
    text_edits: u64,
}

/// Loads `html`, applies `edits` and checks after every one; the error names the failing edit.
fn run_style_edits(html: &str, edits: &[StyleEdit]) -> Result<StyleRun, String> {
    let mut v = loaded(html);
    check_against_full(&v).map_err(|e| format!("after loading: {e}"))?;
    let start = v.debug_counters();
    for (i, &edit) in edits.iter().enumerate() {
        apply_style_edit(&mut v, edit);
        check_against_full(&v).map_err(|e| format!("after edit {i} {edit:?}: {e}"))?;
    }
    let end = v.debug_counters();
    Ok(StyleRun {
        reused: end.reused_text_blocks - start.reused_text_blocks,
        incremental_restyles: end.incremental_restyles - start.incremental_restyles,
        full_restyles: end.restyles - start.restyles,
        paint_only: end.paint_only_updates - start.paint_only_updates,
        text_edits: edits
            .iter()
            .filter(|e| matches!(e, StyleEdit::Text(..)))
            .count() as u64,
    })
}

/// A short sub-sequence of the failing `edits` that still fails (greedy delta debugging), for
/// the report of a failing seed.
fn shrink_style_edits(html: &str, edits: &[StyleEdit]) -> Vec<StyleEdit> {
    let fails = |e: &[StyleEdit]| run_style_edits(html, e).is_err();
    let mut cur = edits.to_vec();
    // Cut after the first failing edit.
    if let Err(e) = run_style_edits(html, &cur)
        && let Some(n) = e
            .strip_prefix("after edit ")
            .and_then(|r| r.split(' ').next())
            .and_then(|n| n.parse::<usize>().ok())
    {
        cur.truncate(n + 1);
    }
    let mut chunk = cur.len().div_ceil(2).max(1);
    loop {
        let mut i = 0;
        while i < cur.len() {
            let mut shorter = cur.clone();
            shorter.drain(i..(i + chunk).min(cur.len()));
            if fails(&shorter) {
                cur = shorter;
            } else {
                i += chunk;
            }
        }
        if chunk == 1 {
            return cur;
        }
        chunk = chunk.div_ceil(2);
    }
}

/// `end` is the end of the page.
fn style_edit_seeds(first_line: bool, end: &str, seeds: &[u64], steps: usize) -> StyleRun {
    let html = style_edit_page(first_line) + end;
    let mut total = StyleRun::default();
    for &seed in seeds {
        let edits = style_edit_script(seed, steps, first_line);
        match run_style_edits(&html, &edits) {
            Ok(run) => {
                total.reused += run.reused;
                total.incremental_restyles += run.incremental_restyles;
                total.full_restyles += run.full_restyles;
                total.paint_only += run.paint_only;
                total.text_edits += run.text_edits;
            }
            Err(e) => {
                let small = shrink_style_edits(&html, &edits);
                panic!(
                    "seed {seed}: {e}\nshrunk to {small:#?}\nwhich fails with: {}",
                    run_style_edits(&html, &small).err().unwrap_or_default()
                );
            }
        }
    }
    total
}

#[test]
fn style_edits_match_a_full_restyle_and_layout() {
    let run = style_edit_seeds(false, "", &[1, 2, 3], 100);
    // The edits must take the incremental paths, or they prove nothing about them.
    assert!(run.incremental_restyles > 200, "{run:?}");
    assert!(run.reused > 2000, "{run:?}");
    assert!(run.paint_only > 0, "{run:?}");
}

#[test]
fn style_edits_with_first_line_rules_match_a_full_layout() {
    // An element that a `::first-line` rule matches makes every restyle a full one: all styles
    // are new allocations, compared field by field, while the block cache keeps its entries.
    // Only a text edit that no style reads takes the incremental path, which recomputes nothing
    // for it.
    let always = "<style>address::first-line { color: teal }</style><address>One line</address>";
    let run = style_edit_seeds(true, always, &[7, 8], 60);
    assert!(run.incremental_restyles <= run.text_edits, "{run:?}");
    assert!(run.full_restyles > 50, "{run:?}");
    assert!(run.reused > 100, "{run:?}");
    // Without that one the edits go back and forth between the two.
    let run = style_edit_seeds(true, "", &[7, 8], 60);
    assert!(run.incremental_restyles > run.text_edits + 40, "{run:?}");
    assert!(run.full_restyles > 10, "{run:?}");
}

/// Runs `edits` on `html`, panicking with the failing edit and what differs.
fn assert_style_edits(html: &str, edits: &[StyleEdit]) -> StyleRun {
    run_style_edits(html, edits).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn inherited_properties_toggled_on_and_back_off() {
    // Each class is set, removed, set again and set once more to the same value (an equal
    // style: the restyle keeps its allocation) on the block, on an inline ancestor of its text
    // and on a section around both, with a text edit after each so the next pass is a relayout.
    let html = format!(
        "{}<body><section><p>Plain text that wraps when narrow</p>\
         <p><span>Span text inside a paragraph</span></p>\
         <p><span><span>nested שלום</span></span></p></section><p>after</p>",
        style_edit_sheet(false)
    );
    let mut edits = vec![];
    let classes = "c,c2,fs,ls,wsp,op,op2,vis,up,cap,pre,nw,rtl,right,ind,lh,lhn,sc,wb,it,bold,\
        mono,pad,contents,contents op,noop,bg,var usevar,sup,relpos";
    for class in classes.split(',') {
        for at in [At("p", 0), At("span", 0), At("span", 1), At("section", 0)] {
            for value in [class, "", class, class] {
                edits.push(StyleEdit::Class(at, value));
                edits.push(StyleEdit::Text(At("p", 3), value));
            }
        }
    }
    for style in [
        "opacity: 1",
        "color: inherit",
        "font-size: 15px",
        "letter-spacing: normal",
        "text-transform: none",
        "margin: 1px 0",
        "",
    ] {
        for at in [At("p", 0), At("span", 0), At("section", 0)] {
            edits.push(StyleEdit::Style(at, style));
            edits.push(StyleEdit::Style(at, style));
        }
    }
    let run = assert_style_edits(&html, &edits);
    assert!(run.reused > 1000, "{run:?}");
}

#[test]
fn pseudo_elements_and_markers_toggled_around_cached_text() {
    let html = format!(
        "{}<body><section><p>first paragraph</p><p><span>second</span></p>\
         <ul><li>item one</li><li>item two</li></ul><ol><li><span>three</span></li></ol>\
         </section><p>last</p>",
        style_edit_sheet(false)
    );
    let mut edits = vec![];
    for (at, classes) in [
        (
            At("section", 0),
            &["on", "", "on", "mk", "on mk", "mk2", "", "on"][..],
        ),
        (At("ul", 0), &["mk", "mk2", "", "mk", "on", ""][..]),
        (
            At("p", 0),
            &["bef", "aft", "", "fl", "bef aft", "", "bef"][..],
        ),
        (At("li", 1), &["bef", "", "fl", "op", ""][..]),
        (At("span", 0), &["bef", "", "aft", "pad", ""][..]),
    ] {
        for &class in classes {
            edits.push(StyleEdit::Class(at, class));
            edits.push(StyleEdit::Text(At("p", 2), class));
            edits.push(StyleEdit::Text(At("li", 0), class));
        }
    }
    let run = assert_style_edits(&html, &edits);
    assert!(run.reused > 50, "{run:?}");
}

#[test]
fn ellipsis_and_clamped_text_edited_and_resized() {
    let html = format!(
        "{}<body><div data-ell><p>An ellipsis line that is far too long to fit on one line</p></div>\
         <div data-ell dir=rtl><p>שלום עולם ellipsis in a right-to-left block, long</p></div>\
         <div data-ell><p><span>Span in an ellipsis line that is far too long to fit</span></p></div>\
         <div data-clamp><p>Clamped paragraph with enough words to need several lines</p></div>\
         <p>plain</p><div class=clamp><p>clamp one</p><p>clamp two</p><p>clamp three</p></div>",
        style_edit_sheet(false)
    );
    let texts = [
        "short",
        "a much longer replacement text that wraps onto several lines here and more",
        "שלום עולם, טקסט ארוך בעברית שצריך לחתוך בסוף השורה הזאת",
        "mixed שלום and English text that is long enough to be cut",
        "A\u{301}e\u{301}o\u{301} combining marks repeated A\u{301}e\u{301}o\u{301} to be cut",
        "",
    ];
    let mut edits = vec![];
    for (n, &text) in texts.iter().enumerate() {
        for p in 0..4 {
            edits.push(StyleEdit::Text(At("p", p), text));
        }
        edits.push(StyleEdit::Resize(140 + 61 * n as u32));
        edits.push(StyleEdit::Class(
            At("span", 0),
            ["op", "", "pad", "c"][n % 4],
        ));
        edits.push(StyleEdit::Class(
            At("p", n),
            ["ell rtl", "rtl", "", "clamp"][n % 4],
        ));
        edits.push(StyleEdit::Text(At("p", 4), text));
        edits.push(StyleEdit::Text(At("p", 5 + n % 3), text));
        edits.push(StyleEdit::Attr(
            At("p", n),
            "dir",
            ["auto", "", "rtl", "ltr"][n % 4],
        ));
    }
    let run = assert_style_edits(&html, &edits);
    assert!(run.reused > 20, "{run:?}");
}

#[test]
fn first_line_rules_and_inline_boxes_toggled_around_cached_text() {
    // `::first-line` on and off on a paragraph and on its section, and inline boxes (an
    // inline-block, a padded span) put around text and taken away again.
    let html = format!(
        "{}<body><section><p>first paragraph that wraps when narrow</p>\
         <p><span>second</span> paragraph</p><p>third</p></section><p>after</p>",
        style_edit_sheet(true)
    );
    let mut edits = vec![];
    for (at, class) in [
        (At("p", 0), "fline"),
        (At("section", 0), "fline"),
        (At("p", 0), ""),
        (At("section", 0), "on fline"),
        (At("section", 0), ""),
        (At("p", 2), "fline c"),
        (At("p", 2), "fline c"),
        (At("p", 2), ""),
    ] {
        edits.push(StyleEdit::Class(at, class));
        edits.push(StyleEdit::Text(At("p", 3), class));
    }
    for class in ["ib", "pad", ""] {
        edits.push(StyleEdit::Insert(At("p", 0), class));
        edits.push(StyleEdit::Text(At("p", 3), class));
        edits.push(StyleEdit::Detach(At("span", 1)));
        edits.push(StyleEdit::Wrap(At("p", 2), class));
        edits.push(StyleEdit::Text(At("p", 3), "x"));
        edits.push(StyleEdit::Unwrap(1));
        edits.push(StyleEdit::Detach(At("span", 0)));
        edits.push(StyleEdit::Insert(At("p", 1), class));
    }
    let run = assert_style_edits(&html, &edits);
    assert!(run.reused > 5, "{run:?}");
}

#[test]
fn a_lang_change_on_greek_uppercase_text() {
    // `text-transform: uppercase` drops the tonos of Greek text, which layout decides from the
    // nearest `lang` attribute (`whitespace::lang_is_greek`). No computed style changes with
    // it, so the block cache keys on it separately; without that it reused "ΆΛΦΑ" where a full
    // layout gives "ΑΛΦΑ".
    let html = "<style>p { text-transform: uppercase }</style><p>άλφα</p>";
    assert_style_edits(html, &[StyleEdit::Attr(At("p", 0), "lang", "el")]);
}

/// Containers reused as a whole (`lode_layout` block cache): edits around nested containers of
/// text blocks (a float before them, clearance, margins of outer siblings that collapse through
/// their edges, percentages, an absolutely positioned descendant whose containing block is
/// outside, resizes, moves and inserts), each followed by the full-layout oracle, with text edits
/// between them so that unchanged containers are reused.
#[test]
fn containers_are_reused_around_floats_margins_and_positioned_boxes() {
    let html = "<style>body{margin:3px} section{margin:6px 0} .c{margin:4px 0 7px} \
        p{margin:2.5px 0}</style><body><div id=f></div><p id=a>above</p>\
        <section><div class=c><p>alpha one two three four</p><p>beta</p></div>\
        <div><div><p>deep nested text</p></div></div></section>\
        <section><p>gamma</p><div class=c><p>delta that wraps at this width, more words</p></div>\
        </section><section><div><p>epsilon</p></div></section><p>tail</p>";
    use StyleEdit::*;
    let mut edits = vec![];
    let around = [
        Style(At("div", 0), "float:left;width:60px;height:40px"),
        Style(At("div", 0), "float:left;width:60px;height:400px"),
        Style(At("section", 1), "clear:both"),
        Style(At("div", 0), ""),
        Style(At("section", 1), ""),
        Style(At("p", 0), "margin-bottom:20px"),
        Style(At("p", 0), "margin-bottom:-5px"),
        Style(At("p", 0), "margin-top:9px"),
        Style(At("p", 0), ""),
        Style(At("section", 0), "padding-top:1px"),
        Style(At("section", 0), "width:60%;padding-left:5%"),
        Style(At("div", 2), "height:50%"),
        Style(At("section", 0), "height:200px"),
        Style(At("section", 0), ""),
        Style(At("body", 0), "position:relative"),
        Style(At("p", 2), "position:absolute;top:3px;left:4px"),
        Style(At("p", 2), "position:relative;top:3px"),
        Style(At("p", 2), ""),
        Style(At("section", 2), "position:relative;top:2px"),
        Resize(300),
        Resize(350),
        Text(At("p", 0), ""),
        Text(At("p", 0), "above again"),
        Insert(At("section", 1), "x"),
        Unwrap(0),
        Detach(At("p", 0)),
        Style(At("div", 1), "display:flow-root"),
        Style(At("div", 1), "overflow:hidden"),
        Style(At("div", 1), ""),
    ];
    for (i, &edit) in around.iter().enumerate() {
        edits.push(edit);
        edits.push(Text(At("p", 7 + i % 3), ["x", "y y", "z z z"][i % 3]));
        edits.push(Text(At("p", 7 + i % 3), "tail"));
    }
    let mut v = loaded(html);
    check_against_full(&v).unwrap_or_else(|e| panic!("after loading: {e}"));
    let before = reused_containers(&v);
    for (i, &edit) in edits.iter().enumerate() {
        apply_style_edit(&mut v, edit);
        check_against_full(&v).unwrap_or_else(|e| panic!("after edit {i} {edit:?}: {e}"));
    }
    let reused = reused_containers(&v) - before;
    assert!(reused > 30, "only {reused} containers reused");
}

/// A width transition: every frame restyles the element with its animated width and lays out
/// incrementally (block reuse and the block cache), which must equal a full style and layout
/// with the same animated values. When it finishes the kept styles are exactly the after-change
/// styles (a full cascade without animated values).
#[test]
fn a_running_width_transition_stays_exact_and_ends_at_the_after_change_style() {
    let html = "<style>#t{width:100px;transition:width 1s linear, margin-left 1s ease, \
                color 1s}</style>\
                <div><p>head</p><div id=t><p>one two three four five six</p><p>seven</p>\
                <div><p>eight nine</p></div></div><p>tail</p></div>";
    let mut v = loaded(html);
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let t = d.element_by_id("t").unwrap();
        d.set_attribute(t, "style", "width:300px;margin-left:20px;color:blue");
    });
    v.pump(t0);
    check_against_full(&v).unwrap_or_else(|e| panic!("at the start: {e}"));
    for i in 1..=11u64 {
        v.pump(t0 + Duration::from_millis(i * 100));
        check_against_full(&v).unwrap_or_else(|e| panic!("at {} ms: {e}", i * 100));
        verify(&v, i as usize);
    }
    // Each frame restyled incrementally (only the animated element and what inherits from it).
    assert!(v.debug_counters().incremental_restyles >= 11);
    let page = v.page.as_ref().unwrap();
    assert_eq!(page.transitions.running(), 0);
    let mut sheets = vec![lode_css::user_agent_stylesheet()];
    sheets.extend(page.author.iter());
    let plain = lode_css::compute_styles_with_environment(
        &page.document,
        &sheets,
        v.viewport.style_viewport(),
        &lode_css::ContainerSizes::new(),
        &crate::fonts::FontUnits::new(&page.fonts.ctx),
        &lode_css::Overrides::default(),
        &v.environment,
    );
    if let Some((node, what, _)) = page.styles.first_difference(&plain, &page.document) {
        panic!(
            "the {what} of node {} differ from the after-change style",
            node.index()
        );
    }
}

/// Half way through a width transition the box is half way between the two widths.
#[test]
fn a_width_transition_lays_out_the_animated_width() {
    let mut v = loaded("<div id=t style='width:100px;transition:width 1s linear'>x</div>");
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let t = d.element_by_id("t").unwrap();
        d.set_attribute(t, "style", "width:200px;transition:width 1s linear");
    });
    v.pump(t0);
    v.pump(t0 + Duration::from_millis(500));
    let page = v.page.as_ref().unwrap();
    let el = page
        .document
        .descendants(page.document.root())
        .find(|&n| page.document.element(n).and_then(|e| e.id()) == Some("t"))
        .unwrap();
    assert_eq!(
        page.styles.get(el).unwrap().width,
        lode_css::LengthPercentageAuto::Px(150.0)
    );
}

/// One rendering update after a style edit, through the view (restyle, transitions, layout,
/// display list). Named so that `--toggle-collect='*measured_relayout*'` selects it too.
#[inline(never)]
fn measured_relayout_update(v: &mut View, now: Instant) {
    std::hint::black_box("measured");
    v.pump(now);
}

#[test]
#[ignore = "release-mode measurement, see ENGINE_TESTING.md"]
fn measure_one_style_edit_in_a_page_with_transitions() {
    // 800 buttons and links with a `transition` (what real pages have), and one plain element
    // whose style changes between passes: no transition starts, so the update should cost what
    // the restyle of that element costs, not a walk over every element with a transition style.
    let passes: usize = std::env::var("LODE_MEASURE_PASSES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20);
    let mut html = String::from(
        "<style>a, button { color: rgb(0, 0, 200); transition: color 200ms, background-color \
         200ms }</style><div id=edit>edit</div>",
    );
    for i in 0..400 {
        html.push_str(&format!(
            "<p><a href=#{i}>link {i}</a> <button>b {i}</button></p>"
        ));
    }
    let mut v = loaded(&html);
    let t0 = Instant::now();
    v.pump(t0);
    let start = std::time::Instant::now();
    for i in 0..passes + 2 {
        v.mutate(|d| {
            let e = d.element_by_id("edit").unwrap();
            d.set_attribute(e, "style", ["color:red", "color:blue"][i % 2]);
        });
        let now = t0 + Duration::from_millis(i as u64);
        if i < 2 {
            v.pump(now);
        } else {
            measured_relayout_update(&mut v, now);
        }
    }
    println!(
        "{passes} style edits with 800 transition elements: {:?}",
        start.elapsed()
    );
}

/// An edit on a page with many elements that have a transition style examines only the
/// elements the update restyled, not every element with a transition style.
#[test]
fn an_edit_examines_only_the_restyled_transition_elements() {
    let mut html = String::from(
        "<style>a { color: rgb(0, 0, 200); transition: color 1s linear }</style>\
         <div id=edit>edit</div>",
    );
    for i in 0..300 {
        html.push_str(&format!("<p><a href=#{i} id=a{i}>link {i}</a></p>"));
    }
    let mut v = loaded(&html);
    let t0 = Instant::now();
    v.pump(t0);
    // An element without a transition style: nothing to examine.
    v.mutate(|d| {
        let e = d.element_by_id("edit").unwrap();
        d.set_attribute(e, "style", "color:red");
    });
    v.pump(t0 + Duration::from_millis(10));
    assert_eq!(v.debug_counters().incremental_restyles, 1);
    assert_eq!(v.page.as_ref().unwrap().transitions.last_scanned(), 0);
    // One link: that link (and it starts its transition).
    v.mutate(|d| {
        let e = d.element_by_id("a150").unwrap();
        d.set_attribute(e, "style", "color:rgb(200, 0, 0)");
    });
    v.pump(t0 + Duration::from_millis(20));
    let page = v.page.as_ref().unwrap();
    assert!(
        page.transitions.last_scanned() <= 2,
        "{}",
        page.transitions.last_scanned()
    );
    assert_eq!(page.transitions.running(), 1);
    // Half way: only the running one is examined.
    v.pump(t0 + Duration::from_millis(520));
    let page = v.page.as_ref().unwrap();
    assert_eq!(page.transitions.last_scanned(), 1);
    let el = page
        .document
        .descendants(page.document.root())
        .find(|&n| page.document.element(n).and_then(|e| e.id()) == Some("a150"))
        .unwrap();
    let c = page.styles.get(el).unwrap().color;
    assert_eq!((c.r, c.b), (100, 100));
    verify(&v, 0);
}

/// A resize that changes a viewport-relative value under a transition style starts the
/// transition in the resize's own update.
#[test]
fn a_resize_starts_transitions_at_once() {
    let mut v =
        loaded("<div id=t style='width:50vw;height:10px;transition:width 1s linear'></div>");
    let t0 = Instant::now();
    v.pump(t0);
    v.resize(ViewConfig {
        width: 550,
        height: 150,
        scale_factor: 1.0,
    });
    let page = v.page.as_ref().unwrap();
    assert_eq!(page.transitions.running(), 1);
    let el = page
        .document
        .descendants(page.document.root())
        .find(|&n| page.document.element(n).and_then(|e| e.id()) == Some("t"))
        .unwrap();
    // The start value (50vw of the old 350px width) is what the resize laid out.
    assert_eq!(
        page.styles.get(el).unwrap().width,
        lode_css::LengthPercentageAuto::Px(175.0)
    );
}

/// An inherited change reaches every child with a transition style that inherits it, shared
/// styles included: each is restyled, examined and starts its transition.
#[test]
fn an_inherited_change_starts_the_transitions_of_the_children_it_reaches() {
    let mut html = String::from(
        "<style>#p { color: rgb(0, 0, 200) } #p.on { color: rgb(200, 0, 0) }\
         span { transition: color 1s linear }</style><div id=p>",
    );
    for i in 0..100 {
        html.push_str(&format!("<span>{i}</span> "));
    }
    html.push_str("</div>");
    let mut v = loaded(&html);
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let e = d.element_by_id("p").unwrap();
        d.set_attribute(e, "class", "on");
    });
    v.pump(t0 + Duration::from_millis(10));
    let page = v.page.as_ref().unwrap();
    assert_eq!(page.transitions.running(), 100);
    assert!(
        (100..=101).contains(&page.transitions.last_scanned()),
        "{}",
        page.transitions.last_scanned()
    );
    v.pump(t0 + Duration::from_millis(510));
    let page = v.page.as_ref().unwrap();
    for n in page.document.descendants(page.document.root()) {
        if page.document.is_element(n, "span") {
            let c = page.styles.get(n).unwrap().color;
            assert_eq!((c.r, c.b), (100, 100));
        }
    }
    verify(&v, 0);
}

/// An element taken out of the tree has no before-change style when it comes back: a style
/// change while it was out starts no transition (CSS Transitions 1 §3).
#[test]
fn a_reinserted_element_does_not_transition_from_its_old_style() {
    let mut v = loaded(
        "<style>a { color: rgb(0, 0, 200); transition: color 1s linear }</style>\
         <div id=box><a href=#x id=a>link</a></div><div id=other>other</div>",
    );
    let t0 = Instant::now();
    v.pump(t0);
    let a = v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        d.detach(a);
        a
    });
    v.pump(t0 + Duration::from_millis(10));
    v.mutate(|d| d.set_attribute(a.unwrap(), "style", "color: rgb(200, 0, 0)"));
    v.pump(t0 + Duration::from_millis(20));
    v.mutate(|d| {
        let b = d.element_by_id("box").unwrap();
        assert!(d.append_child(b, a.unwrap()));
    });
    v.pump(t0 + Duration::from_millis(30));
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 0);
    // Moved in one update: no transition either.
    v.mutate(|d| {
        let o = d.element_by_id("other").unwrap();
        d.set_attribute(a.unwrap(), "style", "color: rgb(0, 200, 0)");
        assert!(d.append_child(o, a.unwrap()));
    });
    v.pump(t0 + Duration::from_millis(40));
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 0);
    // It transitions again once it is back.
    v.mutate(|d| d.set_attribute(a.unwrap(), "style", "color: rgb(0, 0, 0)"));
    v.pump(t0 + Duration::from_millis(50));
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 1);
    verify(&v, 0);
}

/// Sheets that come while the first paint waits, with a script that reads geometry in between:
/// each restyles only what it can match, and what it changes starts no transition.
#[test]
fn a_sheet_before_the_first_paint_restyles_what_it_matches() {
    let html = "<style>a { color: rgb(0, 0, 200); transition: color 1s linear }\
                @keyframes k { from { opacity: 0 } } #at { animation: k 1s }</style>\
                <a href=#x id=a>a</a><p id=p>text</p><div id=at></div>";
    let mut v = loaded(html);
    let later = Instant::now() + Duration::from_secs(60);
    v.page.as_mut().unwrap().render_block = Some(later);
    for css in ["a { color: rgb(200, 0, 0) }", "p { padding: 3px }"] {
        let before = v.counters;
        v.mutate(|d| {
            let (at, style) = (d.element_by_id("at").unwrap(), d.create_element("style"));
            let text = d.create_text(css);
            assert!(d.append_child(style, text) && d.append_child(at, style));
        });
        v.flush_rendering(false);
        assert_eq!(v.counters.restyles, before.restyles, "{css}");
        assert_eq!(
            v.counters.incremental_restyles,
            before.incremental_restyles + 1
        );
        let page = v.page.as_ref().unwrap();
        // The animation started again; no transition did.
        assert_eq!(page.transitions.running(), 1, "{css}");
        verify(&v, 0);
    }
    // Once the page was painted there is something to change from.
    v.page.as_mut().unwrap().render_block = None;
    v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        d.set_attribute(a, "style", "color: rgb(0, 200, 0)");
    });
    v.flush_rendering(false);
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 2);
}

/// An overflowed mutation log does not say what was inserted: elements with running
/// transitions keep them, the others start none in that update.
#[test]
fn an_overflowed_mutation_log_keeps_running_transitions() {
    let mut v = loaded(
        "<style>a { color: rgb(0, 0, 200); transition: color 1s linear }</style>\
         <a href=#x id=a>a</a><a href=#y id=b>b</a>",
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        d.set_attribute(a, "style", "color: rgb(200, 0, 0)");
    });
    v.pump(t0 + Duration::from_millis(10));
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 1);
    v.mutate(|d| {
        // More than the log keeps, and no two at the same place.
        let nodes: Vec<_> = (0..400).map(|_| d.create_element("i")).collect();
        for i in 0..=2 * lode_dom::MAX_LOG_CAPS * lode_dom::MIN_MUTATION_LOG_CAP {
            d.set_attribute(nodes[i % 400], &format!("data-{}", i / 400), "");
        }
        let b = d.element_by_id("b").unwrap();
        d.set_attribute(b, "style", "color: rgb(0, 200, 0)");
    });
    v.pump(t0 + Duration::from_millis(20));
    assert_eq!(
        v.page.as_ref().unwrap().transitions.running(),
        1,
        "a runs, b did not start"
    );
    verify(&v, 0);
}

/// Hiding with a `display` transition keeps the element and its children laid out, as a full
/// style and layout with the same animated values would.
#[test]
fn a_display_transition_keeps_the_subtree_exact() {
    let mut v = loaded(
        "<div id=t style='opacity:1;transition:opacity 1s linear, display 1s allow-discrete'>\
         <p>child <b>text</b></p></div><p>after</p>",
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let t = d.element_by_id("t").unwrap();
        d.set_attribute(
            t,
            "style",
            "display:none;opacity:0;transition:opacity 1s linear, display 1s allow-discrete",
        );
    });
    v.pump(t0);
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 2);
    v.pump(t0 + Duration::from_millis(500));
    verify(&v, 1);
    v.pump(t0 + Duration::from_millis(1000));
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 0);
    verify(&v, 2);
}

/// However many elements an update takes out of the tree (there was a cap of 65 536 noted
/// removals), one that comes back starts without a before-change style.
#[test]
fn a_reinserted_element_does_not_transition_after_many_removals() {
    let html = format!(
        "<style>a {{ color: rgb(0, 0, 200); transition: color 1s linear }} i {{ display: none }}\
         </style><div id=box><a href=#x id=a>link</a></div><div id=many>{}</div>",
        "<i></i>".repeat(70_000)
    );
    let mut v = loaded(&html);
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let many = d.element_by_id("many").unwrap();
        d.detach(many);
        let a = d.element_by_id("a").unwrap();
        d.detach(a);
        d.set_attribute(a, "style", "color: rgb(200, 0, 0)");
        let b = d.element_by_id("box").unwrap();
        assert!(d.append_child(b, a));
    });
    v.pump(t0 + Duration::from_millis(10));
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 0);
    // A later change of the element transitions.
    v.mutate(|d| {
        let a = d.element_by_id("a").unwrap();
        d.set_attribute(a, "style", "color: rgb(0, 200, 0)");
    });
    v.pump(t0 + Duration::from_millis(20));
    assert_eq!(v.page.as_ref().unwrap().transitions.running(), 1);
}

/// Changing the height above a section forces a different fractional y on every
/// pass. Compare both the geometry and the paint commands, including the lines
/// of nested formatting contexts. A stationary second edit exercises a cache
/// hit even for entries which require the incoming floats to stay in place.
#[test]
fn moving_sections_with_mixed_content_match_full_layout() {
    for content in [
        "<p>before <b>mixed inline text</b> after</p>",
        "<div style='overflow:auto;height:20px'>before <i>float</i> after<p>last</p></div>",
        "<p style='text-shadow:1px 2px red;text-emphasis:filled dot'>shadow</p>",
        "<p><span><b style='display:block'>block</b><span>nested</span></span></p>",
        "<p><input value=first><input type=checkbox checked><button>OK</button></p>",
        "<ol><li>one<li style='display:flow-root list-item'>two</ol>",
        "<div class=generated><p>start <b>count</b> end</p></div>",
    ] {
        let mut v = loaded(&format!(
            "<style>section{{padding:1.35px;line-height:1.27}}p{{margin:2.7px}}
            i{{float:left;width:53px}} span{{display:inline-block}}
            .generated::before{{display:block;content:'before'}}
            .generated::after{{content:'after';padding:1px}}
            .generated b::before{{counter-reset:y 5;content:counter(y)}}
            </style><body><header></header><section>{content}</section><footer>tail</footer>"
        ));
        for (step, height) in ["4.2", "39.41", "71.29", "0", "120.01", "4.2"]
            .iter()
            .enumerate()
        {
            v.mutate(|d| {
                let header = d.elements_by_tag("header")[0];
                d.set_attribute(header, "style", &format!("height:{height}px"));
            });
            v.pump(Instant::now());
            verify(&v, step);
            v.mutate(|d| {
                let footer = d.elements_by_tag("footer")[0];
                assert!(d.set_text(d.children(footer)[0], &format!("edit {step}")));
            });
            v.pump(Instant::now());
            verify(&v, step);
        }
    }
}

#[test]
fn moved_mixed_runs_and_decorated_subtrees_skip_reflow() {
    let mut html = String::from(
        "<style>p{margin:2.5px}section{background:#eee;padding:1.75px} b{padding:1px}i{display:inline-block} </style><body><header>change</header>",
    );
    for n in 0..32 {
        html.push_str(&format!("<p>flat <b>mixed {n}</b> text</p><section><div><p>nested <i>item {n}</i> end</p></div></section>"));
    }
    let mut v = loaded(&html);
    for (step, height) in ["4.25", "74.7", "11.13", "101.31"].iter().enumerate() {
        v.mutate(|d| {
            let header = d.elements_by_tag("header")[0];
            d.set_attribute(header, "style", &format!("height:{height}px"));
        });
        v.pump(Instant::now());
        let work = v.debug_counters().last_laid_out_blocks;
        eprintln!("mixed flow {step}: {work} blocks");
        verify(&v, step);
        if step > 0 {
            assert!(work <= 5, "{work} blocks after moving unchanged siblings");
        }
    }
    for (step, width) in [240, 350, 460].into_iter().enumerate() {
        v.mutate(|d| {
            let bold = d.elements_by_tag("b")[9];
            d.set_text(d.children(bold)[0], &format!("changed {step}"));
            let child = d.elements_by_tag("i")[7];
            d.set_attribute(child, "style", &format!("width:{width}px"));
        });
        v.pump(Instant::now());
        verify(&v, step + 4);
    }
}

/// Pages of flex, grid and table containers inside each other with positioned boxes, controls and
/// markers (`lode_layout` subtree reuse): random edits of what a layout reads, each compared with
/// a full layout, layout and display list. Unrelated parts must be reused.
#[test]
fn nested_flex_and_grid_pages_follow_random_edits() {
    let mut html = String::from(
        "<style>.row{display:flex;gap:4px} .col{display:flex;flex-direction:column;flex:1}\
         .grid{display:grid;grid-template-columns:1fr 2fr auto;gap:3px} .rel{position:relative}\
         .badge{position:absolute;top:1px;right:2px} .big{font-size:21px} .wide{width:70%}\
         .up{text-transform:uppercase} .order{order:-1} .gone{display:none} .f{float:left}\
         .ib{display:inline-block;padding:2px} .in{top:3.3px;left:1px}</style><header>top</header>",
    );
    for i in 0..6 {
        html.push_str(&format!(
            "<section class=row><div class='col rel'><h2>Card {i}</h2><p>some text to wrap in a \
             narrow <b class=ib>column {i}</b> of the row</p><i class=badge>{i}</i></div>\
             <div class=grid><p>one</p><p>two words</p><p>three</p><ul><li>item<li>next</ul>\
             <details><summary>more</summary>hidden {i}</details><input type=checkbox></div>\
             <table><tr><td>a<td>b<tr><td>wide cell<td>d</table></section>\
             <article><div><div><div><label>pick <span class='rel in'><i class=badge></i>\
             <div>block {i} in an inline</div></span></label></div></div></div></article>"
        ));
    }
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) as usize % n
    };
    let mut v = loaded(&html);
    verify(&v, 0);
    let mut reused = 0;
    for step in 1..=150 {
        let before = reused_containers(&v);
        v.mutate(|d| {
            let tags = [
                "p", "b", "td", "h2", "i", "li", "div", "section", "ul", "table", "span",
            ];
            let all = d.elements_by_tag(tags[random(tags.len())]);
            let Some(&n) = all.get(random(all.len().max(1))) else {
                return;
            };
            match random(10) {
                0 | 1 => {
                    if let Some(&t) = d.children(n).first() {
                        d.set_text(
                            t,
                            ["short", "a longer text that takes some lines"][random(2)],
                        );
                    }
                }
                2 | 3 => {
                    let class = [
                        "row", "col", "grid", "rel", "badge", "big", "wide", "up", "order", "gone",
                        "f", "ib", "",
                    ];
                    d.set_attribute(n, "class", class[random(class.len())]);
                }
                4 => {
                    let cells = d.elements_by_tag("td");
                    if let Some(&c) = cells.get(random(cells.len().max(1))) {
                        d.set_attribute(c, "colspan", ["1", "2"][random(2)]);
                    }
                }
                5 => {
                    let all = d.elements_by_tag("details");
                    if let Some(&x) = all.get(random(all.len().max(1))) {
                        d.set_attribute(x, "open", "");
                    }
                }
                6 => {
                    d.set_attribute(n, "lang", ["el", "en"][random(2)]);
                }
                8 => {
                    let all = d.elements_by_tag("span");
                    if let Some(&x) = all.get(random(all.len().max(1))) {
                        d.set_attribute(x, "style", &format!("left:{}%", random(9)));
                    }
                }
                7 => {
                    // A new box before all others moves their tree-order keys.
                    let header = d.elements_by_tag("header")[0];
                    let new = d.create_element("p");
                    let first = d.children(header).first().copied();
                    d.insert_before(header, new, first);
                }
                _ => {
                    let header = d.elements_by_tag("header")[0];
                    d.set_attribute(header, "style", &format!("height:{}px", random(90)));
                }
            }
        });
        v.pump(Instant::now());
        verify(&v, step);
        reused += reused_containers(&v) - before;
    }
    assert!(reused > 300, "{reused}");
}

/// A page that changes one small thing at a time and reads its layout each time. What stays the
/// same is laid out twice at most, however many boxes are around it.
#[test]
fn wrappers_around_kept_parts_are_kept_when_asked_for_again() {
    let mut html = String::from("<style>span{position:relative;top:2px}</style><p>text</p>");
    for i in 0..10 {
        html.push_str("<div><section><div><div><div>");
        for _ in 0..4 {
            html.push_str(&format!(
                "<div style='display:flex'><p>a {i}</p><p>b <b>c</b> d</p></div>\
                 <label>pick <span><div>one</div><div>two</div></span></label>"
            ));
        }
        html.push_str("</div></div></div></section></div>");
    }
    let mut v = loaded(&html);
    let step = |v: &mut View, tag: &str, style: &str| {
        v.mutate(|d| {
            let n = d.elements_by_tag(tag)[0];
            d.set_attribute(n, "style", style);
        });
        v.pump(Instant::now());
        verify(v, 0);
        v.debug_counters().last_laid_out_blocks
    };
    for width in 10..13 {
        step(&mut v, "p", &format!("width:{width}px"));
    }
    let laid_out = step(&mut v, "p", "width:20px");
    assert!(laid_out <= 4, "{laid_out} blocks laid out");
    // A block in an inline element follows that element.
    let laid_out = step(&mut v, "span", "top:7px");
    assert!((5..60).contains(&laid_out), "{laid_out} blocks laid out");
}

/// Fades and moves of every kind of box are painted without a layout where that is the same as a
/// full one, and laid out where it is not.
#[test]
fn opacity_and_transform_changes_match_a_full_layout() {
    let html = "<style>
        .flex { display: flex } .grid { display: grid; grid-template-columns: 1fr 1fr }
        .rel { position: relative } .abs { position: absolute; left: 3px; top: 4px }
        .ib { display: inline-block } .float { float: left } .half { opacity: .5 }
        .none { display: none } .contents { display: contents }
        li { display: list-item } .lt::first-letter { float: left; opacity: .3 }
        .before::before { content: 'x'; display: block; opacity: inherit; transform: inherit }
        .kid { opacity: inherit; transform: inherit }
        .gen::before { content: 'g'; opacity: var(--o, 1); transform: var(--t);
            background: var(--b) }
        .gen.block::before { display: block } .gen.flow { position: relative }
        .gen.flow::before { position: absolute; top: 2px } .gen.ib::before { display: inline-block }
        .gen.flex { display: flex } .gen.flex::before { display: flex }
        .gen.two::before, .gen.two::after { content: 'g'; display: block; opacity: var(--o, 1) }
        td { empty-cells: hide } .col { columns: 2 }
        </style>
        <div class=t>text <span class=t>in <b>line</b></span> <i class='t ib'>block <u>in</u></i></div>
        <div class='t flex'><span class=t>item</span><div class=t>item <span class=t>x</span></div>
            <img class=t width=9 height=8></div>
        <div class='t grid'><a class=t>cell</a><p class=t>cell</p></div>
        <div class='t rel'><div class='t abs'>out <div class='t abs'>of flow</div></div></div>
        <span class=half>half <i class='t ib'>block</i> <span class=t><div class=t>split</div></span></span>
        <div class=contents><p class=t>below contents</p></div>
        <span class=t>before <div class=t>split</div> after</span>
        <ul class=t><li class=t>one<li class=t>two</ul>
        <p class='t lt'>First letter</p><p class='t before'>Generated</p>
        <p class='t gen block'>block</p><p class='t gen flow'>out of flow</p>
        <p class='t gen inline'>inline</p><span class='t gen ib'>atomic</span>
        <p class='t gen flex'>flex</p><p class='t gen two'>both</p>
        <div class=t>parent <p class='kid t'>inherits</p></div>
        <table class=t><caption class=t>c</caption><tr class=t><td class=t>1</td><td class=t></td></tr></table>
        <ruby class=t>base<rt class=t>note</rt></ruby>
        <button class=t>button</button><input class=t value=v><textarea class=t>area</textarea>
        <svg class=t width=20 height=20><g class=t><rect class=t width=9 height=9 fill=red /></g></svg>
        <fieldset class=t><legend class=t>l</legend>field</fieldset>
        <div class='t col'><p class=t>one</p><p class=t>two</p></div>
        <div class='t none'>hidden</div><div class='t float'>float</div><p class=t>beside</p>
        <details class=t open><summary class=t>s</summary>d</details><hr class=t>";
    let mut v = loaded(html);
    verify(&v, 0);
    let targets: Vec<lode_dom::NodeId> = {
        let page = v.page.as_ref().unwrap();
        let d = &page.document;
        d.descendants(d.root())
            .filter(|&n| {
                d.element(n)
                    .and_then(|e| e.attr("class"))
                    .is_some_and(|c| c.split(' ').any(|c| c == "t"))
            })
            .collect()
    };
    let styles = [
        "opacity: .5",
        "opacity: .25",
        "opacity: 0",
        "opacity: 1",
        "",
        "transform: translate(3px, 4px)",
        "transform: rotate(3deg)",
        "transform: rotate(4deg) scale(2); opacity: .4",
        "transform: rotate(5deg); opacity: .6; background-color: red",
        "transform: rotate(6deg); opacity: 0; background-color: blue",
        "transform: none; opacity: .7",
        "opacity: 0",
        "--o: .5; --t: rotate(9deg)",
        "--o: .25; --t: rotate(8deg); --b: red",
        "--o: 0; --t: rotate(7deg); --b: red; opacity: .5",
        "background: linear-gradient(red, blue) 0 0/20px 20px; border: 1px solid red",
        "background: linear-gradient(red, lime) 3px 5px/20px 20px; border: 1px solid blue",
        "background: linear-gradient(red, lime) 4px 5px, url(a.png); border-radius: 3px",
        "background: linear-gradient(red, lime) 6px 5px, url(a.png); border-radius: 5px 2px",
        "background: url(b.png); box-shadow: 0 0 2px red; filter: blur(1px); outline: 1px solid",
        "background: url(b.png) 3px; box-shadow: 1px 0 3px red; filter: blur(2px)",
        "mask: linear-gradient(red, transparent) 2px; clip-path: inset(1px); translate: 3px",
        "mask: linear-gradient(red, transparent) 5px; clip-path: inset(2px); translate: 6px 1px",
        "transform-origin: 0 0; rotate: 3deg; backdrop-filter: blur(1px); border-color: red",
        "transform-origin: 9px 0; rotate: 5deg; backdrop-filter: blur(2px); border-color: lime",
    ];
    let start = v.debug_counters();
    let set = |v: &mut View, n: lode_dom::NodeId, style: &str| {
        v.mutate(|d| {
            d.set_attribute(crate::NodeHandle(n), "style", style);
        });
    };
    for (i, &n) in targets.iter().enumerate() {
        for (j, style) in styles.iter().enumerate() {
            set(&mut v, n, style);
            v.pump(Instant::now());
            verify(&v, i * 100 + j);
        }
    }
    let alone = v.debug_counters().paint_only_updates - start.paint_only_updates;
    assert!(alone > targets.len() as u64 * 4, "{alone} painted");
    // Several at a time, on top of each other.
    let mut seed = 7_u64;
    for step in 0..300 {
        for _ in 0..3 {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(99);
            let n = targets[(seed >> 33) as usize % targets.len()];
            set(&mut v, n, styles[(seed >> 13) as usize % styles.len()]);
        }
        v.pump(Instant::now());
        verify(&v, 10_000 + step);
    }
}

/// The state of form controls reaches the layout and other controls without a full restyle.
#[test]
fn form_states_match_a_full_layout() {
    let mut v = loaded(
        "<style>:checked + label { font-size: 20px } form:has(:invalid) p { opacity: .5 }
        :default { margin: 3px } :disabled { letter-spacing: 2px } :indeterminate { width: 9px }
        input:focus { color: red } select:has(option:checked) { padding: 2px }</style>
        <form><input type=checkbox id=c><label>c</label>
        <input type=radio name=r id=r1><label>one</label>
        <input type=radio name=r id=r2><label>two</label>
        <input id=t required><textarea id=a>x</textarea><p>text</p>
        <select id=s><option id=o1>1<option id=o2>2</select>
        <button id=b1>b</button><button id=b2>b</button></form>
        <div id=d></div>",
    );
    verify(&v, 0);
    let id = |v: &View, id: &str| {
        let d = &v.page.as_ref().unwrap().document;
        d.descendants(d.root())
            .find(|&n| d.element(n).and_then(|e| e.attr("id")) == Some(id))
            .unwrap()
    };
    let edits: [(&str, &str, Option<&str>); 18] = [
        ("c", "checked", Some("")),
        ("r1", "checked", Some("")),
        ("r2", "checked", Some("")),
        ("t", "value", Some("v")),
        ("t", "value", Some("")),
        ("t", "required", None),
        ("o2", "selected", Some("")),
        ("b1", "disabled", Some("")),
        ("b1", "class", Some("x")),
        ("c", "checked", None),
        ("s", "disabled", Some("")),
        ("r2", "name", Some("q")),
        ("r1", "type", Some("text")),
        ("a", "required", Some("")),
        ("s", "size", Some("2")),
        ("o2", "selected", None),
        ("b1", "disabled", None),
        ("t", "type", Some("checkbox")),
    ];
    for (i, (node, name, value)) in edits.into_iter().enumerate() {
        let n = id(&v, node);
        v.mutate(|d| match value {
            Some(value) => {
                d.set_attribute(crate::NodeHandle(n), name, value);
            }
            None => {
                d.remove_attribute(crate::NodeHandle(n), name);
            }
        });
        v.pump(Instant::now());
        verify(&v, i + 1);
    }
    // The focus, which no attribute shows.
    // (Not of a text control: the full layout has no caret.)
    for (i, node) in ["c", "r2", "c", "t", "b2", "s"].into_iter().enumerate() {
        let n = id(&v, node);
        let page = v.page.as_mut().unwrap();
        page.document.set_focus(Some(n), i % 2 == 0);
        v.pump(Instant::now());
        verify(&v, 100 + i);
    }
}

/// Generated boxes fade and move without a layout, as elements do.
#[test]
fn animated_generated_boxes_are_only_painted() {
    let mut v = loaded(
        "<style>p { position: relative }
        p::before { content: ''; position: absolute; width: 9px; height: 9px; background: red;
            opacity: var(--o); transform: translateX(var(--x)) }
        p::after { content: 'x'; display: block; opacity: var(--o) }</style>
        <p style='--o: .1; --x: 1px'>one</p><p style='--o: .1; --x: 1px'>two</p>",
    );
    let p: Vec<lode_dom::NodeId> = {
        let d = &v.page.as_ref().unwrap().document;
        d.descendants(d.root())
            .filter(|&n| d.is_element(n, "p"))
            .collect()
    };
    let start = v.debug_counters();
    for i in 0..8_u32 {
        v.mutate(|d| {
            let style = format!("--o: .{}; --x: {}px", i + 2, i + 2);
            d.set_attribute(crate::NodeHandle(p[i as usize % 2]), "style", &style);
        });
        v.pump(Instant::now());
        verify(&v, i as usize);
    }
    let end = v.debug_counters();
    assert_eq!(end.paint_only_updates - start.paint_only_updates, 8);
    assert_eq!(end.relayouts, start.relayouts);
}

/// The surface of a box with contents is painted again without a layout: gradients that move or
/// turn, shadows, filters and corners, also when a custom property gives them.
#[test]
fn animated_surfaces_are_only_painted() {
    let mut v = loaded(
        "<style>div { width: 90px; border: 1px solid; translate: 1px;
            background: linear-gradient(var(--a), red, blue) var(--x) 0/200% 100%, url(a.png);
            box-shadow: 0 0 var(--x) red; filter: blur(var(--x)); border-radius: var(--x);
            outline: var(--x) solid red; border-color: rgb(0 0 var(--n)) }</style>
        <div style='--a: 1deg; --x: 1px; --n: 1'><p>one</p>two</div>",
    );
    let div = {
        let d = &v.page.as_ref().unwrap().document;
        (d.descendants(d.root()).find(|&n| d.is_element(n, "div"))).unwrap()
    };
    let start = v.debug_counters();
    for i in 2..10_u32 {
        v.mutate(|d| {
            let style = format!("--a: {i}deg; --x: {i}px; --n: {i}; translate: {i}px");
            d.set_attribute(crate::NodeHandle(div), "style", &style);
        });
        v.pump(Instant::now());
        verify(&v, i as usize);
    }
    let end = v.debug_counters();
    assert_eq!(end.paint_only_updates - start.paint_only_updates, 8);
    assert_eq!(end.relayouts, start.relayouts);
}

/// With frame pacing, what changes within a frame is one update, and nothing is lost.
#[test]
fn paced_updates_are_one_per_frame() {
    let engine = Engine::new(EngineConfig {
        frame_pacing: true,
        ..Default::default()
    });
    let mut v = engine.create_view(ViewConfig::default(), Box::new(crate::AllowAll));
    v.load_html(
        "<style>p { width: 90px }</style><p>one</p><style id=s>i { color: red }</style>",
        Url::parse("https://a.test/").unwrap(),
    );
    let mut now = Instant::now();
    v.pump(now);
    let find = |v: &View, tag: &str| {
        let d = &v.page.as_ref().unwrap().document;
        d.descendants(d.root())
            .filter(|&n| d.is_element(n, tag))
            .last()
            .unwrap()
    };
    let (p, sheet) = (find(&v, "p"), find(&v, "style"));
    now += Duration::from_secs(1);
    let start = v.debug_counters().relayouts;
    for i in 0..5_u32 {
        v.mutate(|d| {
            let style = format!("height: {}px", 20 + i);
            d.set_attribute(crate::NodeHandle(p), "style", &style);
            if i == 2 {
                let text = d.children(crate::NodeHandle(sheet))[0];
                assert!(d.set_text(text, "p { width: 50px }"));
            }
        });
        let status = v.pump(now + Duration::from_millis(u64::from(i)));
        assert_eq!(status.next_wakeup.is_some(), i > 0, "{i}");
    }
    assert_eq!(v.debug_counters().relayouts - start, 1);
    v.pump(now + Duration::from_secs(1));
    assert_eq!(v.debug_counters().relayouts - start, 2);
    verify(&v, 0);
    // Rendering takes everything in at once.
    v.mutate(|d| {
        d.set_attribute(crate::NodeHandle(p), "style", "height: 7px");
    });
    v.render();
    assert_eq!(v.debug_counters().relayouts - start, 3);
    verify(&v, 1);
}

/// A sheet that is added, changed or removed restyles the elements it can match, and the page
/// looks as if it had been there from the start.
#[test]
fn changed_sheets_match_a_full_layout() {
    let mut v = loaded(
        "<style>p { width: 90px } .a { color: red }</style><style id=s>i { color: red }</style>
        <p class=a>one <b>two</b></p><p>three <i>four</i></p><ul><li>five<li class=a>six</ul>",
    );
    let sheet = {
        let d = &v.page.as_ref().unwrap().document;
        let mut styles = d
            .descendants(d.root())
            .filter(|&n| d.is_element(n, "style"));
        crate::NodeHandle(styles.nth(1).unwrap())
    };
    let start = v.debug_counters();
    let sheets = [
        "p { height: 30px }",
        "li { margin: 4px } .a::before { content: 'x' }",
        "@keyframes k { from { left: 1px } to { left: 2px } }",
        "",
        "b { display: block; width: 4ch } @media print { p { color: blue } }",
        "@font-face { font-family: F; src: url(f.ttf) } p { color: green }",
        "@layer x { p { height: 9px } p:has(b) { left: 1px } }",
        "p { height: 30px }",
    ];
    for (i, css) in sheets.iter().enumerate() {
        v.mutate(|d| {
            let text = d.children(sheet)[0];
            assert!(d.set_text(text, css));
        });
        v.pump(Instant::now());
        verify(&v, i);
    }
    let end = v.debug_counters();
    assert_eq!(end.restyles, start.restyles);
    assert_eq!(
        end.incremental_restyles - start.incremental_restyles,
        sheets.len() as u64
    );
    v.mutate(|d| {
        let text = d.children(sheet)[0];
        assert!(d.set_text(text, "@counter-style x { system: cyclic; symbols: y }"));
    });
    v.pump(Instant::now());
    verify(&v, sheets.len());
    assert_eq!(v.debug_counters().restyles, start.restyles + 1);
}

/// Scripts that read geometry and styles while the page parses get those of the document so far,
/// brought up to date from question to question, and the page starts from the last ones. Every
/// answer must be that of a page which asks once, and the page that of one which never asks.
#[test]
fn questions_during_the_parse_get_and_leave_what_a_full_layout_gives() {
    let asks = "<script>ask()</script>";
    let parts = [
        "<style>p{margin:0;width:100px} .w p{width:50px} p:last-child{height:30px} \
         .late~p{height:7px} #q:empty{width:9px}</style><div id=d><p>one<p>two</div>",
        "<script>document.getElementById('d').className = 'w'</script>",
        "<p id=q></p><script>document.getElementById('q').textContent = 'text here'</script>",
        "<script>document.getElementById('d').style.fontSize = '30px'</script>",
        "<style>p{font-size:20px} @media (min-width:1px){.w{padding:3px}}</style><p>three",
        "<p class=late>four<p>five<script>document.querySelector('style').remove()</script>",
        "<style>@layer a{p{border:1px solid}} @container (min-width:1px){p{height:3px}}</style>\
         <div style=container-type:inline-size><p>six</div>",
        "<script>document.getElementById('d').firstChild.remove()</script>",
        "<meta http-equiv=content-security-policy content=\"style-src 'unsafe-inline'\"><p>end",
    ];
    let head = "<title>-</title><script>var said = []; function ask() { \
        said.push([...document.querySelectorAll('p,div')].map(e => { \
        let r = e.getBoundingClientRect(), s = getComputedStyle(e); \
        return [r.x, r.y, r.width, r.height, s.fontSize, s.borderTopWidth].join() }).join(';')) \
        } function tell() { document.title = said.at(-1) }</script>";
    let load = |html: String| {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
        v.load_html(&html, Url::parse("https://a.test/").unwrap());
        v
    };
    let last = |v: &View| v.title().unwrap_or_default();
    for n in 1..=parts.len() {
        let some = &parts[..n];
        let often = load(format!(
            "{head}{}{asks}<script>tell()</script>",
            some.join(asks)
        ));
        let once = load(format!(
            "{head}{}{asks}<script>tell()</script>",
            some.concat()
        ));
        assert!(last(&often).len() > 20, "{}", last(&often));
        // The scripts that ask are elements too, but none that the sheets count.
        assert_eq!(last(&often), last(&once), "after {n} parts");
        for v in [&once, &often] {
            if let Err(e) = v.debug_check_incremental_layout() {
                panic!("after {n} parts: {e}");
            }
        }
    }
}

/// Boxes that are made of more than their own part of the document (`lode_layout` box reuse), each
/// in a section that no edit touches: what they are made of changes elsewhere, and they follow.
#[test]
fn kept_boxes_follow_what_they_are_made_of_elsewhere() {
    let mut v = loaded(
        "<style>.multi{columns:2} .all{column-span:all} .up{text-transform:uppercase} \
         .fl::first-letter{font-size:2em} .alt ruby{ruby-position:alternate} \
         .in{list-style-position:inside} .ro:read-only{color:red} \
         .count{counter-increment:n} .n::before{content:counters(n,'.')} \
         .scope{counter-reset:n}</style>\
         <main><svg width=0 height=0><defs><g id=a><rect width=5 height=5 /></g>\
         <g id=b><circle r=9 /></g></defs></svg></main>\
         <section><p>icon <svg width=20 height=20><use href=#a /></svg></p><p>x</p></section>\
         <fieldset><legend><input value=l></legend><div><p><input value=v><select><option>o\
         </select></p></div></fieldset>\
         <article><div><p class=up>i\u{307}stanbul</p><p>y</p></div></article>\
         <div class=multi><div><h2>wide</h2><p>narrow</p></div></div>\
         <div class=fl><div><p>letter</p></div></div>\
         <div class=alt><ruby>a<rt>1</rt></ruby> <ruby>b<rt>2</rt></ruby></div>\
         <ul class=in><li><div>item</div></li><li>two</li></ul>\
         <div class=scope><div><p class=n>1</p><p class=n>2</p></div></div>\
         <aside><p>late</p></aside><p>end</p>",
    );
    fn tagged<'a>(
        d: &'a lode_dom::Document,
        tag: &'a str,
    ) -> impl Iterator<Item = lode_dom::NodeId> + 'a {
        let all = d.descendants(d.root());
        all.filter(move |&n| d.element(n).is_some_and(|e| &*e.name == tag))
    }
    fn nth(d: &lode_dom::Document, tag: &str, n: usize) -> lode_dom::NodeId {
        tagged(d, tag).nth(n).unwrap()
    }
    fn last(d: &lode_dom::Document) -> lode_dom::NodeId {
        tagged(d, "p").last().unwrap()
    }
    fn first(d: &lode_dom::Document, tag: &str) -> lode_dom::NodeId {
        nth(d, tag, 0)
    }
    fn by_class(d: &lode_dom::Document, class: &str) -> lode_dom::NodeId {
        let all = d.descendants(d.root());
        let mut all = all.filter(|&n| d.element(n).is_some_and(|e| e.attr("class") == Some(class)));
        all.next().unwrap()
    }
    let edits: Vec<fn(&mut lode_dom::Document)> = vec![
        // What an icon shows: its element gets another name, comes back, and goes.
        |d| {
            let g = first(d, "g");
            d.set_attribute(g, "id", "c");
        },
        |d| {
            let g = nth(d, "g", 1);
            d.set_attribute(g, "id", "a");
        },
        |d| {
            let g = first(d, "g");
            d.set_attribute(g, "id", "a");
        },
        |d| {
            let g = first(d, "g");
            d.detach(g);
        },
        |d| {
            let main = first(d, "main");
            d.detach(main);
        },
        // Controls that a fieldset disables, and the first legend, which it does not.
        |d| {
            let f = first(d, "fieldset");
            d.set_attribute(f, "disabled", "");
        },
        |d| {
            let (f, l) = (first(d, "fieldset"), first(d, "legend"));
            let other = d.create_element("legend", vec![]);
            d.insert_before(f, other, Some(l)).unwrap();
        },
        |d| {
            let (f, l) = (first(d, "fieldset"), first(d, "article"));
            let inside = d.children(f).collect::<Vec<_>>();
            for c in inside {
                d.append_child(l, c).unwrap();
            }
        },
        // The language of what is in capitals.
        |d| {
            let a = first(d, "article");
            d.set_attribute(a, "lang", "tr");
        },
        |d| {
            let a = first(d, "article");
            d.remove_attribute(a, "lang");
        },
        // An element across the columns moves out of them and back.
        |d| {
            let h = first(d, "h2");
            d.set_attribute(h, "class", "all");
        },
        |d| {
            let (h, a) = (first(d, "h2"), first(d, "aside"));
            d.append_child(a, h).unwrap();
        },
        |d| {
            let (h, m) = (first(d, "h2"), by_class(d, "multi"));
            let to = d.children(m).next().unwrap();
            d.append_child(to, h).unwrap();
        },
        // Whose first letter it is.
        |d| {
            let fl = by_class(d, "fl");
            let p = d.create_element("p", vec![]);
            let t = d.create_text("before");
            d.append_child(p, t).unwrap();
            let first = d.children(fl).next().unwrap();
            d.insert_before(fl, p, Some(first)).unwrap();
        },
        |d| {
            let fl = by_class(d, "fl");
            let first = d.children(fl).next().unwrap();
            d.detach(first);
        },
        |d| {
            let fl = by_class(d, "fl");
            d.set_attribute(fl, "class", "none");
        },
        // Nested ruby.
        |d| {
            let (a, b) = (nth(d, "ruby", 0), nth(d, "ruby", 1));
            d.append_child(a, b).unwrap();
        },
        |d| {
            let (a, b) = (first(d, "aside"), nth(d, "ruby", 1));
            d.append_child(a, b).unwrap();
        },
        // Markers in the first line.
        |d| {
            let ul = first(d, "ul");
            d.set_attribute(ul, "class", "out");
        },
        |d| {
            let ul = first(d, "ul");
            d.set_attribute(ul, "class", "in");
        },
        |d| {
            let ul = first(d, "ul");
            let last = d.children(ul).nth(1).unwrap();
            d.detach(last);
        },
        // Counters: one more around, another value, none.
        |d| {
            let (s, a) = (by_class(d, "scope"), first(d, "aside"));
            d.set_attribute(a, "class", "scope");
            d.append_child(a, s).unwrap();
        },
        |d| {
            let a = first(d, "aside");
            let p = d.children(a).next().unwrap();
            d.set_attribute(p, "class", "count");
        },
        |d| {
            let a = first(d, "aside");
            d.remove_attribute(a, "class");
        },
    ];
    for (step, edit) in edits.into_iter().enumerate() {
        v.mutate(|d| edit(d.doc));
        v.pump(Instant::now());
        verify(&v, step);
        // And once more with the boxes of this pass, but for the last paragraph.
        v.mutate(|d| {
            let d = &mut *d.doc;
            let p = last(d);
            let t = d.children(p).next().unwrap();
            assert!(d.set_text(t, if step % 2 == 0 { "end again" } else { "end" }));
        });
        v.pump(Instant::now());
        verify(&v, step);
    }
}
