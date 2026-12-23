//! WPT CSS reftests: a vendored, script-free subset of web-platform-tests (`tests/wpt`, see its
//! README) rendered through the public API. Each test and its match or mismatch reference are
//! loaded from `file:` URLs inside the vendored tree at 800x600, scale 1, and their pixels
//! compared exactly, or within the range of a `<meta name=fuzzy>` when the test has one.
//!
//! `tests/wpt/expected-pass.txt` lists the tests that pass today. The test fails when a listed
//! test fails (a regression) or when fewer than `BASELINE` tests pass; tests that pass without
//! being listed are printed so they can be added. `LODE_WPT_UPDATE=1` rewrites the list from the
//! current results (the baseline is raised by hand, and only ever up).

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, ViewConfig, ViewEvent};

/// Tests drawn in DejaVu Sans instead of the engine's default font, Liberation Sans. Their references are
/// drawn another way than the test and only match it in a font whose lines have no gap, whose
/// letters are in the first face or whose space ends near a whole pixel. Chromium 158 with
/// Liberation fails all but the last two, which it passes because it places glyphs on whole
/// pixels (their boxes match here too).
const IN_DEJAVU: [&str; 9] = [
    "css/CSS2/box-display/box-generation-001.xht",
    "css/CSS2/box-display/display-013.xht",
    "css/CSS2/generated-content/content-counter-009.xht",
    "css/CSS2/generated-content/content-counter-010.xht",
    "css/CSS2/linebox/inline-formatting-context-003.xht",
    "css/CSS2/linebox/inline-formatting-context-005.xht",
    "css/CSS2/linebox/inline-formatting-context-006.xht",
    "css/css-position/position-absolute-in-inline-005.html",
    "css/css-position/position-absolute-in-inline-006.html",
];
const DEJAVU: &str = ":where(html){font-family:DejaVu Sans}";

/// Non-regression floor: the number of vendored tests that pass today. Only ever raised.
const BASELINE: usize = 910;

/// Worker threads (each has its own engine).
const THREADS: usize = 4;
/// A test slower than this (both renders together) is listed in the report.
const SLOW: Duration = Duration::from_secs(2);

/// A test's verdict and how long both renders took.
type Outcome = (Result<(), String>, Duration);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/wpt")
        .canonicalize()
        .expect("tests/wpt exists")
}

/// What `<meta name=fuzzy>` allows: at most `max_difference` per channel on at most
/// `total_pixels` pixels. The lower bounds of the ranges are not enforced.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct Fuzzy {
    max_difference: u32,
    total_pixels: u32,
}

/// The `fuzzy` meta of a test that applies to its reference `ref_name` (a bare
/// `maxDifference=a-b;totalPixels=c-d` applies to every reference).
fn parse_fuzzy(html: &str, ref_name: &str) -> Fuzzy {
    let lower = html.to_ascii_lowercase();
    let mut fuzzy = Fuzzy::default();
    let mut from = 0;
    while let Some(at) = lower[from..].find("<meta") {
        let start = from + at;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        from = end.max(start + 5);
        let tag = &html[start..end];
        if !tag.to_ascii_lowercase().contains("name=\"fuzzy\"")
            && !tag.to_ascii_lowercase().contains("name=fuzzy")
        {
            continue;
        }
        let Some(c) = tag.to_ascii_lowercase().find("content=") else {
            continue;
        };
        let rest = &tag[c + 8..];
        let Some(quote) = rest.chars().next().filter(|q| *q == '"' || *q == '\'') else {
            continue;
        };
        let body = &rest[1..];
        let content = &body[..body.find(quote).unwrap_or(body.len())];
        // `[reference:]maxDifference=a-b;totalPixels=c-d`.
        let content = match content.find("maxDifference") {
            Some(0) => content,
            Some(i) => {
                let target = content[..i].trim().trim_end_matches(':');
                let target_name = target.rsplit('/').next().unwrap_or(target);
                if target_name != ref_name {
                    continue;
                }
                &content[i..]
            }
            None => continue,
        };
        for part in content.split(';') {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            let upper: u32 = value
                .trim()
                .rsplit('-')
                .next()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            match key.trim() {
                "maxDifference" => fuzzy.max_difference = fuzzy.max_difference.max(upper),
                "totalPixels" => fuzzy.total_pixels = fuzzy.total_pixels.max(upper),
                _ => {}
            }
        }
    }
    fuzzy
}

fn render(engine: &Engine, path: &Path, dejavu: bool) -> Result<Frame, String> {
    let mut view = engine.create_view(
        ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let url = Url::from_file_path(path).map_err(|()| format!("bad path {}", path.display()))?;
    view.load_url(url.as_str());
    let events = view.drain_events();
    if !events
        .iter()
        .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
    {
        return Err(format!("load failed: {events:?}"));
    }
    if dejavu {
        view.mutate(|d| {
            if let Some(&head) = d.elements_by_tag("head").first() {
                let style = d.create_element("style");
                let text = d.create_text(DEJAVU);
                assert!(d.append_child(style, text));
                let first = d.children(head).first().copied();
                assert!(d.insert_before(head, style, first));
            }
        });
    }
    Ok(view.render())
}

/// (largest channel difference, number of pixels that differ).
fn diff(a: &Frame, b: &Frame) -> Option<(u32, u32)> {
    if (a.width, a.height) != (b.width, b.height) || a.rgba.len() != b.rgba.len() {
        return None;
    }
    // Most renders match exactly, and a per-pixel loop over a debug build's 800x600 frames took
    // longer than the renders: compare whole frames, then rows, as slices first.
    if a.rgba == b.rgba {
        return Some((0, 0));
    }
    let row = (a.width as usize * 4).max(4);
    let mut max = 0;
    let mut count = 0;
    for (ra, rb) in a.rgba.chunks(row).zip(b.rgba.chunks(row)) {
        if ra == rb {
            continue;
        }
        for (p, q) in ra.chunks_exact(4).zip(rb.chunks_exact(4)) {
            let d = p
                .iter()
                .zip(q)
                .map(|(x, y)| u32::from(x.abs_diff(*y)))
                .max()
                .unwrap_or(0);
            if d > 0 {
                count += 1;
                max = max.max(d);
            }
        }
    }
    Some((max, count))
}

/// Whether the test's render matches its reference (within the fuzz), or why not.
fn run_case(engine: &Engine, root: &Path, test: &str, reference: &str) -> Result<(), String> {
    let html = String::from_utf8_lossy(&std::fs::read(root.join(test)).map_err(|e| e.to_string())?)
        .into_owned();
    let (reference, mismatch) = reference
        .strip_prefix("!= ")
        .map_or((reference, false), |r| (r, true));
    let ref_name = reference.rsplit('/').next().unwrap_or(reference);
    let fuzzy = parse_fuzzy(&html, ref_name);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let dejavu = IN_DEJAVU.contains(&test);
        let a = render(engine, &root.join(test), dejavu)?;
        let b = render(engine, &root.join(reference), dejavu)?;
        Ok::<_, String>(diff(&a, &b))
    }));
    check_relation(result.map_err(|_| "panic".to_string())??, fuzzy, mismatch)
}

fn check_relation(result: Option<(u32, u32)>, fuzzy: Fuzzy, mismatch: bool) -> Result<(), String> {
    match result {
        None => Err("size differs".into()),
        Some((max, count)) => {
            let equal = max <= fuzzy.max_difference && count <= fuzzy.total_pixels;
            if equal != mismatch {
                Ok(())
            } else if mismatch {
                Err("mismatch reference is within tolerance".into())
            } else {
                Err(format!("{count} pixels differ, max difference {max}"))
            }
        }
    }
}

/// The directory a test is counted under: `css/CSS2/<topic>` or `css/<module>`.
fn group(test: &str) -> String {
    let parts: Vec<&str> = test.split('/').collect();
    let n = if parts.get(1) == Some(&"CSS2") { 3 } else { 2 };
    parts[..n.min(parts.len() - 1)].join("/")
}

fn read_lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

#[test]
fn wpt_css_reftests() {
    let root = root();
    let cases: Vec<(String, String)> = read_lines(&root.join("manifest.txt"))
        .iter()
        .filter_map(|l| l.split_once(' ').map(|(t, r)| (t.to_owned(), r.to_owned())))
        .collect();
    assert!(
        cases.len() >= 1000,
        "manifest has only {} tests",
        cases.len()
    );

    let started = Instant::now();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Outcome>>> = Mutex::new(vec![None; cases.len()]);
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                let engine = Engine::new(EngineConfig {
                    allow_file_urls: true,
                    ..EngineConfig::default()
                });
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((test, reference)) = cases.get(i) else {
                        break;
                    };
                    let t = Instant::now();
                    let r = run_case(&engine, &root, test, reference);
                    results.lock().unwrap()[i] = Some((r, t.elapsed()));
                }
            });
        }
    });
    let results: Vec<_> = results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("every case ran"))
        .collect();

    let mut passed: Vec<&str> = Vec::new();
    let mut per_dir: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for ((test, _), (r, took)) in cases.iter().zip(&results) {
        let entry = per_dir.entry(group(test)).or_default();
        entry.1 += 1;
        if r.is_ok() {
            entry.0 += 1;
            passed.push(test);
        }
        if *took > SLOW {
            println!("slow: {test} took {took:.1?}");
        }
    }
    passed.sort_unstable();

    println!("WPT CSS reftests: {}/{} pass", passed.len(), cases.len());
    for (dir, (ok, total)) in &per_dir {
        println!("  {dir}: {ok}/{total}");
    }
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (r, _) in &results {
        if let Err(e) = r {
            let kind = if e.contains("pixels differ") {
                "pixels differ"
            } else {
                e.split(':').next().unwrap_or(e)
            };
            *kinds.entry(kind).or_default() += 1;
        }
    }
    println!("failures by kind: {kinds:?}");
    if std::env::var_os("LODE_WPT_VERBOSE").is_some() {
        for ((test, _), (r, _)) in cases.iter().zip(&results) {
            if let Err(e) = r {
                println!("FAIL {test}: {e}");
            }
        }
    }
    println!("total time {:.1?}", started.elapsed());

    let expected_path = root.join("expected-pass.txt");
    if std::env::var_os("LODE_WPT_UPDATE").is_some_and(|v| v == "1") {
        let mut out = String::from(
            "# WPT CSS reftests that pass (see crates/lodestone/tests/wpt_css.rs). Regenerate with\n\
             # LODE_WPT_UPDATE=1 cargo test -p lodestone --test integration wpt_css:: -- --nocapture\n",
        );
        for t in &passed {
            out.push_str(t);
            out.push('\n');
        }
        std::fs::write(&expected_path, out).unwrap();
        return;
    }

    let expected = read_lines(&expected_path);
    let regressions: Vec<String> = expected
        .iter()
        .filter(|t| !passed.contains(&t.as_str()))
        .map(|t| {
            let why = cases
                .iter()
                .position(|(c, _)| c == t)
                .and_then(|i| results[i].0.as_ref().err().cloned())
                .unwrap_or_else(|| "not in the manifest".into());
            format!("{t}: {why}")
        })
        .collect();
    let new: Vec<&&str> = passed
        .iter()
        .filter(|t| !expected.iter().any(|e| e == **t))
        .collect();
    if !new.is_empty() {
        println!(
            "{} newly passing (add them with LODE_WPT_UPDATE=1):",
            new.len()
        );
        for t in new.iter().take(50) {
            println!("  {t}");
        }
    }
    assert!(
        regressions.is_empty(),
        "{} WPT tests that passed now fail:\n{}",
        regressions.len(),
        regressions.join("\n")
    );
    assert!(
        passed.len() >= BASELINE,
        "passed {} < baseline {BASELINE}",
        passed.len()
    );
}

#[test]
fn mismatch_requires_a_real_difference_and_successful_rendering() {
    let fuzzy = Fuzzy {
        max_difference: 2,
        total_pixels: 4,
    };
    assert!(check_relation(None, fuzzy, true).is_err());
    for diff in [(0, 0), (2, 4), (1, 3)] {
        assert!(check_relation(Some(diff), fuzzy, true).is_err());
        assert!(check_relation(Some(diff), fuzzy, false).is_ok());
    }
    for diff in [(2, 5), (3, 1)] {
        assert!(check_relation(Some(diff), fuzzy, true).is_ok());
        assert!(check_relation(Some(diff), fuzzy, false).is_err());
    }
}
