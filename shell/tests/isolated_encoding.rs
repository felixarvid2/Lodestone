//! Exercise transport, IPC, parsing, script decoding and paint together.
//! Every response body below is a byte string, including the legacy bytes.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::Command,
    time::{Duration, Instant},
};

fn load(content_type: &'static str, html: &'static [u8], expected: &str) -> Vec<u8> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        let js = b"document.title=document.characterSet+'|'+document.querySelector('p').textContent+'|\x80';";
        for (path, mime, body) in [
            ("/", content_type, html),
            // Classic script: HTTP label overrides both the document's
            // encoding and the script element's explicit UTF-8 fallback.
            (
                "/check.js",
                "text/javascript; charset=iso-8859-1",
                js.as_slice(),
            ),
        ] {
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("waiting for {path}: {e}"),
                }
            };
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut headers = BufReader::new(&socket).lines();
            let first = headers.next().unwrap().unwrap();
            assert!(first.starts_with(&format!("GET {path} ")), "{first}");
            for header in headers {
                if header.unwrap().is_empty() {
                    break;
                }
            }
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            socket.write_all(body).unwrap();
        }
    });
    let dir = std::env::temp_dir().join(format!("lode-charset-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let png = dir.join("out.png");
    let result = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .args([
            "--isolated",
            "--allow-network",
            "--enable-javascript",
            "--events",
            "--width",
            "256",
            "--height",
            "100",
            "--png",
        ])
        .arg(&png)
        .arg(url)
        .output()
        .unwrap();
    let pixels = fs::read(&png);
    if pixels.is_ok() {
        fs::remove_file(png).unwrap();
    }
    fs::remove_dir(dir).unwrap();
    let log = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success() && log.contains("seccomp active"),
        "{log}"
    );
    server.join().unwrap();
    assert!(
        log.lines()
            .any(|line| line.strip_prefix("title: ") == Some(expected)),
        "{log}"
    );
    let pixels = pixels.unwrap();
    assert!(pixels.starts_with(b"\x89PNG"));
    pixels
}

#[test]
fn isolated_http_charset_precedence_matches_script_text_and_rendered_pixels() {
    let reference = load(
        "text/html; charset=UTF-8",
        "<!doctype html><p>Café €</p><script charset=utf-8 src=/check.js></script>".as_bytes(),
        "UTF-8|Café €|€",
    );
    let legacy = load("text/html; ChArSeT=\"windows-1252\"",
        b"<!doctype html><meta charset=utf-8><p>Caf\xe9 \x80</p><script charset=utf-8 src=/check.js></script>",
        "windows-1252|Café €|€");
    let meta = load(
        "text/html; charset=unknown-codec",
        "<!doctype html><meta charset=utf-8><p>Café €</p><script charset=utf-8 src=/check.js></script>".as_bytes(),
        "UTF-8|Café €|€",
    );
    let bom = load(
        "text/html; charset=windows-1252",
        "\u{feff}<!doctype html><p>Café €</p><script charset=utf-8 src=/check.js></script>"
            .as_bytes(),
        "UTF-8|Café €|€",
    );
    assert!(legacy == reference, "HTTP charset should outrank meta");
    assert!(meta == reference, "unknown HTTP label should defer to meta");
    assert!(bom == reference, "BOM should outrank HTTP charset");
}
