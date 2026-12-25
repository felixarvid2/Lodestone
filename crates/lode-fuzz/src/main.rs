//! Stable-toolchain fuzz driver.
//!
//! `lode-fuzz <html|xhtml|css|style_attr|pipeline|restyle|relayout|frames|decode|data_url|image_decode|svg|woff2|sniff|redirects|url_policy|http_headers|csp|ipc|script|wasm|all> [--iterations N] [--seed S] [--max-len L]
//! [--slow-ms MS] [--artifacts DIR]`
//!
//! `all` runs every target but `frames` (see `NOT_IN_ALL`).
//!
//! Runs generated and byte-mutated inputs; on a panic or a slow input it writes the input to
//! `<artifacts>/<target>/` and exits non-zero.

use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use lode_fuzz::generate;
use lode_fuzz::rng::Rng;

const CSS_SNIPPETS: &[&str] = &[
    "body { margin: 0; color: #333 } p { margin: 1em 0 } a:hover { color: red }",
    "div > p + p ~ span, .a.b#c[href^='x'] { border: 1px solid rgba(0,0,0,.5); padding: 2px 4px }",
    "@media screen { h1 { font: bold 2em serif } } /* c */ li:nth-child(2n+1) { display: list-item }",
];
const STYLE_SNIPPETS: &[&str] = &[
    "color: red; margin: 0 auto",
    "border: 1px solid #000; padding: 1em; font-weight: bold !important",
];

const DATA_URL_SNIPPETS: &[&str] = &[
    "text/plain;charset=utf-8,Hello%20World",
    ";base64,SGVsbG8=",
    "text/html ; charset = \"a\\\"b\" ;BASE64, SGVs bG8",
    ",",
    "image/png;base64,%00%zz%",
];

/// Smallest real images (base64): 1x1 PNG, GIF and lossless WebP.
const IMAGE_SEEDS: &[&str] = &[
    // BMP scanlines, indexed palettes and both RLE modes.
    "Qk1CAAAAAAAAAD4AAAAoAAAAAgAAAP////8BAAEAAAAAAAQAAAAAAAAAAAAAAAIAAAAAAAAAAAAAAAAA/wAAAAAA",
    "Qk1CAAAAAAAAAD4AAAAoAAAAAgAAAP////8BAAQAAAAAAAQAAAAAAAAAAAAAAAIAAAAAAAAAAAAAAAAA/wAAAAAA",
    "Qk1CAAAAAAAAAD4AAAAoAAAAAgAAAP////8BAAgAAAAAAAQAAAAAAAAAAAAAAAIAAAAAAAAAAAAAAAAA/wAAAAAA",
    "Qk0+AAAAAAAAADYAAAAoAAAAAgAAAP////8BABgAAAAAAAgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    "Qk0+AAAAAAAAADYAAAAoAAAAAgAAAP////8BACAAAAAAAAgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    "Qk1CAAAAAAAAAD4AAAAoAAAAAgAAAP////8BAAQAAgAAAAQAAAAAAAAAAAAAAAIAAAAAAAAAAAAAAAAA/wACAQAB",
    "Qk1CAAAAAAAAAD4AAAAoAAAAAgAAAAEAAAABAAgAAQAAAAQAAAAAAAAAAAAAAAIAAAAAAAAAAAAAAAAA/wACAQAB",
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
    "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7",
    "UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==",
    // AVIF with an alpha item.
    "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAGGbWV0YQAAAAAAAAAhaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAAAAAAAOcGl0bQAAAAAAAQAAACxpbG9jAAAAAEQAAAIAAQAAAAEAAAG/AAAAJQACAAAAAQAAAa4AAAARAAAAQmlpbmYAAAAAAAIAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAABppbmZlAgAAAAACAABhdjAxQWxwaGEAAAAAGmlyZWYAAAAAAAAADmF1eGwAAgABAAEAAADDaXBycAAAAJ1pcGNvAAAAFGlzcGUAAAAAAAAACAAAAAgAAAAQcGl4aQAAAAADCAgIAAAADGF2MUOBAAwAAAAAE2NvbHJuY2x4AAEADQAGgAAAAA5waXhpAAAAAAEIAAAADGF2MUOBABwAAAAAOGF1eEMAAAAAdXJuOm1wZWc6bXBlZ0I6Y2ljcDpzeXN0ZW1zOmF1eGlsaWFyeTphbHBoYQAAAAAeaXBtYQAAAAAAAAACAAEEAQKDBAACBAEFhgcAAAA+bWRhdBIACgUYCL9lUDIGGAAAARAPEgAKCBgIv2yAhoNCMhcZR4eGIYAAaAAAAJBAyRxhSIewuhzxEQ==",
];

/// Targets `all` leaves out: `frames` builds a page with up to a dozen script contexts per input,
/// far slower than the others, so it runs on its own with fewer iterations (CI's `fuzz-smoke`).
const NOT_IN_ALL: &[&str] = &["frames"];

struct Args {
    target: String,
    iterations: u64,
    seed: u64,
    max_len: usize,
    slow: Duration,
    artifacts: PathBuf,
    /// Files to run once each instead of generating inputs (`--replay FILE`, repeatable).
    replay: Vec<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let target = it.next().ok_or("missing target")?;
    let mut a = Args {
        target,
        iterations: 10_000,
        seed: 1,
        max_len: 20_000,
        slow: Duration::from_millis(2000),
        artifacts: PathBuf::from("fuzz/artifacts"),
        replay: Vec::new(),
    };
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--iterations" => a.iterations = val()?.parse().map_err(|e| format!("{e}"))?,
            "--seed" => a.seed = val()?.parse().map_err(|e| format!("{e}"))?,
            "--max-len" => a.max_len = val()?.parse().map_err(|e| format!("{e}"))?,
            "--slow-ms" => {
                a.slow = Duration::from_millis(val()?.parse().map_err(|e| format!("{e}"))?)
            }
            "--artifacts" => a.artifacts = PathBuf::from(val()?),
            "--replay" => a.replay.push(PathBuf::from(val()?)),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(a)
}

fn read_dir_files(dir: &Path, ext: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        let mut paths: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.extension().is_some_and(|e| e == ext)
                && let Ok(b) = fs::read(&p)
            {
                out.push(b);
            }
        }
    }
    out
}

/// Seed corpus: the repository's HTML fixtures (found relative to the workspace root).
/// XML seeds for the `xhtml` target.
const XHTML_SNIPPETS: &[&str] = &[
    "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><p>a&nbsp;&copy;&#169;&#xA9;</p>",
    "<![CDATA[ a > b { color: red } ]]><p/>",
    "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:x=\"http://www.w3.org/1999/xlink\"><use x:href=\"#a\"/></svg>",
    "<template><p>x</p></template><math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi></math>",
    "<!DOCTYPE html [<!ENTITY a \"&b;\"><!ENTITY b \"&a;\">]><p>&a;</p>",
    "<!-- c --><?pi x?><foo xmlns=\"urn:x\"><div/></foo><DIV/><p a=\"1\" a=\"2\"/>",
    "<table><tr><td>1</td></tr></table><img src=\"x\"/><br></div>&bogus;&",
];

fn corpus(target: &str) -> Vec<Vec<u8>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut htmls = read_dir_files(&root.join("tests/fixtures"), "html");
    htmls.extend(read_dir_files(&root.join("tests/reftests"), "html"));
    match target {
        "css" => {
            let mut v: Vec<Vec<u8>> = CSS_SNIPPETS.iter().map(|s| s.as_bytes().to_vec()).collect();
            // Style sheets embedded in the HTML seeds make realistic CSS seeds too.
            for h in &htmls {
                let t = String::from_utf8_lossy(h);
                if let (Some(a), Some(b)) = (t.find("<style"), t.find("</style>"))
                    && let Some(gt) = t[a..].find('>')
                    && a + gt < b
                {
                    v.push(t[a + gt + 1..b].as_bytes().to_vec());
                }
            }
            v
        }
        // The first byte of an input picks the wrapper (see `fuzz_xhtml`).
        "xhtml" => XHTML_SNIPPETS
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut v = vec![(i % 3) as u8];
                v.extend_from_slice(s.as_bytes());
                v
            })
            .chain(htmls.into_iter().map(|h| {
                let mut v = vec![0];
                v.extend(h);
                v
            }))
            .collect(),
        "data_url" => DATA_URL_SNIPPETS
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect(),
        "svg" => (0..10)
            .map(|i| generated(target, &mut Rng::new(0x5eed + i), 4096))
            .collect(),
        "image_decode" => IMAGE_SEEDS
            .iter()
            .filter_map(|s| lode_net::data_url::forgiving_base64_decode(s.as_bytes(), 1 << 16).ok())
            .collect(),
        "woff2" => (0..8)
            .map(|i| generate::woff2(&mut Rng::new(i), 4096))
            .collect(),
        "sniff" | "redirects" | "url_policy" | "http_headers" | "csp" | "script" | "relayout"
        | "ipc" | "websocket" | "wasm" | "frames" => (0..16)
            .map(|i| generated(target, &mut Rng::new(0x5eed + i), 4096))
            .collect(),
        "style_attr" => STYLE_SNIPPETS
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect(),
        "pipeline" => htmls
            .into_iter()
            .map(|h| {
                let mut v = vec![1, 0, 0, 0, 0, 0];
                v.extend(h);
                v
            })
            .collect(),
        _ => htmls,
    }
}

fn generated(target: &str, rng: &mut Rng, max_len: usize) -> Vec<u8> {
    match target {
        "css" => generate::css(rng, max_len),
        "style_attr" => generate::declarations(rng, 12),
        "data_url" => {
            // Pieces that steer the processor: separators, base64 markers, escapes, quotes.
            const PIECES: [&str; 14] = [
                "text/plain",
                ";base64",
                "; base64",
                ";charset=",
                "\"",
                "\\",
                ",",
                "%",
                "%41",
                "%zz",
                "=",
                "AAAA",
                " ",
                "\u{e9}",
            ];
            let mut s = String::new();
            for _ in 0..rng.below(24) {
                s.push_str(PIECES[rng.below(PIECES.len() as u32) as usize]);
            }
            s.into_bytes()
        }
        "woff2" => generate::woff2(rng, max_len),
        "wasm" => (0..200 + rng.below(4000))
            .map(|_| {
                if rng.chance(12) {
                    0
                } else {
                    rng.next_u32() as u8
                }
            })
            .collect(),
        "sniff" => generate::sniff(rng),
        "redirects" => generate::redirects(rng),
        "url_policy" => generate::url_policy(rng),
        "http_headers" => generate::http_headers(rng),
        "csp" => generate::csp(rng),
        "ipc" => generate::ipc(rng),
        "websocket" => generate::websocket(rng),
        // The input only seeds the document and the edits (see `fuzz_relayout`).
        "script" | "relayout" | "frames" => {
            let len = (1 + rng.below(24) as usize).min(max_len);
            (0..len).map(|_| rng.next_u32() as u8).collect()
        }
        "svg" => {
            let mut d = String::from("M1 1");
            for _ in 0..rng.below(12) {
                let x = rng.below(35);
                let y = rng.below(35);
                d.push_str(&match rng.below(6) {
                    0 => format!("A8 7 {x} 1 1 {y} 5"),
                    1 => format!("Q1 3 {x} {y}"),
                    2 => format!("s{x} 2 {y} 3"),
                    3 => format!("T{x} {y}"),
                    4 => format!("l-{x} {y}"),
                    _ => format!("L{x} {y}"),
                });
            }
            format!(r##"<svg viewBox="0 0 32 32"><defs><linearGradient id="a"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><path id="p" fill="url(#a)" stroke="black" d="{d}z"/><use href="#p" x="5"/></svg>"##).into_bytes()
        }
        "image_decode" => {
            // A format signature (or none) followed by random bytes: each decoder is chosen by
            // the real format sniffing and fed noise.
            const MAGIC: [&[u8]; 7] = [
                b"BM",
                b"\x89PNG\r\n\x1a\n",
                b"GIF89a",
                b"RIFF\0\0\0\0WEBPVP8L",
                b"\xff\xd8\xff\xe0\0\x10JFIF\0",
                b"\0\0\0\x14ftypavif\0\0\0\0avif",
                b"",
            ];
            let mut v = MAGIC[rng.below(MAGIC.len() as u32) as usize].to_vec();
            let n = rng.below(max_len.min(4096) as u32 + 1);
            v.extend((0..n).map(|_| rng.next_u32() as u8));
            v
        }
        "decode" => {
            // Raw bytes, optionally behind a BOM or a meta, or generated HTML.
            let mut v: Vec<u8> = match rng.below(4) {
                0 => b"\xEF\xBB\xBF".to_vec(),
                1 => b"\xFF\xFE".to_vec(),
                2 => {
                    // A meta with a label of any decoder family, so each decoder is chosen by
                    // the real prescan path and fed random bytes.
                    const LABELS: [&str; 14] = [
                        "latin1",
                        "shift_jis",
                        "euc-jp",
                        "iso-2022-jp",
                        "gbk",
                        "gb18030",
                        "big5",
                        "euc-kr",
                        "x-user-defined",
                        "iso-2022-kr",
                        "koi8-r",
                        "windows-1251",
                        "utf-16",
                        "utf-8",
                    ];
                    let label = LABELS[rng.below(LABELS.len() as u32) as usize];
                    format!("<meta charset={label} ").into_bytes()
                }
                _ => Vec::new(),
            };
            if rng.chance(50) {
                v.extend(generate::html(rng, max_len));
            } else {
                let n = rng.below(max_len.min(4096) as u32 + 1);
                v.extend((0..n).map(|_| rng.next_u32() as u8));
            }
            v
        }
        "pipeline" => {
            let mut v: Vec<u8> = (0..6).map(|_| rng.next_u32() as u8).collect();
            v.extend(generate::html(rng, max_len));
            v
        }
        _ => generate::html(rng, max_len),
    }
}

fn save(dir: &Path, target: &str, kind: &str, seed: u64, iter: u64, input: &[u8]) {
    let d = dir.join(target);
    let _ = fs::create_dir_all(&d);
    let p = d.join(format!("{kind}-seed{seed}-iter{iter}"));
    match fs::write(&p, input) {
        Ok(()) => eprintln!("  saved {} ({} bytes)", p.display(), input.len()),
        Err(e) => eprintln!("  could not save {}: {e}", p.display()),
    }
}

/// Runs saved inputs once each and reports the time per input. Returns the number of failures.
fn replay(target: &str, a: &Args) -> u32 {
    let Some(f) = lode_fuzz::target(target) else {
        eprintln!("unknown target {target}");
        return 1;
    };
    let mut failures = 0u32;
    for path in &a.replay {
        let input = match fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("could not read {}: {e}", path.display());
                failures += 1;
                continue;
            }
        };
        let t = Instant::now();
        let result = panic::catch_unwind(AssertUnwindSafe(|| f(&input)));
        let dt = t.elapsed();
        let verdict = if result.is_err() {
            failures += 1;
            "PANIC"
        } else if dt > a.slow {
            failures += 1;
            "SLOW"
        } else {
            "ok"
        };
        println!(
            "[{target}] {} ({} bytes): {dt:.2?} {verdict}",
            path.display(),
            input.len()
        );
    }
    failures
}

/// Returns the number of failures (panics or slow inputs).
fn run(target: &str, a: &Args) -> u32 {
    let Some(f) = lode_fuzz::target(target) else {
        eprintln!("unknown target {target}");
        return 1;
    };
    let seeds = corpus(target);
    let mut rng = Rng::new(a.seed);
    let mut failures = 0u32;
    let mut slowest = (Duration::ZERO, 0u64);
    let mut total = Duration::ZERO;
    let start = Instant::now();
    for i in 0..a.iterations {
        let input = if !seeds.is_empty() && rng.chance(50) {
            let s = rng.pick(&seeds).clone();
            generate::mutate(&mut rng, &s, a.max_len)
        } else {
            generated(target, &mut rng, a.max_len)
        };
        let t = Instant::now();
        let result = panic::catch_unwind(AssertUnwindSafe(|| f(&input)));
        let dt = t.elapsed();
        total += dt;
        if dt > slowest.0 {
            slowest = (dt, i);
        }
        if result.is_err() {
            eprintln!("[{target}] PANIC at iteration {i} (seed {})", a.seed);
            save(&a.artifacts, target, "crash", a.seed, i, &input);
            failures += 1;
        } else if dt > a.slow {
            eprintln!("[{target}] SLOW input at iteration {i}: {dt:?}");
            save(&a.artifacts, target, "slow", a.seed, i, &input);
            failures += 1;
        }
        if failures >= 5 {
            eprintln!("[{target}] stopping after 5 failures");
            break;
        }
    }
    println!(
        "[{target}] {} iterations in {:.1?}, mean {:.2?}, slowest {:.2?} (iteration {}), {failures} failure(s)",
        a.iterations,
        start.elapsed(),
        total / a.iterations.max(1) as u32,
        slowest.0,
        slowest.1
    );
    failures
}

fn main() -> ExitCode {
    let a = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!(
                "error: {e}\nusage: lode-fuzz <html|xhtml|css|style_attr|pipeline|restyle|relayout|frames|decode|data_url|image_decode|svg|woff2|sniff|redirects|url_policy|http_headers|csp|ipc|script|wasm|all> [--iterations N] [--seed S] [--max-len L] [--slow-ms MS] [--artifacts DIR] [--replay FILE]..."
            );
            return ExitCode::from(2);
        }
    };
    // Keep one line per panic instead of the default multi-line report flooding the log.
    panic::set_hook(Box::new(|info| eprintln!("  panic: {info}")));
    if !a.replay.is_empty() {
        if a.target == "all" {
            eprintln!("error: --replay needs a single target");
            return ExitCode::from(2);
        }
        return if replay(&a.target, &a) > 0 {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }
    let names: Vec<&str> = if a.target == "all" {
        lode_fuzz::TARGETS
            .iter()
            .map(|(n, _)| *n)
            .filter(|n| !NOT_IN_ALL.contains(n))
            .collect()
    } else {
        vec![a.target.as_str()]
    };
    let failures: u32 = names.iter().map(|n| run(n, &a)).sum();
    if failures > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
