//! Viewport length units (CSS Values 4 §5.1.2): the small, large and dynamic viewports are the
//! viewport itself, and `vi` / `vb` its width and height.

use lode_css::*;
use lode_dom::{Attribute, Document};

/// The computed width in px of a `<div>` with `css` in a 1000 x 500 viewport.
fn width(css: &str, attr: &str) -> Option<f32> {
    let mut d = Document::new();
    let root = d.root();
    let t = d.create_element("div", vec![Attribute::new("data-w", attr)]);
    d.append_child(root, t).unwrap();
    let s = parse_stylesheet(&format!("div{{width:7px;{css}}}"), Origin::Author);
    let vp = Viewport {
        width: 1000.0,
        height: 500.0,
        device_pixel_ratio: 1.0,
    };
    match compute_styles_with_viewport(&d, &[&s], vp).get(t)?.width {
        LengthPercentageAuto::Px(p) => Some(p),
        _ => None,
    }
}

#[test]
fn every_viewport_unit_resolves_against_the_one_viewport() {
    for kind in ["", "s", "l", "d", "D"] {
        for (side, want) in [
            ("vw", 100.0),
            ("vh", 50.0),
            ("vi", 100.0),
            ("vb", 50.0),
            ("vmin", 50.0),
            ("vmax", 100.0),
        ] {
            let unit = format!("{kind}{side}");
            assert_eq!(width(&format!("width:10{unit}"), ""), Some(want), "{unit}");
            assert_eq!(
                width(&format!("width:calc(10{unit} + 1px)"), ""),
                Some(want + 1.0),
                "calc {unit}"
            );
            assert_eq!(
                width("width:attr(data-w type(<length>))", &format!("10{unit}")),
                Some(want),
                "attr {unit}"
            );
        }
    }
}

#[test]
fn unknown_viewport_units_are_rejected() {
    for unit in ["xvh", "dv", "svhh", "dcqw"] {
        assert_eq!(width(&format!("width:10{unit}"), ""), Some(7.0), "{unit}");
    }
}
