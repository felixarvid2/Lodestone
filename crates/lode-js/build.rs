//! Compiles the bindings' own scripts, so that a page's context loads them instead of parsing
//! them. The image of a script holds its source: positions, `toString` and errors are the same.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn scripts(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("a source directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            scripts(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "js") {
            found.push(path);
        }
    }
}

fn compile_all() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-changed=src");
    let mut found = Vec::new();
    scripts(&root.join("src"), &mut found);
    found.sort();
    let source = |path: &Path| fs::read_to_string(path).expect("a script");
    let custom = out.join("custom.js");
    fs::write(
        &custom,
        format!(
            "(function(n,...hooks){{const validation=({})(...hooks);return ({})(n,validation)}})",
            source(&root.join("src/dom/validation.js")),
            source(&root.join("src/dom/custom_core.js"))
        ),
    )
    .expect("a script");
    found.push(custom);
    let mut table = String::from("&[\n");
    for (index, script) in found.iter().enumerate() {
        // The path the script is parsed with: `PATH` in src/sort.rs.
        let path = script.ends_with("src/sort.js").then_some("lodestone:sort");
        let image = boa_engine::images::compile(&source(script), path)
            .unwrap_or_else(|error| panic!("{}: {error}", script.display()));
        let file = out.join(format!("{index}.oxc"));
        fs::write(&file, image).expect("an image");
        writeln!(
            table,
            "    boa_engine::images::Image {{ source: include_str!({script:?}), path: {path:?}, \
             image: include_bytes!({file:?}) }},"
        )
        .expect("a string");
    }
    table.push(']');
    fs::write(out.join("images.rs"), table).expect("the table");
}

fn main() {
    // An unoptimized parser needs more stack than a build script's main thread has.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(compile_all)
        .expect("a thread")
        .join()
        .expect("the scripts compile");
}
