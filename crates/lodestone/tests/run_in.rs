//! End to end: `display: run-in` (CSS Display 3 §5) on adversarial input.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig};

/// A long list of run-in boxes, each running into the block after it, is resolved in one
/// linear pass over the children: before, every run-in was taken out of the list with
/// `Vec::remove`, which made the box generation of such a list quadratic (40 000 pairs took
/// about ten times as long as 40 000 plain block pairs in a release build).
#[test]
fn many_run_ins_are_resolved_in_linear_time() {
    let mut body = String::new();
    for _ in 0..20_000 {
        body.push_str("<span style='display:run-in'>a</span> <div>b</div>");
    }
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: 100,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let start = std::time::Instant::now();
    view.load_html(
        &format!("<!DOCTYPE html><body style='margin:0'>{body}"),
        Url::parse("https://example.test/").unwrap(),
    );
    let _ = view.render();
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}
