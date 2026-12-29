//! `shape-outside` and `shape-margin` on floats (CSS Shapes 1 §3, §4): line boxes wrap around
//! circles, ellipses, insets and reference boxes instead of the float's margin box.
//!
//! Fake metrics at 16px: 8px per character, a line is 19.2px tall. The viewport is 800px wide.

use lode_css::{
    BasicShape, BorderRadius, Color, ComputedStyle, Float, GeometryBox, Gradient,
    GradientDirection, GradientItem, GradientKind, GradientPoint, GradientPosition,
    LengthPercentage as LP, LengthPercentageAuto as LPA, ShapeCommand, ShapeOutside,
    ShapeOutsideImage, ShapeRadius,
};
use std::sync::Arc;

use super::*;

fn with(mut s: ComputedStyle, f: impl FnOnce(&mut ComputedStyle)) -> ComputedStyle {
    f(&mut s);
    s
}

fn float(side: Float, w: f32, h: f32) -> ComputedStyle {
    with(block(), |s| {
        s.float = side;
        s.width = LPA::Px(w);
        s.height = LPA::Px(h);
    })
}

fn shape_style(shape: Option<BasicShape>, reference_box: GeometryBox) -> ShapeOutside {
    ShapeOutside {
        shape,
        reference_box,
        image: None,
    }
}

fn circle(r: f32, cx: f32, cy: f32) -> BasicShape {
    BasicShape::Circle {
        radius: ShapeRadius::Length(LP::Px(r)),
        x: LP::Px(cx),
        y: LP::Px(cy),
    }
}

fn ellipse(rx: f32, ry: f32, cx: f32, cy: f32) -> BasicShape {
    BasicShape::Ellipse {
        rx: ShapeRadius::Length(LP::Px(rx)),
        ry: ShapeRadius::Length(LP::Px(ry)),
        x: LP::Px(cx),
        y: LP::Px(cy),
    }
}

fn inset(t: f32, r: f32, b: f32, l: f32) -> BasicShape {
    BasicShape::Inset {
        top: LP::Px(t),
        right: LP::Px(r),
        bottom: LP::Px(b),
        left: LP::Px(l),
        radius: Box::new(BorderRadius::ZERO),
    }
}

fn polygon(evenodd: bool, points: &[(f32, f32)]) -> BasicShape {
    BasicShape::Polygon {
        evenodd,
        points: points
            .iter()
            .map(|&(x, y)| (LP::Px(x), LP::Px(y)))
            .collect(),
    }
}

fn line_rects(b: &LayoutBox) -> Vec<(f32, f32, f32)> {
    b.lines
        .iter()
        .map(|l| (l.rect.x, l.rect.y, l.rect.width))
        .collect()
}

fn words(n: usize) -> String {
    vec!["aaaaaaaaa"; n].join(" ")
}

/// A left float `w` x `h` with `shape` around it and a paragraph of `n` words beside it.
fn setup(
    side: Float,
    (w, h): (f32, f32),
    shape: Option<BasicShape>,
    reference_box: GeometryBox,
    margin: f32,
    n: usize,
) -> (LayoutTree, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(float(side, w, h), |s| {
            s.shape_outside = Some(Arc::new(shape_style(shape, reference_box)));
            s.shape_margin = LP::Px(margin);
        }),
    );
    let p = d.el(body, "div", block());
    d.text(p, &words(n));
    (d.layout(), p)
}

#[test]
fn a_line_starts_at_the_edge_of_a_circle_shape() {
    // 100 x 100 float at the left; a circle of radius 50 centred at (50, 50).
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(circle(50.0, 50.0, 50.0)),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    // Line 0 (y 0 .. 19.2): the circle's right edge at y = 19.2 is
    // 50 + sqrt(50^2 - 30.8^2) = 89.390...
    let x0 = 50.0 + (50.0f32.powi(2) - 30.8f32.powi(2)).sqrt();
    assert!(approx(r[0].0, x0), "line 0: {:?}, want x {x0}", r[0]);
    assert!(approx(r[0].2, 800.0 - x0), "{:?}", r[0]);
    // Line 2 (y 38.4 .. 57.6) crosses the widest part: the float's right edge, 100.
    assert!(approx(r[2].0, 100.0) && approx(r[2].2, 700.0), "{:?}", r[2]);
    // Line 5 (y 96 .. 115.2) still reaches the bottom tip of the circle.
    let x5 = 50.0 + (50.0f32.powi(2) - 46.0f32.powi(2)).sqrt();
    assert!(approx(r[5].0, x5), "line 5: {:?}, want x {x5}", r[5]);
    // Line 6 is below the circle: the full width again.
    assert!(approx(r[6].0, 0.0) && approx(r[6].2, 800.0), "{:?}", r[6]);
}

#[test]
fn a_right_float_circle_shortens_the_lines_from_the_right() {
    let (t, p) = setup(
        Float::Right,
        (100.0, 100.0),
        Some(circle(50.0, 50.0, 50.0)),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    // The float's margin box is at x 700 .. 800; the circle is centred at 750.
    let left = 750.0 - (50.0f32.powi(2) - 30.8f32.powi(2)).sqrt();
    assert!(approx(r[0].0, 0.0), "{:?}", r[0]);
    assert!(
        approx(r[0].2, left),
        "line 0: {:?}, want width {left}",
        r[0]
    );
    assert!(approx(r[2].2, 700.0), "{:?}", r[2]);
    assert!(approx(r[6].2, 800.0), "{:?}", r[6]);
}

#[test]
fn an_ellipse_shape_wraps_differently_from_a_circle() {
    // 100 x 100 float; ellipse rx 50, ry 25 centred at (50, 50): only y 25 .. 75 is solid.
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(ellipse(50.0, 25.0, 50.0, 50.0)),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    // Line 0 (y 0 .. 19.2) is above the ellipse.
    assert!(approx(r[0].0, 0.0) && approx(r[0].2, 800.0), "{:?}", r[0]);
    // Line 1 (19.2 .. 38.4) meets the ellipse; closest to the centre at y = 38.4.
    let x1 = 50.0f32 + 50.0 * (1.0f32 - ((38.4f32 - 50.0) / 25.0).powi(2)).sqrt();
    assert!(approx(r[1].0, x1), "line 1: {:?}, want x {x1}", r[1]);
    // Line 2 crosses the centre: the full half-width 100.
    assert!(approx(r[2].0, 100.0), "{:?}", r[2]);
    // Line 4 (76.8 .. 96) is below the ellipse.
    assert!(approx(r[4].0, 0.0) && approx(r[4].2, 800.0), "{:?}", r[4]);
}

#[test]
fn an_inset_shape_wraps_at_the_inset_edge() {
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(inset(0.0, 50.0, 0.0, 0.0)),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    // The shape is the left half of the float (x 0 .. 50) for y 0 .. 100.
    assert!(approx(r[0].0, 50.0) && approx(r[0].2, 750.0), "{:?}", r[0]);
    assert!(approx(r[5].0, 50.0), "{:?}", r[5]);
    assert!(approx(r[6].0, 0.0) && approx(r[6].2, 800.0), "{:?}", r[6]);
}

#[test]
fn a_rounded_inset_rounds_its_top_and_bottom_corners() {
    // An inset covering the whole 100 x 100 float with every corner radius 50 is a circle.
    let corner = lode_css::CornerRadius {
        horizontal: LP::Px(50.0),
        vertical: LP::Px(50.0),
    };
    let shape = BasicShape::Inset {
        top: LP::Px(0.0),
        right: LP::Px(0.0),
        bottom: LP::Px(0.0),
        left: LP::Px(0.0),
        radius: Box::new(BorderRadius {
            top_left: corner.clone(),
            top_right: corner.clone(),
            bottom_right: corner.clone(),
            bottom_left: corner,
        }),
    };
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    // Top corner: line 0 (y 0 .. 19.2) meets the arc at its lower edge.
    let x0 = 50.0 + (50.0f32.powi(2) - 30.8f32.powi(2)).sqrt();
    assert!(approx(r[0].0, x0), "line 0: {:?}, want x {x0}", r[0]);
    // Bottom corner: line 5 (y 96 ..) meets the arc at its upper edge, not the square edge.
    let x5 = 50.0 + (50.0f32.powi(2) - 46.0f32.powi(2)).sqrt();
    assert!(approx(r[5].0, x5), "line 5: {:?}, want x {x5}", r[5]);
}

#[test]
fn the_reference_box_sets_the_shape_coordinates() {
    // A 100 x 100 float with a 20px margin on every side: margin box x 0 .. 140, content box
    // x 20 .. 120.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(float(Float::Left, 100.0, 100.0), |s| {
            s.margin.left = LPA::Px(20.0);
            s.margin.right = LPA::Px(20.0);
            s.margin.top = LPA::Px(20.0);
            s.margin.bottom = LPA::Px(20.0);
            s.shape_outside = Some(Arc::new(shape_style(None, GeometryBox::ContentBox)));
        }),
    );
    let p = d.el(body, "div", block());
    d.text(p, &words(80));
    let t = d.layout();
    let r = line_rects(get(&t, p));
    // The content box ends at x = 120; the text starts there for the lines beside the float.
    // (The paragraph begins below the float's 20px top margin and its line boxes are at y 20.)
    assert!(
        r.iter().any(|l| approx(l.0, 120.0)),
        "no line starts at 120: {r:?}"
    );

    // With the margin-box reference box, the shape ends at x = 140.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(float(Float::Left, 100.0, 100.0), |s| {
            s.margin.left = LPA::Px(20.0);
            s.margin.right = LPA::Px(20.0);
            s.margin.top = LPA::Px(20.0);
            s.margin.bottom = LPA::Px(20.0);
            s.shape_outside = Some(Arc::new(shape_style(None, GeometryBox::MarginBox)));
        }),
    );
    let p = d.el(body, "div", block());
    d.text(p, &words(80));
    let t = d.layout();
    let r = line_rects(get(&t, p));
    assert!(
        r.iter().any(|l| approx(l.0, 140.0)),
        "no line starts at 140: {r:?}"
    );
}

#[test]
fn shape_margin_grows_the_float_area() {
    // The inset shape ends at x = 50; a 20px margin moves the line to x = 70.
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(inset(0.0, 50.0, 0.0, 0.0)),
        GeometryBox::MarginBox,
        20.0,
        80,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 70.0) && approx(r[0].2, 730.0), "{:?}", r[0]);

    // A circle with radius 25 normally misses line 0; a 10px margin (radius 35) reaches it.
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(circle(25.0, 50.0, 50.0)),
        GeometryBox::MarginBox,
        10.0,
        80,
    );
    let r = line_rects(get(&t, p));
    let x0 = 50.0 + (35.0f32.powi(2) - (50.0 - 19.2f32).powi(2)).sqrt();
    assert!(approx(r[0].0, x0), "line 0: {:?}, want x {x0}", r[0]);
}

#[test]
fn shape_outside_does_not_move_the_float_or_other_floats() {
    // Two 100 x 100 floats side by side: the shape of the first does not change placement
    // (CSS Shapes 1 §3: floats are still placed by their margin boxes).
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let a = d.el(
        body,
        "div",
        with(float(Float::Left, 100.0, 100.0), |s| {
            s.shape_outside = Some(Arc::new(shape_style(
                Some(inset(0.0, 50.0, 0.0, 0.0)),
                GeometryBox::MarginBox,
            )));
        }),
    );
    let b = d.el(body, "div", float(Float::Left, 100.0, 100.0));
    let t = d.layout();
    let a = get(&t, a).dimensions.content;
    let b = get(&t, b).dimensions.content;
    assert!(approx(a.x, 0.0) && approx(a.y, 0.0));
    assert!(approx(b.x, 100.0) && approx(b.y, 0.0));
}

#[test]
fn a_word_that_does_not_fit_beside_a_shape_moves_below_it() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(float(Float::Left, 100.0, 100.0), |s| {
            s.shape_outside = Some(Arc::new(shape_style(
                Some(inset(0.0, 50.0, 0.0, 0.0)),
                GeometryBox::MarginBox,
            )));
        }),
    );
    let p = d.el(body, "div", block());
    // 80 letters = 640px fit in the 750px beside the shape (which starts at x = 50), so the
    // line stays at the top.
    d.text(p, &"b".repeat(80));
    let t = d.layout();
    let r = line_rects(get(&t, p));
    assert_eq!(r.len(), 1);
    assert!(
        approx(r[0].0, 50.0) && approx(r[0].1, 0.0) && approx(r[0].2, 750.0),
        "{r:?}"
    );

    // 100 letters = 800px do not fit beside the 50px shape (750px); the line moves below the
    // 100px float and takes the full width.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(float(Float::Left, 100.0, 100.0), |s| {
            s.shape_outside = Some(Arc::new(shape_style(
                Some(inset(0.0, 50.0, 0.0, 0.0)),
                GeometryBox::MarginBox,
            )));
        }),
    );
    let p = d.el(body, "div", block());
    d.text(p, &"b".repeat(100));
    let t = d.layout();
    let r = line_rects(get(&t, p));
    assert_eq!(r.len(), 1);
    assert!(
        approx(r[0].0, 0.0) && approx(r[0].1, 100.0) && approx(r[0].2, 800.0),
        "{r:?}"
    );
}

#[test]
fn a_zero_area_shape_shortens_no_line() {
    // An inset whose opposite offsets cross is the empty shape; the float still takes space.
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(inset(0.0, 60.0, 0.0, 60.0)),
        GeometryBox::MarginBox,
        0.0,
        40,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 0.0) && approx(r[0].2, 800.0), "{:?}", r[0]);
}

#[test]
fn a_path_shape_wraps_like_the_polygon() {
    // The right-pointing triangle `polygon()` test writes, as the `shape()` commands that
    // `path()` computes to: (0,0) (100,50) (0,100).
    use ShapeCommand as C;
    let shape = BasicShape::Shape {
        evenodd: false,
        from: (LP::Px(0.0), LP::Px(0.0)),
        commands: vec![
            C::Line {
                to: true,
                x: LP::Px(100.0),
                y: LP::Px(50.0),
            },
            C::Line {
                to: true,
                x: LP::Px(0.0),
                y: LP::Px(100.0),
            },
        ],
    };
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 38.4), "line 0: {:?}", r[0]);
    assert!(approx(r[2].0, 100.0), "line 2: {:?}", r[2]);
    assert!(approx(r[5].0, 8.0), "line 5: {:?}", r[5]);
    assert!(approx(r[6].0, 0.0), "line 6: {:?}", r[6]);
}

#[test]
fn a_path_shape_over_the_point_budget_shortens_no_line() {
    // Every command flattens to at least one point, so 1024 lines plus the start point exceed
    // the 1024-point exclusion budget: the shape is empty and shortens no line.
    use ShapeCommand as C;
    let shape = |n: usize| BasicShape::Shape {
        evenodd: false,
        from: (LP::Px(0.0), LP::Px(0.0)),
        commands: vec![
            C::Line {
                to: true,
                x: LP::Px(100.0),
                y: LP::Px(50.0),
            };
            n
        ],
    };
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape(1024)),
        GeometryBox::MarginBox,
        0.0,
        10,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 0.0), "{:?}", r[0]);
}

#[test]
fn hostile_shape_values_stay_finite() {
    for shape in [
        circle(1e30, 1e30, -1e30),
        circle(0.0, 0.0, 0.0),
        ellipse(1e30, 1e-30, 100.0, 100.0),
        inset(-1e30, 1e30, 1e-30, -1e30),
        inset(1e30, -1e30, 1e30, -1e30),
        polygon(
            false,
            &[(-1e30, -1e30), (1e30, -1e30), (1e30, 1e30), (-1e30, 1e30)],
        ),
        polygon(true, &[(0.0, 0.0), (1e-30, 1e30), (1e30, -1e30)]),
    ] {
        let (t, p) = setup(
            Float::Left,
            (100.0, 100.0),
            Some(shape),
            GeometryBox::MarginBox,
            1e30,
            30,
        );
        let p = get(&t, p);
        for l in p.lines.iter() {
            assert!(l.rect.x.is_finite() && l.rect.width.is_finite() && l.rect.width >= 0.0);
        }
    }
}

#[test]
fn a_triangle_polygon_sets_the_line_offsets() {
    // A 100 x 100 float with a right-pointing triangle (0,0) (100,50) (0,100). The right
    // edge is x = 2y up to y = 50 and x = 200 - 2y after it; the line takes the maximum
    // edge over its vertical extent (19.2px lines).
    let shape = polygon(false, &[(0.0, 0.0), (100.0, 50.0), (0.0, 100.0)]);
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 38.4), "line 0: {:?}", r[0]);
    assert!(approx(r[0].2, 800.0 - 38.4), "{:?}", r[0]);
    assert!(approx(r[1].0, 76.8), "line 1: {:?}", r[1]);
    // Line 2 (y 38.4 .. 57.6) straddles the right vertex at y = 50: full half-width 100.
    assert!(approx(r[2].0, 100.0) && approx(r[2].2, 700.0), "{:?}", r[2]);
    // Line 3 (y 57.6 .. 76.8) takes the maximum at its top edge.
    assert!(approx(r[3].0, 200.0 - 2.0 * 57.6), "{:?}", r[3]);
    assert!(approx(r[4].0, 200.0 - 2.0 * 76.8), "{:?}", r[4]);
    // Line 5 (y 96 .. 115.2) still touches the bottom tip at y = 96 (x = 8).
    assert!(approx(r[5].0, 8.0), "line 5: {:?}", r[5]);
    // Line 6 is below the triangle: the full width again.
    assert!(approx(r[6].0, 0.0) && approx(r[6].2, 800.0), "{:?}", r[6]);
}

#[test]
fn a_concave_polygon_wraps_around_its_outer_edge() {
    // A 100 x 100 float with a notch on its right side from y = 20 to y = 80, x <= 30.
    let shape = polygon(
        false,
        &[
            (0.0, 0.0),
            (100.0, 0.0),
            (100.0, 20.0),
            (30.0, 20.0),
            (30.0, 80.0),
            (100.0, 80.0),
            (100.0, 100.0),
            (0.0, 100.0),
        ],
    );
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape),
        GeometryBox::MarginBox,
        0.0,
        80,
    );
    let r = line_rects(get(&t, p));
    // Lines 0 and 1 overlap the solid part above y = 20 (line 1 at y 19.2 .. 38.4).
    assert!(approx(r[0].0, 100.0), "line 0: {:?}", r[0]);
    assert!(approx(r[1].0, 100.0), "line 1: {:?}", r[1]);
    // Lines 2 and 3 lie inside the notch: the edge is the notch's x = 30.
    assert!(approx(r[2].0, 30.0) && approx(r[2].2, 770.0), "{:?}", r[2]);
    assert!(approx(r[3].0, 30.0), "line 3: {:?}", r[3]);
    // Line 4 (y 76.8 .. 96) reaches the solid part below y = 80.
    assert!(approx(r[4].0, 100.0), "line 4: {:?}", r[4]);
}

#[test]
fn both_polygon_fill_rules_use_the_same_outer_edge() {
    let points = [(0.0, 0.0), (100.0, 50.0), (0.0, 100.0)];
    for evenodd in [false, true] {
        let (t, p) = setup(
            Float::Left,
            (100.0, 100.0),
            Some(polygon(evenodd, &points)),
            GeometryBox::MarginBox,
            0.0,
            80,
        );
        let r = line_rects(get(&t, p));
        assert!(approx(r[0].0, 38.4), "{evenodd}: {:?}", r[0]);
        assert!(approx(r[2].0, 100.0), "{evenodd}: {:?}", r[2]);
        assert!(approx(r[5].0, 8.0), "{evenodd}: {:?}", r[5]);
    }
}

#[test]
fn shape_margin_grows_a_polygon_exactly() {
    // A 50 x 100 rectangle polygon inside the 100 x 100 float, grown by 10px: its right
    // edge moves from x = 50 to x = 60.
    let shape = polygon(
        false,
        &[(0.0, 0.0), (50.0, 0.0), (50.0, 100.0), (0.0, 100.0)],
    );
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape),
        GeometryBox::MarginBox,
        10.0,
        80,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 60.0), "line 0: {:?}", r[0]);
    assert!(approx(r[5].0, 60.0), "line 5: {:?}", r[5]);
    // The expanded shape ends at y = 110, so line 6 (y >= 115.2) has the full width.
    assert!(approx(r[6].0, 0.0) && approx(r[6].2, 800.0), "{:?}", r[6]);

    // A triangle grown by 10px: the dilated edge is a circular arc around its vertices,
    // so line 0's maximum comes from the edge at a stationary point below y = 19.2.
    let shape = polygon(false, &[(0.0, 0.0), (100.0, 50.0), (0.0, 100.0)]);
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape),
        GeometryBox::MarginBox,
        10.0,
        80,
    );
    let r = line_rects(get(&t, p));
    let s = 20.0f32 / 5.0f32.sqrt();
    let want = 2.0 * (19.2 + s) + (100.0 - s * s).sqrt();
    assert!(approx(r[0].0, want), "line 0: {:?}, want x {want}", r[0]);
}

#[test]
fn a_zero_area_polygon_shortens_no_line() {
    // Collinear vertices enclose no area, like an empty shape.
    let shape = polygon(false, &[(0.0, 0.0), (50.0, 50.0), (100.0, 100.0)]);
    let (t, p) = setup(
        Float::Left,
        (100.0, 100.0),
        Some(shape),
        GeometryBox::MarginBox,
        0.0,
        40,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 0.0) && approx(r[0].2, 800.0), "{:?}", r[0]);
}

// ------------------------------------------------------------ image shapes

fn linear(items: Vec<GradientItem>) -> ShapeOutsideImage {
    ShapeOutsideImage::Gradient(Gradient {
        interpolation: None,
        kind: GradientKind::Linear(GradientDirection::Angle(90.0)),
        repeating: false,
        items,
    })
}

fn alpha(a: u8) -> Color {
    Color {
        r: 0,
        g: 0,
        b: 0,
        a,
    }
}

fn stop(a: u8, percent: f32) -> GradientItem {
    GradientItem::Stop {
        color: alpha(a),
        position: Some(GradientPosition::Percent(percent)),
    }
}

fn image_style(
    side: Float,
    (w, h): (f32, f32),
    image: ShapeOutsideImage,
    threshold: f32,
    margin: f32,
) -> ComputedStyle {
    with(float(side, w, h), |s| {
        s.shape_outside = Some(Arc::new(ShapeOutside {
            shape: None,
            reference_box: GeometryBox::MarginBox,
            image: Some(image),
        }));
        s.shape_image_threshold = threshold;
        s.shape_margin = LP::Px(margin);
    })
}

fn image_setup(
    side: Float,
    dims: (f32, f32),
    image: ShapeOutsideImage,
    threshold: f32,
    margin: f32,
    n: usize,
    images: &crate::ImageMap,
) -> (LayoutTree, NodeId) {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        image_style(side, dims, image, threshold, margin),
    );
    let p = d.el(body, "div", block());
    d.text(p, &words(n));
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, images);
    (t, p)
}

#[test]
fn a_linear_gradient_shape_wraps_at_the_opaque_half() {
    let image = linear(vec![
        stop(255, 0.0),
        stop(255, 50.0),
        stop(0, 50.0),
        stop(0, 100.0),
    ]);
    let empty = crate::ImageMap::new();
    let (t, p) = image_setup(
        Float::Left,
        (100.0, 100.0),
        image.clone(),
        0.0,
        0.0,
        80,
        &empty,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 50.0) && approx(r[0].2, 750.0), "{:?}", r[0]);
    assert!(approx(r[5].0, 50.0), "{:?}", r[5]);
    // Below the float the lines take the full width again.
    assert!(approx(r[7].0, 0.0) && approx(r[7].2, 800.0), "{:?}", r[7]);

    // A right float: the opaque half is on the right only with a reversed gradient.
    let image = ShapeOutsideImage::Gradient(Gradient {
        interpolation: None,
        kind: GradientKind::Linear(GradientDirection::Angle(270.0)),
        repeating: false,
        items: vec![
            stop(255, 0.0),
            stop(255, 50.0),
            stop(0, 50.0),
            stop(0, 100.0),
        ],
    });
    let (t, p) = image_setup(Float::Right, (100.0, 100.0), image, 0.0, 0.0, 80, &empty);
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 0.0) && approx(r[0].2, 750.0), "{:?}", r[0]);
}

#[test]
fn shape_image_threshold_decides_which_alpha_is_inside() {
    let image = linear(vec![stop(255, 0.0), stop(0, 100.0)]);
    let empty = crate::ImageMap::new();
    for (threshold, want) in [(0.25, 75.0), (0.5, 50.0), (0.75, 25.0)] {
        let (t, p) = image_setup(
            Float::Left,
            (100.0, 100.0),
            image.clone(),
            threshold,
            0.0,
            80,
            &empty,
        );
        let r = line_rects(get(&t, p));
        assert!(
            approx(r[0].0, want),
            "threshold {threshold}: line {:?}, want x {want}",
            r[0]
        );
    }
    // A transparent gradient is an empty shape and shortens no line.
    let clear = linear(vec![stop(0, 0.0), stop(0, 100.0)]);
    let (t, p) = image_setup(Float::Left, (100.0, 100.0), clear, 0.0, 0.0, 40, &empty);
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 0.0) && approx(r[0].2, 800.0), "{:?}", r[0]);
}

#[test]
fn shape_margin_grows_an_image_shape_up_to_the_margin_box() {
    // Opaque left half x 0 .. 50; a 20px margin moves the line to x = 70.
    let image = linear(vec![
        stop(255, 0.0),
        stop(255, 50.0),
        stop(0, 50.0),
        stop(0, 100.0),
    ]);
    let empty = crate::ImageMap::new();
    let (t, p) = image_setup(
        Float::Left,
        (100.0, 100.0),
        image.clone(),
        0.0,
        20.0,
        80,
        &empty,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 70.0) && approx(r[0].2, 730.0), "{:?}", r[0]);

    // The shape is the whole content box x 20 .. 120 (margin box x 0 .. 140); a 50px
    // shape-margin is clipped to the margin box, so the line starts at 140.
    let full = linear(vec![stop(255, 0.0), stop(255, 100.0)]);
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    d.el(
        body,
        "div",
        with(
            image_style(Float::Left, (100.0, 100.0), full, 0.0, 50.0),
            |s| {
                s.margin.left = LPA::Px(20.0);
                s.margin.right = LPA::Px(20.0);
            },
        ),
    );
    let p = d.el(body, "div", block());
    d.text(p, &words(80));
    let t = d.layout();
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 140.0), "line 0: {:?}, want x 140", r[0]);
}

#[test]
fn a_url_image_shape_uses_the_loaded_alpha_channel() {
    // A 4 x 4 image: opaque on the left half, transparent on the right.
    let mut pixels = vec![0u8; 4 * 4 * 4];
    for y in 0..4usize {
        for x in 0..2usize {
            let i = (y * 4 + x) * 4;
            pixels[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
        }
    }
    let image = Arc::new(lode_image::DecodedImage::from_premultiplied(4, 4, pixels).unwrap());
    let mut images = crate::ImageMap::new();
    images.shapes.insert("shape.png".into(), image.clone());
    let shape = ShapeOutsideImage::Url("shape.png".into());
    let (t, p) = image_setup(
        Float::Left,
        (100.0, 100.0),
        shape.clone(),
        0.0,
        0.0,
        80,
        &images,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 50.0) && approx(r[5].0, 50.0), "{:?}", r[0]);
    assert!(approx(r[7].0, 0.0), "{:?}", r[7]);

    // A missing image is an empty shape (it shortens no line).
    let (t, p) = image_setup(
        Float::Left,
        (100.0, 100.0),
        shape.clone(),
        0.0,
        0.0,
        40,
        &crate::ImageMap::new(),
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 0.0) && approx(r[0].2, 800.0), "{:?}", r[0]);
}

#[test]
fn image_threshold_compares_the_rendered_alpha_byte() {
    // Alpha 128/255 is just above 0.5; at 0.6 the shape is empty.
    let pixels = [0u8, 0, 0, 128].repeat(4 * 4);
    let image = Arc::new(lode_image::DecodedImage::from_premultiplied(4, 4, pixels).unwrap());
    let mut images = crate::ImageMap::new();
    images.shapes.insert("a.png".into(), image);
    let shape = ShapeOutsideImage::Url("a.png".into());
    let (t, p) = image_setup(
        Float::Left,
        (100.0, 100.0),
        shape.clone(),
        0.5,
        0.0,
        80,
        &images,
    );
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 100.0), "{:?}", r[0]);
    let (t, p) = image_setup(Float::Left, (100.0, 100.0), shape, 0.6, 0.0, 40, &images);
    let r = line_rects(get(&t, p));
    assert!(approx(r[0].0, 0.0) && approx(r[0].2, 800.0), "{:?}", r[0]);
}

#[test]
fn radial_and_conic_gradient_shapes_stay_bounded() {
    let empty = crate::ImageMap::new();
    let radial = ShapeOutsideImage::Gradient(Gradient {
        interpolation: None,
        kind: GradientKind::Radial {
            size: lode_css::RadialSize::Extent {
                circle: true,
                extent: lode_css::RadialExtent::ClosestSide,
            },
            center: GradientPoint::CENTER,
        },
        repeating: false,
        items: vec![stop(255, 0.0), stop(255, 100.0), stop(0, 100.0)],
    });
    let (t, p) = image_setup(Float::Left, (100.0, 100.0), radial, 0.0, 0.0, 80, &empty);
    let r = line_rects(get(&t, p));
    // Line 0 reaches the circle near y = 19.2: x between 88 and 91 in the sampled grid.
    assert!((88.0..=91.0).contains(&r[0].0), "line 0: {:?}", r[0]);
    assert!(approx(r[7].0, 0.0), "{:?}", r[7]);

    // A repeating conic gradient with hostile stops still produces finite lines.
    let conic = ShapeOutsideImage::Gradient(Gradient {
        interpolation: None,
        kind: GradientKind::Conic {
            from: 0.0,
            center: GradientPoint::CENTER,
        },
        repeating: true,
        items: vec![stop(255, 0.0), stop(0, 1e6), stop(255, -1e6)],
    });
    let (t, p) = image_setup(Float::Left, (100.0, 100.0), conic, 0.5, 1e30, 80, &empty);
    for l in line_rects(get(&t, p)) {
        assert!(l.0.is_finite() && l.1.is_finite() && l.2.is_finite());
    }
}
