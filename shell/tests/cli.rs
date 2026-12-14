//! End-to-end tests of the `lode-shell` binary.

use std::path::PathBuf;
use std::process::{Command, Output};

fn shell(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .args(args)
        .output()
        .expect("run lode-shell")
}

fn fixture() -> String {
    format!(
        "{}/../tests/fixtures/hello.html",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn temp_png(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("lode-shell-{}-{name}.png", std::process::id()))
}

/// (width, height) from a PNG's signature and IHDR chunk.
fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    assert_eq!(&bytes[12..16], b"IHDR");
    let be = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap());
    (be(16), be(20))
}

#[test]
fn help_exits_zero() {
    let out = shell(&["--help"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("--png"));
}

#[test]
fn bad_args_exit_one() {
    let out = shell(&["--bogus"]);
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn missing_file_exits_one() {
    let out = shell(&[
        "--png",
        temp_png("missing").to_str().unwrap(),
        "/no/such/file.html",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot open"));
}

#[test]
fn renders_png() {
    let path = temp_png("render");
    let out = shell(&["--png", path.to_str().unwrap(), &fixture()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(png_size(&bytes), (800, 600));
}

#[test]
fn full_page_is_at_least_viewport_height() {
    let path = temp_png("full");
    let out = shell(&["--png", path.to_str().unwrap(), "--full-page", &fixture()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let (w, h) = png_size(&bytes);
    assert_eq!(w, 800);
    assert!(h >= 600);
}

#[test]
fn bench_prints_stage_table() {
    let out = shell(&["--bench", "200", "--bench-iterations", "1"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    for needle in [
        "elements:      200",
        "dom nodes:",
        "display items:",
        "stage",
        "min (ms)",
        "median (ms)",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
    for stage in ["parse", "style", "layout", "paint", "raster", "total"] {
        let row = text
            .lines()
            .find(|l| l.starts_with(stage))
            .unwrap_or_else(|| panic!("no {stage} row in:\n{text}"));
        let cells: Vec<&str> = row.split_whitespace().collect();
        assert_eq!(cells.len(), 3, "{row}");
        assert!(cells[1].parse::<f64>().is_ok() && cells[2].parse::<f64>().is_ok());
    }
}

#[test]
fn bench_rejects_oversized_count() {
    let out = shell(&["--bench", "1000001"]);
    assert_eq!(out.status.code(), Some(1));
}

// ---- --allow-network (local sockets only) ----

use std::io::{Read, Write};
use std::net::TcpListener;

/// Serves `connections` requests on a local port: `/old` redirects to `/new`, `/new` is an HTML
/// page, `/plain` is `text/plain`. Returns the port and a handle that yields the request paths.
fn serve(connections: usize) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let mut paths = Vec::new();
        for _ in 0..connections {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (status, headers, body) = match path.as_str() {
                "/fetch" => (
                    "200 OK",
                    "Content-Type: text/html\r\n",
                    "<!DOCTYPE html><script>fetch('/slow').then(r=>r.text()).then(t=>console.log(t))</script>",
                ),
                "/slow" => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    ("200 OK", "Content-Type: text/plain\r\n", "delayed reply")
                }
                "/old" => ("302 Found", "Location: /new\r\n", ""),
                "/new" => (
                    "200 OK",
                    "Content-Type: text/html\r\n",
                    "<!DOCTYPE html><title>Over HTTP</title><p>hello</p>",
                ),
                "/plain" => (
                    "200 OK",
                    "Content-Type: text/plain\r\n",
                    "<b>not markup</b>",
                ),
                _ => (
                    "404 Not Found",
                    "Content-Type: text/html\r\n",
                    "<title>Gone</title>",
                ),
            };
            let response = format!(
                "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            paths.push(path);
        }
        paths
    });
    (port, handle)
}

#[test]
fn http_is_refused_without_allow_network() {
    // The shell must not even try to connect, and it must say why.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let path = temp_png("nonet");
    let url = format!("http://127.0.0.1:{port}/new");
    let out = shell(&["--png", path.to_str().unwrap(), &url]);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--allow-network"), "{err}");
    assert!(!path.exists());
    assert!(listener.accept().is_err(), "the shell connected anyway");
}

#[test]
fn allow_network_loads_an_http_page_through_a_redirect() {
    let (port, server) = serve(2);
    let path = temp_png("net");
    let out = shell(&[
        "--allow-network",
        "--events",
        "--png",
        path.to_str().unwrap(),
        &format!("http://127.0.0.1:{port}/old"),
    ]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert_eq!(server.join().unwrap(), ["/old", "/new"]);
    // The page URL is the final URL, and its title arrived.
    let committed = err
        .lines()
        .find(|l| l.contains("UrlChanged"))
        .unwrap_or_default();
    assert!(
        committed.contains("path: \"/new\"") && committed.contains(&port.to_string()),
        "{err}"
    );
    assert!(err.contains("Over HTTP"), "{err}");
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(png_size(&bytes), (800, 600));
}

#[test]
fn wait_keeps_listening_for_script_fetches_after_load_finished() {
    let (port, server) = serve(2);
    let path = temp_png("delayed");
    let out = shell(&[
        "--allow-network",
        "--enable-javascript",
        "--wait",
        "1000",
        "--png",
        path.to_str().unwrap(),
        &format!("http://127.0.0.1:{port}/fetch"),
    ]);
    let err = String::from_utf8_lossy(&out.stderr);
    let _ = std::fs::remove_file(&path);
    assert!(
        out.status.success() && err.contains("console.log: delayed reply"),
        "{err}"
    );
    assert_eq!(server.join().unwrap(), ["/fetch", "/slow"]);
}

#[test]
fn allow_network_renders_text_plain() {
    let (port, server) = serve(1);
    let path = temp_png("plain");
    let out = shell(&[
        "--allow-network",
        "--png",
        path.to_str().unwrap(),
        &format!("http://127.0.0.1:{port}/plain"),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    server.join().unwrap();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn allow_network_reports_a_refused_connection() {
    // Bind and drop to get a port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let path = temp_png("refused");
    let out = shell(&[
        "--allow-network",
        "--png",
        path.to_str().unwrap(),
        &format!("http://127.0.0.1:{port}/"),
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("failed to load"));
}

/// `/old` sets a cookie and redirects to `/new`. Returns the port and a handle that yields the
/// `Cookie` header of each request (`None` when absent).
fn serve_cookie(connections: usize) -> (u16, std::thread::JoinHandle<Vec<Option<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let mut cookies = Vec::new();
        for _ in 0..connections {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            cookies.push(request.lines().find_map(|l| {
                let (name, value) = l.split_once(": ")?;
                name.eq_ignore_ascii_case("cookie")
                    .then(|| value.to_string())
            }));
            let (status, headers, body) = if path == "/old" {
                (
                    "302 Found",
                    "Location: /new\r\nSet-Cookie: sid=1; Path=/\r\n",
                    "",
                )
            } else {
                (
                    "200 OK",
                    "Content-Type: text/html\r\n",
                    "<title>Cookie</title>",
                )
            };
            let response = format!(
                "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
        }
        cookies
    });
    (port, handle)
}

#[test]
fn cookies_flag_sends_a_redirect_cookie_and_is_off_by_default() {
    for (flag, want) in [(true, Some("sid=1".to_string())), (false, None)] {
        let (port, server) = serve_cookie(2);
        let path = temp_png(if flag { "cookies-on" } else { "cookies-off" });
        let mut args = vec!["--allow-network"];
        if flag {
            args.push("--cookies");
        }
        let url = format!("http://127.0.0.1:{port}/old");
        args.extend(["--png", path.to_str().unwrap(), &url]);
        let out = shell(&args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(server.join().unwrap(), [None, want]);
    }
}

#[test]
fn cookies_flag_needs_allow_network() {
    let out = shell(&["--cookies", "http://127.0.0.1:9/"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--allow-network"));
}

#[test]
fn enable_javascript_runs_inline_scripts_and_prints_console_output() {
    let html = std::env::temp_dir().join(format!("lode-shell-{}-js.html", std::process::id()));
    std::fs::write(
        &html,
        "<script>console.warn('hi', 1 + 1); throw new Error('boom')</script><p>text</p>",
    )
    .unwrap();
    let png = temp_png("js");
    let run = |extra: &[&str]| {
        let mut args = vec!["--png", png.to_str().unwrap(), html.to_str().unwrap()];
        args.extend_from_slice(extra);
        shell(&args)
    };
    let off = run(&[]);
    assert!(off.status.success());
    assert!(!String::from_utf8_lossy(&off.stderr).contains("console."));
    let on = run(&["--enable-javascript"]);
    let stderr = String::from_utf8_lossy(&on.stderr).into_owned();
    let _ = std::fs::remove_file(&html);
    let _ = std::fs::remove_file(&png);
    assert!(on.status.success(), "{stderr}");
    assert!(stderr.contains("console.warn: hi 2"), "{stderr}");
    assert!(
        stderr.contains("script error:") && stderr.contains("boom"),
        "{stderr}"
    );
}

#[test]
fn wait_requires_a_scripted_snapshot_and_a_valid_limit() {
    for args in [
        vec!["--enable-javascript", "--wait", "1", "--window"],
        vec!["--wait", "10", "--png", "ignored.png"],
        vec![
            "--enable-javascript",
            "--wait",
            "-1",
            "--png",
            "ignored.png",
        ],
    ] {
        let out = shell(&args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("--wait"));
    }
}

fn script_snapshot(name: &str, html: &str, extra: &[&str]) -> (String, Vec<u8>) {
    let png = temp_png(name);
    let path = png.with_extension("html");
    std::fs::write(&path, html).unwrap();
    let mut args = vec![
        "--enable-javascript",
        "--png",
        png.to_str().unwrap(),
        path.to_str().unwrap(),
        "--width",
        "20",
        "--height",
        "20",
    ];
    args.extend_from_slice(extra);
    let out = shell(&args);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{stderr}");
    let bytes = std::fs::read(&png).unwrap();
    let _ = std::fs::remove_file(png);
    let _ = std::fs::remove_file(path);
    (stderr, bytes)
}

#[test]
fn a_delayed_timer_and_animation_frame_paint_without_input() {
    let html = r#"<body style="margin:0;background:red"><script>
        setTimeout(()=>requestAnimationFrame(()=>{
            document.body.style.background='blue';
            console.log('frame ready');
        }),25);
    </script>"#;
    let (logs, actual) = script_snapshot("frame", html, &["--wait", "2000"]);
    let (_, expected) = script_snapshot("blue", r#"<body style="margin:0;background:blue">"#, &[]);
    assert!(logs.contains("console.log: frame ready"), "{logs}");
    assert_eq!(actual, expected);
}

#[test]
fn snapshot_does_not_wait_for_future_work_by_default_or_past_its_limit() {
    for (name, options) in [("due", &[][..]), ("bounded", &["--wait", "30"][..])] {
        let (logs, _) = script_snapshot(
            name,
            r#"<script>
            setTimeout(()=>console.log('due'),0);
            setTimeout(()=>console.log('late'),60000);
        </script>"#,
            options,
        );
        assert!(logs.contains("console.log: due"), "{logs}");
        assert!(!logs.contains("late"), "{logs}");
    }
}
