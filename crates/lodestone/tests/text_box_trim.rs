//! End to end, on painted pixels: `text-box-trim` and `text-box-edge` trim the leading above
//! the cap height and below the baseline of a button label (CSS Inline Layout 3 §6).

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(html: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 160,
            height: 120,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(html, Url::parse("https://example.test/").unwrap());
    view.render()
}

fn blue(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i] < 64 && f.rgba[i + 1] < 64 && f.rgba[i + 2] > 192
}

fn dark(f: &Frame, x: u32, y: u32) -> bool {
    let i = ((y * f.width + x) * 4) as usize;
    f.rgba[i] < 80 && f.rgba[i + 1] < 80 && f.rgba[i + 2] < 80
}

/// The `(top, bottom)` rows with blue background pixels in column `x`.
fn blue_rows(f: &Frame, x: u32) -> Option<(u32, u32)> {
    let mut rows = (0..f.height).filter(|&y| blue(f, x, y));
    let first = rows.next()?;
    Some((first, rows.next_back().unwrap_or(first)))
}

/// The `(top, bottom)` rows with dark text ink in the button's area.
fn ink_rows(f: &Frame) -> (u32, u32) {
    let mut top = u32::MAX;
    let mut bottom = 0;
    for y in 0..f.height {
        for x in 0..120 {
            if dark(f, x, y) {
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    assert!(top != u32::MAX, "no text ink");
    (top, bottom)
}

const BASE: &str = "body{margin:0;background:#fff}\
button{appearance:none;display:block;width:120px;margin:0;padding:0;border:0;\
background:#00f;color:#000;font:32px/48px sans-serif}";

fn page(style: &str) -> String {
    format!("<!DOCTYPE html><style>{BASE}</style><button style=\"{style}\">H</button>")
}

#[test]
fn trimming_a_button_label_removes_the_leading_and_the_descender_space() {
    let plain = render(&page(""));
    let (pt, pb) = blue_rows(&plain, 8).expect("untrimmed background");
    assert!(pb - pt + 1 >= 46, "untrimmed button {pt}..{pb}");
    let (ink_top, _) = ink_rows(&plain);
    // With `line-height: 48px` the 32px font (ascent 30, descent 8) has 5px half-leading
    // above and below; the cap is about 23px high, so the ink starts about 12px down.
    assert!(ink_top >= 8, "untrimmed ink top {ink_top}");

    let trimmed = render(&page("text-box: trim-both cap alphabetic"));
    let (tt, tb) = blue_rows(&trimmed, 8).expect("trimmed background");
    // The button's height is the cap height (about 23.3px): the half-leading, the descent
    // and the space above the cap height are gone.
    assert!(tb - tt < 25, "trimmed button {tt}..{tb}");
    assert!(
        tb < pt || tb - tt + 1 < pb - pt - 15,
        "trimmed {tt}..{tb} vs plain {pt}..{pb}"
    );
    let (t_ink_top, _) = ink_rows(&trimmed);
    // The cap height sits at the top edge of the button.
    assert!(t_ink_top <= 2, "trimmed ink top {t_ink_top}");
}

#[test]
fn trim_start_only_moves_the_label_up_and_leaves_the_bottom() {
    let plain = render(&page(""));
    let (_, p_bottom) = blue_rows(&plain, 8).expect("background");
    let start = render(&page("text-box-trim: trim-start; text-box-edge: text text"));
    let (_, s_bottom) = blue_rows(&start, 8).expect("background");
    // `text-box-edge: text` removes only the 5px half-leading above the first line.
    assert!(s_bottom + 1 < p_bottom, "{s_bottom} vs {p_bottom}");
    let (ink_top, _) = ink_rows(&start);
    assert!((4..=9).contains(&ink_top), "ink top {ink_top}");
}

#[test]
fn vertical_trim_takes_leading_off_the_column_not_its_inline_extent() {
    for mode in ["vertical-lr", "vertical-rl"] {
        let bounds = |trim: &str| {
            let f = render(&format!(
                "<style>body{{margin:0}}div{{writing-mode:{mode};height:90px;font:32px/60px sans-serif;background:blue;text-box-trim:{trim};text-box-edge:cap alphabetic}}</style><div>H</div>"
            ));
            let xs: Vec<_> = (0..f.width).filter(|x| blue(&f, *x, 75)).collect();
            let x = xs[xs.len() / 2];
            (xs.len(), blue_rows(&f, x).unwrap())
        };
        let (w, h) = bounds("none");
        let (tw, th) = bounds("trim-both");
        assert_eq!(h, th, "{mode}");
        assert!(w >= 58 && tw > 10 && tw < w - 10, "{mode}: {w} {tw}");
    }
}

#[test]
fn line_fit_edge_supplies_the_default_trimming_edge() {
    let blue_height = |style: &str| {
        let f = render(&page(style));
        let (top, bottom) = blue_rows(&f, 8).expect("background");
        bottom - top + 1
    };
    let plain = blue_height("");
    let explicit = blue_height("text-box: trim-both cap alphabetic; text-box-edge: cap alphabetic");
    let implied = blue_height("text-box: trim-both; line-fit-edge: cap alphabetic");
    assert_eq!(implied, explicit);
    assert!(implied < plain - 15, "implied {implied} vs plain {plain}");
    // `leading` reads as `text` for trimming: only the half-leading goes.
    let leading = blue_height("text-box: trim-both; line-fit-edge: leading");
    let text = blue_height("text-box-trim: trim-both; text-box-edge: text text");
    assert_eq!(leading, text);
    assert!(leading < plain && leading > implied);
}

#[test]
fn ideographic_edges_use_the_fallback_metrics_and_trim() {
    let blue_height = |style: &str| {
        let f = render(&page(style));
        let (top, bottom) = blue_rows(&f, 8).expect("background");
        bottom - top + 1
    };
    let plain = blue_height("");
    let text = blue_height("text-box-trim: trim-both; text-box-edge: text text");
    // The bundled faces have no BASE ideographic entries and no 永 glyph, so the
    // ideographic edges fall back to the ascent and descent, the same as `text`.
    for style in [
        "text-box: trim-both ideographic ideographic",
        "text-box: trim-both ideographic-ink ideographic-ink",
        "text-box-trim: trim-both; line-fit-edge: ideographic",
        "text-box-trim: trim-both; line-fit-edge: ideographic-ink",
    ] {
        let trimmed = blue_height(style);
        assert_eq!(trimmed, text, "{style}");
        assert!(trimmed < plain, "{style}");
    }
}
