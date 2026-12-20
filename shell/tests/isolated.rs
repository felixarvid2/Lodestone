//! Real child processes, real kernel filter, loopback-only HTTP fixtures.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

fn shell() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_lode-shell"));
    cmd.args(["--isolated", "--width", "120", "--height", "80", "--events"]);
    cmd
}
fn temp(suffix: &str) -> PathBuf {
    std::env::temp_dir().join(format!("lode-isolated-{}-{suffix}", std::process::id()))
}
#[test]
fn isolated_scripts_timer_and_png_match_normal_view() {
    let html = temp("timer.html");
    let a = temp("ordinary.png");
    let b = temp("isolated.png");
    fs::write(&html,r#"<body style="background:red"><script>setTimeout(()=>{document.title="changed";document.body.style.background="lime"},10)</script>"#).unwrap();
    for (isolated, out) in [(true, &b), (false, &a)] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lode-shell"));
        if isolated {
            cmd.arg("--isolated");
        }
        let r = cmd
            .args(["--enable-javascript", "--events", "--wait", "1000", "--png"])
            .arg(out)
            .arg(&html)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&r.stderr);
        assert!(r.status.success() && log.contains("changed"), "{log}");
        if isolated {
            assert!(log.contains("seccomp active"));
        }
    }
    assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
    for path in [a, b, html] {
        fs::remove_file(path).unwrap();
    }
}
#[test]
fn a_killed_renderer_restarts_without_reusing_the_child() {
    use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
    let html = temp("recover.html");
    let png = temp("recover.png");
    fs::write(
        &html,
        r#"<title>ready</title><script>setInterval(()=>{},25)</script>"#,
    )
    .unwrap();
    let mut broker = shell()
        .args(["--enable-javascript", "--wait", "1500", "--png"])
        .arg(&png)
        .arg(&html)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(broker.stderr.take().unwrap());
    let mut log = String::new();
    while !log.contains("title: ready") {
        assert_ne!(stderr.read_line(&mut log).unwrap(), 0, "{log}");
    }
    let child: i32 = log
        .lines()
        .find_map(|s| s.strip_prefix("renderer pid: "))
        .unwrap()
        .parse()
        .unwrap();
    let handle = pidfd_open(Pid::from_raw(child).unwrap(), PidfdFlags::empty()).unwrap();
    // Pin identity, then verify the renderer belongs to this test's broker.
    let status = fs::read_to_string(format!("/proc/{child}/status")).unwrap();
    let parent: u32 = status
        .lines()
        .find_map(|s| s.strip_prefix("PPid:"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(parent, broker.id());
    pidfd_send_signal(handle, Signal::KILL).unwrap();
    std::io::Read::read_to_string(&mut stderr, &mut log).unwrap();
    assert!(broker.wait().unwrap().success(), "{log}");
    assert_eq!(log.matches("restarting once").count(), 1, "{log}");
    assert_eq!(log.matches("seccomp active").count(), 2, "{log}");
    assert!(fs::read(&png).unwrap().starts_with(b"\x89PNG"));
    fs::remove_file(html).unwrap();
    fs::remove_file(png).unwrap();
}

#[test]
fn broker_enforces_network_opt_in_and_blocks_foreign_hops() {
    let origin = TcpListener::bind("127.0.0.1:0").unwrap();
    let foreign = TcpListener::bind("127.0.0.1:0").unwrap();
    foreign.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", origin.local_addr().unwrap());
    let other = format!("http://{}/", foreign.local_addr().unwrap());
    let png = temp("site.png");
    let no = shell().arg("--png").arg(&png).arg(&url).output().unwrap();
    assert!(!no.status.success() && !png.exists());
    origin.set_nonblocking(true).unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let service = std::thread::spawn(move || {
        let mut paths = Vec::new();
        while rx.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty) {
            let Ok((mut stream, _)) = origin.accept() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let path = line.split_whitespace().nth(1).unwrap().to_string();
            for header in reader.lines() {
                let h = header.unwrap();
                if h.is_empty() {
                    break;
                }
                assert!(!h.to_ascii_lowercase().starts_with("cookie:"));
            }
            let (status,headers,body)=match path.as_str(){
                "/"=>("200 OK","Content-Type: text/html\r\nSet-Cookie: hidden=x\r\nContent-Security-Policy: connect-src 'none'\r\n".into(),
                    format!(r#"<title>top</title><link rel="stylesheet" href="/ok.css"><iframe src="{other}"></iframe><iframe src="/jump"></iframe><script>fetch('/forbidden').catch(()=>console.log('blocked'))</script>"#)),
                "/ok.css"=>("200 OK","Content-Type: text/css\r\n".into(),"body{background:lime}".into()),
                "/jump"=>("302 Found",format!("Location: {other}\r\n"),String::new()),
                _=>("403 Forbidden",String::new(),String::new()),
            };
            paths.push(path);
            write!(stream,"HTTP/1.1 {status}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        }
        paths
    });
    let r = shell()
        .args([
            "--allow-network",
            "--enable-javascript",
            "--wait",
            "400",
            "--png",
        ])
        .arg(&png)
        .arg(&url)
        .output()
        .unwrap();
    tx.send(()).unwrap();
    let paths = service.join().unwrap();
    let log = String::from_utf8_lossy(&r.stderr);
    assert!(
        r.status.success() && log.contains("title: top"),
        "{paths:?} {log}"
    );
    assert!(
        paths.iter().any(|s| s == "/ok.css") && paths.iter().any(|s| s == "/jump"),
        "{paths:?} {log}"
    );
    assert!(!paths.iter().any(|s| s == "/forbidden"));
    assert!(matches!(foreign.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    fs::remove_file(png).unwrap();
}

// Use the very same broker as the window with real child binaries and
// deterministic input so this runs on headless CI.
#[path = "../src/isolation/broker.rs"]
mod broker;
#[path = "../src/isolation/network.rs"]
mod network;

fn fixture(html: String) -> lodestone::Url {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = lodestone::Url::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut lines = BufReader::new(&stream).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "GET / HTTP/1.1");
        for h in lines {
            if h.unwrap().is_empty() {
                break;
            }
        }
        write!(stream,"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{html}",html.len()).unwrap();
    });
    url
}
#[test]
fn only_a_user_navigation_switches_the_renderer_and_network_origin() {
    use broker::{Session, Settings, Source};
    use lode_ipc::{Input, Message, Size};
    let other = fixture("<title>second</title><body style='background:blue'>second".into());
    let first = fixture(format!(
        r#"<title>first</title><body style="margin:0"><a style="display:block;width:120px;height:80px" href="{other}">next</a>
        <script>location.href="{other}"</script>"#
    ));
    let mut size = Size {
        width: 120,
        height: 80,
        scale: 1.0,
    };
    let settings = Settings {
        size,
        executable: env!("CARGO_BIN_EXE_lode-shell").into(),
        scripts: true,
        events: true,
        full: false,
        window: true,
        network: true,
    };
    let mut s = Session::new(Source::remote(first, true).unwrap(), settings).unwrap();
    assert_eq!(s.title, "first");
    let original = s.renderer_id().unwrap();
    s.step(Message::Tick).unwrap();
    size.width = 140;
    s.step(Message::Resize(size)).unwrap();
    assert_eq!(s.frame().unwrap().width, 140);
    assert_eq!(s.renderer_id(), Some(original));
    assert_eq!(s.title, "first");
    s.step(Message::Input(Input::Move(8., 8.))).unwrap();
    for down in [true, false] {
        s.step(Message::Input(Input::Button {
            x: 8.,
            y: 8.,
            down,
            button: 0,
            modifiers: 0,
        }))
        .unwrap();
    }
    assert_eq!(s.title, "second");
    assert_ne!(s.renderer_id().unwrap(), original);
    assert_eq!(s.frame().unwrap().width, 140);
}

#[test]
fn service_rejects_foreign_requests_even_without_a_broker() {
    use lode_ipc::{Kind, Message, receive, send};
    let mut child = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .args(["--network-service", "--allow-network", "https://a.example"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut input = child.stdin.take().unwrap();
    assert!(matches!(
        receive(&mut out).unwrap().0,
        Message::Ready { .. }
    ));
    for url in [
        "file:///etc/hosts",
        "http://a.example/",
        "https://a.example:8080/",
        "https://b.example/",
        "https://user@a.example/",
    ] {
        send(
            &mut input,
            &Message::Fetch {
                url: url.into(),
                kind: Kind::Document,
            },
            &[],
        )
        .unwrap();
        assert_eq!(receive(&mut out).unwrap(), (Message::Refused, vec![]));
    }
    drop(input);
    assert!(!child.wait().unwrap().success());
}
#[test]
fn renderer_rejects_truncated_or_oversized_packets() {
    use lode_ipc::{Message, receive};
    for packet in [
        &b"LD\0\x01\xff\xff\xff\xff"[..],
        &b"LD\0\x01\x06\0\0\0\0\0\0\0\"Ti"[..],
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
            .arg("--renderer-process")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = child.stdout.take().unwrap();
        assert!(matches!(
            receive(&mut out).unwrap().0,
            Message::Ready { .. }
        ));
        child.stdin.take().unwrap().write_all(packet).unwrap();
        assert!(!child.wait().unwrap().success());
        assert!(receive(&mut out).is_err());
    }
}
