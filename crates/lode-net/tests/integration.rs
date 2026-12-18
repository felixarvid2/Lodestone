//! Every integration test of `lode-net` in one test binary: one link instead of one per file.
//! Each `tests/*.rs` file is a module here (the files are not moved, so their history and paths
//! stay put). Run one file's tests with `cargo test -p lode-net --test integration <file>::`.
//! `every_test_file_is_a_module` fails when a new `tests/*.rs` file is not listed below.

#[path = "body.rs"]
mod body;
#[cfg(feature = "http-client")]
#[path = "cache.rs"]
mod cache;
#[cfg(feature = "http-client")]
#[path = "cookies.rs"]
mod cookies;
#[path = "cors.rs"]
mod cors;
#[path = "data_url.rs"]
mod data_url;
#[path = "fetch.rs"]
mod fetch;
#[cfg(feature = "http-client")]
#[path = "http.rs"]
mod http;
#[path = "origin.rs"]
mod origin;
#[path = "policy.rs"]
mod policy;
#[path = "redirect.rs"]
mod redirect;
#[path = "referrer.rs"]
mod referrer;
#[path = "referrer_policy.rs"]
mod referrer_policy;
#[path = "sniff.rs"]
mod sniff;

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
