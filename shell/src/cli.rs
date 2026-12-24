//! Command-line parsing (std only).

use std::path::PathBuf;

use lodestone::Url;

use crate::{bench, timings};

pub const HELP: &str = "\
Lodestone test host

Usage: lode-shell [OPTIONS] <FILE.html | URL>

Options:
  --png <OUT>     Render once, write a PNG and exit (headless)
  --width <px>    Viewport width in device pixels (default 800)
  --height <px>   Viewport height in device pixels (default 600)
  --scale <f>     Device scale factor (default 1.0)
  --readable      With --png: try responsive reflow for obscured large text
  --find <text>   Highlight text in a viewport PNG and print the match count
  --find-index N  Select the Nth match, 1..1000 (requires --find)
  --find-case     Match case (requires --find)
  --find-word     Match whole words (requires --find)
  --find-ignore-accents
                  Ignore combining accents (requires --find)
  --full-page     With --png: use the document height (capped at 16384)
  --isolated      Linux sandboxed renderer, one origin per process,
                  local UTF-8 HTML or same-origin GET with --allow-network
  --mcp           Isolated window driven by an AI agent: a Model Context Protocol server
                  on stdin and stdout, with the tools a person at the window has
                  (docs/MCP.md). The file or URL is optional
  --remote-frames With --isolated --allow-network, run nested cross-origin HTTP(S)
                  frames in separate renderers (up to eight)
  --download-dir <DIR>  Offer downloads in an existing folder after confirmation
                  (isolated network windows only, off by default)
  --window        Open a window (default when --png is not given)
  --gpu           Use wgpu for an ordinary window or an isolated PNG.
                  Isolated windows use wgpu by default and fall back to CPU
                  display if the compositor fails.
  --cpu           Use CPU display for an isolated window
  --events        Print view events to stderr
  --measure-paint Report the first contentful frame to stdout as JSON
                  (isolated viewport PNG with JavaScript enabled)
  --allow-network Allow http(s) URLs (built-in HTTP client with TLS certificate
                  verification, redirects, no cookies, in-memory HTTP cache); without it the shell
                  makes no network access and an http(s) URL is refused
  --cookies       With --allow-network: keep cookies in memory for this run (RFC 6265bis;
                  third-party cookies are blocked; nothing is written to disk).
                  Isolated mode with --allow-network always does this
  --cookie-file <path>
                  With --allow-network: like --cookies, and keep the persistent cookies in
                  this file across runs (read at start, written at exit; it holds login
                  sessions, so it is created readable by the owner only)
  --no-cache      With --allow-network: turn the in-memory HTTP cache off (the cache
                  follows RFC 9111 as a private cache; reload revalidates; at most 8 MiB
                  per response and 64 MiB in total; nothing is written to disk)
  --enable-javascript
                  Run scripts on a dedicated 256 MiB stack (off by default).
                  Console messages and errors go to stderr. Use trusted pages only.
  --wait <ms>     With --enable-javascript and --png, wait up to this many
                  milliseconds for timers, frames and pending loads. With
                  --allow-network, listen for replies for the full interval. By default
                  process only work already due before taking the snapshot.
  --system-fonts  Match font-family names against the system's fonts (output then
                  depends on the machine). Isolated Linux uses up to 32 MiB from
                  /usr/share/fonts. By default only bundled fonts are used.
  --bench [N]     Time parse/style/layout/paint/raster on a generated page of N
                  elements (default 10000, at most 1000000); needs no file
  --bench-iterations <n>
                  With --bench: runs per stage (default 5, at most 1000)
  --timings [BYTES]
                  Time each layout stage of a full layout and of a resize relayout, on
                  FILE.html if given, else on a generated text-heavy page of about BYTES
                  (default 540000, at most 67108864); --width is the first width
  --resize-width <px>
                  With --timings: the width after the resize (default 640)
  --timings-iterations <n>
                  With --timings: runs, the minimum per stage is printed (default 3, at most 100)
  -h, --help      Show this help
  --version       Show the version

Window keys: Alt+Left/Right back/forward (single-process mode), F5 or Ctrl+R reload, arrows,
Home/End/PageUp/PageDown scroll, Ctrl+Q quits (Escape too, without --isolated).
Ctrl+= / Ctrl+- zoom, Ctrl+0 reset, F9 try reading reflow at the top of a page.
F7 toggles caret browsing. Move with arrows or Home/End, hold Shift to select.
";

#[derive(Debug, PartialEq)]
pub struct Options {
    pub isolated: bool,
    /// `--mcp`: an agent drives the isolated window over stdin and stdout.
    pub mcp: bool,
    pub remote_frames: bool,
    pub target: String,
    pub png: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub readable: bool,
    pub find: Option<lode_ipc::Find>,
    pub find_index: Option<u16>,
    pub full_page: bool,
    pub events: bool,
    pub measure_paint: bool,
    /// Present through wgpu (default for isolated windows only).
    pub gpu: bool,
    /// `--system-fonts`: also use the operating system's fonts.
    pub system_fonts: bool,
    /// `--enable-javascript`: `EngineConfig::scripting`.
    pub enable_javascript: bool,
    pub wait_ms: Option<u32>,
    /// `--allow-network`: give the view an `HttpFetcher`.
    pub allow_network: bool,
    /// `--cookies`: the `HttpFetcher` gets an in-memory cookie jar (needs `--allow-network`).
    pub cookies: bool,
    /// `--cookie-file`: the persistent cookies are read from and written to this file (implies
    /// `cookies`).
    pub cookie_file: Option<PathBuf>,
    /// `--no-cache`: no HTTP memory cache around the fetcher (needs `--allow-network`).
    pub no_cache: bool,
    /// `--bench`: element count of the generated page.
    pub bench: Option<usize>,
    pub bench_iterations: usize,
    /// `--timings`: `Some(bytes)` of the generated page (used when no file is given).
    pub timings: Option<usize>,
    pub resize_width: u32,
    pub timings_iterations: usize,
}

#[derive(Debug, PartialEq)]
pub enum Command {
    Run(Box<Options>),
    Help,
    Version,
}

fn value<'a>(it: &mut impl Iterator<Item = &'a String>, flag: &str) -> Result<&'a String, String> {
    it.next().ok_or_else(|| format!("{flag} needs a value"))
}

fn number<T: std::str::FromStr>(text: &str, flag: &str) -> Result<T, String> {
    text.parse()
        .map_err(|_| format!("invalid value for {flag}: {text}"))
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let mut target = None;
    let mut png = None;
    let mut download_dir = None;
    let (mut width, mut height, mut scale) = (800u32, 600u32, 1.0f32);
    let (mut full_page, mut events, mut window) = (false, false, false);
    let mut readable = false;
    let mut measure_paint = false;
    let (mut query, mut find_index) = (None, None);
    let (mut case_sensitive, mut whole_word, mut ignore_accents) = (false, false, false);
    let mut system_fonts = false;
    let mut isolated = false;
    let mut mcp = false;
    let mut remote_frames = false;
    let mut gpu = false;
    let mut cpu = false;
    let mut enable_javascript = false;
    let mut wait_ms = None;
    let mut allow_network = false;
    let mut cookies = false;
    let mut cookie_file = None;
    let mut no_cache = false;
    let mut bench = None;
    let mut bench_iterations = None;
    let mut timings = None;
    let mut resize_width = timings::DEFAULT_RESIZE_WIDTH;
    let mut timings_iterations = None;
    let mut it = args.iter().peekable();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--version" => return Ok(Command::Version),
            "--download-dir" => {
                download_dir = Some(PathBuf::from(value(&mut it, "--download-dir")?))
            }
            "--png" => png = Some(PathBuf::from(value(&mut it, "--png")?)),
            "--width" => width = number(value(&mut it, "--width")?, "--width")?,
            "--height" => height = number(value(&mut it, "--height")?, "--height")?,
            "--scale" => scale = number(value(&mut it, "--scale")?, "--scale")?,
            "--find" => {
                let text = value(&mut it, "--find")?;
                if text.is_empty()
                    || text.chars().count() > lode_ipc::MAX_QUERY
                    || text.chars().any(char::is_control)
                {
                    return Err("--find expects 1 to 256 characters without controls".into());
                }
                query = Some(text.to_string());
            }
            "--find-index" => {
                let index = number(value(&mut it, "--find-index")?, "--find-index")?;
                if !(1..=1000).contains(&index) {
                    return Err("--find-index expects 1 to 1000".into());
                }
                find_index = Some(index);
            }
            "--find-case" => case_sensitive = true,
            "--find-word" => whole_word = true,
            "--find-ignore-accents" => ignore_accents = true,
            "--readable" => readable = true,
            "--full-page" => full_page = true,
            "--window" => window = true,
            "--events" => events = true,
            "--measure-paint" => measure_paint = true,
            "--isolated" => isolated = true,
            "--mcp" => (mcp, isolated) = (true, true),
            "--remote-frames" => remote_frames = true,
            "--gpu" => gpu = true,
            "--cpu" => cpu = true,
            "--system-fonts" => system_fonts = true,
            "--enable-javascript" => enable_javascript = true,
            "--wait" => wait_ms = Some(number(value(&mut it, "--wait")?, "--wait")?),
            "--allow-network" => allow_network = true,
            "--cookies" => cookies = true,
            "--cookie-file" => {
                cookie_file = Some(PathBuf::from(value(&mut it, "--cookie-file")?));
                cookies = true;
            }
            "--no-cache" => no_cache = true,
            "--bench" => {
                // The count is optional: only a purely numeric next argument is taken.
                let n = match it.next_if(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()))
                {
                    Some(text) => number(text, "--bench")?,
                    None => bench::DEFAULT_ELEMENTS,
                };
                if !(4..=bench::MAX_ELEMENTS).contains(&n) {
                    return Err(format!(
                        "--bench must be between 4 and {} elements",
                        bench::MAX_ELEMENTS
                    ));
                }
                bench = Some(n);
            }
            "--timings" => {
                let n = match it.next_if(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()))
                {
                    Some(text) => number(text, "--timings")?,
                    None => timings::DEFAULT_BYTES,
                };
                if !(1000..=timings::MAX_BYTES).contains(&n) {
                    return Err(format!(
                        "--timings must be between 1000 and {} bytes",
                        timings::MAX_BYTES
                    ));
                }
                timings = Some(n);
            }
            "--resize-width" => {
                resize_width = number(value(&mut it, "--resize-width")?, "--resize-width")?;
            }
            "--timings-iterations" => {
                let n: usize = number(
                    value(&mut it, "--timings-iterations")?,
                    "--timings-iterations",
                )?;
                if !(1..=timings::MAX_ITERATIONS).contains(&n) {
                    return Err(format!(
                        "--timings-iterations must be between 1 and {}",
                        timings::MAX_ITERATIONS
                    ));
                }
                timings_iterations = Some(n);
            }
            "--bench-iterations" => {
                let n: usize = number(value(&mut it, "--bench-iterations")?, "--bench-iterations")?;
                if !(1..=bench::MAX_ITERATIONS).contains(&n) {
                    return Err(format!(
                        "--bench-iterations must be between 1 and {}",
                        bench::MAX_ITERATIONS
                    ));
                }
                bench_iterations = Some(n);
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            positional => {
                if target.replace(positional.to_string()).is_some() {
                    return Err("only one file or URL may be given".into());
                }
            }
        }
    }
    if bench.is_some() {
        if target.is_some() || png.is_some() || window || full_page || events {
            return Err(
                "--bench cannot be combined with a file, --png, --window, --full-page or --events"
                    .into(),
            );
        }
    } else if bench_iterations.is_some() {
        return Err("--bench-iterations needs --bench".into());
    }
    if wait_ms.is_some() && (!enable_javascript || png.is_none()) {
        return Err("--wait needs --enable-javascript and --png".into());
    }
    if enable_javascript && (bench.is_some() || timings.is_some()) {
        return Err("--enable-javascript cannot be combined with --bench or --timings".into());
    }
    if download_dir.is_some() && (!isolated || !allow_network || png.is_some() || bench.is_some()) {
        return Err("--download-dir requires --isolated --allow-network and a window".into());
    }
    if cookies && !allow_network {
        return Err("--cookies needs --allow-network".into());
    }
    if no_cache && !allow_network {
        return Err("--no-cache needs --allow-network".into());
    }
    if allow_network && (bench.is_some() || timings.is_some()) {
        return Err("--allow-network cannot be combined with --bench or --timings".into());
    }
    if timings.is_some() {
        if bench.is_some() || png.is_some() || window || full_page || events {
            return Err(
                "--timings cannot be combined with --bench, --png, --window, --full-page or --events"
                    .into(),
            );
        }
        if resize_width == 0 {
            return Err("--resize-width must be at least 1".into());
        }
    } else if timings_iterations.is_some() {
        return Err("--timings-iterations needs --timings".into());
    }
    if mcp && png.is_some() {
        return Err("--mcp needs a window".into());
    }
    let target = match (target, bench, timings) {
        (None, _, _) if mcp => String::new(),
        (Some(t), _, _) => t,
        (None, Some(_), _) | (None, _, Some(_)) => String::new(),
        (None, None, None) => return Err("missing <FILE.html | URL>".into()),
    };
    if width == 0 || height == 0 {
        return Err("--width and --height must be at least 1".into());
    }
    if !(scale.is_finite() && scale > 0.0) {
        return Err("--scale must be a positive number".into());
    }
    if window && png.is_some() {
        return Err("--window and --png cannot be combined".into());
    }
    if query.is_none() && (find_index.is_some() || case_sensitive || whole_word || ignore_accents) {
        return Err("find options require --find".into());
    }
    if query.is_some() && (png.is_none() || full_page) {
        return Err("--find needs a viewport --png capture".into());
    }
    if readable && (png.is_none() || full_page) {
        return Err("--readable needs a viewport --png capture".into());
    }
    if full_page && png.is_none() {
        return Err("--full-page needs --png".into());
    }
    if cpu && (gpu || !isolated || png.is_some()) {
        return Err("--cpu requires an isolated window without --gpu".into());
    }
    gpu |= isolated && png.is_none() && !cpu;
    if gpu && ((png.is_some() && !isolated) || bench.is_some() || timings.is_some()) {
        return Err(
            "--gpu with --png requires --isolated and cannot be used with benchmarks".into(),
        );
    }
    if isolated && (bench.is_some() || timings.is_some()) {
        return Err("--isolated does not support --bench or --timings".into());
    }
    if measure_paint
        && (!isolated
            || !enable_javascript
            || png.is_none()
            || full_page
            || readable
            || query.is_some())
    {
        return Err("--measure-paint needs --isolated --enable-javascript and a viewport --png without --find or --readable".into());
    }
    if remote_frames && !(isolated && allow_network) {
        return Err("--remote-frames requires --isolated and --allow-network".into());
    }
    Ok(Command::Run(Box::new(Options {
        isolated,
        mcp,
        download_dir,
        remote_frames,
        target,
        png,
        width,
        height,
        scale,
        full_page,
        readable,
        find: query.map(|query| lode_ipc::Find::Set {
            query,
            case_sensitive,
            whole_word,
            ignore_accents,
        }),
        find_index,
        events,
        measure_paint,
        gpu,
        system_fonts,
        enable_javascript,
        wait_ms,
        allow_network,
        cookies,
        cookie_file,
        no_cache,
        bench,
        bench_iterations: bench_iterations.unwrap_or(bench::DEFAULT_ITERATIONS),
        timings,
        resize_width,
        timings_iterations: timings_iterations.unwrap_or(timings::DEFAULT_ITERATIONS),
    })))
}

/// Turns a bare path into an absolute `file:` URL; URLs with a scheme pass through.
pub fn resolve_target(target: &str) -> Result<Url, String> {
    // A single-letter "scheme" is a Windows drive letter, not a URL.
    if let Ok(url) = Url::parse(target)
        && url.scheme().len() > 1
    {
        return Ok(url);
    }
    let path = std::fs::canonicalize(target).map_err(|e| format!("cannot open {target}: {e}"))?;
    Url::from_file_path(&path)
        .map_err(|()| format!("cannot make a file URL from {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn find_requires_a_bounded_query_and_viewport() {
        let whole = [
            "--find",
            "Åland",
            "--find-word",
            "--find-ignore-accents",
            "--find-index",
            "3",
            "--png",
            "out.png",
            "doc.html",
        ];
        let Command::Run(o) = parse(&args(&whole)).unwrap() else {
            panic!()
        };
        assert_eq!(o.find_index, Some(3));
        assert!(matches!(
            o.find,
            Some(lode_ipc::Find::Set {
                case_sensitive: false,
                whole_word: true,
                ignore_accents: true,
                ..
            })
        ));
        assert!(parse(&args(&["--find", "test", "doc.html"])).is_err());
        assert!(parse(&args(&["--find-word", "--png", "out", "doc.html"])).is_err());
        for ix in ["0", "1001", "-1", "bad"] {
            let mut query = args(&whole);
            query[5] = ix.into();
            assert!(parse(&query).is_err());
        }
        for q in ["".into(), "a\nb".into(), "x".repeat(257)] {
            let mut query = args(&whole);
            query[1] = q;
            assert!(parse(&query).is_err());
        }
    }

    #[test]
    fn parses_png_options() {
        let c = parse(&args(&["--png", "o.png", "--width", "320", "a.html"])).unwrap();
        let Command::Run(o) = c else { panic!() };
        assert_eq!(o.width, 320);
        assert_eq!(o.height, 600);
        assert_eq!(o.png, Some(PathBuf::from("o.png")));
    }

    #[test]
    fn gpu_is_opt_in_for_ordinary_windows() {
        let Command::Run(o) = parse(&args(&["a.html"])).unwrap() else {
            panic!()
        };
        assert!(!o.gpu);
        let Command::Run(o) = parse(&args(&["--gpu", "--window", "a.html"])).unwrap() else {
            panic!()
        };
        assert!(o.gpu);
        assert!(parse(&args(&["--gpu", "--png", "o.png", "a.html"])).is_err());
        assert!(parse(&args(&["--gpu", "--bench"])).is_err());
    }

    #[test]
    fn only_isolated_windows_default_to_gpu() {
        let gpu = |args_list: &[&str]| {
            let Command::Run(o) = parse(&args(args_list)).unwrap() else {
                panic!()
            };
            o.gpu
        };
        assert!(gpu(&["--isolated", "a.html"]));
        assert!(gpu(&[
            "--window",
            "--isolated",
            "--enable-javascript",
            "a.html"
        ]));
        assert!(!gpu(&["--cpu", "--isolated", "a.html"]));
        assert!(!gpu(&["--isolated", "--png", "out.png", "a.html"]));
        assert!(gpu(&["--isolated", "--gpu", "--png", "out.png", "a.html"]));
        assert!(parse(&args(&["--isolated", "--cpu", "--gpu", "a.html"])).is_err());
        assert!(
            parse(&args(&[
                "--cpu",
                "--isolated",
                "--png",
                "out.png",
                "a.html"
            ]))
            .is_err()
        );
        assert!(parse(&args(&["--cpu", "a.html"])).is_err());
    }

    #[test]
    fn mcp_is_an_isolated_window_with_an_optional_page() {
        let Command::Run(o) = parse(&args(&["--mcp"])).unwrap() else {
            panic!()
        };
        assert!(o.mcp && o.isolated && o.gpu && o.target.is_empty());
        let Command::Run(o) = parse(&args(&["--mcp", "a.html"])).unwrap() else {
            panic!()
        };
        assert_eq!(o.target, "a.html");
        for with in ["--png", "--bench"] {
            assert!(parse(&args(&["--mcp", with, "9", "a.html"])).is_err());
        }
        assert!(parse(&args(&["--isolated"])).is_err());
    }

    #[test]
    fn paint_measurement_is_limited_to_scripted_isolated_viewports() {
        let flags = [
            "--measure-paint",
            "--enable-javascript",
            "--isolated",
            "--png",
            "out.png",
            "a.html",
        ];
        assert!(parse(&args(&flags)).is_ok());
        for omitted in ["--enable-javascript", "--isolated", "--png"] {
            let mut bad = flags.to_vec();
            bad.retain(|v| *v != omitted && !(omitted == "--png" && *v == "out.png"));
            assert!(parse(&args(&bad)).is_err());
        }
        for extra in ["--readable", "--full-page"] {
            let mut bad = flags.to_vec();
            bad.push(extra);
            assert!(parse(&args(&bad)).is_err());
        }
    }

    #[test]
    fn system_fonts_flag_is_opt_in() {
        let Command::Run(o) = parse(&args(&["a.html"])).unwrap() else {
            panic!()
        };
        assert!(!o.system_fonts);
        let Command::Run(o) = parse(&args(&["--system-fonts", "a.html"])).unwrap() else {
            panic!()
        };
        assert!(o.system_fonts);
        let Command::Run(o) = parse(&args(&["--isolated", "--system-fonts", "a.html"])).unwrap()
        else {
            panic!()
        };
        assert!(o.isolated && o.system_fonts);
        assert!(parse(&args(&["--isolated", "--cookies", "a.html"])).is_err());
        let with = [
            "--isolated",
            "--allow-network",
            "--cookie-file",
            "c",
            "a.html",
        ];
        assert!(parse(&args(&with)).is_ok());
    }

    #[test]
    fn enable_javascript_is_opt_in_and_only_snapshots_have_a_wait_limit() {
        let Command::Run(o) = parse(&args(&["a.html"])).unwrap() else {
            panic!()
        };
        assert!(!o.enable_javascript);
        let Command::Run(o) =
            parse(&args(&["--enable-javascript", "--png", "o.png", "a.html"])).unwrap()
        else {
            panic!()
        };
        assert!(o.enable_javascript);
        assert!(parse(&args(&["--enable-javascript", "a.html"])).is_ok());
        assert!(parse(&args(&["--enable-javascript", "--window", "a.html"])).is_ok());
        assert!(parse(&args(&["--enable-javascript", "--wait", "5", "a.html"])).is_err());
        assert!(parse(&args(&["--png", "a.png", "--wait", "5", "a.html"])).is_err());
        assert!(parse(&args(&["--enable-javascript", "--bench"])).is_err());
    }

    #[test]
    fn allow_network_flag_is_opt_in() {
        let Command::Run(o) = parse(&args(&["http://a.test/"])).unwrap() else {
            panic!()
        };
        assert!(!o.allow_network);
        let Command::Run(o) = parse(&args(&["--allow-network", "http://a.test/"])).unwrap() else {
            panic!()
        };
        assert!(o.allow_network);
        assert_eq!(o.target, "http://a.test/");
        assert!(parse(&args(&["--no-cache", "http://a.test/"])).is_err());
        let Command::Run(o) =
            parse(&args(&["--allow-network", "--no-cache", "http://a.test/"])).unwrap()
        else {
            panic!()
        };
        assert!(o.no_cache);
        assert!(parse(&args(&["--allow-network", "--bench"])).is_err());
        assert!(parse(&args(&["--allow-network", "--timings"])).is_err());
    }

    #[test]
    fn downloads_need_an_isolated_network_window() {
        let Command::Run(o) = parse(&args(&[
            "--isolated",
            "--allow-network",
            "--download-dir",
            "folder",
            "a.html",
        ]))
        .unwrap() else {
            panic!()
        };
        assert_eq!(
            o.download_dir.as_deref(),
            Some(std::path::Path::new("folder"))
        );
        for argv in [
            vec!["--isolated", "--download-dir", "folder", "a.html"],
            vec!["--allow-network", "--download-dir", "folder", "a.html"],
            vec![
                "--isolated",
                "--allow-network",
                "--download-dir",
                "folder",
                "--png",
                "a.png",
                "a.html",
            ],
        ] {
            assert!(parse(&args(&argv)).is_err());
        }
    }

    #[test]
    fn cookies_flag_needs_allow_network() {
        let Command::Run(o) =
            parse(&args(&["--allow-network", "--cookies", "http://a.test/"])).unwrap()
        else {
            panic!()
        };
        assert!(o.cookies);
        let Command::Run(o) = parse(&args(&["--allow-network", "http://a.test/"])).unwrap() else {
            panic!()
        };
        assert!(!o.cookies);
        assert!(parse(&args(&["--cookies", "http://a.test/"])).is_err());
        let Command::Run(o) = parse(&args(&[
            "--allow-network",
            "--cookie-file",
            "c.txt",
            "http://a.test/",
        ]))
        .unwrap() else {
            panic!()
        };
        assert!(o.cookies);
        assert_eq!(o.cookie_file, Some(PathBuf::from("c.txt")));
        assert!(parse(&args(&["--cookie-file", "c.txt", "http://a.test/"])).is_err());
        assert!(
            parse(&args(&[
                "--isolated",
                "--allow-network",
                "--cookie-file",
                "c.txt",
                "http://a.test/"
            ]))
            .is_ok()
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["--bogus", "a"])).is_err());
        assert!(parse(&args(&["--width", "x", "a"])).is_err());
        assert!(parse(&args(&["--full-page", "a"])).is_err());
        assert!(parse(&args(&["a", "b"])).is_err());
    }

    #[test]
    fn parses_bench_options() {
        let run = |a: &[&str]| match parse(&args(a)).unwrap() {
            Command::Run(o) => o,
            _ => panic!(),
        };
        assert_eq!(run(&["--bench"]).bench, Some(10_000));
        assert_eq!(run(&["--bench", "250"]).bench, Some(250));
        let o = run(&["--bench", "--bench-iterations", "2", "--width", "300"]);
        assert_eq!(
            (o.bench, o.bench_iterations, o.width),
            (Some(10_000), 2, 300)
        );
        assert!(parse(&args(&["--bench", "1000001"])).is_err());
        assert!(parse(&args(&["--bench", "3"])).is_err());
        assert!(parse(&args(&["--bench-iterations", "0", "--bench"])).is_err());
        assert!(parse(&args(&["--bench-iterations", "3"])).is_err());
        assert!(parse(&args(&["--bench", "a.html"])).is_err());
    }

    #[test]
    fn parses_timings_options() {
        let run = |a: &[&str]| match parse(&args(a)).unwrap() {
            Command::Run(o) => o,
            _ => panic!(),
        };
        let o = run(&["--timings"]);
        assert_eq!(
            (o.timings, o.resize_width, o.timings_iterations),
            (Some(540_000), 640, 3)
        );
        let o = run(&["--timings", "5400000", "--resize-width", "500"]);
        assert_eq!((o.timings, o.resize_width), (Some(5_400_000), 500));
        assert_eq!(run(&["--timings", "a.html"]).target, "a.html");
        assert!(parse(&args(&["--timings", "999"])).is_err());
        assert!(parse(&args(&["--timings", "--resize-width", "0"])).is_err());
        assert!(parse(&args(&["--timings-iterations", "2"])).is_err());
        assert!(parse(&args(&["--timings", "--bench"])).is_err());
        assert!(parse(&args(&["--timings", "--png", "o.png"])).is_err());
    }

    #[test]
    fn urls_pass_through() {
        assert_eq!(
            resolve_target("about:blank").unwrap().as_str(),
            "about:blank"
        );
        assert!(resolve_target("/definitely/not/here.html").is_err());
    }
}
