//! Stack budget of the recursive layout: `MAX_DEPTH` levels of every kind of nesting must lay out
//! on a small thread stack in a debug build (see `docs/SECURITY_MODEL.md`).

use super::*;

/// Nests `MAX_DEPTH + 1` boxes of `display` (each with a text sibling, `columns` columns when
/// set) and lays them out on a thread with a `stack` byte stack.
fn nested(display: Display, columns: Option<u32>, stack: usize) -> bool {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let mut d = Doc::new();
            let (_, body) = d.html_body();
            let mut parent = body;
            for _ in 0..crate::MAX_DEPTH + 1 {
                d.text(parent, "a b ");
                parent = d.el(
                    parent,
                    "div",
                    ComputedStyle {
                        display,
                        padding: Edges::all(LP::Px(1.0)),
                        column_count: columns,
                        ..ComputedStyle::default()
                    },
                );
            }
            d.text(parent, "bottom");
            assert_finite_box(d.layout().root.as_ref().unwrap());
        })
        .expect("spawn")
        .join()
        .is_ok()
}

const KINDS: [(&str, Display, Option<u32>); 8] = [
    ("table", Display::Table, None),
    ("inline-table", Display::InlineTable, None),
    ("table-cell", Display::TableCell, None),
    ("grid", Display::Grid, None),
    ("flex", Display::Flex, None),
    ("block", Display::Block, None),
    ("inline-block", Display::InlineBlock, None),
    ("multicol", Display::Block, Some(2)),
];

#[test]
fn maximum_nesting_fits_in_the_stack_budget() {
    // The budget is 1.5 MiB (25% below the 2 MiB default of a spawned thread); a debug build
    // needs at most about 1.2 MiB for the deepest kind (`inline-table`, 4.7 KiB a level).
    const KIB: usize = 1500;
    for (name, display, columns) in KINDS {
        assert!(
            nested(display, columns, KIB * 1024),
            "{name} nesting overflowed a {KIB} KiB stack"
        );
    }
}
