//! Every integration test of `lodestone` in one test binary: one link instead of one per file.
//! Each `tests/*.rs` file is a module here (the files are not moved, so their history and paths
//! stay put). Run one file's tests with `cargo test -p lodestone --test integration <file>::`.
//! `every_test_file_is_a_module` fails when a new `tests/*.rs` file is not listed below.

#[path = "absolute_position.rs"]
mod absolute_position;
#[path = "abspos_inline.rs"]
mod abspos_inline;
#[path = "abspos_static_margins.rs"]
mod abspos_static_margins;
#[path = "anchor_position.rs"]
mod anchor_position;
#[path = "animated_images.rs"]
mod animated_images;
#[path = "api.rs"]
mod api;
#[path = "aspect_ratio.rs"]
mod aspect_ratio;
#[path = "async_stylesheets.rs"]
mod async_stylesheets;
#[path = "attr_pixels.rs"]
mod attr_pixels;
#[path = "backdrop_filter.rs"]
mod backdrop_filter;
#[path = "background_attachment.rs"]
mod background_attachment;
#[path = "background_blend_modes.rs"]
mod background_blend_modes;
#[path = "background_clip_text.rs"]
mod background_clip_text;
#[path = "background_images.rs"]
mod background_images;
#[path = "background_layers.rs"]
mod background_layers;
#[path = "base_url.rs"]
mod base_url;
#[path = "baseline_aliases.rs"]
mod baseline_aliases;
#[path = "bidi.rs"]
mod bidi;
#[path = "blend_modes.rs"]
mod blend_modes;
#[path = "blob_frame_navigation.rs"]
mod blob_frame_navigation;
#[path = "blob_frames.rs"]
mod blob_frames;
#[path = "blob_urls.rs"]
mod blob_urls;
#[path = "border_image.rs"]
mod border_image;
#[path = "borders.rs"]
mod borders;
#[path = "box_decoration_break.rs"]
mod box_decoration_break;
#[path = "box_generation_bounds.rs"]
mod box_generation_bounds;
#[path = "box_shadow.rs"]
mod box_shadow;
#[path = "calc_size.rs"]
mod calc_size;
#[path = "canvas_element.rs"]
mod canvas_element;
#[path = "clip_path.rs"]
mod clip_path;
#[path = "color_fonts.rs"]
mod color_fonts;
#[path = "color_functions.rs"]
mod color_functions;
#[path = "complex_selectors.rs"]
mod complex_selectors;
#[path = "compressible_images.rs"]
mod compressible_images;
#[path = "container_queries.rs"]
mod container_queries;
#[path = "container_units.rs"]
mod container_units;
#[path = "containment.rs"]
mod containment;
#[path = "content_editing.rs"]
mod content_editing;
#[path = "context_menu.rs"]
mod context_menu;
#[path = "control_look.rs"]
mod control_look;
#[path = "control_sizes.rs"]
mod control_sizes;
#[path = "cors.rs"]
mod cors;
#[path = "counter_style.rs"]
mod counter_style;
#[path = "counters.rs"]
mod counters;
#[path = "csp.rs"]
mod csp;
#[path = "csp_late_meta.rs"]
mod csp_late_meta;
#[path = "css_grammar.rs"]
mod css_grammar;
#[path = "cssom.rs"]
mod cssom;
#[path = "cssom_origin_clean.rs"]
mod cssom_origin_clean;
#[path = "date_inputs.rs"]
mod date_inputs;
#[path = "deferred_scripts.rs"]
mod deferred_scripts;
#[path = "details.rs"]
mod details;
#[path = "dom_events.rs"]
mod dom_events;
#[path = "downloads.rs"]
mod downloads;
#[path = "early_document.rs"]
mod early_document;
#[path = "encoding.rs"]
mod encoding;
#[path = "engine_panic.rs"]
mod engine_panic;
#[path = "env.rs"]
mod env;
#[path = "filters.rs"]
mod filters;
#[path = "find.rs"]
mod find;
#[path = "first_letter.rs"]
mod first_letter;
#[path = "first_line.rs"]
mod first_line;
#[path = "fixed_position.rs"]
mod fixed_position;
#[path = "flex_collapse.rs"]
mod flex_collapse;
#[path = "flex_paint.rs"]
mod flex_paint;
#[path = "float_lines.rs"]
mod float_lines;
#[path = "float_paint_order.rs"]
mod float_paint_order;
#[path = "float_placement.rs"]
mod float_placement;
#[path = "focus_hidden.rs"]
mod focus_hidden;
#[path = "font_fallback.rs"]
mod font_fallback;
#[path = "font_features.rs"]
mod font_features;
#[path = "font_shorthand_keywords.rs"]
mod font_shorthand_keywords;
#[path = "font_synthesis.rs"]
mod font_synthesis;
#[path = "font_units.rs"]
mod font_units;
#[path = "foreign_window.rs"]
mod foreign_window;
#[path = "form_appearance.rs"]
mod form_appearance;
#[path = "form_colors.rs"]
mod form_colors;
#[path = "form_controls.rs"]
mod form_controls;
#[path = "form_controls_part5.rs"]
mod form_controls_part5;
#[path = "form_editing.rs"]
mod form_editing;
#[path = "form_frames.rs"]
mod form_frames;
#[path = "form_history.rs"]
mod form_history;
#[path = "form_list_box_style.rs"]
mod form_list_box_style;
#[path = "form_optgroup_labels.rs"]
mod form_optgroup_labels;
#[path = "form_selection.rs"]
mod form_selection;
#[path = "form_submission.rs"]
mod form_submission;
#[path = "form_targets.rs"]
mod form_targets;
#[path = "fragments.rs"]
mod fragments;
#[path = "frame_access.rs"]
mod frame_access;
#[path = "frame_sheets.rs"]
mod frame_sheets;
#[path = "generated_content.rs"]
mod generated_content;
#[path = "geometry_utils.rs"]
mod geometry_utils;
#[path = "gradients.rs"]
mod gradients;
#[path = "grid.rs"]
mod grid;
#[path = "grid_baseline.rs"]
mod grid_baseline;
#[path = "grid_lanes.rs"]
mod grid_lanes;
#[path = "grid_measure_budget.rs"]
mod grid_measure_budget;
#[path = "grid_part2.rs"]
mod grid_part2;
#[path = "grid_part3.rs"]
mod grid_part3;
#[path = "has_selector.rs"]
mod has_selector;
#[path = "hit_test.rs"]
mod hit_test;
#[path = "http_cache.rs"]
mod http_cache;
#[path = "http_images.rs"]
mod http_images;
#[path = "iframe_activation.rs"]
mod iframe_activation;
#[path = "iframe_input.rs"]
mod iframe_input;
#[path = "iframe_layout.rs"]
mod iframe_layout;
#[path = "iframe_messages.rs"]
mod iframe_messages;
#[path = "iframe_scripts.rs"]
mod iframe_scripts;
#[path = "iframes.rs"]
mod iframes;
#[path = "iframes_find.rs"]
mod iframes_find;
#[path = "iframes_horizontal.rs"]
mod iframes_horizontal;
#[path = "iframes_keyboard.rs"]
mod iframes_keyboard;
#[path = "iframes_navigation.rs"]
mod iframes_navigation;
#[path = "iframes_pointer.rs"]
mod iframes_pointer;
#[path = "iframes_resources.rs"]
mod iframes_resources;
#[path = "iframes_scrollbars.rs"]
mod iframes_scrollbars;
#[path = "iframes_selection.rs"]
mod iframes_selection;
#[path = "image_documents.rs"]
mod image_documents;
#[path = "image_maps.rs"]
mod image_maps;
#[path = "image_orientation.rs"]
mod image_orientation;
#[path = "image_url_sources.rs"]
mod image_url_sources;
#[path = "images.rs"]
mod images;
#[path = "incremental_relayout.rs"]
mod incremental_relayout;
#[path = "incremental_restyle.rs"]
mod incremental_restyle;
#[path = "indexed_tasks.rs"]
mod indexed_tasks;
#[path = "individual_transforms.rs"]
mod individual_transforms;
#[path = "inline_look.rs"]
mod inline_look;
#[path = "inline_relative.rs"]
mod inline_relative;
#[path = "inline_svg.rs"]
mod inline_svg;
#[path = "intersection_observer.rs"]
mod intersection_observer;
#[path = "justify.rs"]
mod justify;
#[path = "keyboard.rs"]
mod keyboard;
#[path = "layout_cache.rs"]
mod layout_cache;
#[path = "lazy_images.rs"]
mod lazy_images;
#[path = "legacy_charset.rs"]
mod legacy_charset;
#[path = "legacy_html.rs"]
mod legacy_html;
#[path = "legacy_scripts.rs"]
mod legacy_scripts;
#[path = "line_clamp.rs"]
mod line_clamp;
#[path = "link_preload.rs"]
mod link_preload;
#[path = "list_inside.rs"]
mod list_inside;
#[path = "logical_properties.rs"]
mod logical_properties;
#[path = "logical_radius.rs"]
mod logical_radius;
#[path = "look_ahead.rs"]
mod look_ahead;
#[path = "margin_clear.rs"]
mod margin_clear;
#[path = "marker.rs"]
mod marker;
#[path = "mask.rs"]
mod mask;
#[path = "mask_border.rs"]
mod mask_border;
#[path = "math_round.rs"]
mod math_round;
#[path = "mathml.rs"]
mod mathml;
#[path = "media_features.rs"]
mod media_features;
#[path = "multicol.rs"]
mod multicol;
#[path = "multipart_submission.rs"]
mod multipart_submission;
#[path = "named_window.rs"]
mod named_window;
#[path = "nested_declarations.rs"]
mod nested_declarations;
#[path = "nesting.rs"]
mod nesting;
#[path = "net_security.rs"]
mod net_security;
#[path = "network_nav.rs"]
mod network_nav;
#[path = "node_ids.rs"]
mod node_ids;
#[path = "oblique.rs"]
mod oblique;
#[path = "out_of_flow_stacking.rs"]
mod out_of_flow_stacking;
#[path = "outline_radius.rs"]
mod outline_radius;
#[path = "overflow.rs"]
mod overflow;
#[path = "overflow_clip_margin.rs"]
mod overflow_clip_margin;
#[path = "overscroll_behavior.rs"]
mod overscroll_behavior;
#[path = "page_screen.rs"]
mod page_screen;
#[path = "paint_order.rs"]
mod paint_order;
#[path = "paused_parse.rs"]
mod paused_parse;
#[path = "percentage_heights.rs"]
mod percentage_heights;
#[path = "permission_delegate.rs"]
mod permission_delegate;
#[path = "pixel_snapping.rs"]
mod pixel_snapping;
#[path = "pointer.rs"]
mod pointer;
#[path = "prefixed_css.rs"]
mod prefixed_css;
#[path = "preload_scan.rs"]
mod preload_scan;
#[path = "property_rule.rs"]
mod property_rule;
#[path = "pump_mutation.rs"]
mod pump_mutation;
#[path = "quirks_mode.rs"]
mod quirks_mode;
#[path = "raster_counters.rs"]
mod raster_counters;
#[path = "redirects.rs"]
mod redirects;
#[path = "referrer_policy.rs"]
mod referrer_policy;
#[path = "refresh_favicon.rs"]
mod refresh_favicon;
#[path = "reftests.rs"]
mod reftests;
#[path = "register_property.rs"]
mod register_property;
#[path = "relative_inline.rs"]
mod relative_inline;
#[path = "resource_timing.rs"]
mod resource_timing;
#[path = "responsive_images.rs"]
mod responsive_images;
#[path = "rounded_borders_clip.rs"]
mod rounded_borders_clip;
#[path = "rtl_layout.rs"]
mod rtl_layout;
#[path = "ruby.rs"]
mod ruby;
#[path = "scope.rs"]
mod scope;
#[path = "script_fetch.rs"]
mod script_fetch;
#[path = "script_modules.rs"]
mod script_modules;
#[path = "script_navigation.rs"]
mod script_navigation;
#[path = "script_sources.rs"]
mod script_sources;
#[path = "script_startup.rs"]
mod script_startup;
#[path = "script_storage.rs"]
mod script_storage;
#[path = "script_timers.rs"]
mod script_timers;
#[path = "script_workers.rs"]
mod script_workers;
#[path = "scripting.rs"]
mod scripting;
#[path = "scroll_animation.rs"]
mod scroll_animation;
#[path = "scroll_containers.rs"]
mod scroll_containers;
#[path = "scroll_margin.rs"]
mod scroll_margin;
#[path = "scroll_snap.rs"]
mod scroll_snap;
#[path = "scroll_state_queries.rs"]
mod scroll_state_queries;
#[path = "scrollbar_gutter.rs"]
mod scrollbar_gutter;
#[path = "scrollbars.rs"]
mod scrollbars;
#[path = "selection.rs"]
mod selection;
#[path = "self_alignment.rs"]
mod self_alignment;
#[path = "shadow_dom.rs"]
mod shadow_dom;
#[path = "shape_outside.rs"]
mod shape_outside;
#[path = "sheet_events.rs"]
mod sheet_events;
#[path = "size_keywords.rs"]
mod size_keywords;
#[path = "small_caps.rs"]
mod small_caps;
#[path = "smil.rs"]
mod smil;
#[path = "soft_hyphens.rs"]
mod soft_hyphens;
#[path = "starting_style.rs"]
mod starting_style;
#[path = "sticky.rs"]
mod sticky;
#[path = "sticky_horizontal.rs"]
mod sticky_horizontal;
#[path = "style_rules.rs"]
mod style_rules;
#[path = "stylesheets.rs"]
mod stylesheets;
#[path = "svg_dom.rs"]
mod svg_dom;
#[path = "svg_images.rs"]
mod svg_images;
#[path = "svg_sprites.rs"]
mod svg_sprites;
#[path = "system_fonts.rs"]
mod system_fonts;
#[path = "tab_size.rs"]
mod tab_size;
#[path = "table_cell_clamp.rs"]
mod table_cell_clamp;
#[path = "tables.rs"]
mod tables;
#[path = "tables_collapse.rs"]
mod tables_collapse;
#[path = "tables_minmax.rs"]
mod tables_minmax;
#[path = "tables_part3.rs"]
mod tables_part3;
#[path = "tables_wpt.rs"]
mod tables_wpt;
#[path = "target.rs"]
mod target;
#[path = "text_box_trim.rs"]
mod text_box_trim;
#[path = "text_decoration_skip_ink.rs"]
mod text_decoration_skip_ink;
#[path = "text_decoration_style.rs"]
mod text_decoration_style;
#[path = "text_emphasis.rs"]
mod text_emphasis;
#[path = "text_fragments.rs"]
mod text_fragments;
#[path = "text_overflow.rs"]
mod text_overflow;
#[path = "text_processing.rs"]
mod text_processing;
#[path = "text_shadow.rs"]
mod text_shadow;
#[path = "text_spacing_trim.rs"]
mod text_spacing_trim;
#[path = "text_stroke.rs"]
mod text_stroke;
#[path = "text_underline_offset.rs"]
mod text_underline_offset;
#[path = "text_wrap.rs"]
mod text_wrap;
#[path = "theme_color.rs"]
mod theme_color;
#[path = "transforms.rs"]
mod transforms;
#[path = "transitions.rs"]
mod transitions;
#[path = "trusted_types.rs"]
mod trusted_types;
#[path = "ua_styles.rs"]
mod ua_styles;
#[path = "unseen_animations.rs"]
mod unseen_animations;
#[path = "vertical_align.rs"]
mod vertical_align;
#[path = "vertical_flow.rs"]
mod vertical_flow;
#[path = "video_element.rs"]
mod video_element;
#[path = "visibility_canvas.rs"]
mod visibility_canvas;
#[path = "visible.rs"]
mod visible;
#[path = "web_fonts.rs"]
mod web_fonts;
#[path = "webkit_box.rs"]
mod webkit_box;
#[path = "white_space_trim.rs"]
mod white_space_trim;
#[path = "will_change.rs"]
mod will_change;
#[path = "word_breaks.rs"]
mod word_breaks;
#[path = "wpt_css.rs"]
mod wpt_css;
#[path = "xhtml.rs"]
mod xhtml;
#[path = "z_index.rs"]
mod z_index;
#[path = "zoom.rs"]
mod zoom;
#[path = "zoom_property.rs"]
mod zoom_property;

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
