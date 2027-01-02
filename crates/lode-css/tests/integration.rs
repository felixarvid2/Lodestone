//! Every integration test of `lode-css` in one test binary: one link instead of one per file.
//! Each `tests/*.rs` file is a module here (the files are not moved, so their history and paths
//! stay put). Run one file's tests with `cargo test -p lode-css --test integration <file>::`.
//! `every_test_file_is_a_module` fails when a new `tests/*.rs` file is not listed below.

#[path = "anchor.rs"]
mod anchor;
#[path = "animation.rs"]
mod animation;
#[path = "appearance.rs"]
mod appearance;
#[path = "attr.rs"]
mod attr;
#[path = "background_layers.rs"]
mod background_layers;
#[path = "bidi.rs"]
mod bidi;
#[path = "border_image.rs"]
mod border_image;
#[path = "box_decoration_break.rs"]
mod box_decoration_break;
#[path = "calc.rs"]
mod calc;
#[path = "calc_size.rs"]
mod calc_size;
#[path = "clear.rs"]
mod clear;
#[path = "color_scheme.rs"]
mod color_scheme;
#[path = "contain.rs"]
mod contain;
#[path = "contain_intrinsic.rs"]
mod contain_intrinsic;
#[path = "container.rs"]
mod container;
#[path = "container_units.rs"]
mod container_units;
#[path = "corner_shape.rs"]
mod corner_shape;
#[path = "counter_style.rs"]
mod counter_style;
#[path = "counters.rs"]
mod counters;
#[path = "css.rs"]
mod css;
#[path = "custom_properties.rs"]
mod custom_properties;
#[path = "deferred_numbers.rs"]
mod deferred_numbers;
#[path = "details.rs"]
mod details;
#[path = "emphasis.rs"]
mod emphasis;
#[path = "env.rs"]
mod env;
#[path = "exponential_math.rs"]
mod exponential_math;
#[path = "first_line.rs"]
mod first_line;
#[path = "float.rs"]
mod float;
#[path = "font_family_names.rs"]
mod font_family_names;
#[path = "font_feature_values.rs"]
mod font_feature_values;
#[path = "font_features.rs"]
mod font_features;
#[path = "font_size_adjust.rs"]
mod font_size_adjust;
#[path = "font_variation.rs"]
mod font_variation;
#[path = "form_states.rs"]
mod form_states;
#[path = "gap_rules.rs"]
mod gap_rules;
#[path = "grid_lanes.rs"]
mod grid_lanes;
#[path = "has.rs"]
mod has;
#[path = "heading.rs"]
mod heading;
#[path = "if_function.rs"]
mod if_function;
#[path = "image_orientation.rs"]
mod image_orientation;
#[path = "image_set.rs"]
mod image_set;
#[path = "img_hints.rs"]
mod img_hints;
#[path = "lang.rs"]
mod lang;
#[path = "layer.rs"]
mod layer;
#[path = "line_units.rs"]
mod line_units;
#[path = "logical.rs"]
mod logical;
#[path = "marker.rs"]
mod marker;
#[path = "mask_border.rs"]
mod mask_border;
#[path = "multicol.rs"]
mod multicol;
#[path = "namespace.rs"]
mod namespace;
#[path = "nesting.rs"]
mod nesting;
#[path = "node_ids.rs"]
mod node_ids;
#[path = "object_view_box.rs"]
mod object_view_box;
#[path = "overflow_clip_margin.rs"]
mod overflow_clip_margin;
#[path = "overscroll_behavior.rs"]
mod overscroll_behavior;
#[path = "page_and_palette.rs"]
mod page_and_palette;
#[path = "pointer.rs"]
mod pointer;
#[path = "progress.rs"]
mod progress;
#[path = "property_rule.rs"]
mod property_rule;
#[path = "pseudo.rs"]
mod pseudo;
#[path = "restyle_diff.rs"]
mod restyle_diff;
#[path = "ruby.rs"]
mod ruby;
#[path = "scope.rs"]
mod scope;
#[path = "scroll_margin.rs"]
mod scroll_margin;
#[path = "scroll_snap.rs"]
mod scroll_snap;
#[path = "shadow.rs"]
mod shadow;
#[path = "sheet_base_url.rs"]
mod sheet_base_url;
#[path = "sibling_functions.rs"]
mod sibling_functions;
#[path = "specified_values.rs"]
mod specified_values;
#[path = "svg.rs"]
mod svg;
#[path = "target.rs"]
mod target;
#[path = "template_contents.rs"]
mod template_contents;
#[path = "text_box.rs"]
mod text_box;
#[path = "text_justify.rs"]
mod text_justify;
#[path = "text_spacing.rs"]
mod text_spacing;
#[path = "text_stroke.rs"]
mod text_stroke;
#[path = "text_wrap.rs"]
mod text_wrap;
#[path = "typed_om.rs"]
mod typed_om;
#[path = "viewport_units.rs"]
mod viewport_units;
#[path = "writing_mode.rs"]
mod writing_mode;
#[path = "zoom.rs"]
mod zoom;

/// Files in `tests/` that are helpers of other test files, not test modules of their own.
const NOT_TEST_MODULES: &[&str] = &[];

/// A test file nobody adds to this list would silently never run: fail instead.
#[test]
fn every_test_file_is_a_module() {
    // Without carriage returns, so a CRLF checkout matches too.
    let this = include_str!("integration.rs").replace('\r', "");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("tests directory") {
        let name = entry.expect("tests entry").file_name();
        let name = name.to_string_lossy();
        let Some(stem) = name.strip_suffix(".rs") else {
            continue;
        };
        if name == "integration.rs" || NOT_TEST_MODULES.contains(&name.as_ref()) {
            continue;
        }
        if !this.contains(&format!("#[path = \"{name}\"]\nmod {stem};")) {
            missing.push(name.into_owned());
        }
    }
    missing.sort();
    assert!(
        missing.is_empty(),
        "add these files to tests/integration.rs as `#[path = \"<file>\"] mod <file>;`: {missing:?}"
    );
}
