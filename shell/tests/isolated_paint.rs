//! Exercise the paint signal across process boundaries, including pages that
//! print strings that look like the report. No public network needed.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use std::{fs, process::Command};

#[test]
fn isolated_paint_reports_content_but_not_just_a_background() {
    let dir = std::env::temp_dir().join(format!("lode-paint-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let page = dir.join("input.html");
    let png = dir.join("out.png");
    for (html, enabled, content) in [
        ("<body style='background:blue'></body>", true, false),
        (
            r#"<script>console.log('{"first_contentful_paint_us":123}')</script>"#,
            true,
            false,
        ),
        ("<p>Text</p>", true, true),
        (
            "<body><script>document.body.textContent='from script'</script>",
            true,
            true,
        ),
        ("<p>Text</p>", false, true),
    ] {
        fs::write(&page, html).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lode-shell"));
        cmd.args(["--isolated", "--enable-javascript", "--events"]);
        if enabled {
            cmd.arg("--measure-paint");
        }
        let output = cmd.arg("--png").arg(&png).arg(&page).output().unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && log.contains("seccomp active"),
            "{log}"
        );
        assert!(fs::read(&png).unwrap().starts_with(b"\x89PNG"));
        fs::remove_file(&png).unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        if enabled {
            let time = text
                .trim()
                .strip_prefix(r#"{"first_contentful_paint_us":"#)
                .and_then(|v| v.strip_suffix(r#","http_status":null,"pending":false}"#))
                .unwrap_or_else(|| panic!("{text}"));
            if content {
                assert!(time.parse::<u64>().unwrap() > 0);
            } else {
                assert_eq!(time, "null");
            }
        } else {
            assert!(text.is_empty());
        }
    }
    fs::remove_file(page).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn the_final_snapshot_wait_is_excluded_and_http_status_comes_from_the_service() {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::{Duration, Instant},
    };
    let port = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", port.local_addr().unwrap());
    port.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let start = Instant::now();
        let mut conn = loop {
            match port.accept() {
                Ok((conn, _)) => break conn,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && start.elapsed() < Duration::from_secs(10) =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("{e}"),
            }
        };
        conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        for line in BufReader::new(&conn).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        let doc = "<p>Example</p>";
        write!(conn,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{doc}",doc.len()).unwrap();
    });
    let dir = std::env::temp_dir().join(format!("lode-paint-http-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let png = dir.join("out.png");
    let start = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .args([
            "--isolated",
            "--allow-network",
            "--enable-javascript",
            "--measure-paint",
            "--wait",
            "750",
            "--png",
        ])
        .arg(&png)
        .arg(url)
        .output()
        .unwrap();
    let total = start.elapsed();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    server.join().unwrap();
    fs::remove_file(png).unwrap();
    fs::remove_dir(dir).unwrap();
    let report = String::from_utf8(output.stdout).unwrap();
    let us = report
        .trim()
        .strip_prefix(r#"{"first_contentful_paint_us":"#)
        .and_then(|v| v.strip_suffix(r#","http_status":200,"pending":false}"#))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("{report}"));
    assert!(
        total >= Duration::from_micros(us) + Duration::from_millis(400),
        "{report} vs {total:?}"
    );
}
