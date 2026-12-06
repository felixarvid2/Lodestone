//! The rasterization counters of `View::debug_counters` and the display-list index
//! (`docs/design/PHASE6_NETWORK_INPUT.md` M3.11): a viewport of a long page visits only a
//! small part of the display list.

use lodestone::{AllowAll, Engine, EngineConfig, InputEvent, Url, ViewConfig};

#[test]
fn a_raster_of_a_long_page_visits_few_items() {
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view(
        ViewConfig {
            width: 300,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let mut html = String::from("<body style='margin:0'>");
    for i in 0..2000 {
        html.push_str(&format!(
            "<div style='height:20px;background:#{:06x}'>row {i}</div>",
            (i * 7919) % 0xffffff
        ));
    }
    v.load_html(&html, Url::parse("https://example.test/").unwrap());
    assert_eq!(v.debug_counters().rasters, 0);
    let _ = v.render();
    let c = v.debug_counters();
    assert_eq!(c.rasters, 1);
    assert!(c.last_raster_items_visited > 0);
    assert!(c.last_raster_items_visited < 100, "{c:?}");
    v.send_input(InputEvent::Wheel { delta_y: 20_000.0 });
    let _ = v.render();
    let d = v.debug_counters();
    assert_eq!(d.rasters, 2);
    assert!(d.last_raster_items_visited < 100, "{d:?}");
    assert_eq!(
        d.raster_items_visited,
        c.last_raster_items_visited + d.last_raster_items_visited
    );
}
