//! End to end: the math functions `round()`, `mod()`, `rem()`, `abs()` and `sign()` resolve
//! against the percentage basis at layout time.

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig};

fn render(body: &str) -> Frame {
    let engine = Engine::new(EngineConfig::default());
    let mut view = engine.create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    view.load_html(
        &format!(
            "<!DOCTYPE html><body style='margin:0;background:#fff'>\
             <style>.r{{background:#f00}}</style>{body}"
        ),
        Url::parse("https://example.test/").unwrap(),
    );
    view.render()
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

/// The (min x, max x, min y, max y) of the red pixels.
fn red(f: &Frame) -> Option<(u32, u32, u32, u32)> {
    let mut out: Option<(u32, u32, u32, u32)> = None;
    for y in 0..f.height {
        for x in 0..f.width {
            if px(f, x, y)[..3] == [255, 0, 0] {
                let (x0, x1, y0, y1) = out.unwrap_or((x, x, y, y));
                out = Some((x0.min(x), x1.max(x), y0.min(y), y1.max(y)));
            }
        }
    }
    out
}

fn width(decl: &str) -> u32 {
    let f = render(&format!("<div class=r style='{decl};height:10px'></div>"));
    let (x0, x1, _, _) = red(&f).expect("the box paints");
    assert_eq!(x0, 0);
    x1 + 1
}

#[test]
fn round_resolves_against_the_percentage_basis_at_layout_time() {
    // 33% of 400 is 132px: up and nearest to 140px and 130px.
    assert_eq!(width("width:round(up, 33%, 10px)"), 140);
    assert_eq!(width("width:round(nearest, 33%, 10px)"), 130);
    assert_eq!(width("width:round(down, 33%, 10px)"), 130);
    assert_eq!(width("width:round(to-zero, 33%, 10px)"), 130);
    // 10% of 400 is 40px: up to 42px, plus 1px.
    assert_eq!(width("width:calc(round(up, 10%, 7px) + 1px)"), 43);
    // A nested block's percentage basis is its parent's content width.
    let f = render(
        "<div style='width:200px'>\
         <div class=r style='width:round(up, 25%, 7px);height:10px'></div></div>",
    );
    let (_, x1, _, _) = red(&f).expect("the box paints");
    assert_eq!(x1 + 1, 56);
}

#[test]
fn mod_rem_abs_and_sign_resolve_at_layout_time() {
    // 400 mod 37 and 400 rem 37 are both 30px.
    assert_eq!(width("width:mod(100%, 37px)"), 30);
    assert_eq!(width("width:rem(100%, 37px)"), 30);
    // |-200px + 260px| is 60px.
    assert_eq!(width("width:abs(-50% + 260px)"), 60);
    // sign(-100) is -1: 100px - 20px.
    assert_eq!(width("width:calc(sign(100% - 500px) * 20px + 100px)"), 80);
    // `abs()` of a percentage alone is the percentage.
    assert_eq!(width("width:abs(-50%)"), 200);
}
