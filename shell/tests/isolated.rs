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
fn stop_test_renderer(child: i32, owner: u32) {
    use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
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
    assert_eq!(parent, owner);
    pidfd_send_signal(handle, Signal::KILL).unwrap();
}

#[test]
fn a_window_stops_at_the_first_crash_and_reloads_only_when_asked() {
    let source = broker::Source {
        url: lodestone::Url::parse("file:///document.html").unwrap(),
        local: Some(b"<title>original</title>".to_vec()),
        foreign: false,
        within: None,
        referrer: None,
        post: None,
    };
    let settings = history_settings(false);
    let mut size = settings.size;
    let mut page = broker::Session::new(source.clone(), settings.clone()).unwrap();
    let mut other = broker::Session::new(source, settings).unwrap();
    let unaffected = other.renderer_id();
    for width in [190, 240] {
        let pid = page.renderer_id().unwrap();
        stop_test_renderer(pid as i32, std::process::id());
        assert!(page.frame().is_err());
        assert_eq!(page.renderer_id(), None);
        assert!(page.step(lode_ipc::Message::Tick).is_err());
        assert_eq!(page.renderer_id(), None);
        assert_eq!(other.renderer_id(), unaffected);
        assert!(other.frame().is_ok());
        size.width = width;
        let denied = lodestone::Url::parse("https://example.test/").unwrap();
        assert!(page.restart(size, Some(denied)).is_err());
        assert_eq!(page.renderer_id(), None);
        page.restart(size, None).unwrap();
        assert_ne!(page.renderer_id(), Some(pid));
        assert_eq!(page.frame().unwrap().width, width);
        assert_eq!(page.title, "original");
    }
}

#[test]
fn the_agent_host_reads_what_is_visible_and_where_to_click() {
    let source = broker::Source {
        url: lodestone::Url::parse("file:///document.html").unwrap(),
        local: Some(
            b"<!doctype html><style>body{margin:0}</style><p>seen</p><p hidden>not</p>\
              <div style='height:900px'></div><a href='https://a.test/'>Far</a>"
                .to_vec(),
        ),
        foreign: false,
        within: None,
        referrer: None,
        post: None,
    };
    let mut settings = history_settings(false);
    settings.size.scale = 2.;
    let mut page = broker::Session::new(source, settings.clone()).unwrap();
    let seen = page.read(false).unwrap();
    assert_eq!((seen.text.as_str(), seen.controls.len()), ("seen", 0));
    assert!(seen.scroll.1 > 1800., "device pixels: {:?}", seen.scroll);
    assert_eq!(page.reveal(0).unwrap(), None);
    let all = page.read(true).unwrap();
    assert_eq!(all.controls[0].link.as_deref(), Some("https://a.test/"));
    assert_eq!(all.controls[0].point, None);
    let (x, y) = page.reveal(0).unwrap().expect("scrolled to it");
    assert!(x > 0. && y > 0. && y < settings.size.height as f32);
    assert!(page.read(false).unwrap().scroll.0 > 0.);
}

#[test]
fn a_killed_renderer_restarts_without_reusing_the_child() {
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
    stop_test_renderer(child, broker.id());
    std::io::Read::read_to_string(&mut stderr, &mut log).unwrap();
    assert!(broker.wait().unwrap().success(), "{log}");
    assert_eq!(log.matches("restarting once").count(), 1, "{log}");
    assert_eq!(log.matches("seccomp active").count(), 2, "{log}");
    assert!(fs::read(&png).unwrap().starts_with(b"\x89PNG"));
    fs::remove_file(html).unwrap();
    fs::remove_file(png).unwrap();
}

/// Every thread of the renderer that allocates while others do can get an arena of the C library
/// of its own, which reserves 64 MiB of the 2 GiB of address space there are.
#[test]
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn many_images_at_once_leave_address_space_to_the_renderer() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = server.accept() {
            std::thread::spawn(move || {
                let mut lines = BufReader::new(&stream).lines();
                let first = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
                let (kind, body) = if first.starts_with("GET / ") {
                    let images: String = (0..60).map(|i| format!("<img src='{i}.svg'>")).collect();
                    let html = format!(
                        "<body>{images}<script>onload=()=>{{document.title='all here'}};\
                         setInterval(()=>{{}},25)</script>"
                    );
                    ("text/html", html)
                } else {
                    std::thread::sleep(Duration::from_millis(100));
                    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>";
                    ("image/svg+xml", svg.to_owned())
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: {kind}\r\n\
                     Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    let png = temp("many.png");
    let mut broker = shell()
        .args([
            "--allow-network",
            "--enable-javascript",
            "--wait",
            "2500",
            "--png",
        ])
        .arg(&png)
        .arg(url)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(broker.stderr.take().unwrap());
    let mut log = String::new();
    while !log.contains("title: all here") {
        assert_ne!(stderr.read_line(&mut log).unwrap(), 0, "{log}");
    }
    let child = log.lines().find_map(|s| s.strip_prefix("renderer pid: "));
    let status = fs::read_to_string(format!("/proc/{}/status", child.unwrap())).unwrap();
    let peak = status.lines().find_map(|l| l.strip_prefix("VmPeak:"));
    let peak: u64 = peak
        .unwrap()
        .trim()
        .trim_end_matches(" kB")
        .parse()
        .unwrap();
    std::io::Read::read_to_string(&mut stderr, &mut log).unwrap();
    assert!(broker.wait().unwrap().success(), "{log}");
    fs::remove_file(png).unwrap();
    assert!(peak < 1 << 20, "{} MiB", peak >> 10);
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
                // The page's own cookie goes back to its origin, never to `foreign`.
                if h.to_ascii_lowercase().starts_with("cookie:") {
                    assert!(path != "/" && h.ends_with(": hidden=x"), "{path} {h}");
                }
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
    with_headers(html, "")
}
fn with_headers(html: String, headers: &str) -> lodestone::Url {
    let headers = headers.to_owned();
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
        write!(stream,"HTTP/1.1 200 OK\r\nConnection: close\r\n{headers}Content-Type: text/html\r\nContent-Length: {}\r\n\r\n{html}",html.len()).unwrap();
    });
    url
}
#[test]
fn a_link_switches_the_renderer_and_network_origin_and_no_page_opens_a_file() {
    use broker::{Session, Settings, Source};
    use lode_ipc::{Input, Message, Size};
    let other = fixture("<title>second</title><body style='background:blue'>second".into());
    let first = fixture(format!(
        r#"<title>first</title><body style="margin:0"><a style="display:block;width:120px;height:80px" href="{other}">next</a>
        <script>location.href="file:///etc/hosts"</script>"#
    ));
    let mut size = Size {
        width: 120,
        height: 80,
        scale: 1.0,
    };
    let settings = Settings {
        downloads: false,
        fonts: Default::default(),
        remote: false,
        size,
        executable: env!("CARGO_BIN_EXE_lode-shell").into(),
        scripts: true,
        events: true,
        full: false,
        window: true,
        network: true,
        cookies: None,
        wake: waker(),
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
                id: 7,
                url: url.into(),
                kind: Kind::Document,
                method: lode_ipc::Method::Post,
                headers: vec![],
                content_type: None,
                referrer: None,
                credentials: true,
                discreet: false,
                cookie: Some("a=b".into()),
                from: None,
                posted: None,
            },
            &[],
        )
        .unwrap();
        let refused = Message::Fetched {
            id: 7,
            response: None,
        };
        assert_eq!(receive(&mut out).unwrap(), (refused, vec![]));
    }
    drop(input);
    assert!(!child.wait().unwrap().success());
}
#[test]
fn isolated_named_fonts_use_only_the_supplied_snapshot() {
    // Explicit local input keeps the test independent of the CI machine's
    // font configuration. The requested family is not the generic sans.
    let source = broker::Source {
        url: lodestone::Url::parse("file:///document.html").unwrap(),
        local: Some(br#"<body style="margin:0;font:24px 'OpszTest',sans-serif">HH H"#.to_vec()),
        foreign: false,
        within: None,
        referrer: None,
        post: None,
    };
    let mut settings = history_settings(false);
    let render = |s: broker::Settings| {
        let mut page = broker::Session::new(source.clone(), s).unwrap();
        page.frame().unwrap().rgba
    };
    let bundled = render(settings.clone());
    settings.fonts = vec![vec![0; 128]].into();
    assert!(render(settings.clone()) == bundled);
    settings.fonts =
        vec![include_bytes!("../../crates/lode-text/fonts/OpszTest.ttf").to_vec()].into();
    let supplied = render(settings.clone());
    assert!(supplied != bundled, "the named face was not selected");
    assert!(supplied == render(settings));
    assert!(bundled == render(history_settings(false)));
}

#[test]
fn isolated_renderer_accepts_at_most_one_font_snapshot_before_open() {
    use lode_ipc::{Message, receive, send};
    let mut child = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .arg("--renderer-process")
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
    let msg = Message::FontSet(vec![1]);
    send(&mut input, &msg, &[0]).unwrap();
    assert_eq!(receive(&mut out).unwrap(), (Message::FontsReceived, vec![]));
    send(&mut input, &msg, &[0]).unwrap();
    assert!(matches!(receive(&mut out).unwrap().0, Message::Failure(_)));
    drop(input);
    assert!(!child.wait().unwrap().success());
}

#[test]
fn renderer_rejects_truncated_or_oversized_packets() {
    use lode_ipc::{Message, receive};
    for packet in [&b"\xff\xff\xff\xff"[..], &b"\x06\0\0\0\0\0\0\0\"Ti"[..]] {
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
        let packet = [&lode_ipc::MAGIC[..], packet].concat();
        child.stdin.take().unwrap().write_all(&packet).unwrap();
        assert!(!child.wait().unwrap().success());
        assert!(receive(&mut out).is_err());
    }
}

/// Wakes this thread, which waits as the one that takes a picture does.
fn waker() -> std::sync::Arc<dyn Fn() + Send + Sync> {
    let waiting = std::thread::current();
    std::sync::Arc::new(move || waiting.unpark())
}
fn remote(top: lodestone::Url) -> broker::Session {
    let settings = broker::Settings {
        downloads: false,
        fonts: Default::default(),
        executable: env!("CARGO_BIN_EXE_lode-shell").into(),
        size: lode_ipc::Size {
            width: 120,
            height: 80,
            scale: 1.,
        },
        remote: true,
        scripts: true,
        events: true,
        window: false,
        full: false,
        network: true,
        cookies: None,
        wake: waker(),
    };
    broker::Session::new(broker::Source::remote(top, true).unwrap(), settings).unwrap()
}
fn advance(s: &mut broker::Session) {
    for _ in 0..6 {
        s.step(lode_ipc::Message::Tick).unwrap();
    }
}
/// Drives `s` as a tab does, which sleeps for as long as it is told and paints only what is not
/// quiet, until `done` or for `time`. The last picture and how often it was asked for and painted.
fn drive(
    s: &mut broker::Session,
    time: Duration,
    done: impl Fn(&broker::Session, &lodestone::Frame) -> bool,
) -> (lodestone::Frame, usize, usize) {
    let end = std::time::Instant::now() + time;
    let mut frame = s.frame().unwrap();
    let (mut ticks, mut paints) = (0, 0);
    while !done(s, &frame) {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        let wait = s.next.unwrap_or(Duration::from_secs(1));
        std::thread::sleep(wait.max(Duration::from_millis(16)).min(left));
        s.step(lode_ipc::Message::Tick).unwrap();
        ticks += 1;
        if !s.quiet {
            frame = s.frame().unwrap();
            paints += 1;
        }
    }
    (frame, ticks, paints)
}
fn pixel(frame: &lodestone::Frame, x: usize, y: usize) -> &[u8] {
    let offset = (frame.width as usize * y + x) * 4;
    &frame.rgba[offset..offset + 4]
}
fn embed(url: &lodestone::Url, attrs: &str) -> String {
    format!(
        r#"<body style="margin:10px"><iframe id="slot" {attrs} style="display:block;width:90px;height:60px;border:0" src="{url}"></iframe>"#
    )
}
#[test]
fn separate_frame_pixels_messages_and_pointer() {
    use lode_ipc::{Input, Message};
    let child = fixture(
        r#"<body style="background:lime">
        <script>
        addEventListener('message',e=>{
            if(e.source!==parent)return;
            parent.postMessage({reply:e.data.q[0]},e.origin);
        });
        document.addEventListener('click',()=>parent.postMessage({reply:'clicked'},'*'))
        </script>"#
            .into(),
    );
    let owner = fixture(format!(
        r#"{}
        <div style="background:red;position:absolute;left:10px;top:10px;width:15px;height:15px"></div>
        <script>
        const box=document.querySelector('iframe');
        box.onload=()=>{{
           box.contentWindow.postMessage({{q:['ok']}},'{origin}');
           box.contentWindow.postMessage({{q:['leaked']}},'https://wrong.example');
        }};
        addEventListener('message', e=>{{
            if(e.source===box.contentWindow && e.origin==='{origin}')document.title=e.data.reply;
        }});
        </script>"#,
        embed(&child, ""),
        origin = child.origin().ascii_serialization()
    ));
    let mut s = remote(owner);
    advance(&mut s);
    assert_eq!(s.title, "ok");
    let frame = s.frame().unwrap();
    assert_eq!(pixel(&frame, 5, 5), [255; 4]);
    assert_eq!(pixel(&frame, 11, 11), [255, 0, 0, 255]);
    assert_eq!(pixel(&frame, 45, 43), [0, 255, 0, 255]);
    for (x, want) in [(12., "ok"), (50., "clicked")] {
        for down in [true, false] {
            s.step(Message::Input(Input::Button {
                x,
                y: 14.,
                down,
                button: 0,
                modifiers: 0,
            }))
            .unwrap();
        }
        advance(&mut s);
        assert_eq!(s.title, want);
    }
}
#[test]
fn typing_after_a_focused_frame_disappears_requires_a_new_click() {
    use lode_ipc::{Input, Message};
    let child = fixture(
        "<body style='background:lime'><script>document.addEventListener('click',()=>parent.postMessage('remove','*'))</script>".into(),
    );
    let mut s = remote(fixture(format!(
        "{}<script>addEventListener('message',()=>{{document.querySelector('iframe').remove();document.title='gone'}});addEventListener('keydown',()=>document.title='typed')</script>",
        embed(&child, "")
    )));
    advance(&mut s);
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), [0, 255, 0, 255]);
    let click = |s: &mut broker::Session| {
        for down in [true, false] {
            s.step(Message::Input(Input::Button {
                x: 40.,
                y: 40.,
                down,
                button: 0,
                modifiers: 0,
            }))
            .unwrap();
        }
        advance(s);
    };
    let key = Message::Input(Input::Key {
        key: "a".into(),
        pressed: true,
        modifiers: 0,
    });
    click(&mut s);
    assert_eq!(s.title, "gone");
    s.step(key.clone()).unwrap();
    assert_eq!(s.title, "gone");
    click(&mut s);
    s.step(key).unwrap();
    assert_eq!(s.title, "typed");
}

#[test]
fn cross_origin_frames_keep_ancestor_and_response_checks() {
    for headers in [
        "X-Frame-Options: DENY\r\n",
        "X-Frame-Options: SAMEORIGIN\r\n",
        "Content-Security-Policy: frame-ancestors 'self'\r\n",
    ] {
        let target = with_headers(
            "<body style='background:lime'><script>parent.postMessage('bad','*')</script>".into(),
            headers,
        );
        let mut s = remote(fixture(format!(
            "{}<script>onmessage=()=>document.title='bad'</script>",
            embed(&target, "")
        )));
        advance(&mut s);
        assert_eq!(pixel(&s.frame().unwrap(), 40, 40), [255; 4]);
        assert!(s.title.is_empty());
    }
    let blocked = TcpListener::bind("127.0.0.1:0").unwrap();
    blocked.set_nonblocking(true).unwrap();
    let target =
        lodestone::Url::parse(&format!("http://{}/", blocked.local_addr().unwrap())).unwrap();
    let mut s = remote(with_headers(
        embed(&target, ""),
        "Content-Security-Policy: frame-src 'none'\r\n",
    ));
    advance(&mut s);
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), [255; 4]);
    assert!(matches!(blocked.accept(), Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
}
#[test]
fn opaque_frames_require_wildcard_and_never_report_the_network_origin() {
    for (attrs, want) in [("sandbox", ""), ("sandbox='allow-scripts'", "null:ok")] {
        let child = fixture(
            r#"<body style="background:lime"><script>
            addEventListener('message',e=>parent.postMessage(e.data,'*'));
        </script>"#
                .into(),
        );
        let mut s = remote(fixture(format!(
            r#"{}
          <script>
            const slot=document.querySelector('iframe');
            slot.onload=()=>{{
               slot.contentWindow.postMessage('ok','*');
               slot.contentWindow.postMessage('bad','{}');
            }};
            addEventListener('message',e=>document.title=e.origin+':'+e.data);
          </script>"#,
            embed(&child, attrs),
            child.origin().ascii_serialization()
        )));
        advance(&mut s);
        assert_eq!(pixel(&s.frame().unwrap(), 40, 40), [0, 255, 0, 255]);
        assert_eq!(s.title, want);
    }
}

#[test]
fn replacing_a_frame_drops_the_old_window_and_its_queued_messages() {
    let first = fixture(
        r#"<body style="background:lime"><script>
        addEventListener('message',()=>parent.postMessage('stale','*'))
    </script>"#
            .into(),
    );
    let second = fixture(
        r#"<body style="background:blue"><script>
        addEventListener('message',()=>parent.postMessage('wrong','*'))
    </script>"#
            .into(),
    );
    let owner = fixture(format!(
        r#"{}
        <script>
        let count=0;
        const el=document.querySelector('iframe');
        el.onload=()=>{{
           if(++count===1){{
               const old=el.contentWindow;
               old.postMessage('queued','*');
               el.src='{second}';
           }}else document.title='replaced';
        }};
        addEventListener('message',e=>document.title=e.data);
        </script>"#,
        embed(&first, "")
    ));
    let mut s = remote(owner);
    advance(&mut s);
    advance(&mut s);
    assert_eq!(s.title, "replaced");
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), [0, 0, 255, 255]);
}

#[test]
fn remote_frames_are_explicit_and_keep_working_without_script() {
    for arg in ["--isolated", "--allow-network"] {
        assert!(
            !Command::new(env!("CARGO_BIN_EXE_lode-shell"))
                .args([
                    arg,
                    "--remote-frames",
                    "--png",
                    "ignored.png",
                    "https://example.invalid/"
                ])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let target = fixture(
        "<body style='background:lime'><script>document.body.style.background='red'</script>"
            .into(),
    );
    let top = fixture(embed(&target, ""));
    let file = temp("remote.png");
    let r = shell()
        .args(["--allow-network", "--remote-frames", "--png"])
        .arg(&file)
        .arg(top.as_str())
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&r.stderr);
    assert!(r.status.success(), "{log}");
    let ids: Vec<_> = log
        .lines()
        .filter_map(|line| line.split_once("renderer pid: ").map(|(_, id)| id))
        .collect();
    assert_eq!(ids.len(), 2, "{log}");
    assert_ne!(ids[0], ids[1]);
    let mut rgba = [255; 4].repeat(120 * 80);
    for y in 10..70 {
        for x in 10..100 {
            let i = 4 * (y * 120 + x);
            rgba[i..i + 4].copy_from_slice(&[0, 255, 0, 255]);
        }
    }
    assert!(
        fs::read(&file).unwrap()
            == lodestone::Frame {
                width: 120,
                height: 80,
                rgba
            }
            .to_png(),
        "{log}"
    );
    fs::remove_file(file).unwrap();
}

fn press(s: &mut broker::Session, x: f32, y: f32) {
    for down in [true, false] {
        s.step(lode_ipc::Message::Input(lode_ipc::Input::Button {
            x,
            y,
            down,
            button: 0,
            modifiers: 0,
        }))
        .unwrap();
    }
    advance(s);
}

#[test]
fn nested_renderers_compose_and_route_input_and_messages_one_hop_at_a_time() {
    let inner = fixture(
        r#"<body style="margin:0;background:lime"><script>
        document.addEventListener("click",()=>parent.postMessage('inside','*'));
    </script>"#
            .into(),
    );
    let middle = fixture(format!(
        r#"{}<script>
        addEventListener("message",e=>{{if(e.origin==='{}' && e.source===document.querySelector('iframe').contentWindow)
          parent.postMessage(e.data+' relayed','*')}});
        </script>"#,
        embed(&inner, ""),
        inner.origin().ascii_serialization()
    ));
    let mut s = remote(fixture(format!(
        "{}<script>onmessage=e=>document.title=e.data</script>",
        embed(&middle, "")
    )));
    advance(&mut s);
    let frame = s.frame().unwrap();
    assert_eq!(pixel(&frame, 14, 14), [255; 4]);
    assert_eq!(pixel(&frame, 37, 44), [0, 255, 0, 255]);
    press(&mut s, 37., 44.);
    assert_eq!(s.title, "inside relayed");
}

#[test]
fn nested_csp_checks_the_outer_origin_even_when_the_immediate_parent_matches() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let middle =
        lodestone::Url::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    let headers = format!(
        "Content-Security-Policy: frame-ancestors {}\r\n",
        middle.origin().ascii_serialization()
    );
    let inner = with_headers("<body style='background:lime'>".into(), &headers);
    std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        for line in BufReader::new(&stream).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        let html = embed(&inner, "");
        write!(stream,"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{html}",html.len()).unwrap();
    });
    let mut s = remote(fixture(embed(&middle, "")));
    advance(&mut s);
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), [255; 4]);
}

#[test]
fn transformed_iframe_uses_the_same_inverse_for_pixels_and_input() {
    let child=fixture(r#"<body style="margin:0;background:blue"><div style="width:12px;height:12px;background:lime" onclick="parent.postMessage('hit','*')"></div>"#.into());
    let mut s = remote(fixture(format!(
        r#"<body style="margin:0"><iframe style="border:0;width:40px;height:30px;transform-origin:0 0;transform:translate(80px,10px) rotate(90deg) scale(1.5)" src="{child}"></iframe><script>onmessage=e=>document.title=e.data</script>"#
    )));
    advance(&mut s);
    let frame = s.frame().unwrap();
    assert_eq!(pixel(&frame, 6, 6), [255; 4]);
    assert_eq!(pixel(&frame, 50, 45), [0, 0, 255, 255]);
    assert_eq!(pixel(&frame, 73, 18), [0, 255, 0, 255]);
    press(&mut s, 50., 45.);
    assert!(s.title.is_empty());
    press(&mut s, 73., 18.);
    assert_eq!(s.title, "hit");
}

#[test]
fn tab_and_shift_tab_cross_process_boundaries_without_replaying_keys() {
    let inner = fixture(
        r#"<body style="margin:0"><button onfocus="parent.postMessage('child','*')">in</button>"#
            .into(),
    );
    let mut s = remote(fixture(format!(
        r#"<body style="margin:0"><button onfocus="document.title='first'">a</button><iframe style="width:48px;height:35px;border:0" src="{inner}"></iframe><button onfocus="document.title='last'">b</button><script>onmessage=e=>document.title=e.data</script>"#
    )));
    advance(&mut s);
    s.frame().unwrap();
    for (modifiers, want) in [
        (0, "first"),
        (0, "child"),
        (0, "last"),
        (2, "child"),
        (2, "first"),
    ] {
        s.step(lode_ipc::Message::Input(lode_ipc::Input::Key {
            key: "Tab".into(),
            pressed: true,
            modifiers,
        }))
        .unwrap();
        advance(&mut s);
        s.frame().unwrap();
        assert_eq!(s.title, want);
    }
}

#[test]
fn inert_or_pointer_transparent_frames_show_pixels_but_do_not_get_clicks() {
    for attrs in ["inert", ""] {
        let child = fixture(
            r#"<body style="background:lime"><script>
            addEventListener("click",()=>parent.postMessage('child','*'))
        </script>"#
                .into(),
        );
        let css = if attrs.is_empty() {
            "<style>#slot{pointer-events:none}</style>"
        } else {
            ""
        };
        let mut s = remote(fixture(format!(
            r#"{}{}<script>onmessage=e=>document.title=e.data;onclick=()=>document.title="parent"</script>"#,
            css,
            embed(&child, attrs)
        )));
        advance(&mut s);
        assert_eq!(pixel(&s.frame().unwrap(), 48, 34), [0, 255, 0, 255]);
        press(&mut s, 48., 34.);
        assert_ne!(s.title, "child");
        if attrs.is_empty() {
            assert_eq!(s.title, "parent");
        }
    }
}

#[test]
fn global_slot_budget_and_sandbox_block_descendants_before_network() {
    for (depth, attrs) in [
        (lode_ipc::MAX_ANCESTORS, ""),
        (1, "sandbox='allow-scripts allow-same-origin'"),
    ] {
        let blocked = TcpListener::bind("127.0.0.1:0").unwrap();
        blocked.set_nonblocking(true).unwrap();
        let mut url =
            lodestone::Url::parse(&format!("http://{}/", blocked.local_addr().unwrap())).unwrap();
        for _ in 0..depth {
            url = fixture(format!(
                "<style>body{{background:lime}}</style>{}",
                embed(&url, "")
            ));
        }
        let mut s = remote(fixture(embed(&url, attrs)));
        advance(&mut s);
        let frame = s.frame().unwrap();
        assert_eq!(
            pixel(&frame, depth * 10 + 4, depth * 10 + 4),
            [0, 255, 0, 255]
        );
        assert!(matches!(blocked.accept(), Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    }
}

#[test]
fn nested_tab_tracks_owner_focus_and_blurs_on_exit() {
    use lode_ipc::{Input, Message};
    let nested = fixture(r#"<body style="margin:0"><input style="width:35px" onfocus="parent.postMessage('focus','*')" oninput="parent.postMessage(this.value,'*')" onblur="parent.postMessage('blur','*')">"#.into());
    let middle = fixture(format!(
        r#"{}<script>
        addEventListener('message',e=>parent.postMessage(e.data+':'+document.activeElement.id,'*'))
    </script>"#,
        embed(&nested, "")
    ));
    let mut s = remote(fixture(format!(
        r#"{}<button id="outside">out</button>
        <script>onmessage=e=>document.title=e.data+':'+document.activeElement.id</script>"#,
        embed(&middle, "")
    )));
    advance(&mut s);
    s.frame().unwrap();
    let tab = Message::Input(Input::Key {
        key: "Tab".into(),
        pressed: true,
        modifiers: 0,
    });
    s.step(tab.clone()).unwrap();
    advance(&mut s);
    assert_eq!(s.title, "focus:slot:slot");
    s.step(Message::Input(Input::Text("inner".into()))).unwrap();
    advance(&mut s);
    assert_eq!(s.title, "inner:slot:slot");
    s.step(tab).unwrap();
    advance(&mut s);
    assert_eq!(s.title, "blur::outside");
}

#[test]
fn tab_rechecks_coverage_after_scrolling_and_skips_fully_covered_slots() {
    use lode_ipc::{Input, Message};
    let hidden = fixture(r#"<input onfocus="parent.postMessage('covered','*')">"#.into());
    let below = fixture(r#"<input onfocus="parent.postMessage('below','*')">"#.into());
    let mut s = remote(fixture(format!(
        r#"<style>body{{margin:0}}iframe{{display:block;border:0;width:75px;height:40px}}</style>
        <iframe src="{hidden}"></iframe>
        <div style="background:red;position:absolute;top:0;left:0;width:80px;height:45px"></div>
        <div style="height:180px"></div>
        <iframe src="{below}"></iframe>
        <script>onmessage=e=>document.title+=e.data</script>"#
    )));
    advance(&mut s);
    assert_eq!(pixel(&s.frame().unwrap(), 10, 10), [255, 0, 0, 255]);
    s.step(Message::Input(Input::Key {
        key: "Tab".into(),
        pressed: true,
        modifiers: 0,
    }))
    .unwrap();
    advance(&mut s);
    assert_eq!(s.title, "below");
}

#[test]
fn script_focus_change_cannot_redirect_typing_across_processes() {
    use lode_ipc::{Input, Message};
    let child = fixture(
        r#"<body style="margin:0"><input style="width:60px"
        onfocus="parent.postMessage('ready','*')" oninput="parent.postMessage('child','*')">"#
            .into(),
    );
    let mut s = remote(fixture(format!(
        r#"{}
        <input id="local" oninput="document.title='parent'">
        <script>onmessage=e=>{{
            document.title=e.data;
            document.getElementById('local').focus();
        }}</script>"#,
        embed(&child, "")
    )));
    advance(&mut s);
    s.frame().unwrap();
    press(&mut s, 24., 18.);
    assert_eq!(s.title, "ready");
    s.step(Message::Input(Input::Text("private".into())))
        .unwrap();
    advance(&mut s);
    assert_eq!(s.title, "ready");
}

// Test-only pipe for tests/sites/isolated.py. Only viewport input and a
// numbered archive path cross it. There is no script evaluation IPC.
#[test]
#[ignore = "requires tests/sites/isolated.py and a loopback archive"]
fn corpus_input() {
    use lode_ipc::{Input, Message};
    let port: u16 = std::env::var("LODE_CORPUS_PORT").unwrap().parse().unwrap();
    let mut session = None;
    eprintln!("M5 READY");
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let fields: Vec<_> = line.split_whitespace().collect();
        if let ["open", path] = fields.as_slice() {
            assert!(
                *path == "search" || (path.len() == 3 && path.bytes().all(|b| b.is_ascii_digit()))
            );
            let url =
                lodestone::Url::parse(&format!("http://127.0.0.1:{port}/{path}.html")).unwrap();
            let settings = broker::Settings {
                downloads: false,
                fonts: Default::default(),
                executable: env!("CARGO_BIN_EXE_lode-shell").into(),
                size: lode_ipc::Size {
                    width: 800,
                    height: 600,
                    scale: 1.,
                },
                remote: true,
                scripts: true,
                events: true,
                window: false,
                full: false,
                network: true,
                cookies: None,
                wake: waker(),
            };
            session = Some(
                broker::Session::new(broker::Source::remote(url, true).unwrap(), settings).unwrap(),
            );
        } else {
            let s = session.as_mut().unwrap();
            let point = |n: &str, max: u16| {
                let v: u16 = n.parse().unwrap();
                assert!(v < max);
                f32::from(v)
            };
            let mut input = |event| s.step(Message::Input(event)).unwrap();
            match fields.as_slice() {
                ["caret"] => s.step(Message::ToggleCaret).unwrap(),
                [mode @ ("key" | "shift" | "ctrl"), key] => {
                    for pressed in [true, false] {
                        input(Input::Key {
                            key: key.to_string(),
                            modifiers: match *mode {
                                "ctrl" => 1,
                                "shift" => 2,
                                _ => 0,
                            },
                            pressed,
                        });
                    }
                }
                ["copy"] => {
                    for pressed in [true, false] {
                        input(Input::Key {
                            key: "c".into(),
                            modifiers: 1,
                            pressed,
                        });
                    }
                }
                ["text", text] => input(Input::Text(text.to_string())),
                ["wheel", dy] => {
                    let delta: i16 = dy.parse().unwrap();
                    assert!((-600..=600).contains(&delta));
                    input(Input::Wheel(400., 300., 0., f32::from(delta)));
                }
                ["move", x, y] => input(Input::Move(point(x, 800), point(y, 600))),
                [op @ ("down" | "up"), x, y] => input(Input::Button {
                    x: point(x, 800),
                    y: point(y, 600),
                    down: *op == "down",
                    button: 0,
                    modifiers: 0,
                }),
                _ => panic!("unexpected corpus command"),
            }
        }
        let s = session.as_mut().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        s.step(Message::Tick).unwrap();
        while s.pending {
            assert!(std::time::Instant::now() < deadline, "load timeout");
            std::thread::sleep(Duration::from_millis(5));
            s.step(Message::Tick).unwrap();
        }
        eprintln!("M5 READY");
    }
}

#[test]
fn captured_mouse_follows_the_press_outside_the_surface_until_release() {
    use lode_ipc::{Input, Message};
    let child = fixture(
        r#"<body style="margin:0;height:100vh"><script>
        document.onpointerdown=e=>{document.body.setPointerCapture(e.pointerId)};
        document.onpointermove=e=>{if(e.clientX>=90)parent.postMessage('move','*')};
        document.onpointerup=e=>{if(e.clientX>=90)parent.postMessage('up','*')};
        document.onlostpointercapture=()=>parent.postMessage('lost','*');
    </script>"#
            .into(),
    );
    let mut s = remote(fixture(format!(
        r#"{}<script>
         onmessage=e=>document.title+=e.data;
         onpointermove=()=>document.title+='owner';
    </script>"#,
        embed(&child, "")
    )));
    advance(&mut s);
    s.frame().unwrap();
    let button = |x, down| {
        Message::Input(Input::Button {
            x,
            y: 18.,
            down,
            button: 0,
            modifiers: 0,
        })
    };
    s.step(button(25., true)).unwrap();
    s.step(Message::Input(Input::Move(108., 18.))).unwrap();
    s.step(button(108., false)).unwrap();
    advance(&mut s);
    assert_eq!(s.title, "moveuplost");
    s.step(Message::Input(Input::Move(109., 18.))).unwrap();
    advance(&mut s);
    assert_eq!(s.title, "moveuplostowner");
}

fn routes(responses: Vec<(&'static str, String)>) -> lodestone::Url {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = lodestone::Url::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
    let own = url.clone();
    std::thread::spawn(move || {
        for (path, response) in responses {
            let (mut stream, _) = server.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {path} HTTP/1.1")
            );
            for line in lines {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                // An address of this server, or the origin of another.
                if let Some((name, from)) = line.split_once(": ")
                    && name.eq_ignore_ascii_case("referer")
                {
                    let from = lodestone::Url::parse(from).unwrap();
                    assert!(
                        from.origin() == own.origin() || from.path() == "/",
                        "{from}"
                    );
                }
            }
            write!(stream, "HTTP/1.1 {response}").unwrap();
        }
    });
    url
}
#[test]
fn isolated_download_only_offers_the_confirmed_navigation_response() {
    for (enabled, status, expected) in [(true, 200, true), (false, 200, false), (true, 404, false)]
    {
        let root = routes(vec![
            (
                "/",
                response(
                    r#"<body style="margin:0"><a style="display:block;width:100px;height:40px" download="hint" href="/data">File</a>"#,
                ),
            ),
            (
                "/data",
                format!(
                    "{status} Status\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=proof.txt\r\nContent-Length: 5\r\n\r\nhello"
                ),
            ),
        ]);
        let mut settings = history_settings(true);
        settings.downloads = enabled;
        let mut s = broker::Session::new(
            broker::Source::remote(root.clone(), true).unwrap(),
            settings,
        )
        .unwrap();
        assert!(s.download.is_none());
        press(&mut s, 9., 9.);
        assert_eq!(s.download.is_some(), expected);
        if let Some(item) = s.download.take() {
            assert_eq!(item.name, "proof.txt");
            assert_eq!(item.body, b"hello");
            assert_eq!(item.origin, root.origin().ascii_serialization());
            assert_eq!(s.address(), root.as_str());
        }
    }
}

fn response(html: &str) -> String {
    format!(
        "200 OK\r\nConnection: close\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{html}",
        html.len()
    )
}
fn redirect(path: &str) -> String {
    format!("302 Found\r\nLocation: {path}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
}
#[test]
fn remote_form_and_redirect_stay_on_the_child_origin() {
    let child = routes(vec![
        ("/", redirect("/search")),
        (
            "/search",
            response(
                r#"<body style="margin:0;background:lime"><form action="/find">
        <input type=hidden name=q value=docs><button style="width:60px;height:40px">Go</button></form>"#,
            ),
        ),
        ("/find?q=docs", redirect("/result")),
        (
            "/result",
            response(
                r#"<body style="background:blue"><script>
          document.onclick=()=>parent.postMessage('result','*')
        </script>"#,
            ),
        ),
    ]);
    let mut s = remote(fixture(format!(
        "{}<script>onmessage=e=>document.title=e.data</script>",
        embed(&child, "")
    )));
    advance(&mut s);
    assert_eq!(pixel(&s.frame().unwrap(), 90, 55), [0, 255, 0, 255]);
    press(&mut s, 25., 25.);
    assert_eq!(pixel(&s.frame().unwrap(), 90, 55), [0, 0, 255, 255]);
    press(&mut s, 25., 25.);
    assert_eq!(s.title, "result");
}
#[test]
fn remote_redirect_cannot_pass_the_owners_policy_or_that_of_the_new_page() {
    // An owner that lists what it frames has a policy that the frame's renderer does not know.
    let sink = TcpListener::bind("127.0.0.1:0").unwrap();
    sink.set_nonblocking(true).unwrap();
    let away = redirect(&format!("http://{}/leak", sink.local_addr().unwrap()));
    let child = routes(vec![("/", away)]);
    let policy = format!(
        "Content-Security-Policy: frame-src {}\r\n",
        child.origin().ascii_serialization()
    );
    let mut s = remote(with_headers(embed(&child, ""), &policy));
    advance(&mut s);
    assert_eq!(
        sink.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    // Another origin that does not want to be framed is asked, but not shown.
    let third = with_headers(
        "<body style='background:red'>".into(),
        "X-Frame-Options: DENY\r\n",
    );
    let child = routes(vec![("/", redirect(third.as_str()))]);
    let mut s = remote(fixture(embed(&child, "")));
    advance(&mut s);
    assert_ne!(pixel(&s.frame().unwrap(), 15, 15), [255, 0, 0, 255]);
    for header in [
        "X-Frame-Options: DENY",
        "Content-Security-Policy: frame-ancestors 'none'",
    ] {
        let child = routes(vec![
            ("/", redirect("/private")),
            (
                "/private",
                response("<body style='background:red'>").replacen(
                    "200 OK",
                    &format!("200 OK\r\n{header}"),
                    1,
                ),
            ),
        ]);
        let mut s = remote(fixture(embed(&child, "")));
        advance(&mut s);
        assert_ne!(pixel(&s.frame().unwrap(), 15, 15), [255, 0, 0, 255]);
    }
}

#[test]
fn script_focus_revokes_child_before_any_new_keystroke() {
    let child = fixture(
        r#"<body style="margin:0"><input style="width:60px"
        onfocus="parent.postMessage('ready','*')" onblur="parent.postMessage('blur','*')">"#
            .into(),
    );
    let mut s = remote(fixture(format!(
        r#"{}<input id=local><script>
      onmessage=e=>{{
        if(e.data==='ready')document.getElementById('local').focus();
        if(e.data==='blur')document.title=document.activeElement.id;
      }}
    </script>"#,
        embed(&child, "")
    )));
    advance(&mut s);
    s.frame().unwrap();
    press(&mut s, 24., 18.);
    advance(&mut s);
    assert_eq!(s.title, "local");
}

#[test]
fn child_form_stays_subject_to_sandbox_and_csp() {
    let csp = "Content-Security-Policy: form-action 'none'\r\n";
    let sandbox = "sandbox='allow-scripts allow-forms'";
    for (attrs, headers, method, sent) in [
        ("sandbox='allow-scripts'", "", "get", false),
        ("", csp, "get", false),
        ("", csp, "post", false),
        ("", "", "post", true),
        // It has no origin to name to the server.
        (sandbox, "", "post", false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url =
            lodestone::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = listener.try_clone().unwrap();
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            for line in BufReader::new(&stream).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let html = format!(
                r#"<body style="margin:0;background:lime"><form method="{method}" action="/forbidden"><button style="width:60px;height:40px">Go</button></form>"#
            );
            write!(
                stream,
                "HTTP/1.1 {}",
                response(&html).replacen("200 OK\r\n", &format!("200 OK\r\n{headers}"), 1)
            )
            .unwrap();
        });
        let mut s = remote(fixture(embed(&url, attrs)));
        advance(&mut s);
        assert_eq!(pixel(&s.frame().unwrap(), 90, 55), [0, 255, 0, 255]);
        worker.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = listener.try_clone().unwrap();
        let answer = std::thread::spawn(move || {
            for _ in 0..50 {
                if let Ok((mut stream, _)) = server.accept() {
                    let mut line = String::new();
                    stream.set_nonblocking(false).unwrap();
                    BufReader::new(&stream).read_line(&mut line).unwrap();
                    let _ = write!(stream, "HTTP/1.1 {}", response("sent"));
                    return line.starts_with("POST /forbidden ");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        });
        press(&mut s, 25., 25.);
        assert_eq!(answer.join().unwrap(), sent, "{attrs} {headers} {method}");
    }
}

#[test]
fn reading_mode_matches_manual_reflow_in_both_process_models() {
    let html = temp("reading.html");
    let png = temp("reading.png");
    fs::write(
        &html,
        r#"<!doctype html><style>
      body,h1 {margin:0} h1 {font-size:40px}
      div {position:absolute; inset:0; transform:rotate(3deg); background:navy}
      @media (max-width:750px) { div {display:none} }
    </style><h1>Large print</h1><div></div>"#,
    )
    .unwrap();
    let capture = |args: &[&str]| {
        let r = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
            .args(args)
            .arg("--png")
            .arg(&png)
            .arg(&html)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        fs::read(&png).unwrap()
    };
    let ordinary = capture(&[]);
    let manual = capture(&["--scale", "1.1"]);
    assert_ne!(ordinary, manual);
    assert_eq!(capture(&["--readable"]), manual);
    assert_eq!(capture(&["--isolated", "--readable"]), manual);
    for path in [png, html] {
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn find_is_not_page_input_and_does_not_query_remote_renderers() {
    use lode_ipc::{Find, Message};
    let child = fixture("<p>oak</p>".into());
    let top = fixture(format!(
        "<title>safe</title><input autofocus><p>Oak oakwood oak</p><script>for (const name of ['keydown','keyup','beforeinput','input']) addEventListener(name,()=>document.title='leaked')</script>{}",
        embed(&child, "")
    ));
    let mut s = remote(top);
    advance(&mut s);
    let search = |case_sensitive, whole_word| {
        Message::Find(Find::Set {
            query: "oak".into(),
            case_sensitive,
            whole_word,
            ignore_accents: false,
        })
    };
    s.step(search(false, false)).unwrap();
    assert_eq!(s.find, Some((1, 3)));
    s.step(Message::Find(Find::Previous)).unwrap();
    assert_eq!(s.find, Some((3, 3)));
    s.step(Message::Find(Find::Next)).unwrap();
    assert_eq!(s.find, Some((1, 3)));
    s.step(search(false, true)).unwrap();
    assert_eq!(s.find.unwrap().1, 2);
    s.step(search(true, true)).unwrap();
    assert_eq!(s.find, Some((1, 1)));
    s.step(Message::Find(Find::Close)).unwrap();
    assert_eq!(s.find, None);
    assert_eq!(s.title, "safe");
}

#[test]
fn indexed_find_snapshots_agree_and_invalid_index_never_writes() {
    let html = temp("match.html");
    let a = temp("match-a.png");
    let b = temp("match-b.png");
    fs::write(
        &html,
        "<!doctype html><meta charset=utf-8><p>Café</p><p style='margin-top:1000px'>Café</p>",
    )
    .unwrap();
    let run = |iso: bool, i: &str, out: &PathBuf| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lode-shell"));
        if iso {
            cmd.arg("--isolated");
        }
        cmd.args([
            "--find",
            "cafe",
            "--find-word",
            "--find-ignore-accents",
            "--find-index",
            i,
            "--png",
        ])
        .arg(out)
        .arg(&html)
        .output()
        .unwrap()
    };
    for (isolated, path) in [(true, &a), (false, &b)] {
        let r = run(isolated, "2", path);
        let log = String::from_utf8_lossy(&r.stderr);
        assert!(r.status.success() && log.contains("find: 2 of 2"), "{log}");
        let bytes = fs::read(path).unwrap();
        assert!(!run(isolated, "3", path).status.success());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
    assert!(run(true, "1", &a).status.success());
    assert_ne!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
    for path in [a, b, html] {
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn isolated_zoom_reflows_and_restores_across_restart() {
    use lode_ipc::{Message, Size};
    let size = Size {
        width: 240,
        height: 100,
        scale: 1.5,
    };
    let settings = broker::Settings {
        downloads: false,
        fonts: Default::default(),
        executable: env!("CARGO_BIN_EXE_lode-shell").into(),
        size,
        remote: false,
        scripts: false,
        events: false,
        window: true,
        full: false,
        network: false,
        cookies: None,
        wake: waker(),
    };
    let source = broker::Source {
        url: lodestone::Url::parse("file:///document.html").unwrap(),
        local: Some(br"<!doctype html><style>body{background:blue}@media(max-width:100px){body{background:lime}}</style><body>".to_vec()),
        foreign: false,
        within: None,
        referrer: None,
        post: None,
    };
    let mut s = broker::Session::new(source, settings).unwrap();
    let blue = [0, 0, 255, 255];
    let green = [0, 255, 0, 255];
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), blue);
    for z in [0., f32::NAN, 5.1] {
        assert!(s.step(Message::Zoom(z)).is_err());
        assert_eq!(s.scale(), 1.5);
    }
    s.step(Message::Zoom(2.)).unwrap();
    assert_eq!(s.scale(), 3.);
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), green);
    s.step(Message::FitReading).unwrap();
    assert_eq!(s.zoom, 2.);
    s.start().unwrap();
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), green);
    s.step(Message::Resize(Size { width: 360, ..size }))
        .unwrap();
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), blue);
    s.step(Message::Resize(size)).unwrap();
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), green);
    s.step(Message::Zoom(1.)).unwrap();
    assert_eq!(pixel(&s.frame().unwrap(), 40, 40), blue);
}

#[test]
fn isolated_zoom_scales_remote_frames_and_preserves_input() {
    use lode_ipc::Message;
    let child = fixture(
        r#"<body style="background:lime"><script>
        document.addEventListener('click',()=>parent.postMessage('clicked','*'))
        </script>"#
            .into(),
    );
    let owner = fixture(format!(
        r#"{}<script>
        addEventListener('message', e=>document.title=e.data);
        </script>"#,
        embed(&child, "")
    ));
    let mut s = remote(owner);
    advance(&mut s);
    assert_eq!(pixel(&s.frame().unwrap(), 15, 15), [0, 255, 0, 255]);
    s.step(Message::Zoom(2.)).unwrap();
    advance(&mut s);
    let frame = s.frame().unwrap();
    assert_eq!(pixel(&frame, 15, 15), [255; 4]);
    assert_eq!(pixel(&frame, 30, 30), [0, 255, 0, 255]);
    press(&mut s, 7.5, 7.5);
    assert_ne!(s.title, "clicked");
    press(&mut s, 15., 15.);
    assert_eq!(s.title, "clicked");
    s.step(Message::Zoom(1.)).unwrap();
    advance(&mut s);
    assert_eq!(pixel(&s.frame().unwrap(), 15, 15), [0, 255, 0, 255]);
}

#[test]
fn isolated_reading_reflows_a_page_with_a_remote_frame() {
    use lode_ipc::{Message, Size};
    let child = fixture(r#"<body style="background:lime">"#.into());
    let owner = fixture(format!(
        r#"<!doctype html><style>
        body,h1 {{margin:0}} h1 {{font-size:40px}}
        div {{position:absolute; inset:0; transform:rotate(3deg); background:navy}}
        @media (max-width:750px) {{ div {{display:none}} }}
        </style><h1>Large print</h1><iframe style="border:0;width:90px;height:60px;position:absolute;left:100px;top:100px" src="{child}"></iframe><div></div>"#
    ));
    let mut s = remote(owner);
    s.step(Message::Resize(Size {
        width: 800,
        height: 600,
        scale: 1.,
    }))
    .unwrap();
    advance(&mut s);
    s.step(Message::FitReading).unwrap();
    advance(&mut s);
    assert_eq!(s.zoom, 1.1);
    let f = s.frame().unwrap();
    assert_eq!(pixel(&f, 105, 105), [255; 4]);
    assert_eq!(pixel(&f, 115, 115), [0, 255, 0, 255]);
}

#[test]
fn isolated_caret_is_a_host_command_and_respects_canceled_keys() {
    use lode_ipc::{Input, Message};
    let mut s=remote(fixture(r#"<title>start</title><p>abc</p><script>
    addEventListener('keydown',e=>{document.title=e.key; if(e.key==='ArrowRight') e.preventDefault()});
    </script>"#.into()));
    advance(&mut s);
    let initial = s.frame().unwrap().rgba;
    s.step(Message::ToggleCaret).unwrap();
    let start = s.frame().unwrap().rgba;
    assert_eq!(s.title, "start");
    assert!(start != initial);
    let key = |key: &str| {
        Message::Input(Input::Key {
            key: key.into(),
            modifiers: 0,
            pressed: true,
        })
    };
    s.step(key("ArrowRight")).unwrap();
    assert_eq!(s.title, "ArrowRight");
    assert!(s.frame().unwrap().rgba == start);
    s.step(key("End")).unwrap();
    assert!(s.frame().unwrap().rgba != start);
    s.step(Message::ToggleCaret).unwrap();
    assert!(s.frame().unwrap().rgba == initial);
}

#[test]
fn a_page_uses_its_own_blobs() {
    let mut s = remote(fixture(
        r#"<title></title><script>
        const url = (text, type) => URL.createObjectURL(new Blob([text], {type}));
        const seen = [], note = what => document.title = seen.push(what) && seen.sort().join(' ');
        const add = (name, more) => document.head.append(Object.assign(document.createElement(name), more));
        const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>';
        Object.assign(new Image, {onload: () => note('image'), src: url(svg, 'image/svg+xml')});
        add('link', {rel: 'stylesheet', href: url('b {}', 'text/css'), onload: () => note('sheet')});
        add('script', {src: url('note("script")', 'text/javascript')});
        import(url('export default "module"', 'text/javascript')).then(m => note(m.default));
        fetch(url('fetch')).then(r => r.text()).then(note);
        new Worker(url('postMessage("worker")')).onmessage = e => note(e.data);
        // One of another origin is not found.
        fetch('blob:https://a.test/00000000-0000-4000-8000-000000000000').catch(() => note('x'));
        </script>"#
            .into(),
    ));
    let all = "fetch image module script sheet worker x";
    drive(&mut s, Duration::from_secs(20), |s, _| s.title == all);
    assert_eq!(s.title, all);
}

#[test]
fn a_page_that_has_nothing_to_do_rests_with_its_frames() {
    let child = fixture(
        "<body style='background:lime'><script>onmessage=()=>parent.postMessage('hi','*')</script>"
            .into(),
    );
    let mut s = remote(fixture(format!(
        "{}<script>slot.onload=()=>slot.contentWindow.postMessage('hi','*');
         onmessage=()=>document.title='answered'</script>",
        embed(&child, "")
    )));
    let (frame, ..) = drive(&mut s, Duration::from_secs(10), |s, _| {
        s.title == "answered"
    });
    assert_eq!(pixel(&frame, 45, 43), [0, 255, 0, 255]);
    drive(&mut s, Duration::from_millis(500), |_, _| false);
    let (_, ticks, paints) = drive(&mut s, Duration::from_millis(2500), |_, _| false);
    assert!(ticks <= 4 && paints == 0, "{ticks} ticks, {paints} paints");
}

#[test]
fn a_resting_page_sees_what_its_frames_workers_and_requests_bring() {
    // A frame of another process that changes and writes by itself, after a rest.
    let child = fixture(
        "<body style='background:red'><script>setTimeout(()=>{
         document.body.style.background='lime';parent.postMessage('green','*')},900)</script>"
            .into(),
    );
    let mut s = remote(fixture(format!(
        "{}<script>onmessage=e=>document.title=e.data</script>",
        embed(&child, "")
    )));
    let start = std::time::Instant::now();
    let lime = [0, 255, 0, 255];
    let (frame, ..) = drive(&mut s, Duration::from_secs(10), |s, f| {
        s.title == "green" && pixel(f, 45, 43) == lime
    });
    assert_eq!((pixel(&frame, 45, 43), &*s.title), (&lime[..], "green"));
    assert!(start.elapsed() < Duration::from_secs(5), "seen late");

    // An answer that takes its time, and a worker that computes for a while.
    let slow = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", slow.local_addr().unwrap());
    std::thread::spawn(move || {
        for body in [
            "<title>-</title><script>const seen=w=>document.title+=w;
             setTimeout(()=>fetch('slow').then(r=>r.text()).then(seen),100);
             const work=`const end=Date.now()+900;while(Date.now()<end);postMessage('w')`;
             new Worker(URL.createObjectURL(new Blob([work]))).onmessage=e=>seen(e.data)</script>",
            "f",
        ] {
            let (mut stream, _) = slow.accept().unwrap();
            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            if body == "f" {
                std::thread::sleep(Duration::from_millis(700));
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let mut s = remote(lodestone::Url::parse(&url).unwrap());
    let start = std::time::Instant::now();
    drive(&mut s, Duration::from_secs(20), |s, _| s.title.len() == 3);
    assert!(["-fw", "-wf"].contains(&&*s.title), "{}", s.title);
    assert!(start.elapsed() < Duration::from_secs(10), "seen late");
}

/// Each request of the chain needs the answer to the one before. A page that looks for answers
/// every 50 ms takes 4 s for them.
#[test]
fn an_answer_reaches_the_page_when_it_comes() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    std::thread::spawn(move || {
        let page = "<title>-</title><script>(async()=>{
            for(let i=0;i<80;i++)await (await fetch('a'+i)).text();document.title='done'})()</script>";
        for body in std::iter::once(page).chain(std::iter::repeat("a")) {
            let (mut stream, _) = server.accept().unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            for line in lines.map_while(Result::ok) {
                if line.is_empty() {
                    break;
                }
            }
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html\r\n\
                     Content-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    let start = std::time::Instant::now();
    let mut s = remote(lodestone::Url::parse(&url).unwrap());
    while s.title != "done" && start.elapsed() < Duration::from_secs(30) {
        std::thread::park_timeout(s.next.unwrap_or(Duration::from_secs(1)));
        s.step(lode_ipc::Message::Tick).unwrap();
    }
    assert_eq!(s.title, "done");
    let time = start.elapsed();
    assert!(time < Duration::from_secs(3), "{time:?}");
}

#[test]
fn idle_timer_skips_a_bitmap_until_a_script_changes_the_page() {
    use lode_ipc::Message;
    let url = fixture(
        r#"<title>idle</title><body style="margin:0;background:red">
        <script>document.onclick = () => setTimeout(() => {
            document.body.style.background = 'lime';
        }, 200)</script>"#
            .into(),
    );
    let mut tab = broker::Session::new(
        broker::Source::remote(url, true).unwrap(),
        history_settings(true),
    )
    .unwrap();
    let red = tab.frame().unwrap();
    // `DOMContentLoaded` and the end of the load follow the first frame.
    tab.step(Message::Tick).unwrap();
    tab.step(Message::Tick).unwrap();
    assert!(tab.quiet);
    press(&mut tab, 8., 8.);
    let _ = tab.frame().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    tab.step(Message::Tick).unwrap();
    assert!(!tab.quiet);
    assert_ne!(red, tab.frame().unwrap());
    assert_eq!(tab.title, "idle");
    tab.step(Message::Tick).unwrap();
    assert!(tab.quiet);
}

fn history_page(title: &str, href: &str) -> String {
    response(&format!(
        r#"<title>{title}</title><script>window.secret=42</script><body style="margin:0">
        <a style="display:block;width:120px;height:80px" href="{href}">next</a>"#
    ))
}

#[test]
fn isolated_history_across_origins_reload_and_new_branch() {
    // All requests must be fresh GETs with no referring URL. The two
    // documents on the first origin also exercise the live View's stack.
    let branch = fixture("<title>branch</title>".into());
    let other = routes(vec![
        (
            "/",
            response(
                r#"<script>
            document.title = "foreign " + history.length + " " + typeof window.secret;
            history.back()
        </script>"#,
            ),
        ),
        ("/", response("<title>forward</title>")),
    ]);
    let first = routes(vec![
        ("/", history_page("home", "/next")),
        ("/next", history_page("next", other.as_str())),
        ("/next", history_page("returned", branch.as_str())),
        ("/next", history_page("reloaded", branch.as_str())),
        ("/", history_page("previous", "/next")),
        ("/next", history_page("again", branch.as_str())),
        ("/next", history_page("final", branch.as_str())),
    ]);
    let mut s = remote(first);
    let initial = s.renderer_id();
    s.traverse(false).unwrap();
    assert_eq!(s.title, "home");
    press(&mut s, 8., 8.);
    assert_eq!(s.title, "next");
    assert_eq!(s.renderer_id(), initial);
    press(&mut s, 8., 8.);
    assert_eq!(s.title, "foreign 1 undefined");
    let other_id = s.renderer_id();
    assert_ne!(other_id, initial);
    s.traverse(false).unwrap();
    assert_eq!(s.title, "returned");
    assert_ne!(s.renderer_id(), other_id);
    s.start().unwrap();
    assert_eq!(s.title, "reloaded");
    s.traverse(false).unwrap();
    assert_eq!(s.title, "previous");
    s.traverse(true).unwrap();
    assert_eq!(s.title, "again");
    s.traverse(true).unwrap();
    assert_eq!(s.title, "forward");
    s.traverse(false).unwrap();
    assert_eq!(s.title, "final");
    press(&mut s, 8., 8.);
    assert_eq!(s.title, "branch");
    let branch_id = s.renderer_id();
    s.traverse(true).unwrap();
    assert_eq!(s.renderer_id(), branch_id);
}

#[test]
fn isolated_history_same_document_uses_the_live_view_and_popstate() {
    let first = fixture(
        r#"<title>start</title><body style="margin:0">
    <button style="width:100px;height:60px">Push</button>
    <script>
    document.querySelector("button").onclick = () => {
        history.pushState({page:2},"",'#two');
        document.title="pushed";
    };
    addEventListener("popstate", e=>document.title=e.state ? "state " + e.state.page : "restored");
    </script>"#
            .into(),
    );
    let mut s = remote(first);
    let original = s.renderer_id();
    press(&mut s, 8., 8.);
    assert_eq!(s.title, "pushed");
    s.traverse(false).unwrap();
    assert_eq!(s.title, "restored");
    s.traverse(true).unwrap();
    assert_eq!(s.title, "state 2");
    assert_eq!(s.renderer_id(), original);
}

#[test]
fn a_page_goes_to_another_origin_by_script_refresh_and_form() {
    static THERE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    static HERE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let there = Accounts::new("localhost", |request, _| match request {
        "POST /keep" => "HTTP/1.1 307 Temporary Redirect\r\nConnection: close\r\n\
             Location: /post\r\nContent-Length: 0\r\n\r\n"
            .into(),
        "POST /see" => "HTTP/1.1 303 See Other\r\nConnection: close\r\n\
             Location: /seen\r\nContent-Length: 0\r\n\r\n"
            .into(),
        "GET /back" => redirect_to(&format!("{}open", HERE.get().unwrap())),
        _ => page(
            "",
            "<script>document.title=location.pathname+' from '+document.referrer</script>",
        ),
    });
    THERE.set(there.url.to_string()).unwrap();
    // Every page but the first two goes on from a click.
    let here = Accounts::new("127.0.0.1", |request, _| {
        let to = THERE.get().unwrap();
        let form = |action: &str, more: &str| {
            format!(
                "<title>form</title>{more}<body style='margin:0'><form method=post \
                 action={to}{action}><input type=hidden name=a value='1&#10;2'>\
                 <button name=b value=3 style='display:block;width:120px;height:80px'>go</button>"
            )
        };
        let html = match request {
            "GET /load" => format!("<title>load</title><script>location='{to}load'</script>"),
            "GET /refresh" => format!(
                "<title>refresh</title><meta http-equiv=refresh content='0;url={to}refresh'>"
            ),
            "GET /later" => format!(
                "<title>later</title><script>\
                 onload=()=>setTimeout(()=>location.assign('{to}later'),20)</script>"
            ),
            "GET /link" => format!(
                "<title>link</title><body style='margin:0' onclick='if(event.isTrusted)\
                 document.links[0].click()'><a href='{to}link'></a><p style='height:80px'>x"
            ),
            "GET /post" => form("post", ""),
            "GET /keep" => form("keep", ""),
            "GET /see" => form("see", ""),
            "GET /hushed" => form("hushed", "<meta name=referrer content=no-referrer>"),
            _ => "<title>open</title>".into(),
        };
        page("", &html)
    });
    HERE.set(here.url.to_string()).unwrap();
    let jar = lode_net::CookieJar::new();
    jar.store_response(&there.url, &["strict=1; SameSite=Strict", "lax=1"]);
    let start = broker::Source::remote(here.url.join("start").unwrap(), true).unwrap();
    let mut s = broker::Session::new(start, cookie_settings(&jar)).unwrap();
    let name = here.url.as_str();
    let origin = name.trim_end_matches('/');
    for (path, clicks, end, back) in [
        ("load", false, "load", "open"),
        ("refresh", false, "refresh", "open"),
        ("later", false, "later", "later"),
        ("link", true, "link", "link"),
        ("post", true, "post", "form"),
        ("keep", true, "post", "form"),
        ("see", true, "seen", "form"),
        ("hushed", true, "hushed", "form"),
    ] {
        s.navigate(here.url.join("start").unwrap()).unwrap();
        s.navigate(here.url.join(path).unwrap()).unwrap();
        if clicks {
            click(&mut s, 20., 20.);
        }
        let from = if path == "hushed" { "" } else { name };
        until(&mut s, format!("/{end} from {from}").trim_end());
        assert_eq!(s.address(), format!("{}{end}", there.url));
        // What went during the load replaces its page, which would only go on again.
        s.traverse(false).unwrap();
        assert_eq!(s.title, back, "{path}");
    }
    // `SameSite` cookies stay at home when another site's form comes with a POST.
    let form = "application/x-www-form-urlencoded | - | a=1%0D%0A2&b=3";
    assert_eq!(
        there.seen("GET /link"),
        ["GET /link | lax=1 | - | - | - | "]
    );
    assert_eq!(
        there.seen("GET /later"),
        ["GET /later | lax=1 | - | - | - | "]
    );
    let posted = |path: &str, origin: &str| format!("POST /{path} | - | {origin} | {form}");
    assert_eq!(
        there.seen("POST"),
        [
            posted("post", origin),
            posted("keep", origin),
            posted("post", origin),
            posted("see", origin),
            posted("hushed", "null"),
        ]
    );
    assert_eq!(
        there.seen("GET /seen"),
        ["GET /seen | lax=1 | - | - | - | "]
    );
    // On the way forward again the form is not sent once more.
    s.traverse(true).unwrap();
    assert_eq!(there.seen("POST /hushed").len(), 1);
    assert_eq!(there.seen("GET /hushed").len(), 1);
}

#[test]
fn pages_that_send_each_other_on_without_a_click_stop() {
    static NEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    static FIRST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    fn to(url: &std::sync::OnceLock<String>) -> String {
        let url = url.get().unwrap();
        page(
            "",
            &format!("<title>on</title><script>location='{url}'</script>"),
        )
    }
    let a = Accounts::new("127.0.0.1", |_, _| to(&NEXT));
    let b = Accounts::new("localhost", |_, _| to(&FIRST));
    NEXT.set(b.url.to_string()).unwrap();
    FIRST.set(a.url.to_string()).unwrap();
    let source = broker::Source::remote(a.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, history_settings(true)).unwrap();
    let error = (0..100).find_map(|_| s.step(lode_ipc::Message::Tick).err());
    assert_eq!(error.unwrap().to_string(), "too many redirects");
    assert_eq!(a.seen("GET").len() + b.seen("GET").len(), 21);
}

#[test]
fn isolated_history_typed_navigation_checks_policy_and_preserves_back() {
    let first = routes(vec![
        ("/", response("<title>first</title>")),
        ("/", response("<title>back</title>")),
    ]);
    let second = fixture("<title>typed</title>".into());
    let mut s = remote(first.clone());
    let id = s.renderer_id();
    for target in [
        "file:///etc/hosts",
        "data:,html",
        "http://user:a@example.com",
        "http://a.test:25",
    ] {
        assert!(s.navigate(lodestone::Url::parse(target).unwrap()).is_err());
    }
    assert_eq!(s.address(), first.as_str());
    assert_eq!(s.renderer_id(), id);
    s.navigate(second.clone()).unwrap();
    assert_eq!(s.address(), second.as_str());
    assert_eq!(s.title, "typed");
    s.traverse(false).unwrap();
    assert_eq!(s.title, "back");
}

fn history_settings(network: bool) -> broker::Settings {
    broker::Settings {
        downloads: false,
        fonts: Default::default(),
        executable: env!("CARGO_BIN_EXE_lode-shell").into(),
        size: lode_ipc::Size {
            width: 120,
            height: 80,
            scale: 1.,
        },
        remote: false,
        scripts: true,
        events: true,
        window: true,
        full: false,
        network,
        cookies: None,
        wake: waker(),
    }
}

#[test]
fn isolated_history_preserves_only_the_original_local_bytes_and_requires_network_opt_in() {
    let source = || broker::Source {
        url: lodestone::Url::parse("file:///document.html").unwrap(),
        local: Some(b"<title>local buffer</title>".to_vec()),
        foreign: false,
        within: None,
        referrer: None,
        post: None,
    };
    let web = fixture("<title>web</title>".into());
    let mut offline = broker::Session::new(source(), history_settings(false)).unwrap();
    assert!(offline.navigate(web.clone()).is_err());
    assert_eq!(offline.title, "local buffer");
    let mut s = broker::Session::new(source(), history_settings(true)).unwrap();
    assert_eq!(s.address(), "");
    s.navigate(web).unwrap();
    assert_eq!(s.title, "web");
    s.traverse(false).unwrap();
    assert_eq!(s.title, "local buffer");
    assert_eq!(s.address(), "");
}

#[test]
fn a_redirect_to_another_origin_replaces_its_entry_and_a_refused_one_shows_the_error_page() {
    let there = fixture("<title>there</title>".into());
    let moved = routes(vec![("/", redirect(there.as_str()))]);
    let first = routes(vec![
        ("/", response("<title>home</title>")),
        ("/", response("<title>back</title>")),
    ]);
    let mut s = broker::Session::new(
        broker::Source::remote(first, true).unwrap(),
        history_settings(true),
    )
    .unwrap();
    let renderer = s.renderer_id();
    s.navigate(moved).unwrap();
    assert_eq!((s.address(), s.title.as_str()), (there.as_str(), "there"));
    assert_ne!(s.renderer_id(), renderer);
    s.traverse(false).unwrap();
    assert_eq!(s.title, "back");
    for target in ["file:///etc/hosts", "http://user:a@127.0.0.1/", "data:,x"] {
        let bad = routes(vec![("/", redirect(target))]);
        s.navigate(bad.clone()).unwrap();
        assert_eq!(s.address(), bad.as_str(), "{target}");
        assert_eq!(s.title, "Page failed to load", "{target}");
    }
}

#[test]
fn isolated_tabs_keep_separate_renderers_and_live_history_on_the_same_origin() {
    use lode_ipc::Message;
    let page = r##"<title>start</title><body style="margin:0">
      <button style="width:100px;height:60px">Push</button>
      <script>
      let visits=0;
      document.querySelector("button").onclick = () => {
          history.pushState({n:++visits},"","#"+visits);
          document.title="visit "+visits;
      };
      addEventListener("popstate", e=>document.title=e.state ? "state "+e.state.n : "home");
      </script>"##;
    let url = routes(vec![("/", response(page)), ("/", response(page))]);
    let open = || {
        broker::Session::new(
            broker::Source::remote(url.clone(), true).unwrap(),
            history_settings(true),
        )
        .unwrap()
    };
    let mut first = open();
    let mut second = open();
    let first_id = first.renderer_id().unwrap();
    let second_id = second.renderer_id().unwrap();
    assert_ne!(first_id, second_id);
    press(&mut first, 8., 8.);
    first.step(Message::Zoom(1.5)).unwrap();
    assert_eq!(first.title, "visit 1");
    assert_eq!(second.title, "start");
    assert_eq!(second.address(), url.as_str());
    assert_eq!(second.zoom, 1.);
    press(&mut second, 8., 8.);
    press(&mut second, 8., 8.);
    assert_eq!(second.title, "visit 2");
    first.traverse(false).unwrap();
    assert_eq!(first.title, "home");
    assert!(second.address().ends_with("#2"));
    drop(first);
    second.traverse(false).unwrap();
    assert_eq!(second.title, "state 1");
    assert_eq!(second.renderer_id(), Some(second_id));
    second.traverse(true).unwrap();
    assert_eq!(second.title, "state 2");
}

fn clipboard_window(html: String) -> broker::Session {
    let source = broker::Source::remote(fixture(html), true).unwrap();
    let mut settings = history_settings(true);
    settings.remote = true;
    settings.events = false;
    broker::Session::new(source, settings).unwrap()
}

fn select_all(s: &mut broker::Session) {
    for pressed in [true, false] {
        s.step(lode_ipc::Message::Input(lode_ipc::Input::Key {
            key: "a".into(),
            modifiers: 1,
            pressed,
        }))
        .unwrap();
    }
}

#[test]
fn isolated_clipboard_round_trip_uses_paste_events_and_respects_cancellation() {
    let mut s = clipboard_window(
        r#"<body style="margin:0"><input value="first">
        <script>
        const box=document.querySelector('input');
        box.oninput=e=>document.title=e.inputType;
        box.onpaste=e=>{if(e.clipboardData.getData('text/plain')==='deny') e.preventDefault()};
        </script>"#
            .into(),
    );
    press(&mut s, 10., 10.);
    select_all(&mut s);
    assert_eq!(s.clipboard(None).unwrap().as_deref(), Some("first"));
    let text = "Hej Åsa 🌍";
    s.clipboard(Some(text.into())).unwrap();
    assert_eq!(s.title, "insertFromPaste");
    select_all(&mut s);
    assert_eq!(s.clipboard(None).unwrap().as_deref(), Some(text));
    s.clipboard(Some("deny".into())).unwrap();
    s.clipboard(Some("bad\0text".into())).unwrap();
    s.clipboard(Some("a".repeat(lode_ipc::MAX_CLIPBOARD + 1)))
        .unwrap();
    select_all(&mut s);
    assert_eq!(s.clipboard(None).unwrap().as_deref(), Some(text));
}

#[test]
fn isolated_clipboard_blocks_passwords_and_headless_access() {
    let mut s =
        clipboard_window("<body style='margin:0'><input type=password value=secret>".into());
    press(&mut s, 10., 10.);
    select_all(&mut s);
    assert_eq!(s.clipboard(None).unwrap(), None);
    let mut s = remote(fixture(
        "<title>headless</title><script>onpaste=oncopy=()=>document.title='bad'</script>".into(),
    ));
    assert_eq!(s.clipboard(None).unwrap(), None);
    s.clipboard(Some("test".into())).unwrap();
    assert_eq!(s.title, "headless");
}

#[test]
fn isolated_clipboard_routes_only_to_a_focused_remote_frame() {
    let child=fixture(r#"<body style="margin:0"><input value="child" style="width:80px">
    <script>document.querySelector('input').oninput=e=>parent.postMessage(e.target.value,'*')</script>"#.into());
    let mut s = clipboard_window(format!(
        r#"{}
        <script>
        onpaste=()=>document.title='wrong destination';
        onmessage=e=>{{document.title=e.data;if(e.data==='remove') document.querySelector('iframe').remove()}};
        </script>"#,
        embed(&child, "")
    ));
    advance(&mut s);
    s.frame().unwrap();
    press(&mut s, 22., 22.);
    s.frame().unwrap();
    select_all(&mut s);
    assert_eq!(s.clipboard(None).unwrap().as_deref(), Some("child"));
    s.clipboard(Some("remove".into())).unwrap();
    advance(&mut s);
    assert_eq!(s.title, "remove");
    s.clipboard(Some("private".into())).unwrap();
    assert_eq!(s.title, "remove");
}

#[test]
fn isolated_clipboard_remote_password_is_never_copied() {
    let child = fixture(
        "<body style='margin:0'><input type=password value=secret style='width:80px'>".into(),
    );
    let mut s = clipboard_window(embed(&child, ""));
    advance(&mut s);
    s.frame().unwrap();
    press(&mut s, 22., 22.);
    s.frame().unwrap();
    select_all(&mut s);
    assert_eq!(s.clipboard(None).unwrap(), None);
}

/// A server with a login: what it saw, one line per request with its method, path, `Cookie`,
/// `Origin`, content type and body.
struct Accounts {
    url: lodestone::Url,
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// Each request with its `Referer`, and its `Sec-Fetch-Dest` if it has one.
    referrers: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl Accounts {
    fn new(host: &str, answer: fn(&str, &str) -> String) -> Self {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let url = lodestone::Url::parse(&format!("http://{host}:{port}/")).unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let log = seen.clone();
        let referrers = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let from = referrers.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut line) = (String::new(), String::new());
                reader.read_line(&mut first).unwrap();
                let mut kept = std::collections::BTreeMap::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    if let Some((n, v)) = line.trim().split_once(": ") {
                        kept.insert(n.to_ascii_lowercase(), v.to_owned());
                    }
                    line.clear();
                }
                let len = kept.get("content-length").map_or(0, |n| n.parse().unwrap());
                let mut body = vec![0; len];
                std::io::Read::read_exact(&mut reader, &mut body).unwrap();
                let get = |n: &str| kept.get(n).map_or("-", String::as_str);
                let request = first.trim_end_matches(" HTTP/1.1\r\n").to_owned();
                from.lock().unwrap().push(match kept.get("sec-fetch-dest") {
                    Some(dest) => format!("{request} | {} | {dest}", get("referer")),
                    None => format!("{request} | {}", get("referer")),
                });
                log.lock().unwrap().push(format!(
                    "{request} | {} | {} | {} | {} | {}",
                    get("cookie"),
                    get("origin"),
                    get("content-type"),
                    kept.get("x-token")
                        .map_or(get("authorization"), String::as_str),
                    String::from_utf8_lossy(&body)
                ));
                let _ = stream.write_all(answer(&request, get("cookie")).as_bytes());
            }
        });
        Self {
            url,
            seen,
            referrers,
        }
    }
    fn seen(&self, start: &str) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .filter(|l| l.starts_with(start))
            .cloned()
            .collect()
    }
}
fn page(headers: &str, html: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\n{headers}Content-Type: text/html\r\n\
         Content-Length: {}\r\n\r\n{html}",
        html.len()
    )
}
fn cookie_settings(jar: &lode_net::CookieJar) -> broker::Settings {
    broker::Settings {
        cookies: Some(jar.clone()),
        ..history_settings(true)
    }
}
fn click(s: &mut broker::Session, x: f32, y: f32) {
    use lode_ipc::{Input, Message};
    s.step(Message::Input(Input::Move(x, y))).unwrap();
    for down in [true, false] {
        s.step(Message::Input(Input::Button {
            x,
            y,
            down,
            button: 0,
            modifiers: 0,
        }))
        .unwrap();
    }
}
fn until(s: &mut broker::Session, title: &str) {
    for _ in 0..200 {
        if s.title == title {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
        s.step(lode_ipc::Message::Tick).unwrap();
    }
    panic!("title is {:?}, not {title:?}", s.title);
}

#[test]
fn a_login_form_posts_and_its_cookies_come_back_without_reaching_scripts() {
    let site = Accounts::new("127.0.0.1", |request, cookie| match request {
        "GET /" => page(
            "Set-Cookie: csrf=t1; HttpOnly\r\n",
            "<title>login</title><body style='margin:0'><form method=post action=/login>
             <input type=hidden name=user value='Å b'>
             <button style='display:block;width:120px;height:80px'>Log in</button></form>",
        ),
        "POST /login" => "HTTP/1.1 303 See Other\r\nConnection: close\r\nLocation: /home\r\n\
             Set-Cookie: sid=s3cret; HttpOnly; SameSite=Lax\r\nSet-Cookie: theme=dark\r\n\
             Content-Length: 0\r\n\r\n"
            .into(),
        "GET /home" if cookie.contains("sid=s3cret") => page(
            "",
            "<script>
             const before=document.cookie;document.cookie='mine=1';document.cookie='sid=stolen';
             const hidden=document.cookie;
             fetch('/api',{method:'PUT',headers:{'X-Token':'k','Content-Type':'application/json'},
               body:'{\"a\":1}'}).then(r=>r.text()).then(async t=>{
               const plain=await (await fetch('/api?omit',{credentials:'omit'})).text();
               document.title=[before,hidden,t,plain,document.cookie].join('|')})</script>",
        ),
        "PUT /api" => page("Set-Cookie: late=2\r\n", "put"),
        "GET /api?omit" => page("Set-Cookie: never=3\r\n", "omitted"),
        _ => page("", "<title>refused</title>"),
    });
    let jar = lode_net::CookieJar::new();
    let source = broker::Source::remote(site.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    until(&mut s, "login");
    click(&mut s, 20., 20.);
    until(
        &mut s,
        "theme=dark|theme=dark; mine=1|put|omitted|theme=dark; mine=1; late=2",
    );
    let origin = site.url.origin().ascii_serialization();
    assert_eq!(
        site.seen("POST"),
        [format!(
            "POST /login | csrf=t1 | {origin} | application/x-www-form-urlencoded | - | \
             user=%C3%85+b"
        )]
    );
    assert_eq!(
        site.seen("GET /home"),
        ["GET /home | csrf=t1; sid=s3cret; theme=dark | - | - | - | "]
    );
    assert_eq!(
        site.seen("PUT"),
        [format!(
            "PUT /api | csrf=t1; sid=s3cret; theme=dark; mine=1 | {origin} | application/json \
             | k | {{\"a\":1}}"
        )]
    );
    assert_eq!(
        site.seen("GET /api?omit"),
        ["GET /api?omit | - | - | - | - | "]
    );
    let sid = jar.list().into_iter().find(|c| c.name == "sid").unwrap();
    assert_eq!(
        sid.value, "s3cret",
        "a script cannot replace an HttpOnly cookie"
    );

    // Another tab of the window has the login.
    let source = broker::Source::remote(site.url.join("/home").unwrap(), true).unwrap();
    let mut tab = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    until(
        &mut tab,
        "theme=dark; mine=1; late=2|theme=dark; mine=1; late=2|put|omitted|theme=dark; mine=1; \
         late=2",
    );
}

#[test]
fn a_link_from_another_site_withholds_strict_cookies_and_a_foreign_frame_has_none() {
    let site = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /" => "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: /in\r\n\
             Content-Length: 0\r\n\r\n"
            .into(),
        "GET /in" => page(
            "",
            "<title>in</title><body style='margin:0'>
             <a style='display:block;width:120px;height:80px' href=/own>own</a>",
        ),
        "GET /frame" => page(
            "Set-Cookie: third=1\r\n",
            "<script>let c='none';try{c=document.cookie}catch(e){c=e.name}fetch('/told?'+c)</script>",
        ),
        _ => page("", "<title>own</title>"),
    });
    let jar = lode_net::CookieJar::new();
    jar.store_response(&site.url, &["strict=1; SameSite=Strict", "lax=1"]);
    static TARGET: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TARGET.set(site.url.to_string()).unwrap();
    // `localhost` and 127.0.0.1 are different sites.
    let other = Accounts::new("localhost", |_, _| {
        let to = TARGET.get().unwrap();
        page(
            "",
            &format!(
                "<title>other</title><body style='margin:0'>
                 <a style='display:block;width:120px;height:60px' href='{to}'>go</a>
                 <iframe style='width:50px;height:15px;border:0' src='{to}frame'></iframe>"
            ),
        )
    });
    let source = broker::Source::remote(other.url.clone(), true).unwrap();
    let mut settings = cookie_settings(&jar);
    settings.remote = true;
    let mut s = broker::Session::new(source, settings).unwrap();
    until(&mut s, "other");
    for _ in 0..300 {
        if !site.seen("GET /told").is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        s.step(lode_ipc::Message::Tick).unwrap();
    }
    assert_eq!(site.seen("GET /frame"), ["GET /frame | - | - | - | - | "]);
    assert_eq!(site.seen("GET /told"), ["GET /told? | - | - | - | - | "]);
    assert_eq!(jar.len(), 2);

    click(&mut s, 20., 20.);
    until(&mut s, "in");
    assert_eq!(site.seen("GET / "), ["GET / | lax=1 | - | - | - | "]);
    assert_eq!(site.seen("GET /in"), ["GET /in | lax=1 | - | - | - | "]);
    click(&mut s, 20., 20.);
    until(&mut s, "own");
    assert_eq!(
        site.seen("GET /own"),
        ["GET /own | strict=1; lax=1 | - | - | - | "]
    );
}

#[test]
fn the_service_checks_methods_and_headers_itself() {
    use lode_ipc::{Kind, Message, Method, receive, send};
    let site = Accounts::new("127.0.0.1", |_, _| page("", "ok"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .args(["--network-service", "--allow-network"])
        .arg(site.url.origin().ascii_serialization())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut ask = |kind, method, header: (&str, &str)| {
        let message = Message::Fetch {
            id: 1,
            url: site.url.to_string(),
            kind,
            method,
            headers: vec![(header.0.into(), header.1.into())],
            content_type: None,
            referrer: None,
            credentials: true,
            discreet: false,
            cookie: None,
            from: None,
            posted: None,
        };
        send(&mut input, &message, &[]).unwrap();
        let (answer, _) = receive(&mut out).unwrap();
        matches!(
            answer,
            Message::Fetched {
                id: 1,
                response: Some(_)
            }
        )
    };
    assert!(ask(Kind::Connect, Method::Delete, ("X-A", "1")));
    assert!(!ask(Kind::Document, Method::Delete, ("X-A", "1")));
    assert!(!ask(Kind::Image, Method::Post, ("X-A", "1")));
    for header in [
        ("Host", "b"),
        ("Cookie", "a=b"),
        ("Origin", "x"),
        ("X-A", "1\r\nb: 2"),
    ] {
        assert!(!ask(Kind::Connect, Method::Get, header), "{header:?}");
    }
    assert_eq!(site.seen("").len(), 1);
    drop(input);
    child.wait().unwrap();
}

#[test]
fn a_recovered_snapshot_cannot_supply_a_paint_sample() {
    let source = broker::Source {
        url: lodestone::Url::parse("file:///document.html").unwrap(),
        local: Some(b"<p>text</p>".to_vec()),
        foreign: false,
        within: None,
        referrer: None,
        post: None,
    };
    let mut settings = history_settings(false);
    settings.window = false;
    let mut page = broker::Session::new(source, settings).unwrap();
    page.frame().unwrap();
    assert_eq!(page.document_status(), None);
    assert!(page.contentful_paint().unwrap());
    let first = page.renderer_id().unwrap();
    stop_test_renderer(first as i32, std::process::id());
    page.frame().unwrap();
    assert_ne!(page.renderer_id(), Some(first));
    assert!(page.contentful_paint().is_err());
}

/// One page for the tests of other origins: `localhost` is another site than 127.0.0.1.
static STRANGER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

#[test]
fn a_page_takes_subresources_from_other_origins_without_cookies_or_unchecked_reads() {
    let stranger = Accounts::new("localhost", |request, _| {
        let answer = |headers: &str, kind: &str, body: &str| {
            page(headers, body).replacen("text/html", kind, 1)
        };
        match request {
            "GET /style.css" => answer(
                "Set-Cookie: tracked=1\r\n",
                "text/css",
                "body{background:rgb(0,0,255)}",
            ),
            "GET /hop.js" => "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: /script.js\r\n\
                 Content-Length: 0\r\n\r\n"
                .into(),
            "GET /script.js" => answer("", "text/javascript", "window.got='script'"),
            "GET /image.svg" => answer(
                "",
                "image/svg+xml",
                "<svg xmlns='http://www.w3.org/2000/svg' width='7' height='7'/>",
            ),
            "GET /private" => answer(
                &format!(
                    "Access-Control-Allow-Origin: {}\r\nAccess-Control-Allow-Credentials: true\r\n",
                    PAGE.get().unwrap()
                ),
                "text/plain",
                "private",
            ),
            "GET /open" | "GET /open?away" => {
                answer("Access-Control-Allow-Origin: *\r\n", "text/plain", "open")
            }
            _ => answer("", "text/plain", "closed"),
        }
    });
    STRANGER.set(stranger.url.to_string()).unwrap();
    let site = Accounts::new("127.0.0.1", |request, _| {
        let b = STRANGER.get().unwrap();
        match request {
            "GET /" => page(
                "",
                &format!(
                    "<link rel=stylesheet href='{b}style.css'><script src='{b}hop.js'></script>
                     <img src='{b}image.svg'><style>@font-face{{font-family:f;src:url({b}f.woff2)}}
                     </style><p style='font-family:f'>text</p><script>
                     const ask=(u,o)=>fetch(u,o).then(r=>r.text()).catch(e=>e.name);
                     onload=async()=>{{
                       const seen=[got,document.images[0].naturalWidth,await ask('{b}private',{{credentials:'include'}}),
                         await ask('{b}closed'),await ask('{b}post',{{method:'POST',body:'x'}}),
                         await ask('{b}open',{{headers:{{'X-Token':'k'}}}}),
                         await ask('/away')];
                       document.title=seen.join('|')}}</script>"
                ),
            ),
            "GET /away" => format!(
                "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: {b}open?away\r\n\
                 Content-Length: 0\r\n\r\n"
            ),
            _ => page("", ""),
        }
    });
    let origin = site.url.origin().ascii_serialization();
    PAGE.set(origin.clone()).unwrap();
    let jar = lode_net::CookieJar::new();
    jar.store_response(&stranger.url, &["id=1", "open=2; SameSite=Lax"]);
    let source = broker::Source::remote(site.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    until(
        &mut s,
        "script|7|private|TypeError|TypeError|TypeError|open",
    );
    assert_eq!(pixel(&s.frame().unwrap(), 100, 70), [0, 0, 255, 255]);
    let mut seen = stranger.seen("");
    seen.sort();
    assert_eq!(
        seen,
        [
            format!("GET /closed | - | {origin} | - | - | "),
            // A font is a CORS request, but the server is not asked for its leave first.
            format!("GET /f.woff2 | - | {origin} | - | - | "),
            "GET /hop.js | - | - | - | - | ".into(),
            "GET /image.svg | - | - | - | - | ".into(),
            format!("GET /open?away | - | {origin} | - | - | "),
            format!("GET /private | - | {origin} | - | - | "),
            "GET /script.js | - | - | - | - | ".into(),
            "GET /style.css | - | - | - | - | ".into(),
            format!("OPTIONS /open | - | {origin} | - | - | "),
            format!("OPTIONS /post | - | {origin} | - | - | "),
        ],
        "no cookie, and nothing but the question of what the server has not allowed"
    );
    assert_eq!(jar.len(), 2, "nothing is stored either");
}

#[test]
fn a_public_page_cannot_reach_this_machine_through_another_name() {
    use lode_ipc::{Kind, Message, Sender, receive, send};
    let sink = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = sink.local_addr().unwrap().port();
    let ask_as = |sender: Sender, root: &str, urls: &[String]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
            .args(["--foreign-service", "--allow-network", root])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = child.stdout.take().unwrap();
        let mut input = child.stdin.take().unwrap();
        let answers: Vec<bool> = (urls.iter().enumerate())
            .map(|(id, url)| {
                let id = id as u32;
                let message = Message::Foreign {
                    id,
                    url: url.clone(),
                    kind: Kind::Image,
                    method: lode_ipc::Method::Get,
                    headers: vec![],
                    content_type: None,
                    credentials: false,
                    cookie: None,
                    sender,
                    referrer: None,
                };
                send(&mut input, &message, &[]).unwrap();
                match receive(&mut out).unwrap().0 {
                    Message::Fetched { id: got, response } if got == id => response.is_some(),
                    other => panic!("{other:?}"),
                }
            })
            .collect();
        drop(input);
        assert!(!child.wait().unwrap().success());
        answers
    };
    let ask = |root: &str, urls: &[String]| ask_as(Sender::Unnamed, root, urls);
    let here = [
        format!("http://127.0.0.1:{port}/"),
        format!("http://localhost:{port}/"),
        format!("http://[::ffff:127.0.0.1]:{port}/"),
        format!("http://0.0.0.0:{port}/"),
    ];
    assert_eq!(ask("http://a.example", &here), [false; 4]);
    assert_eq!(ask("http://192.168.7.7", &here), [false; 4]);
    sink.set_nonblocking(true).unwrap();
    assert_eq!(
        sink.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    // The page's own origin has a service of its own. This one asks there for a sandboxed document,
    // which is a stranger to it: never in the name of the page, and by the same rule for addresses.
    let site = Accounts::new("127.0.0.1", |_, _| page("", "ok"));
    let own = site.url.origin().ascii_serialization();
    let urls = [site.url.to_string()];
    assert_eq!(ask_as(Sender::Own, &own, &urls), [false]);
    assert!(site.seen("").is_empty());
    assert_eq!(ask(&own, &urls), [true]);
    assert_eq!(site.seen(""), ["GET / | - | - | - | - | "]);
    assert_eq!(ask("http://127.0.0.1:8", &[site.url.to_string()]), [true]);
}

#[test]
fn a_silent_host_does_not_hold_up_the_page() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", silent.local_addr().unwrap());
    let mut s = remote(fixture(format!(
        "<title>0</title><img src='{url}a.png'><script>
         setInterval(()=>document.title=+document.title+1,1)</script>"
    )));
    let start = std::time::Instant::now();
    while s.title.parse::<u32>().unwrap() < 5 {
        s.step(lode_ipc::Message::Tick).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5), "{}", s.title);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(s.pending, "the image is still awaited");
}

#[test]
fn a_link_redirected_to_another_site_gets_a_new_renderer_and_no_strict_cookies() {
    static TARGET: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let there = Accounts::new("localhost", |request, _| match request {
        "GET /loop" => redirect_to(&format!("{}loop", TARGET.get().unwrap())),
        _ => page("", "<title>there</title>"),
    });
    static BACK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BACK.set(there.url.to_string()).unwrap();
    let here = Accounts::new("127.0.0.1", |request, _| {
        let there = BACK.get().unwrap();
        match request {
            "GET /go" => redirect_to(&format!("{there}in?code=1#part")),
            "GET /loop" => redirect_to(&format!("{there}loop")),
            _ => page(
                "",
                "<title>here</title><body style='margin:0'>
                 <a style='display:block;width:120px;height:80px' href=/go>go</a>",
            ),
        }
    });
    TARGET.set(here.url.to_string()).unwrap();
    let jar = lode_net::CookieJar::new();
    jar.store_response(&there.url, &["strict=1; SameSite=Strict", "lax=1"]);
    let source = broker::Source::remote(here.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    let renderer = s.renderer_id();
    click(&mut s, 20., 20.);
    until(&mut s, "there");
    assert_eq!(s.address(), format!("{}in?code=1#part", there.url));
    assert_ne!(s.renderer_id(), renderer);
    assert_eq!(
        there.seen("GET /in"),
        ["GET /in?code=1 | lax=1 | - | - | - | "]
    );
    s.traverse(false).unwrap();
    assert_eq!((s.address(), s.title.as_str()), (here.url.as_str(), "here"));

    let error = s.navigate(here.url.join("/loop").unwrap()).unwrap_err();
    assert_eq!(error.to_string(), "too many redirects");
    assert_eq!(
        here.seen("GET /loop").len() + there.seen("GET /loop").len(),
        21
    );
}
fn redirect_to(url: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: {url}\r\nContent-Length: 0\r\n\r\n"
    )
}

#[test]
fn a_public_redirect_cannot_open_a_page_on_this_machine() {
    let sink = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", sink.local_addr().unwrap());
    let mut source = broker::Source::remote(url.parse().unwrap(), true).unwrap();
    source.within = Some(lode_net::AddressSpace::Public);
    let s = broker::Session::new(source, history_settings(true)).unwrap();
    assert_eq!(s.title, "Page failed to load");
    sink.set_nonblocking(true).unwrap();
    assert_eq!(
        sink.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

/// A server of another origin that lets some requests come, by their path.
fn careful_server(origin: &'static std::sync::OnceLock<String>) -> Accounts {
    static ORIGIN: std::sync::OnceLock<&std::sync::OnceLock<String>> = std::sync::OnceLock::new();
    ORIGIN.set(origin).unwrap();
    Accounts::new("localhost", |request, _| {
        let own = ORIGIN.get().unwrap().get().unwrap();
        let (method, path) = request.split_once(' ').unwrap();
        let allow = |origin: &str, rest: &str| {
            page(
                &format!("Access-Control-Allow-Origin: {origin}\r\n{rest}"),
                "ok",
            )
        };
        let all = "Access-Control-Allow-Methods: *\r\nAccess-Control-Allow-Headers: *\r\n";
        match (method, path) {
            ("OPTIONS", "/cart") => allow(
                own,
                "Access-Control-Allow-Methods: PUT\r\n\
                 Access-Control-Allow-Headers: X-Token, content-type\r\n\
                 Set-Cookie: tracked=1\r\n",
            ),
            (_, "/cart") => allow(own, "Set-Cookie: tracked=2\r\n"),
            ("OPTIONS", "/hop") => allow("*", all),
            (_, "/hop") => "HTTP/1.1 307 Temporary Redirect\r\nConnection: close\r\n\
                 Access-Control-Allow-Origin: *\r\nLocation: /silent\r\nContent-Length: 0\r\n\r\n"
                .into(),
            (_, "/any") => allow("*", all),
            ("OPTIONS", "/signed") => allow(own, "Access-Control-Allow-Headers: Authorization\r\n"),
            (_, "/signed") => allow(own, ""),
            (_, "/names") => allow("*", ""),
            (_, "/other") => allow("https://c.example", all),
            (_, "/error") => allow("*", all).replacen("200 OK", "404 Not Found", 1),
            _ => page("", "ok"),
        }
    })
}

#[test]
fn a_server_of_another_origin_gets_a_body_or_own_headers_only_after_it_agrees() {
    static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let shop = careful_server(&PAGE);
    let site = fixture(format!(
        "<script>const ask=(path,o)=>fetch('{}'+path,o).then(r=>r.text(),e=>'-');
         const json={{'Content-Type':'application/json','X-Token':'k'}};
         onload=async()=>{{const seen=[
           await ask('cart',{{method:'POST',body:'{{}}',headers:json}}),
           await ask('cart',{{method:'PUT',body:'2',headers:json}}),
           await ask('cart',{{method:'DELETE'}}),
           await ask('cart',{{headers:{{'X-Token':'k'}}}}),
           await ask('any',{{method:'DELETE'}}),
           await ask('any',{{method:'DELETE',credentials:'include'}}),
           await ask('names',{{method:'POST',body:'a'}}),
           await ask('names',{{method:'POST',body:'b',headers:json}}),
           await ask('other',{{method:'POST',body:'c'}}),
           await ask('error',{{method:'POST',body:'d'}}),
           await ask('silent',{{method:'POST',body:'e'}}),
           await ask('silent',{{method:'POST',body:'f',mode:'no-cors'}}),
           await ask('hop',{{method:'POST',body:'g'}}),
           await ask('signed',{{headers:{{Authorization:'Bearer k'}}}}),
           await ask('any',{{headers:{{Authorization:'Bearer k'}}}})];
         document.title=seen.join(' ')}}</script>",
        shop.url
    ));
    let origin = site.origin().ascii_serialization();
    PAGE.set(origin.clone()).unwrap();
    let jar = lode_net::CookieJar::new();
    jar.store_response(&shop.url, &["id=1"]);
    let source = broker::Source::remote(site, true).unwrap();
    let mut s = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    until(&mut s, "ok ok - ok ok - ok - - - - - - ok -");
    let from = |line: &str| line.replace('@', &origin);
    assert_eq!(
        shop.seen(""),
        [
            from("OPTIONS /cart | - | @ | - | - | "),
            from("POST /cart | - | @ | application/json | k | {}"),
            from("OPTIONS /cart | - | @ | - | - | "),
            from("PUT /cart | - | @ | application/json | k | 2"),
            from("OPTIONS /cart | - | @ | - | - | "),
            from("OPTIONS /cart | - | @ | - | - | "),
            from("GET /cart | - | @ | - | k | "),
            from("OPTIONS /any | - | @ | - | - | "),
            from("DELETE /any | - | @ | - | - | "),
            from("OPTIONS /any | - | @ | - | - | "),
            // A simple POST has to be allowed too.
            from("OPTIONS /names | - | @ | - | - | "),
            from("POST /names | - | @ | text/plain;charset=UTF-8 | - | a"),
            from("OPTIONS /names | - | @ | - | - | "),
            from("OPTIONS /other | - | @ | - | - | "),
            from("OPTIONS /error | - | @ | - | - | "),
            from("OPTIONS /silent | - | @ | - | - | "),
            // So does one in `no-cors` mode, which the web would send without a word.
            from("OPTIONS /silent | - | @ | - | - | "),
            // The place that a redirect leads to is asked as well.
            from("OPTIONS /hop | - | @ | - | - | "),
            from("POST /hop | - | @ | text/plain;charset=UTF-8 | - | g"),
            from("OPTIONS /silent | - | @ | - | - | "),
            from("OPTIONS /signed | - | @ | - | - | "),
            from("GET /signed | - | @ | - | Bearer k | "),
            // `*` does not stand for this one.
            from("OPTIONS /any | - | @ | - | - | "),
        ]
    );
    assert_eq!(jar.len(), 1, "no cookie is sent and none is stored");
}

#[test]
fn the_service_asks_the_server_whatever_the_renderer_says() {
    use lode_ipc::{Kind, Message, Method, Sender, receive, send};
    let server = Accounts::new("localhost", |_, _| page("", "ok"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .args(["--foreign-service", "--allow-network", "http://127.0.0.1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut ask = |kind, method, sender, header: &str, body: &[u8]| {
        let message = Message::Foreign {
            id: 1,
            url: server.url.to_string(),
            kind,
            method,
            headers: (!header.is_empty())
                .then(|| (header.into(), "1".into()))
                .into_iter()
                .collect(),
            content_type: None,
            credentials: false,
            cookie: None,
            sender,
            referrer: None,
        };
        send(&mut input, &message, body).unwrap();
        match receive(&mut out).unwrap().0 {
            Message::Fetched { response, .. } => response.is_some(),
            other => panic!("{other:?}"),
        }
    };
    assert!(ask(Kind::Connect, Method::Get, Sender::Own, "", b""));
    assert!(!ask(Kind::Connect, Method::Post, Sender::Own, "", b"x"));
    assert!(!ask(Kind::Connect, Method::Post, Sender::Null, "", b"x"));
    assert!(!ask(
        Kind::Connect,
        Method::Get,
        Sender::Own,
        "x-token",
        b""
    ));
    // Written another way it is still not one of the headers that need no leave.
    assert!(!ask(
        Kind::Connect,
        Method::Get,
        Sender::Own,
        "X-Token",
        b""
    ));
    for sender in [Sender::Unnamed, Sender::Own] {
        assert!(!ask(Kind::Image, Method::Get, sender, "x-token", b""));
    }
    assert!(!ask(Kind::Connect, Method::Post, Sender::Unnamed, "", b"x"));
    assert!(!ask(
        Kind::Connect,
        Method::Post,
        Sender::Own,
        "cookie",
        b"x"
    ));
    let seen: Vec<String> = (server.seen("").iter())
        .map(|l| l.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(seen, ["GET", "OPTIONS", "OPTIONS", "OPTIONS", "OPTIONS"]);
    drop(input);
    child.wait().unwrap();
}

#[test]
fn a_frame_of_another_origin_asks_like_a_page_and_without_cookies() {
    let third = Accounts::new("localhost", |request, _| match request {
        "OPTIONS /PUT" => page("Access-Control-Allow-Origin: *\r\n", ""),
        _ => page(
            "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: x-token\r\n",
            "ok",
        ),
    });
    let frame = fixture(format!(
        "<script>(async()=>{{const ask=(m,headers)=>fetch('{}'+m,{{method:m,headers}})
           .then(r=>r.status,e=>e.name);
         parent.postMessage([await ask('HEAD'),await ask('POST'),await ask('GET',{{'x-token':'k'}}),
           await ask('PUT')].join('|'),'*')}})()</script>",
        third.url
    ));
    let mut s = remote(fixture(format!(
        "{}<script>onmessage=e=>document.title=e.data</script>",
        embed(&frame, "")
    )));
    until(&mut s, "200|200|200|TypeError");
    let seen: Vec<_> = (third.seen("").iter())
        .map(|l| l.split(" | ").next().unwrap().to_owned())
        .collect();
    assert_eq!(
        seen,
        [
            "HEAD /HEAD",
            "OPTIONS /POST",
            "POST /POST",
            "OPTIONS /GET",
            "GET /GET",
            "OPTIONS /PUT"
        ]
    );
}

/// A frame of another site is a stranger, one of the same site is not, unless something between it
/// and the page is.
#[test]
fn a_frame_has_cookies_only_when_all_above_it_are_of_its_site() {
    static SHOP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    static OTHER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let shop = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /near" | "GET /back" | "GET /boxed" => page(
            "Set-Cookie: set=1\r\n",
            "<title>frame</title><script>
             let c = '-'; try { c = document.cookie; localStorage.a = 1; c += localStorage.a }
             catch (e) { c = e.name }
             fetch('/told' + location.pathname + '?' + c, {method: 'POST', body: 'x'})</script>",
        ),
        _ => page("", "ok"),
    });
    SHOP.set(shop.url.to_string()).unwrap();
    let other = Accounts::new("localhost", |_, _| {
        page(
            "",
            &format!("<iframe src='{}back'></iframe>", SHOP.get().unwrap()),
        )
    });
    OTHER.set(other.url.to_string()).unwrap();
    let site = Accounts::new("127.0.0.1", |_, _| {
        let (shop, other) = (SHOP.get().unwrap(), OTHER.get().unwrap());
        page(
            "",
            &format!(
                "<iframe src='{shop}near'></iframe><iframe src='{other}'></iframe>
                 <iframe sandbox=allow-scripts src='{shop}boxed'></iframe>"
            ),
        )
    });
    let jar = lode_net::CookieJar::new();
    jar.store_response(&shop.url, &["id=1; HttpOnly"]);
    let mut settings = cookie_settings(&jar);
    settings.remote = true;
    let source = broker::Source::remote(site.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, settings).unwrap();
    step_until(&mut s, "frames", |_| shop.seen("POST /told").len() == 2);
    let cookie = |start: &str| {
        let seen = shop.seen(start);
        seen[0].split(" | ").nth(1).unwrap().to_owned()
    };
    assert_eq!(cookie("GET /near "), "id=1");
    assert_eq!(cookie("POST /told/near?set=1"), "id=1; set=1");
    assert_eq!(cookie("GET /back "), "-");
    assert_eq!(cookie("POST /told/back?1"), "-");
    step_until(&mut s, "the sandboxed one", |_| {
        !shop.seen("GET /boxed ").is_empty()
    });
    assert_eq!(cookie("GET /boxed "), "-");
    assert_eq!(jar.len(), 2);
}

#[test]
fn a_download_behind_a_redirect_to_another_origin_is_offered_on_the_page_of_the_click() {
    let store = routes(vec![(
        "/file",
        "200 OK\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\
         Content-Disposition: attachment; filename=proof.txt\r\nContent-Length: 5\r\n\r\nhello"
            .into(),
    )]);
    let html = response(
        "<title>shop</title><body style='margin:0'>
         <a style='display:block;width:100px;height:40px' href=/data>File</a>",
    );
    let shop = routes(vec![
        ("/", html.clone()),
        ("/data", redirect(store.join("/file").unwrap().as_str())),
        ("/", html),
    ]);
    let mut settings = history_settings(true);
    settings.downloads = true;
    let mut s = broker::Session::new(
        broker::Source::remote(shop.clone(), true).unwrap(),
        settings,
    )
    .unwrap();
    press(&mut s, 9., 9.);
    let item = s.download.take().expect("an offer");
    assert_eq!(
        (item.name.as_str(), item.body.as_slice()),
        ("proof.txt", &b"hello"[..])
    );
    assert_eq!(item.origin, store.origin().ascii_serialization());
    assert_eq!((s.address(), s.title.as_str()), (shop.as_str(), "shop"));
}

/// A server that answers each request on a thread of its own, after some milliseconds or never.
struct Slow {
    url: lodestone::Url,
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl Slow {
    fn new(answer: impl Fn(&str) -> Option<(u64, String)> + Send + Sync + 'static) -> Self {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let (log, answer) = (seen.clone(), std::sync::Arc::new(answer));
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let (log, answer) = (log.clone(), answer.clone());
                std::thread::spawn(move || {
                    let mut stream = stream.unwrap();
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let (mut first, mut line) = (String::new(), String::new());
                    reader.read_line(&mut first).unwrap();
                    while reader.read_line(&mut line).unwrap() > 2 {
                        line.clear();
                    }
                    let request = first.trim_end_matches(" HTTP/1.1\r\n");
                    log.lock().unwrap().push(request.to_owned());
                    if let Some((wait, answer)) = answer(request) {
                        std::thread::sleep(Duration::from_millis(wait));
                        let _ = stream.write_all(answer.as_bytes());
                    } else {
                        let _ = std::io::Read::read(&mut stream, &mut [0]);
                    }
                });
            }
        });
        let url = url.parse().unwrap();
        Self { url, seen }
    }
    fn open(&self, jar: &lode_net::CookieJar) -> broker::Session {
        let source = broker::Source::remote(self.url.clone(), true).unwrap();
        broker::Session::new(source, cookie_settings(jar)).unwrap()
    }
    fn count(&self, start: &str) -> usize {
        let seen = self.seen.lock().unwrap();
        seen.iter().filter(|r| r.starts_with(start)).count()
    }
}
fn step_until(s: &mut broker::Session, what: &str, done: impl Fn(&broker::Session) -> bool) {
    let start = std::time::Instant::now();
    while !done(s) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what}: {}",
            s.title
        );
        std::thread::sleep(Duration::from_millis(10));
        s.step(lode_ipc::Message::Tick).unwrap();
    }
}
const LINK: &str = "<body style='margin:0'><a style='display:block;height:40px' href=";

#[test]
fn long_polls_of_pages_that_are_gone_hold_up_no_other() {
    let site = Slow::new(|request| match request {
        "GET /" | "GET /2" | "GET /3" => {
            let n = request[5..].parse().unwrap_or(1);
            let html = format!(
                "<title>{n}</title>{LINK}/{}>Next</a><script>
                 for (let n = 0; n < 4; n++) fetch('/poll')</script>",
                n + 1
            );
            Some((0, page("", &html)))
        }
        "GET /4" => Some((0, page("", "<script src=/s.js></script>"))),
        "GET /s.js" => {
            let script = page("", "document.title='done'");
            Some((0, script.replacen("text/html", "text/javascript", 1)))
        }
        _ => None,
    });
    let mut s = site.open(&Default::default());
    for n in 1..=3 {
        step_until(&mut s, "polls", |_| site.count("GET /poll") == 4 * n);
        let start = std::time::Instant::now();
        press(&mut s, 9., 9.);
        assert!(start.elapsed() < Duration::from_secs(3), "page {n}");
    }
    until(&mut s, "done");
}

#[test]
fn aborted_requests_leave_their_places_and_a_late_cookie_still_counts() {
    let site = Slow::new(|request| match request {
        "GET /" => {
            let html = format!(
                "<title>0</title>{LINK}/next>Next</a><script>
                 const ask = (url, method) => {{
                     const c = new AbortController();
                     fetch(url, {{method, signal: c.signal}}).catch(() => {{}});
                     setTimeout(() => c.abort(), 60);
                 }};
                 let n = 0;
                 ask('/login', 'POST');
                 const timer = setInterval(() => {{
                     if (++n > 36) return clearInterval(timer);
                     ask('/search', 'GET');
                 }}, 40)</script>"
            );
            Some((0, page("", &html)))
        }
        "POST /login" => Some((300, page("Set-Cookie: sid=1; HttpOnly\r\n", "in"))),
        "GET /next" => Some((0, page("", "<title>next</title>"))),
        _ => None,
    });
    let jar = lode_net::CookieJar::new();
    let mut s = site.open(&jar);
    // More than one renderer may have outstanding, were they not cancelled.
    step_until(&mut s, "searches", |_| site.count("GET /search") >= 34);
    assert_eq!((site.count("POST /login"), jar.len()), (1, 1));
    press(&mut s, 9., 9.);
    until(&mut s, "next");
}

#[test]
fn a_logout_sent_while_leaving_for_another_site_ends_and_deletes_its_cookie() {
    let other = Slow::new(|_| Some((0, page("", "<title>other</title>"))));
    let link = other.url.to_string();
    let site = Slow::new(move |request| match request {
        "GET /" => {
            let html = format!(
                "<title>0</title>{LINK}'{link}'
                 onclick=\"fetch('/logout',{{method:'POST',keepalive:true}})\">Out</a><script>
                 for (let n = 0; n < 3; n++) fetch('/poll')</script>"
            );
            Some((0, page("Set-Cookie: sid=1; HttpOnly\r\n", &html)))
        }
        "POST /logout" => Some((200, page("Set-Cookie: sid=; Max-Age=0\r\n", "bye"))),
        _ => None,
    });
    let jar = lode_net::CookieJar::new();
    let mut s = site.open(&jar);
    step_until(&mut s, "polls", |_| site.count("GET /poll") == 3);
    assert_eq!(jar.len(), 1);
    click(&mut s, 9., 9.);
    until(&mut s, "other");
    step_until(&mut s, "logout", |_| jar.is_empty());
    assert_eq!(site.count("POST /logout"), 1);
}

#[test]
fn a_page_fetches_its_own_files_in_parallel_and_can_leave_while_they_wait() {
    use std::sync::{Arc, Condvar, Mutex};
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    let seen = Arc::new((Mutex::new(Vec::<String>::new()), Condvar::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut line) = (String::new(), String::new());
                reader.read_line(&mut first).unwrap();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
                let count =
                    |seen: &[String], start| seen.iter().filter(|p| p.starts_with(start)).count();
                let mut seen = log.0.lock().unwrap();
                seen.push(path.clone());
                log.1.notify_all();
                let body = match path.as_str() {
                    "/" => {
                        "<title>0</title><body style='margin:0'>
                         <a style='display:block;height:40px' href=/next>Next</a>
                         <img src=/pair1><img src=/pair2><script>
                         for (const i of document.images) i.onload = () => {
                             if (++document.title == 2)
                                 for (let n = 0; n < 4; n++) fetch('/poll' + n);
                         }</script>"
                    }
                    "/next" => "<img src=/last onload='document.title=\"next\"'>",
                    "/last" => "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>",
                    path if path.starts_with("/pair") => {
                        // Neither is answered before both are asked for.
                        let alone = |seen: &mut Vec<String>| count(seen, "/pair") < 2;
                        let wait = Duration::from_secs(5);
                        let (_seen, late) = log.1.wait_timeout_while(seen, wait, alone).unwrap();
                        if late.timed_out() {
                            return;
                        }
                        "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>"
                    }
                    _ => {
                        drop(seen);
                        // A long poll: no answer while the page is there.
                        let _ = std::io::Read::read(&mut stream, &mut [0]);
                        return;
                    }
                };
                let answer = page("", body);
                let kind = if body.starts_with("<svg") {
                    "image/svg+xml"
                } else {
                    "text/html"
                };
                let _ = stream.write_all(answer.replacen("text/html", kind, 1).as_bytes());
            });
        }
    });
    let mut s = broker::Session::new(
        broker::Source::remote(url.parse().unwrap(), true).unwrap(),
        history_settings(true),
    )
    .unwrap();
    until(&mut s, "2");
    let renderer = s.renderer_id();
    // A long poll holds every network thread of the engine.
    for _ in 0..200 {
        if seen
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.starts_with("/poll"))
            .count()
            == 4
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        s.step(lode_ipc::Message::Tick).unwrap();
    }
    assert_eq!(seen.0.lock().unwrap().len(), 7);
    let start = std::time::Instant::now();
    press(&mut s, 9., 9.);
    until(&mut s, "next");
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(s.renderer_id(), renderer);
}

/// Serves pages, and WebSockets that send every message back except at `/page`.
struct Live {
    url: lodestone::Url,
    /// The heads of all requests, and `END` for each WebSocket that ended.
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl Live {
    fn new(answer: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let (log, answer) = (seen.clone(), std::sync::Arc::new(answer));
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let (log, answer) = (log.clone(), answer.clone());
                std::thread::spawn(move || {
                    let mut stream = stream.unwrap();
                    let mut head = String::new();
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    while !head.ends_with("\r\n\r\n") {
                        if reader.read_line(&mut head).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    log.lock().unwrap().push(head.clone());
                    let key = head.split("Sec-WebSocket-Key: ").nth(1);
                    let Some(key) = key.filter(|_| !head.starts_with("GET /page")) else {
                        let first = head.split(" HTTP/").next().unwrap();
                        let _ = stream.write_all(answer(first).as_bytes());
                        return;
                    };
                    let key = key.split("\r\n").next().unwrap();
                    let _ = Self::echo(key, &mut reader, &mut stream);
                    log.lock().unwrap().push("END".into());
                });
            }
        });
        Self {
            url: url.parse().unwrap(),
            seen,
        }
    }
    fn echo(
        key: &str,
        input: &mut impl std::io::Read,
        out: &mut impl Write,
    ) -> std::io::Result<()> {
        use base64::Engine as _;
        let digest = ring::digest::digest(
            &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        );
        let accept = base64::prelude::BASE64_STANDARD.encode(digest);
        write!(
            out,
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\nSet-Cookie: live=1; HttpOnly\r\n\r\n"
        )?;
        loop {
            let mut head = [0; 2];
            input.read_exact(&mut head)?;
            let len = match head[1] & 127 {
                126 => {
                    let mut n = [0; 2];
                    input.read_exact(&mut n)?;
                    usize::from(u16::from_be_bytes(n))
                }
                127 => {
                    let mut n = [0; 8];
                    input.read_exact(&mut n)?;
                    u64::from_be_bytes(n) as usize
                }
                n => usize::from(n),
            };
            let mut mask = [0; 4];
            input.read_exact(&mut mask)?;
            let mut body = vec![0; len];
            input.read_exact(&mut body)?;
            for (i, b) in body.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
            match len {
                0..126 => out.write_all(&[head[0], len as u8])?,
                _ => {
                    out.write_all(&[head[0], 127])?;
                    out.write_all(&(len as u64).to_be_bytes())?;
                }
            }
            out.write_all(&body)?;
            if head[0] & 15 == 8 {
                return Ok(());
            }
        }
    }
    fn heads(&self, start: &str) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        (seen.iter().filter(|h| h.starts_with(start)).cloned()).collect()
    }
    fn open(&self, jar: &lode_net::CookieJar) -> broker::Session {
        let source = broker::Source::remote(self.url.clone(), true).unwrap();
        broker::Session::new(source, cookie_settings(jar)).unwrap()
    }
    fn socket(&self, path: &str) -> String {
        format!("{}{path}", self.url).replacen("http", "ws", 1)
    }
}

#[test]
fn web_sockets_reach_both_origins_and_only_the_pages_own_gets_and_sets_cookies() {
    // `localhost` is another site than 127.0.0.1.
    let other = Live::new(|_| page("", ""));
    let far = other.socket("far").replacen("127.0.0.1", "localhost", 1);
    let site = Live::new(move |_| {
        let html = format!(
            "<title>0</title><script>
             const far = new WebSocket('{far}'), near = new WebSocket('/near');
             near.binaryType = 'arraybuffer';
             const big = 'å'.repeat(1024).repeat(1024), lines = [];
             near.onopen = () => {{ near.send(big); near.send(new Uint8Array([1, 2])); }};
             near.onmessage = e => {{
                 if (typeof e.data === 'string') return lines.push(e.data === big);
                 lines.push(new Uint8Array(e.data).join(), near.bufferedAmount, document.cookie);
                 near.close(4000, 'bye');
             }};
             near.onclose = e => {{
                 lines.push(e.code, e.reason, e.wasClean);
                 far.readyState === 1 ? far.send('x') : far.onopen = () => far.send('x');
             }};
             far.onmessage = e => {{
                 lines.push(e.data, new URL(e.origin).protocol);
                 document.title = lines.join('|');
             }};
             </script>"
        );
        page("Set-Cookie: sid=1; HttpOnly\r\n", &html)
    });
    let jar = lode_net::CookieJar::new();
    let mut s = site.open(&jar);
    step_until(&mut s, "messages", |s| {
        s.title != "0" && !s.title.is_empty()
    });
    assert_eq!(s.title, "true|1,2|0||4000|bye|true|x|ws:");
    let origin = format!(
        "\r\nOrigin: {}\r\n",
        site.url.origin().ascii_serialization()
    );
    let (near, far) = (site.heads("GET /near"), other.heads("GET /far"));
    assert!(near.len() == 1 && near[0].contains(&origin));
    assert!(near[0].contains("\r\nCookie: sid=1\r\n"), "{near:?}");
    assert!(far.len() == 1 && far[0].contains(&origin));
    assert!(!far[0].contains("\r\nCookie:"), "{far:?}");
    assert_eq!(jar.len(), 2);
    let own = jar
        .cookie_header(&site.url, lode_net::SiteContext::SameSite)
        .unwrap();
    assert!(own.contains("live=1") && own.contains("sid=1"), "{own}");
}

/// Two ports of one host are one site and share its cookies.
#[test]
fn other_origins_of_the_pages_site_get_cookies_when_the_page_asks_for_them() {
    static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let shop = Accounts::new("127.0.0.1", |request, _| {
        let own = PAGE.get().unwrap();
        let allow = format!(
            "Access-Control-Allow-Origin: {own}\r\nAccess-Control-Allow-Credentials: true\r\n"
        );
        match request {
            "GET /in" => page(&format!("{allow}Set-Cookie: seen=1\r\n"), "in"),
            "OPTIONS /out" => page(&allow, ""),
            "POST /out" => page(&format!("{allow}Set-Cookie: out=1; HttpOnly\r\n"), "out"),
            "GET /hop" => format!(
                "HTTP/1.1 302 Found\r\nConnection: close\r\n{allow}Location: /in\r\n\
                 Content-Length: 0\r\n\r\n"
            ),
            "GET /any" => page("Access-Control-Allow-Origin: *\r\n", "secret"),
            "GET /none" => page("Set-Cookie: none=1\r\n", "secret"),
            _ => page("", "ok"),
        }
    });
    let live = Live::new(|_| page("", ""));
    let site = fixture(format!(
        "<img src='{0}image'><script>const ask=(path,o)=>fetch('{0}'+path,o).then(r=>r.text(),e=>'-');
         const include={{credentials:'include'}};
         onload=async()=>{{const seen=[
           await ask('in',include), document.cookie.includes('seen=1'),
           await ask('out',{{method:'POST',body:'a',...include}}), document.cookie.includes('out=1'),
           await ask('hop',include),
           await ask('any',include), await ask('any'),
           await ask('none',include)];
         const s=new WebSocket('{1}');
         s.onopen=()=>document.title=seen.join(' ')}}</script>",
        shop.url,
        live.socket("live")
    ));
    let origin = site.origin().ascii_serialization();
    PAGE.set(origin.clone()).unwrap();
    let jar = lode_net::CookieJar::new();
    jar.store_response(&shop.url, &["id=1; HttpOnly; SameSite=Strict"]);
    let source = broker::Source::remote(site, true).unwrap();
    let mut s = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    until(&mut s, "in true out false in - secret -");
    let line = |line: &str| line.replace('@', &origin);
    assert_eq!(
        shop.seen(""),
        [
            // Only what a script asks for with cookies has them.
            line("GET /image | - | - | - | - | "),
            line("GET /in | id=1 | @ | - | - | "),
            line("OPTIONS /out | - | @ | - | - | "),
            line("POST /out | id=1; seen=1 | @ | text/plain;charset=UTF-8 | - | a"),
            line("GET /hop | id=1; seen=1; out=1 | @ | - | - | "),
            line("GET /in | id=1; seen=1; out=1 | @ | - | - | "),
            line("GET /any | id=1; seen=1; out=1 | @ | - | - | "),
            line("GET /any | - | @ | - | - | "),
            line("GET /none | id=1; seen=1; out=1 | @ | - | - | "),
        ]
    );
    let head = &live.heads("GET /live")[0];
    assert!(head.contains(&line("\r\nOrigin: @\r\n")));
    assert!(
        head.contains("\r\nCookie: id=1; seen=1; out=1; none=1\r\n"),
        "{head}"
    );
}

/// A renderer in an attacker's hands says that the server allows what it does not.
#[test]
fn the_service_with_cookies_gives_no_answer_that_the_server_does_not_allow() {
    use lode_ipc::{Kind, Message, Method, Sender, receive, send};
    let shop = Accounts::new("127.0.0.1", |_, _| {
        page("Set-Cookie: a=1\r\nX-Secret: b\r\n", "secret")
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_lode-shell"))
        .args(["--kin-service", "--allow-network", "http://127.0.0.1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = child.stdout.take().unwrap();
    let mut input = child.stdin.take().unwrap();
    let elsewhere = shop.url.to_string().replacen("127.0.0.1", "localhost", 1);
    let mut ask = |url: &str, kind, credentials, sender| {
        let message = Message::Foreign {
            id: 1,
            url: url.into(),
            kind,
            method: Method::Get,
            headers: vec![],
            content_type: None,
            credentials,
            cookie: Some("id=1".into()),
            sender,
            referrer: None,
        };
        send(&mut input, &message, &[]).unwrap();
        match receive(&mut out).unwrap() {
            (Message::Fetched { id: 1, response }, body) => (response, body),
            other => panic!("{other:?}"),
        }
    };
    let (url, own) = (shop.url.as_str(), Sender::Own);
    let (response, body) = ask(url, Kind::Connect, true, own);
    let cookies = vec![("set-cookie".to_owned(), "a=1".to_owned())];
    assert_eq!((response, body), (Some((200, cookies)), vec![]));
    let refused = (None, vec![]);
    assert_eq!(ask(url, Kind::Connect, false, own), refused);
    assert_eq!(ask(url, Kind::Connect, true, Sender::Null), refused);
    assert_eq!(ask(url, Kind::Connect, true, Sender::Unnamed), refused);
    assert_eq!(ask(url, Kind::Image, true, own), refused);
    assert_eq!(ask(&elsewhere, Kind::Connect, true, own), refused);
    assert_eq!(shop.seen("").len(), 1);
    drop(input);
    assert!(!child.wait().unwrap().success());
}

#[test]
fn a_web_socket_ends_with_its_page() {
    let site = Live::new(|request| match request {
        "GET /" => page(
            "",
            &format!(
                "<title>0</title>{LINK}/next>Next</a><script>
                 const s = new WebSocket('/live');
                 s.onopen = () => document.title = 'open'</script>"
            ),
        ),
        _ => page("", "<title>next</title>"),
    });
    let mut s = site.open(&Default::default());
    until(&mut s, "open");
    assert!(site.heads("END").is_empty());
    press(&mut s, 9., 9.);
    until(&mut s, "next");
    step_until(&mut s, "end", |_| site.heads("END").len() == 1);
}

#[test]
fn a_frame_of_another_origin_opens_a_web_socket_without_cookies() {
    let child = Live::new(|_| {
        page(
            "",
            "<script>const s = new WebSocket('/live');
             s.onopen = s.onclose = e =>
                 parent.postMessage(e.type + ' ' + e.code + ' ' + e.wasClean, '*')</script>",
        )
    });
    let jar = lode_net::CookieJar::new();
    jar.store_response(&child.url, &["id=1"]);
    let mut settings = cookie_settings(&jar);
    settings.remote = true;
    let mut owner = fixture(format!(
        "{}<script>addEventListener('message', e => document.title = e.data)</script>",
        embed(&child.url, "")
    ));
    // Another site than 127.0.0.1.
    owner.set_host(Some("localhost")).unwrap();
    let source = broker::Source::remote(owner, true).unwrap();
    let mut s = broker::Session::new(source, settings).unwrap();
    until(&mut s, "open undefined undefined");
    let heads = child.heads("GET /live");
    assert!(
        heads.len() == 1 && !heads[0].contains("\r\nCookie:"),
        "{heads:?}"
    );
}

#[test]
fn a_web_socket_that_is_cut_or_refused_tells_the_page() {
    let site = Live::new(|_| {
        page(
            "",
            "<title>0</title><script>
             const lines = [];
             const open = url => new Promise(done => {
                 const s = new WebSocket(url);
                 for (const t of ['open', 'error', 'close'])
                     s.addEventListener(t, e => lines.push(t));
                 s.onclose = e => { lines.push(e.code); done() };
             });
             (async () => {
                 // A blocked port, and a server that answers with a page.
                 await open('ws://127.0.0.1:1/');
                 await open('/page');
                 document.title = lines.join();
             })()</script>",
        )
    });
    let mut s = site.open(&Default::default());
    until(&mut s, "error,close,1006,error,close,1006");
}

#[test]
fn a_page_gives_its_address_to_its_own_server_and_only_its_origin_to_others() {
    static OTHER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let other = Accounts::new("localhost", |_, _| page("", ""));
    OTHER.set(other.url.to_string()).unwrap();
    let site = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /shop?q=1" => page(
            "",
            &format!(
                "<link rel=stylesheet href=/own.css><img src=/own.png>
                 <img src=/quiet.png referrerpolicy=no-referrer><img src={0}away.png>
                 <img src={0}quiet.png referrerpolicy=no-referrer>
                 <img src={0}all.png referrerpolicy=unsafe-url>
                 <script>onload=async()=>{{await fetch('/own.json');
                 await fetch('/quiet.json',{{referrerPolicy:'no-referrer'}});
                 await fetch('{0}api').catch(()=>{{}});
                 document.title='done'}}</script>",
                OTHER.get().unwrap()
            ),
        ),
        _ => page("", ""),
    });
    let shop = site.url.join("/shop?q=1#top").unwrap();
    let source = broker::Source::remote(shop, true).unwrap();
    let mut s = broker::Session::new(source, history_settings(true)).unwrap();
    until(&mut s, "done");
    let sorted = |a: &Accounts| {
        let mut all = a.referrers.lock().unwrap().clone();
        all.sort();
        all
    };
    let from = format!("{}shop?q=1", site.url);
    assert_eq!(
        sorted(&site),
        [
            format!("GET /own.css | {from}"),
            format!("GET /own.json | {from}"),
            format!("GET /own.png | {from}"),
            "GET /quiet.json | -".into(),
            "GET /quiet.png | -".into(),
            "GET /shop?q=1 | -".into(),
        ]
    );
    let origin = &site.url;
    assert_eq!(
        sorted(&other),
        [
            format!("GET /all.png | {origin}"),
            format!("GET /api | {origin}"),
            format!("GET /away.png | {origin}"),
            "GET /quiet.png | -".into(),
        ]
    );
}

/// A clicked link names the page to its own server and its origin to another, also when that one is
/// reached by a redirect. `document.referrer` says the same.
#[test]
fn a_link_to_another_origin_names_the_page_it_was_on() {
    static OTHER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    const SAY: &str = "<script>document.title='from '+document.referrer</script>";
    let other = Accounts::new("localhost", |request, _| match request {
        "GET /hop" => redirect_to("/end"),
        _ => page("", SAY),
    });
    OTHER.set(other.url.to_string()).unwrap();
    let site = Accounts::new("127.0.0.1", |request, _| {
        let link = |href: &str, more: &str| {
            page(
                "",
                &format!(
                    "<title>links</title><body style='margin:0'><a href='{href}' {more}
                     style='display:block;height:80px'>go</a>"
                ),
            )
        };
        let other = OTHER.get().unwrap();
        match request {
            "GET /own?a=1" => link("/next", ""),
            "GET /away?a=1" => link(&format!("{other}x"), ""),
            "GET /quiet?a=1" => link(&format!("{other}quiet"), "rel=noreferrer"),
            "GET /through?a=1" => link("/out", ""),
            "GET /hushed?a=1" => link("/out-hushed", ""),
            "GET /private?a=1" => link("/out-private", "referrerpolicy=same-origin"),
            "GET /out-private" => redirect_to(&format!("{other}private")),
            "GET /out" => redirect_to(&format!("{other}hop")),
            "GET /out-hushed" => redirect_to(&format!("{other}hushed")).replacen(
                "\r\n",
                "\r\nReferrer-Policy: no-referrer\r\n",
                1,
            ),
            _ => page("", SAY),
        }
    });
    let follow = |path: &str, title: &str| {
        let source = broker::Source::remote(site.url.join(path).unwrap(), true).unwrap();
        let mut s = broker::Session::new(source, history_settings(true)).unwrap();
        until(&mut s, "links");
        click(&mut s, 20., 20.);
        until(&mut s, title);
        s
    };
    let own = &site.url;
    follow("/own?a=1", &format!("from {own}own?a=1"));
    follow("/away?a=1", &format!("from {own}"));
    follow("/quiet?a=1", "from");
    let mut s = follow("/through?a=1", &format!("from {own}"));
    // A reload is not led to by anybody.
    s.start().unwrap();
    until(&mut s, "from");
    follow("/hushed?a=1", "from");
    follow("/private?a=1", "from");
    let seen = |a: &Accounts| a.referrers.lock().unwrap().clone();
    assert_eq!(
        seen(&other),
        [
            format!("GET /x | {own}"),
            "GET /quiet | -".into(),
            format!("GET /hop | {own}"),
            format!("GET /end | {own}"),
            "GET /end | -".into(),
            "GET /hushed | -".into(),
            "GET /private | -".into(),
        ]
    );
    let asked = seen(&site);
    assert!(asked.contains(&format!("GET /next | {own}own?a=1")));
    assert!(asked.contains(&format!("GET /out | {own}through?a=1")));
    assert!(asked.contains(&format!("GET /out-private | {own}private?a=1")));
}

/// The messages between a page and a frame in another process are whole structured clones, also
/// when they are long or many.
#[test]
fn messages_to_a_frame_of_another_origin_are_structured_clones() {
    let child = fixture(
        r#"<script>
        onmessage = e => {
            if (e.data === 'many') for (let i = 0; i < 600; i++) parent.postMessage({i}, '*');
            else parent.postMessage({echo: e.data}, '*');
        }</script>"#
            .into(),
    );
    let script = r#"<script>
        const sent = {undef: undefined, nan: NaN, big: -255n, when: new Date(5), rx: /a+/gi,
            map: new Map([['k', new Set([1])]]), bytes: new Uint8Array([1, 2, 255]).subarray(1),
            lone: '\ud800', err: new TypeError('no'), long: 'å\n"'.repeat(60000), hole: [, 1],
            file: new File(['a\xe5'], 'n.txt', {type: 'text/plain', lastModified: 7})};
        sent.me = sent;
        sent.twice = sent.map;
        slot.onload = () => {
            slot.contentWindow.postMessage(sent, '*');
            slot.contentWindow.postMessage('many', '*');
        };
        let first, next = 0;
        const done = () => { if (first && next === 600) document.title = first };
        onmessage = async ({data}) => {
            if (data.echo) {
                const d = data.echo, text = await d.file.text();
                first = ['undef' in d, d.nan, d.big, d.when.getTime(), d.rx, d.map.get('k').has(1),
                    d.bytes.join(), d.bytes.constructor.name, d.lone === '\ud800',
                    d.err instanceof TypeError, d.err.message, d.long === sent.long, 0 in d.hole,
                    d.hole.length, d.me === d, d.twice === d.map,
                    d.file instanceof File, d.file.name, d.file.type, d.file.lastModified,
                    text].join(' ');
                done();
            } else if (data.i === next && ++next === 600) done();
        }</script>"#;
    let mut s = remote(fixture(format!("{}{script}", embed(&child, ""))));
    until(
        &mut s,
        "true NaN -255 5 /a+/gi true 2,255 Uint8Array true true no true false 2 true true true n.txt text/plain 7 a\u{e5}",
    );
}

/// A page shows eight frames in processes of their own at a time.
#[test]
fn eight_frames_of_other_origins_are_shown() {
    let frame = |_| {
        let child = fixture("<script>parent.postMessage('in', '*')</script>".into());
        format!("<iframe style='width:20px;height:9px' src='{child}'></iframe>")
    };
    let frames: String = (0..9).map(frame).collect();
    let mut s = remote(fixture(format!(
        "{frames}<script>let n = 0; onmessage = () => document.title = ++n</script>"
    )));
    until(&mut s, "8");
    for _ in 0..5 {
        advance(&mut s);
    }
    assert_eq!(s.title, "8");
}

#[test]
fn a_frame_of_another_origin_learns_who_embeds_it() {
    let other = Accounts::new("localhost", |request, _| match request {
        "GET /embed" => page(
            "",
            "<img src=/own.png><script>parent.postMessage('1 '+document.referrer+name,'*')</script>",
        ),
        "GET /quiet" => page(
            "",
            "<script>parent.postMessage('2 '+document.referrer,'*')</script>",
        ),
        _ => page("", ""),
    });
    let html = format!(
        "{}{}<iframe src=/own></iframe>
         <script>const got=[];onmessage=e=>{{got.push(e.data);
           if(got.length===2)document.title=got.sort().join('|')}}</script>",
        embed(
            &other.url.join("/embed").unwrap(),
            "name='{&quot;a&quot;:1}'"
        ),
        embed(
            &other.url.join("/quiet").unwrap(),
            "referrerpolicy=no-referrer"
        ),
    );
    static HTML: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HTML.set(html).unwrap();
    let site = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /shop?q=1" => page("", HTML.get().unwrap()),
        _ => page("", ""),
    });
    let mut s = remote(site.url.join("/shop?q=1").unwrap());
    until(&mut s, &format!("1 {}{{\"a\":1}}|2", site.url));
    for _ in 0..200 {
        if other.referrers.lock().unwrap().len() == 3 {
            break;
        }
        advance(&mut s);
        std::thread::sleep(Duration::from_millis(10));
    }
    let sorted = |a: &Accounts| {
        let mut all = a.referrers.lock().unwrap().clone();
        all.sort();
        all
    };
    assert_eq!(
        sorted(&other),
        [
            format!("GET /embed | {} | iframe", site.url),
            format!("GET /own.png | {}embed", other.url),
            "GET /quiet | - | iframe".into(),
        ]
    );
    assert_eq!(
        sorted(&site),
        [
            format!("GET /own | {}shop?q=1 | iframe", site.url),
            "GET /shop?q=1 | -".into(),
        ]
    );
}

/// The page's script is asked for, with the cookie of the page, before the page has ended.
#[test]
fn the_beginning_of_a_page_is_enough_to_ask_for_its_script() {
    use std::sync::{Arc, Condvar, Mutex};
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.local_addr().unwrap());
    // The requests for the script, with whether each had the cookie.
    let asked = Arc::new((Mutex::new(Vec::<bool>::new()), Condvar::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut line, mut cookie) = (String::new(), String::new(), false);
                reader.read_line(&mut first).unwrap();
                while reader.read_line(&mut line).unwrap() > 2 {
                    cookie |= line.to_ascii_lowercase().trim_end() == "cookie: sid=1";
                    line.clear();
                }
                let (requests, changed) = &*log;
                if first.starts_with("GET /a.js ") {
                    requests.lock().unwrap().push(cookie);
                    changed.notify_all();
                    let script = page("", "document.title += ' script'");
                    let script = script.replacen("text/html", "text/javascript", 1);
                    let _ = stream.write_all(script.as_bytes());
                } else if first.starts_with("GET / ") {
                    let start = format!(
                        "<title>page</title><script src=/a.js></script><!--{}-->",
                        " ".repeat(2000)
                    );
                    let end = "<script>document.title += ' end'</script>";
                    let whole = page("Set-Cookie: sid=1; HttpOnly\r\n", &(start + end));
                    let (start, end) = whole.split_at(whole.len() - end.len());
                    stream.write_all(start.as_bytes()).unwrap();
                    let time = Duration::from_secs(5);
                    let wait = changed
                        .wait_timeout_while(requests.lock().unwrap(), time, |r| r.is_empty());
                    // Without the request the page is cut off.
                    if !wait.unwrap().1.timed_out() {
                        let _ = stream.write_all(end.as_bytes());
                    }
                }
            });
        }
    });
    let jar = lode_net::CookieJar::new();
    let source = broker::Source::remote(url.parse().unwrap(), true).unwrap();
    let mut s = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    until(&mut s, "page script end");
    assert_eq!(*asked.0.lock().unwrap(), [true], "asked once");
}

/// As when a payment goes by way of a bank: the frame of a shop goes to a third origin with a form,
/// and from there back to the shop. Each page is told apart by its own origin. Each goes on in the turn
/// in which it wrote its last message, which arrives all the same.
#[test]
fn a_frame_of_another_origin_goes_on_to_others_and_back_to_its_owners() {
    static URLS: std::sync::OnceLock<[String; 3]> = std::sync::OnceLock::new();
    fn url(i: usize) -> &'static str {
        &URLS.get().unwrap()[i]
    }
    const SAY: &str = "onmessage=e=>parent.postMessage('got '+e.data,'*');
        parent.postMessage('at '+location.pathname,'*');";
    let shop = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /" => page(
            "",
            &format!(
                "{}<script>const got=[];let loads=0;slot.onload=()=>loads++;
                 onmessage=e=>{{got.push(e.origin+' '+e.data);
                   if(e.data.startsWith('at '))for(const o of {:?})
                     slot.contentWindow.postMessage(o,o);
                   document.title=got.length+' '+loads}};
                 let shown=0;onclick=()=>document.title=got[shown++]</script>",
                embed(
                    &lodestone::Url::parse(&format!("{}pay", url(1))).unwrap(),
                    ""
                ),
                URLS.get().unwrap(),
            ),
        ),
        _ => page("", &format!("<script>{SAY}</script>")),
    });
    let pay = Accounts::new("localhost", |_, _| {
        page(
            "",
            &format!(
                "<form method=post action='{}bank'><input name=sum value='1 2'></form><script>{SAY}
                 addEventListener('message',()=>document.forms[0].submit())</script>",
                url(2)
            ),
        )
    });
    let bank = Accounts::new("localhost", |request, _| match request {
        "POST /bank" => page(
            "",
            &format!(
                "<script>{SAY}addEventListener('message',()=>location='{}back')</script>",
                url(2)
            ),
        ),
        _ => redirect_to(&format!("{}done", url(0))),
    });
    URLS.set([&shop.url, &pay.url, &bank.url].map(ToString::to_string))
        .unwrap();
    let origins = [&shop.url, &pay.url, &bank.url].map(|u| u.origin().ascii_serialization());
    let jar = lode_net::CookieJar::new();
    jar.store_response(&shop.url, &["lax=1", "none=1; SameSite=None; Secure"]);
    let mut settings = cookie_settings(&jar);
    settings.remote = true;
    let source = broker::Source::remote(shop.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, settings).unwrap();
    step_until(&mut s, "the last page", |s| s.title.starts_with("6 "));
    until(&mut s, "6 3");
    let [own, first, second] = &origins;
    for expected in [
        format!("{first} at /pay"),
        format!("{first} got {first}/"),
        format!("{second} at /bank"),
        format!("{second} got {second}/"),
        format!("{own} at /done"),
        format!("{own} got {own}/"),
    ] {
        click(&mut s, 110., 75.);
        assert_eq!(s.title, expected);
    }
    // Each is told who led to it, and no more than the origin.
    let led = |server: &Accounts| server.referrers.lock().unwrap().join(", ");
    assert_eq!(led(&pay), format!("GET /pay | {own}/ | iframe"));
    assert_eq!(
        led(&bank),
        format!("POST /bank | {first}/ | iframe, GET /back | {second}/bank | iframe")
    );
    assert_eq!(
        led(&shop),
        format!("GET / | -, GET /done | {second}/ | iframe")
    );
    // The form went whole, and no cookie with it or on the way back.
    assert_eq!(
        bank.seen("POST"),
        [format!(
            "POST /bank | - | {first} | application/x-www-form-urlencoded | - | sum=1+2"
        )]
    );
    assert_eq!(shop.seen("GET /done"), ["GET /done | - | - | - | - | "]);
}

/// Another site that leads a frame to the page's own cannot hide that behind a redirect of a server
/// of that site: the request has no cookies.
#[test]
fn a_frame_led_home_by_another_site_through_a_redirect_asks_without_cookies() {
    static URLS: std::sync::OnceLock<[String; 3]> = std::sync::OnceLock::new();
    fn url(i: usize) -> &'static str {
        &URLS.get().unwrap()[i]
    }
    let site = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /" => page("", &embed(&lodestone::Url::parse(url(1)).unwrap(), "")),
        _ => page("", "ok"),
    });
    let other = Accounts::new("localhost", |_, _| {
        page("", &format!("<script>location='{}'</script>", url(2)))
    });
    let hop = Accounts::new("127.0.0.1", |_, _| redirect_to(&format!("{}end", url(0))));
    URLS.set([&site.url, &other.url, &hop.url].map(ToString::to_string))
        .unwrap();
    let jar = lode_net::CookieJar::new();
    jar.store_response(&site.url, &["id=1; SameSite=Strict"]);
    let mut settings = cookie_settings(&jar);
    settings.remote = true;
    let source = broker::Source::remote(site.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, settings).unwrap();
    step_until(&mut s, "the end", |_| !site.seen("GET /end").is_empty());
    assert_eq!(
        site.seen("GET /"),
        ["GET / | id=1 | - | - | - | ", "GET /end | - | - | - | - | "]
    );
    assert_eq!(hop.seen("GET /"), ["GET / | - | - | - | - | "]);
}

/// The first answer of a frame can send it on too. A sandbox goes along, and stays nameless.
#[test]
fn a_redirected_frame_opens_at_another_origin_with_its_sandbox() {
    let last = fixture("<script>parent.postMessage('in','*')</script>".into());
    let child = routes(vec![("/", redirect(last.as_str()))]);
    let mut s = remote(fixture(format!(
        "{}<script>onmessage=e=>document.title=e.origin+' '+e.data</script>",
        embed(&child, "sandbox=allow-scripts")
    )));
    until(&mut s, "null in");
}

/// A page sends its frame to another origin with a form (as a shop opens the bank's question about a
/// card), by script, by a link and by a redirect of its own server.
#[test]
fn a_page_sends_its_frame_to_another_origin_by_form_script_link_and_redirect() {
    static BANK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let bank = Accounts::new("localhost", |request, _| {
        page(
            "",
            &format!("<script>parent.postMessage('{request}','*')</script>"),
        )
    });
    BANK.set(bank.url.to_string()).unwrap();
    let shop = Accounts::new("127.0.0.1", |request, _| {
        let to = BANK.get().unwrap();
        match request {
            "GET /pay" => redirect_to(&format!("{to}paid")),
            "POST /see" => format!(
                "HTTP/1.1 303 See Other\r\nConnection: close\r\nLocation: {to}seen\r\n\
                 Content-Length: 0\r\n\r\n"
            ),
            "POST /keep" => format!(
                "HTTP/1.1 307 Temporary Redirect\r\nConnection: close\r\nLocation: {to}kept\r\n\
                 Content-Length: 0\r\n\r\n"
            ),
            _ => page(
                "",
                &format!(
                    "<body style='margin:0'><iframe name=f style='width:50px;height:30px'></iframe>
                     <form method=post action='{to}ask' target=f><input name=a value=1></form>
                     <a href='{to}link' target=f rel=noreferrer></a><script>
                     const form = document.forms[0], steps = [
                       () => form.submit(),
                       () => f.location = '{to}script',
                       () => document.links[0].click(),
                       () => document.querySelector('iframe').src = '/pay',
                       () => {{ form.action = '/see'; form.submit() }},
                       () => {{ form.action = '/keep'; form.submit();
                         setTimeout(() => f.location = '{to}end', 300) }}];
                     const f = window[0];
                     onmessage = e => {{ document.title = (e.source === f) + e.data;
                       steps.shift()?.() }};
                     onload = steps.shift()</script>"
                ),
            ),
        }
    });
    let mut s = remote(shop.url.clone());
    until(&mut s, "trueGET /end");
    let (own, form) = (
        shop.url.as_str().trim_end_matches('/'),
        "application/x-www-form-urlencoded | - | a=1",
    );
    assert_eq!(
        bank.seen(""),
        [
            format!("POST /ask | - | {own} | {form}"),
            "GET /script | - | - | - | - | ".into(),
            "GET /link | - | - | - | - | ".into(),
            "GET /paid | - | - | - | - | ".into(),
            "GET /seen | - | - | - | - | ".into(),
            // The body of the form does not go on to another origin.
            "GET /end | - | - | - | - | ".into(),
        ]
    );
    assert_eq!(
        *bank.referrers.lock().unwrap(),
        [
            format!("POST /ask | {own}/ | iframe"),
            format!("GET /script | {own}/ | iframe"),
            "GET /link | - | iframe".into(),
            format!("GET /paid | {own}/ | iframe"),
            format!("GET /seen | {own}/ | iframe"),
            format!("GET /end | {own}/ | iframe"),
        ]
    );
}

/// Ports cross with a message, also inside its data, and from there on to a third process. What was
/// written to a port before it left comes along.
#[test]
fn message_ports_reach_frames_of_other_origins() {
    static URLS: std::sync::OnceLock<[String; 2]> = std::sync::OnceLock::new();
    let inner = Accounts::new("localhost", |_, _| {
        page(
            "",
            "<script>onmessage=e=>{const p=e.ports[0];
               p.onmessage=m=>p.postMessage('inner '+m.data+' '+m.origin+(m.source===null))}</script>",
        )
    });
    let outer = Accounts::new("localhost", |_, _| {
        page(
            "",
            &format!(
                "<iframe id=f src='{}'></iframe><script>
                 const loaded=new Promise(r=>f.onload=r);
                 const c=new MessageChannel;
                 c.port1.onmessage=e=>c.port1.postMessage('outer '+e.data);
                 onmessage=async e=>{{const p=e.data.port;
                   if(p!==e.ports[0]||e.ports.length!=2)throw 1;
                   p.onmessage=m=>p.postMessage('echo '+m.data);
                   await loaded;f.contentWindow.postMessage('take','*',[e.ports[1]]);
                   parent.postMessage({{deep:[c.port2]}},'*',[c.port2])}}</script>",
                URLS.get().unwrap()[0]
            ),
        )
    });
    let site = Accounts::new("127.0.0.1", |_, _| {
        page(
            "",
            &format!(
                "<iframe id=f src='{}'></iframe><script>const got=[];
                 const say=m=>{{got.push(m);document.title=got.sort().join('|')}};
                 const a=new MessageChannel,b=new MessageChannel;
                 for(const c of [a,b])c.port1.onmessage=e=>say(e.data);
                 onmessage=e=>{{const p=e.data.deep[0];p.onmessage=m=>say(m.data);p.postMessage(3)}};
                 a.port1.postMessage(1);b.port1.postMessage(2);
                 f.onload=()=>{{
                   f.contentWindow.postMessage({{port:a.port2}},'*',[a.port2,b.port2]);
                   a.port1.postMessage(4)}}</script>",
                URLS.get().unwrap()[1]
            ),
        )
    });
    URLS.set([&inner.url, &outer.url].map(ToString::to_string))
        .unwrap();
    let jar = lode_net::CookieJar::new();
    let mut settings = cookie_settings(&jar);
    settings.remote = true;
    let source = broker::Source::remote(site.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, settings).unwrap();
    until(&mut s, "echo 1|echo 4|inner 2 true|outer 3");
}

/// A sandboxed document in the sandbox process: its scripts and requests have neither the cookies nor
/// the name of the origin it came from.
#[test]
fn a_sandboxed_frames_scripts_have_no_cookies_and_no_name() {
    let site = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /" => page(
            "",
            "<script>onmessage=e=>document.title=e.data</script>
             <iframe sandbox=allow-scripts src=/box></iframe>",
        ),
        "GET /box" => page(
            "",
            "<img src=/a.png><link rel=stylesheet href=/a.css>
             <script src=/a.js></script><script>
             const get=(u,o)=>fetch(u,o).then(r=>r.text(),e=>e.name);
             (async()=>parent.postMessage([a,await get('/closed'),await get('/open'),
               await get('/open',{method:'POST',body:'x'})].join(),'*'))()</script>",
        ),
        "GET /a.js" => page("", "var a='script'").replace("text/html", "text/javascript"),
        "GET /open" | "POST /open" | "OPTIONS /open" => {
            page("Access-Control-Allow-Origin: null\r\n", "open")
        }
        _ => page("", "closed"),
    });
    let jar = lode_net::CookieJar::new();
    jar.store_response(&site.url, &["who=me; SameSite=Lax"]);
    let source = broker::Source::remote(site.url.clone(), true).unwrap();
    let mut s = broker::Session::new(source, cookie_settings(&jar)).unwrap();
    until(&mut s, "script,TypeError,open,open");
    for path in ["GET /a.png", "GET /a.css", "GET /a.js"] {
        assert_eq!(site.seen(path), [format!("{path} | - | - | - | - | ")]);
    }
    for path in ["GET /closed", "GET /open"] {
        assert_eq!(site.seen(path), [format!("{path} | - | null | - | - | ")]);
    }
    assert_eq!(
        site.seen("POST /open"),
        ["POST /open | - | null | text/plain;charset=UTF-8 | - | x"]
    );
}

/// A frame without a place on the page runs, keeps its document when it is shown and hidden, and does
/// not take the slots of those that are seen.
#[test]
fn hidden_frames_run_and_keep_their_document() {
    static BANK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let shop = Accounts::new("127.0.0.1", |request, _| {
        let bank = BANK.get().unwrap();
        page(
            "",
            &match request {
                "GET /one" => format!(
                    "<body style='margin:0'><iframe style='display:none;width:90px;height:60px;border:0' \
                     src='{bank}count'></iframe><script>
                     const f=document.querySelector('iframe'),said=[];
                     onmessage=e=>{{
                       said.push(e.data);
                       if(said.length==1)f.style.display='block';
                       if(said.length==2)f.style.display='none';
                       if(said.length==3)document.title=said.join();
                     }}</script>"
                ),
                // Sizes: none, a full page, and what no bitmap holds.
                "GET /sizes" => format!(
                    "<body style='margin:0'><script>
                     const said=[];
                     onmessage=e=>{{said.push(e.data);
                       if(said.length==3)document.title=said.sort().join()}};
                     for(const [w,h] of [[0,0],[1280,1600],[800,30000]]){{
                       const f=document.createElement('iframe');
                       f.style='border:0;width:'+w+'px;height:'+h+'px';f.src='{bank}size?'+h;
                       document.body.append(f)}}</script>"
                ),
                _ => {
                    let hidden = format!("<iframe hidden src='{bank}hi?hidden'></iframe>");
                    format!(
                        "<body>{}<iframe src='{bank}hi?seen'></iframe><script>
                         const said=[];
                         onmessage=e=>{{said.push(e.data);
                           if(said.length==5)setTimeout(()=>document.title=said.sort().join(),100)}}
                         </script>",
                        hidden.repeat(6)
                    )
                }
            },
        )
    });
    let bank = Accounts::new("localhost", |request, _| {
        page(
            "",
            if request.starts_with("GET /size") {
                "<script>parent.postMessage(location.search+' '+innerWidth+'x'+innerHeight,'*')</script>"
            } else if request.starts_with("GET /hi") {
                "<script>parent.postMessage(location.search,'*')</script>"
            } else {
                "<script>let n=0;const say=()=>parent.postMessage(++n+':'+innerWidth,'*');
                 onresize=say;say()</script>"
            },
        )
    });
    BANK.set(bank.url.to_string()).unwrap();
    let open = |path: &str| {
        let mut settings = history_settings(true);
        settings.remote = true;
        let source = broker::Source::remote(shop.url.join(path).unwrap(), true).unwrap();
        broker::Session::new(source, settings).unwrap()
    };
    let mut s = open("one");
    until(&mut s, "1:1,2:90,3:1");
    s.frame().unwrap();
    assert_eq!(bank.seen("GET /count").len(), 1);
    let mut s = open("sizes");
    until(&mut s, "?0 1x1,?1600 1280x1600,?30000 800x5242");
    s.frame().unwrap();
    let mut s = open("many");
    until(&mut s, "?hidden,?hidden,?hidden,?hidden,?seen");
}

/// A frame of another origin sends the tab elsewhere: into the origin of the page from there, else
/// only once the user has clicked in it. The page's server hears whose form it is.
#[test]
fn a_frame_sends_the_tab_on_from_its_own_origin_or_after_a_click() {
    static URLS: std::sync::OnceLock<[String; 2]> = std::sync::OnceLock::new();
    fn url(i: usize) -> &'static str {
        &URLS.get().unwrap()[i]
    }
    let shop = Accounts::new("127.0.0.1", |request, _| match request {
        "GET /back" => page(
            "",
            "<form method=post action=/done target=_top><input name=a value=1></form>
             <script>document.forms[0].submit()</script>",
        ),
        "GET /thanks" | "POST /done" => page(
            "",
            "<script>document.title=location.pathname+' from '+document.referrer</script>",
        ),
        // `/show?bank/click` has a frame with that page of the bank.
        request => page(
            "",
            &embed(
                &lodestone::Url::parse(url(1))
                    .unwrap()
                    .join(request.split_once('?').unwrap().1)
                    .unwrap(),
                if request.contains("boxed") {
                    "sandbox=allow-scripts"
                } else {
                    ""
                },
            ),
        ),
    });
    let bank = Accounts::new("localhost", |request, _| {
        let to = url(0);
        page(
            "",
            &match request {
                // Home, and from there to the top.
                "GET /home" => format!("<script>location='{to}back'</script>"),
                "GET /unasked" => format!(
                    "<script>top.location='{to}thanks';
                     onclick=()=>parent.location.href='{to}thanks'</script>"
                ),
                "GET /boxed" => {
                    format!("<script>onclick=()=>top.location='{to}thanks'</script>")
                }
                _ => format!(
                    "<body style='margin:0'><a href='{to}thanks' target=_top \
                     style='display:block;height:50px'>x</a>"
                ),
            },
        )
    });
    URLS.set([&shop.url, &bank.url].map(ToString::to_string))
        .unwrap();
    let jar = lode_net::CookieJar::new();
    jar.store_response(&shop.url, &["strict=1; SameSite=Strict", "lax=1"]);
    let open = |path: &str| {
        let mut settings = cookie_settings(&jar);
        settings.remote = true;
        let url = shop.url.join(&format!("/show?{path}")).unwrap();
        let source = broker::Source::remote(url, true).unwrap();
        broker::Session::new(source, settings).unwrap()
    };
    let own = shop.url.as_str().trim_end_matches('/');
    let mut s = open("home");
    until(&mut s, "/done from");
    let cookies = "lax=1; strict=1";
    let form = "application/x-www-form-urlencoded | - | a=1";
    let posted = shop.seen("POST /done");
    assert!(
        posted == [format!("POST /done | {cookies} | {own} | {form}")]
            || posted == [format!("POST /done | strict=1; lax=1 | {own} | {form}")],
        "{posted:?}"
    );
    // Back is the page with the frame, which sends the form again.
    s.traverse(false).unwrap();
    assert!(s.address().contains("/show?home"), "{}", s.address());
    for path in ["unasked", "link"] {
        let before = shop.seen("GET /thanks").len();
        let mut s = open(path);
        for _ in 0..20 {
            advance(&mut s);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(shop.seen("GET /thanks").len(), before, "{path}");
        s.frame().unwrap();
        click(&mut s, 30., 30.);
        until(&mut s, &format!("/thanks from {}", bank.url));
        // Another site led here.
        let seen = shop.seen("GET /thanks").pop().unwrap();
        assert_eq!(seen, "GET /thanks | lax=1 | - | - | - | ", "{path}");
    }
    // A sandbox without the flag for it holds the frame.
    let before = shop.seen("GET /thanks").len();
    let mut s = open("boxed");
    advance(&mut s);
    s.frame().unwrap();
    click(&mut s, 30., 30.);
    for _ in 0..10 {
        advance(&mut s);
    }
    assert_eq!(shop.seen("GET /thanks").len(), before);
}

/// A form of a sandboxed frame says neither in `Origin` nor in `Referer` where it was.
#[test]
fn a_form_of_a_sandboxed_frame_goes_on_nameless() {
    static BANK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let bank = Accounts::new("localhost", |_, _| page("", ""));
    BANK.set(bank.url.to_string()).unwrap();
    let pay = Accounts::new("127.0.0.1", |_, _| {
        page(
            "",
            &format!(
                "<form method=post action='{}'><input name=a value=1></form>
                 <script>document.forms[0].submit()</script>",
                BANK.get().unwrap()
            ),
        )
    });
    let mut s = remote(fixture(embed(
        &pay.url,
        "sandbox='allow-scripts allow-forms'",
    )));
    step_until(&mut s, "the form", |_| !bank.seen("POST").is_empty());
    let form = "application/x-www-form-urlencoded | - | a=1";
    assert_eq!(bank.seen("POST"), [format!("POST / | - | null | {form}")]);
    assert_eq!(*bank.referrers.lock().unwrap(), ["POST / | - | iframe"]);
}

/// In a frame of another origin there can be one of its own origin, in the same process, and one of
/// a third, which goes on to a fourth.
#[test]
fn frames_inside_a_frame_of_another_origin_load_and_go_on() {
    let last = fixture("<script>parent.postMessage('last','*')</script>".into());
    let third = routes(vec![("/", redirect(last.as_str()))]);
    static THIRD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    THIRD.set(third.to_string()).unwrap();
    let other = Accounts::new("localhost", |request, _| match request {
        "GET /" => page(
            "",
            &format!(
                "<iframe src=/own></iframe><iframe src='{}'></iframe><script>
                 onmessage=e=>parent.postMessage(e.data,'*')</script>",
                THIRD.get().unwrap()
            ),
        ),
        "GET /own" => redirect_to("/moved"),
        _ => page("", "<script>parent.postMessage('own','*')</script>"),
    });
    let mut s = remote(fixture(format!(
        "{}<script>const got=[];onmessage=e=>{{got.push(e.data);
           document.title=got.sort().join(' ')}}</script>",
        embed(&other.url, "")
    )));
    until(&mut s, "last own");
}

/// Two origins that send a frame to each other without end come to a stop.
#[test]
fn a_frame_that_is_sent_round_in_circles_stops() {
    static URLS: std::sync::OnceLock<[String; 2]> = std::sync::OnceLock::new();
    let round = |i: usize| match i {
        0 => Accounts::new("127.0.0.1", |_, _| redirect_to(&URLS.get().unwrap()[1])),
        _ => Accounts::new("localhost", |_, _| redirect_to(&URLS.get().unwrap()[0])),
    };
    let (a, b) = (round(0), round(1));
    URLS.set([a.url.to_string(), b.url.to_string()]).unwrap();
    let mut s = remote(fixture(embed(&a.url, "")));
    let count = || a.seen("GET").len() + b.seen("GET").len();
    let mut before = 0;
    for _ in 0..200 {
        advance(&mut s);
        let now = count();
        if now == before {
            break;
        }
        before = now;
    }
    assert!((3..=64).contains(&before), "{before}");
    advance(&mut s);
    assert_eq!(count(), before);
}

/// A frame in a renderer of its own goes where its script says, but not to another origin when its
/// owner limits what it frames.
#[test]
fn the_script_of_a_frame_of_another_origin_stays_there_when_its_owner_limits_frames() {
    static AWAY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let third = Accounts::new("127.0.0.1", |_, _| page("", ""));
    AWAY.set(third.url.join("/away").unwrap().to_string())
        .unwrap();
    let other = Accounts::new("localhost", |request, _| match request {
        "GET /one" => page("", "<script>location.href='/two?a=1'</script>"),
        "GET /two?a=1" => page(
            "",
            &format!(
                "<script>parent.postMessage('at '+location.search,'*');
                 setTimeout(()=>location.href='{}',50)</script>",
                AWAY.get().unwrap()
            ),
        ),
        _ => page("", ""),
    });
    static HTML: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let frame = embed(&other.url.join("/one").unwrap(), "");
    HTML.set(format!(
        "{frame}<script>onmessage=e=>document.title=e.data</script>"
    ))
    .unwrap();
    let site = Accounts::new("127.0.0.1", |_, _| {
        page(
            "Content-Security-Policy: frame-src http://localhost:*\r\n",
            HTML.get().unwrap(),
        )
    });
    let mut s = remote(site.url.clone());
    until(&mut s, "at ?a=1");
    for _ in 0..30 {
        advance(&mut s);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(s.title, "at ?a=1");
    assert!(third.referrers.lock().unwrap().is_empty());
}
