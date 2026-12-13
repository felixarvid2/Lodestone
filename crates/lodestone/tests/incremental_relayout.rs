//! Reductions of mismatches the `relayout` fuzz target (`crates/lode-fuzz`) found between an
//! incremental rendering update and a layout from scratch.

use std::time::Instant;

use lodestone::{AllowAll, Engine, EngineConfig, Url, View, ViewConfig};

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
/// holds only the reference: the restyle finds the styles unchanged and the rendering update
/// stops without a layout, so the old generated text stays.
#[test]
#[ignore = "an attribute read by attr() in generated content does not invalidate layout"]
fn attr_in_generated_content_follows_the_attribute() {
    let mut v = loaded("<style>p::after { content: attr(title) }</style><p title=t>x</p>");
    v.mutate(|d| {
        let p = d.elements_by_tag("p")[0];
        d.set_attribute(p, "title", "tt");
    });
    v.pump(Instant::now());
    v.debug_check_incremental_layout().unwrap();
}
