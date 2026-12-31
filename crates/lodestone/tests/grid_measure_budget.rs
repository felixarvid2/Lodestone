//! The nested grid measuring budget (`MAX_GRID_MEASURE_WORK`) must not change the layout of
//! ordinary large grids: a flat grid of many cards and a grid of cards that each hold a small
//! grid keep every row's height.

use lodestone::{AllowAll, Engine, EngineConfig, Url, ViewConfig, ViewEvent};

/// The rounded top and height of the last `.c` card, for a three-column
/// grid of `cards` cards of `inner` lines each, optionally laid out by an inner grid.
fn last_card(cards: usize, inner: usize, nested: bool) -> (i64, i64) {
    let lines = "<div><span>Product name</span> <b>9.99</b></div>".repeat(inner);
    let card = if nested {
        format!(
            "<div class=c><div style='display:grid;grid-template-columns:1fr 1fr'>{lines}</div></div>"
        )
    } else {
        format!("<div class=c>{lines}</div>")
    };
    let html = format!(
        "<!DOCTYPE html><body style='margin:0;font:16px/18px sans-serif'>\
         <div style='display:grid;grid-template-columns:repeat(3,1fr)'>{}</div><script>
         const r = document.querySelector('.c:last-child').getBoundingClientRect();
         console.log(Math.round(r.top) + ' ' + Math.round(r.height));
         </script>",
        card.repeat(cards)
    );
    // Page scripts need the stack of the shell's main thread.
    let run = move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let mut v = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
        v.load_html(&html, Url::parse("https://a.test/").unwrap());
        // Parsing and the script may take several turns on a busy machine.
        for _ in 0..10_000 {
            v.pump(std::time::Instant::now());
            for e in v.drain_events() {
                match e {
                    ViewEvent::Console { message, .. } => return message,
                    ViewEvent::ScriptError { message } => panic!("{message}"),
                    _ => {}
                }
            }
        }
        panic!("no console line");
    };
    let line = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
    let (top, zero) = line.split_once(' ').expect("two numbers");
    (top.parse().unwrap(), zero.parse().unwrap())
}

// Both pages lay out well over 30 000 units of measuring work, where a budget that charged
// every grid measurement cut the later rows to zero height.

#[test]
fn a_large_flat_grid_keeps_every_row() {
    // 300 cards of 20 lines of 18px: 100 rows of 360px, the last card at 99 * 360.
    assert_eq!(last_card(300, 20, false), (99 * 360, 360));
}

#[test]
fn a_large_grid_of_cards_with_inner_grids_keeps_every_row() {
    // 300 cards whose 24 lines sit in a two-column inner grid (12 rows, each line possibly
    // wrapped in the narrow inner columns): every row as tall as the last card.
    let (top, height) = last_card(300, 24, true);
    assert!(height >= 12 * 18, "card height {height}");
    assert_eq!(top, 99 * height);
}
