//! Reductions of mismatches the `relayout` fuzz target (`crates/lode-fuzz`) found between an
//! incremental rendering update and a layout from scratch.

use std::time::Instant;

use lodestone::{AllowAll, DomEditor, Engine, EngineConfig, NodeHandle, Url, View, ViewConfig};

fn loaded(html: &str) -> View {
    let e = Engine::new(EngineConfig::default());
    let mut v = e.create_view(
        ViewConfig {
            width: 300,
            height: 150,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://fuzz.test/").unwrap());
    v.drain_events();
    v.debug_check_incremental_layout().unwrap();
    v
}

/// `content: attr(title)` reads the attribute when boxes are generated, but the computed style
/// holds only the reference: the restyle finds the styles unchanged, so the attribute change
/// itself must ask for a layout, or the old generated text stays.
#[test]
fn attr_in_generated_content_follows_the_attribute() {
    let mut v = loaded("<style>p::after { content: attr(title) }</style><p title=t>x</p>");
    v.mutate(|d| {
        let p = d.elements_by_tag("p")[0];
        d.set_attribute(p, "title", "tt");
    });
    v.pump(Instant::now());
    v.debug_check_incremental_layout().unwrap();
}

/// Loads `html`, applies `edit` to its first `tag` element, renders, checks the kept layout
/// against one from scratch and returns how many layouts the edit caused.
fn relayouts_after(
    html: &str,
    tag: &str,
    edit: impl FnOnce(&mut DomEditor<'_>, NodeHandle),
) -> u64 {
    let mut v = loaded(html);
    let before = v.debug_counters().relayouts;
    v.mutate(|d| {
        let el = d.elements_by_tag(tag)[0];
        edit(d, el);
    });
    v.pump(Instant::now());
    v.debug_check_incremental_layout().unwrap();
    v.debug_counters().relayouts - before
}

#[test]
fn attr_in_before_follows_a_style_only_attribute() {
    // `class`, `id` and `data-*` only restyle, and no selector reads these values.
    for (name, value) in [("class", "longer"), ("id", "other"), ("data-x", "longer")] {
        let html =
            format!("<style>p::before {{ content: attr({name}) \" \" }}</style><p {name}=v>x</p>");
        let n = relayouts_after(&html, "p", |d, p| {
            d.set_attribute(p, name, value);
        });
        assert_eq!(n, 1, "{name}");
    }
}

#[test]
fn attr_of_the_style_attribute_follows_it() {
    // The new declaration changes no computed value, so only the generated text differs.
    let n = relayouts_after(
        "<style>p::after { content: attr(style) }</style><p style='display: block'>x</p>",
        "p",
        |d, p| {
            d.set_attribute(p, "style", "display: block; ");
        },
    );
    assert_eq!(n, 1);
}

#[test]
fn attr_in_marker_follows_the_attribute() {
    for position in ["outside", "inside"] {
        let html = format!(
            "<style>li {{ list-style-position: {position} }} li::marker {{ content: attr(title) }}\
             </style><ul><li title=t>x</li></ul>"
        );
        let n = relayouts_after(&html, "li", |d, li| {
            d.set_attribute(li, "title", "a longer marker");
        });
        assert_eq!(n, 1, "{position}");
    }
}

#[test]
fn attr_in_generated_content_follows_an_added_or_removed_attribute() {
    let css = "<style>p::after { content: \"[\" attr(title) \"]\" }</style>";
    let n = relayouts_after(&format!("{css}<p>x</p>"), "p", |d, p| {
        d.set_attribute(p, "title", "added");
    });
    assert_eq!(n, 1, "added");
    let n = relayouts_after(&format!("{css}<p title=gone>x</p>"), "p", |d, p| {
        d.remove_attribute(p, "title");
    });
    assert_eq!(n, 1, "removed");
}

#[test]
fn attr_in_generated_content_with_a_paint_only_change_in_the_same_update() {
    let n = relayouts_after(
        "<style>p::after { content: attr(title) }</style><div>y</div><p title=t>x</p>",
        "p",
        |d, p| {
            d.set_attribute(p, "title", "tt");
            let div = d.elements_by_tag("div")[0];
            d.set_attribute(div, "style", "background-color: red");
        },
    );
    assert_eq!(n, 1);
}

#[test]
fn an_attribute_that_generated_content_does_not_read_lays_out_nothing() {
    let n = relayouts_after(
        "<style>p::after { content: attr(title) }</style><p title=t data-y=1>x</p>",
        "p",
        |d, p| {
            d.set_attribute(p, "data-y", "2");
            d.set_attribute(p, "id", "i");
        },
    );
    assert_eq!(n, 0);
    // Another element's attribute of the same name.
    let n = relayouts_after(
        "<style>p::after { content: attr(title) }</style><p>x</p><div title=t>y</div>",
        "div",
        |d, div| {
            d.set_attribute(div, "title", "tt");
        },
    );
    assert_eq!(n, 0);
}

/// `dir=auto` takes the direction from the text, so a text edit below it changes the element's
/// style. In a document the incremental restyle does not handle (here a `::first-line` rule) the
/// restyle gives up, and that must restyle everything although the edit was text only.
#[test]
fn text_under_dir_auto_restyles_where_the_incremental_restyle_gives_up() {
    for extra in ["p::first-line { color: red }", ""] {
        let html = format!("<style>{extra}</style><div dir=auto><p>abc</p></div><p>x</p>");
        let mut v = loaded(&html);
        v.mutate(|d| {
            let p = d.elements_by_tag("p")[0];
            let t = d.children(p)[0];
            d.set_text(t, "שלום");
        });
        v.pump(Instant::now());
        v.debug_check_incremental_layout().unwrap();
    }
}

/// A text edit that no style reads restyles nothing, even in a document the incremental restyle
/// does not handle.
#[test]
fn text_without_dir_auto_lays_out_without_restyling() {
    let mut v = loaded("<style>p::first-line { color: red }</style><p>abc</p><p>x</p>");
    let before = v.debug_counters();
    v.mutate(|d| {
        let p = d.elements_by_tag("p")[0];
        let t = d.children(p)[0];
        d.set_text(t, "שלום");
    });
    v.pump(Instant::now());
    v.debug_check_incremental_layout().unwrap();
    let after = v.debug_counters();
    assert_eq!(after.restyles, before.restyles);
    assert_eq!(after.relayouts, before.relayouts + 1);
}

/// A sticky box with a `bottom` inset below the fold is painted at the bottom of the viewport:
/// the check paints the layout from scratch with the same sticky offsets.
#[test]
fn a_sticky_box_moved_at_the_scroll_position_matches_a_layout_from_scratch() {
    let mut v = loaded(
        "<div style='height:300px'></div><p>a</p>\
         <p style='position: sticky; bottom: 2px'>b</p>",
    );
    v.mutate(|d| {
        let p = d.elements_by_tag("p")[0];
        let t = d.children(p)[0];
        d.set_text(t, "a longer text");
    });
    v.pump(Instant::now());
    v.debug_check_incremental_layout().unwrap();
}

/// The relayout fuzzer's seed 122330, iteration 19389. A style read left
/// work for the next layout, then the host repeated its current size.
#[test]
fn same_viewport_finishes_edits_without_forcing_another_layout() {
    let mut v = loaded("<style>p {height:200px} p.tall {height:400px}</style><p>word</p>");
    let size = v.viewport();
    let height = v.document_height();
    let before = v.debug_counters().relayouts;
    v.mutate(|d| {
        let p = d.elements_by_tag("p")[0];
        d.set_attribute(p, "class", "tall");
    });
    assert!(v.debug_read_styles(false).unwrap());
    v.resize(size);
    v.debug_check_incremental_layout().unwrap();
    assert_eq!(v.document_height(), height + 200.0);
    assert_eq!(v.debug_counters().relayouts, before + 1);
    v.resize(size);
    assert_eq!(v.debug_counters().relayouts, before + 1);
    assert!(v.drain_events().is_empty());
}

/// The relayout fuzzer's seed 15985, iteration 7172. Container queries make a style read lay out,
/// so that only the paint is left when the host repeats its current size.
#[test]
fn same_viewport_paints_what_a_style_read_laid_out() {
    let mut v = loaded(
        "<style>div {container-type:inline-size} @container (width < 40px) {p {height:6px}}</style>\
         <div><p>word</p></div>",
    );
    let size = v.viewport();
    v.mutate(|d| {
        let t = d.children(d.elements_by_tag("p")[0])[0];
        d.set_text(t, "another word");
    });
    assert!(!v.debug_read_styles(false).unwrap());
    v.resize(size);
    v.debug_check_incremental_layout().unwrap();
    assert!(v.drain_events().is_empty());
}

#[test]
fn same_sanitized_size_applies_pending_dom_edits_and_preserves_zoom() {
    let mut v = loaded("<p style='height:250px'>word</p>");
    v.set_zoom(1.5);
    v.drain_events();
    let size = v.viewport();
    let height = v.document_height();
    v.mutate(|d| {
        let p = d.elements_by_tag("p")[0];
        d.set_attribute(p, "style", "height:350px");
    });
    v.resize(ViewConfig {
        scale_factor: f32::NAN,
        ..size
    });
    v.debug_check_incremental_layout().unwrap();
    assert_eq!(v.document_height(), height + 100.0);
    assert_eq!(v.effective_scale(), 1.5);
    assert!(v.drain_events().is_empty());
}

/// An `if(style(--v: ...))` condition in generated content depends on a custom property: a
/// change on an ancestor restyles the subtree and regenerates the chosen content.
#[test]
fn if_custom_property_in_generated_content_follows_it() {
    let html = "<style>:root { --v: one } p { font-size: 32px } \
                p::before { content: if(style(--v: two): 'tt'; else: 'x') }</style><p>x</p>";
    let mut v = loaded(html);
    let before = v.render();
    v.mutate(|d| {
        let html = d.elements_by_tag("html")[0];
        d.set_attribute(html, "style", "--v: two");
    });
    v.pump(Instant::now());
    v.debug_check_incremental_layout().unwrap();
    let after = v.render();
    assert_ne!(before.rgba, after.rgba, "the generated content changed");
}
