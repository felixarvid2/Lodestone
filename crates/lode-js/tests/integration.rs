//! Every integration test of `lode-js` in one test binary: one link instead of one per file.
//! Each `tests/*.rs` file is a module here (the files are not moved, so their history and paths
//! stay put). Run one file's tests with `cargo test -p lode-js --test integration <file>::`.
//! `every_test_file_is_a_module` fails when a new `tests/*.rs` file is not listed below.

#[path = "call_time_builtins.rs"]
mod call_time_builtins;
#[path = "canvas_drawing.rs"]
mod canvas_drawing;
#[path = "created_document_events.rs"]
mod created_document_events;
#[path = "custom_elements.rs"]
mod custom_elements;
#[path = "dom_core.rs"]
mod dom_core;
#[path = "dom_cssom.rs"]
mod dom_cssom;
#[path = "dom_events.rs"]
mod dom_events;
#[path = "dom_string_list.rs"]
mod dom_string_list;
#[path = "dom_wrappers.rs"]
mod dom_wrappers;
#[path = "engine_regressions.rs"]
mod engine_regressions;
#[path = "event_loop.rs"]
mod event_loop;
#[path = "file_inputs.rs"]
mod file_inputs;
#[path = "frames.rs"]
mod frames;
#[path = "function_origins.rs"]
mod function_origins;
#[path = "html_all_collection.rs"]
mod html_all_collection;
#[path = "inherited_traps.rs"]
mod inherited_traps;
#[path = "inline_style.rs"]
mod inline_style;
#[path = "interface_objects.rs"]
mod interface_objects;
#[path = "interfaces.rs"]
mod interfaces;
#[path = "intl.rs"]
mod intl;
#[path = "lazy_bindings.rs"]
mod lazy_bindings;
#[path = "listener_errors.rs"]
mod listener_errors;
#[path = "markup.rs"]
mod markup;
#[path = "media.rs"]
mod media;
#[path = "observers.rs"]
mod observers;
#[path = "platform.rs"]
mod platform;
#[path = "platform25.rs"]
mod platform25;
#[path = "platform26.rs"]
mod platform26;
#[path = "platform27.rs"]
mod platform27;
#[path = "reflection.rs"]
mod reflection;
#[path = "shadow.rs"]
mod shadow;
#[path = "smil.rs"]
mod smil;
#[path = "stream_lifecycle.rs"]
mod stream_lifecycle;
#[path = "teardown.rs"]
mod teardown;
#[path = "traversal.rs"]
mod traversal;
#[path = "trusted_types.rs"]
mod trusted_types;
#[path = "url_patterns.rs"]
mod url_patterns;
#[path = "web_assembly.rs"]
mod web_assembly;
#[path = "web_globals.rs"]
mod web_globals;
#[path = "web_platform24.rs"]
mod web_platform24;

/// The largest `n` for which `plain(n)`, a function that calls itself `n` times, does not run
/// out of stack.
fn deepest_call(mut eval: impl FnMut(&str) -> Result<lode_js::Value, lode_js::JsError>) -> u32 {
    let mut fits = |n: u32| eval(&format!("plain({n})")) == Ok(lode_js::Value::Number(1.0));
    let (mut low, mut high) = (0, 1 << 20);
    assert!(!fits(high));
    while low + 1 < high {
        let middle = u32::midpoint(low, high);
        if fits(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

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
