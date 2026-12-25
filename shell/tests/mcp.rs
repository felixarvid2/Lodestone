//! The MCP server (`--mcp`) from the outside: a client on its pipes, the real window on a
//! private X server, the real sandbox, and pages from a loopback server.
//! Needs Xvfb (Debian: `xvfb`, `libxkbcommon-x11-0`).
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

struct Screen(Child, String);
impl Screen {
    fn new() -> Self {
        // Xvfb picks a free display and writes its number when it is ready.
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1000x800x24"])
            .args(["-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb is needed for this test");
        let mut line = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(!line.trim().is_empty(), "Xvfb did not start");
        Self(server, format!(":{}", line.trim()))
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Agent {
    browser: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    id: u64,
    _screen: Screen,
}
impl Agent {
    fn start(args: &[&str]) -> Self {
        let mut shell = Command::new(env!("CARGO_BIN_EXE_lode-shell"));
        shell.args(["--mcp", "--cpu"]).args(args);
        Self::run(shell)
    }
    fn run(mut shell: Command) -> Self {
        let screen = Screen::new();
        let mut browser = shell
            .args(["--width", "600", "--height", "400"])
            .env("DISPLAY", &screen.1)
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut agent = Self {
            input: browser.stdin.take(),
            output: BufReader::new(browser.stdout.take().unwrap()),
            browser,
            id: 0,
            _screen: screen,
        };
        let hello = agent.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "test", "version": "1"}}),
        );
        assert_eq!(hello["serverInfo"]["name"], "lodestone");
        agent.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        agent
    }
    fn send(&mut self, message: &Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let mut answer: Value = serde_json::from_str(&line).expect(&line);
        assert_eq!(answer["id"], self.id, "{answer}");
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].take()
    }
    fn result(&mut self, tool: &str, args: Value) -> (bool, Vec<Value>) {
        let mut r = self.request("tools/call", json!({"name": tool, "arguments": args}));
        let failed = r["isError"] == true;
        let Value::Array(content) = r["content"].take() else {
            panic!("{r}")
        };
        (failed, content)
    }
    /// The text of each content item of a call that works.
    fn call(&mut self, tool: &str, args: Value) -> Vec<String> {
        let (failed, content) = self.result(tool, args.clone());
        assert!(!failed, "{tool} {args}: {content:?}");
        content
            .iter()
            .map(|c| c["text"].as_str().unwrap_or_default().to_owned())
            .collect()
    }
    fn fails(&mut self, tool: &str, args: Value) -> String {
        let (failed, content) = self.result(tool, args.clone());
        assert!(failed, "{tool} {args}: {content:?}");
        content[0]["text"].as_str().unwrap().to_owned()
    }
    /// The page's text and its controls, in the view.
    fn read(&mut self) -> (String, String) {
        let mut parts = self.call("read_page", json!({})).into_iter().skip(1);
        (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        )
    }
    /// The number of the control whose line has `name`.
    fn control(&mut self, name: &str) -> u64 {
        let (_, controls) = self.read();
        let line = controls
            .lines()
            .find(|l| l.contains(name))
            .unwrap_or_else(|| panic!("no {name} in {controls}"));
        line[1..line.find(']').unwrap()].parse().unwrap()
    }
    fn screenshot(&mut self) -> String {
        let (failed, content) = self.result("screenshot", json!({}));
        assert!(!failed);
        assert_eq!(content[1]["mimeType"], "image/png");
        content[1]["data"].as_str().unwrap().to_owned()
    }
    /// Closing the client's end closes the browser.
    fn finish(mut self) {
        drop(self.input.take());
        let mut rest = String::new();
        self.output.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "", "only answers on stdout");
        assert!(self.browser.wait().unwrap().success());
    }
}
impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.browser.kill();
        let _ = self.browser.wait();
    }
}

/// A login that ends in a persistent cookie, over the real form path.
fn accounts() -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head).unwrap() > 0 {}
            let lower = head.to_ascii_lowercase();
            let len = lower
                .split("content-length: ")
                .nth(1)
                .map_or(0, |v| v.lines().next().unwrap().parse().unwrap());
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let (extra, html) = if head.starts_with("POST /login") {
                assert_eq!(body, b"user=eva&word=hemligt");
                (
                    "Set-Cookie: sid=42; Max-Age=3600; HttpOnly\r\nLocation: /\r\n",
                    String::new(),
                )
            } else if lower.contains("cookie: sid=42") {
                ("", "<!doctype html><title>Account</title>Hello eva".into())
            } else {
                (
                    "",
                    "<!doctype html><title>Log in</title><form method=post action=/login>\
                     <input name=user aria-label=User><input name=word type=password \
                     aria-label=Password><button>Log in</button></form>"
                        .into(),
                )
            };
            let status = if extra.is_empty() {
                "200 OK"
            } else {
                "303 See Other"
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 {extra}Connection: close\r\n\r\n{html}",
                html.len()
            );
        }
    });
    origin
}

fn serve(page: fn(&str) -> Option<(&'static str, String)>) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let mut head = BufReader::new(stream.try_clone().unwrap()).lines();
            let first = head.next().and_then(Result::ok).unwrap_or_default();
            while head
                .next()
                .and_then(Result::ok)
                .is_some_and(|l| !l.is_empty())
            {}
            let path = first.split(' ').nth(1).unwrap_or("/");
            if path == "/never" {
                // No answer, and the connection stays open.
                std::mem::forget(stream);
                continue;
            }
            let (status, (kind, body)) = match page(path) {
                Some(found) => ("200 OK", found),
                None => ("404 Not Found", ("text/html", "missing".into())),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    origin
}

fn site(path: &str) -> Option<(&'static str, String)> {
    let page = |title: &str, body: &str| {
        Some((
            "text/html; charset=utf-8",
            format!("<!doctype html><title>{title}</title><body style='margin:0'>{body}"),
        ))
    };
    match path.split('?').next().unwrap() {
        "/" => page(
            "Start",
            "<h1>Welcome</h1><a href=/form>To the form</a>
             <div style='height:2000px'></div><p>The end</p><a href=/long>Last link</a>",
        ),
        "/form" => page(
            "Form",
            "<form action=/done><label>Name <input name=n></label>
             <label><input type=checkbox name=ok> Agree</label><button>Send</button></form>
             <p id=log></p><script>
             let keys='';addEventListener('keydown',e=>{keys+=e.isTrusted?e.key+' ':'';
             document.getElementById('log').textContent=keys})</script>",
        ),
        "/need" => page(
            "Need",
            "<form action=/done><label>Mail <input name=m required></label><button>Send</button>",
        ),
        "/done" => page("Done", &format!("<p>Got {}</p>", path.replace('&', " "))),
        "/long" => page(
            "Long",
            &"<p>Many words here, more than fit.</p>".repeat(1500),
        ),
        "/file" => Some(("application/octet-stream", "payload".into())),
        "/restless" => page(
            "Restless",
            "<a href=/form>To the form</a><div style='height:3000px'></div>
             <img src=/never>",
        ),
        "/late" => page(
            "Late",
            "<p id=p>early</p><script>setTimeout(()=>p.textContent='late',1500)</script>",
        ),
        "/get" => page("Get", "<a href=/file download=notes.txt>Get file</a>"),
        _ => None,
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lode-mcp-{name}-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn an_agent_browses_reads_fills_a_form_and_goes_back() {
    let origin = serve(site);
    let mut a = Agent::start(&["--allow-network", "--enable-javascript"]);
    let tools = a.request("tools/list", json!({}));
    assert!(tools["tools"].as_array().unwrap().len() > 20);
    let place = a.call("open_url", json!({"url": format!("{origin}/")}));
    assert!(place[0].contains("Title: \"Start\""), "{place:?}");
    let (text, controls) = a.read();
    assert!(text.contains("Welcome") && !text.contains("The end"));
    assert!(controls.contains("link \"To the form\" -> http://127.0.0.1"));

    let form = a.control("To the form");
    let place = a.call("click", json!({"control": form}));
    assert!(place[0].contains("/form"), "{place:?}");
    let name = a.control("textbox \"Name\"");
    a.call("type", json!({"control": name, "text": "Å b"}));
    let agree = a.control("checkbox \"Agree\"");
    a.call("click", json!({"control": agree}));
    let (text, controls) = a.read();
    assert!(controls.contains("\"Name\" = \"Å b\""), "{controls}");
    assert!(controls.contains("(checked"), "{controls}");
    // Real key events reached the page, Escape too, and did not close the browser.
    assert!(text.contains("Å b"), "{text}");
    a.call("press_key", json!({"key": "Escape"}));
    assert!(a.read().0.contains("Escape"));
    a.call(
        "type",
        json!({"control": name, "text": "Bo", "clear": true, "submit": true}),
    );
    let (text, _) = a.read();
    assert!(text.contains("n=Bo") && text.contains("ok=on"), "{text}");

    assert!(a.call("back", json!({}))[0].contains("/form"));
    assert!(a.call("back", json!({}))[0].contains("\"Start\""));
    assert!(a.call("forward", json!({}))[0].contains("/form"));
    assert!(a.call("reload", json!({}))[0].contains("\"Form\""));
    a.finish();
}

#[test]
fn an_agent_scrolls_finds_zooms_and_copies() {
    let origin = serve(site);
    let mut a = Agent::start(&["--allow-network", &format!("{origin}/")]);
    a.call("wait", json!({"seconds": 0}));
    let top = a.screenshot();
    assert!(top.len() < 200_000, "{} bytes", top.len());
    a.call("scroll", json!({"down": 5000}));
    assert_ne!(a.screenshot(), top);
    assert!(a.read().0.contains("The end"));
    a.call("scroll", json!({"down": -5000}));
    assert_eq!(a.screenshot(), top);

    // A control out of view is scrolled to and clicked.
    let whole = a.call("read_page", json!({"whole": true}));
    let line = whole[2].lines().find(|l| l.contains("Last link")).unwrap();
    assert!(line.contains("not in view"), "{line}");
    let last: u64 = line[1..line.find(']').unwrap()].parse().unwrap();
    assert!(a.call("click", json!({"control": last}))[0].contains("/long"));
    let mut read = a.call("read_page", json!({"whole": true}));
    let mut all = String::new();
    while let Some(at) = read[0].split("from=").nth(1) {
        let from: u64 = at.split(' ').next().unwrap().parse().unwrap();
        all += &read[1];
        read = a.call("read_page", json!({"from": from}));
    }
    all += &read[1];
    assert_eq!(all.matches("Many words here").count(), 1500);

    let found = a.call("find", json!({"query": "many WORDS", "match_case": false}));
    assert!(found[0].contains("Find: match 1 of 1000"), "{found:?}");
    assert!(a.call("find", json!({}))[0].contains("match 2 of"));
    assert!(a.call("find", json!({"previous": true}))[0].contains("match 1 of"));
    assert!(!a.call("find", json!({"close": true}))[0].contains("Find:"));

    // Going back restores the scroll offset.
    a.call("back", json!({}));
    assert!(a.read().0.contains("The end"));
    a.call("scroll", json!({"down": -5000}));
    assert!(a.fails("copy", json!({})).contains("nothing"));
    a.call("click", json!({"x": 30, "y": 40, "count": 2}));
    assert_eq!(a.call("copy", json!({}))[1].trim(), "Welcome");
    assert!(a.call("zoom", json!({"to": "in"}))[0].contains("Zoom: 1"));
    assert!(!a.call("zoom", json!({"to": "reset"}))[0].contains("Zoom"));
    a.call("open_url", json!({"url": format!("{origin}/form")}));
    let name = a.control("textbox \"Name\"");
    a.call("click", json!({"control": name}));
    a.call("press_key", json!({"key": "Control+V"}));
    assert!(a.read().1.contains("= \"Welcome"));
    a.finish();
}

#[test]
fn an_agent_looks_around_quickly_on_a_page_that_never_stops_fetching() {
    let origin = serve(site);
    let mut a = Agent::start(&["--allow-network", "--enable-javascript"]);
    let place = a.call("open_url", json!({"url": format!("{origin}/restless")}));
    assert!(place[0].ends_with("Still loading."), "{place:?}");
    let start = std::time::Instant::now();
    for _ in 0..3 {
        let place = a.call("scroll", json!({"down": 100}));
        assert!(place[0].ends_with("Still loading."), "{place:?}");
    }
    // Three times the full wait would be 24 s.
    assert!(start.elapsed().as_secs() < 16, "{:?}", start.elapsed());
    a.call("scroll", json!({"down": -300}));
    let form = a.control("To the form");
    let place = a.call("click", json!({"control": form}));
    assert!(place[0].contains("/form") && !place[0].contains("Still"));
    a.finish();
}

/// Each question is answered without a turn of the page, and none may put its next turn off.
#[test]
fn an_agent_that_keeps_reading_does_not_hold_up_the_timers() {
    let origin = serve(site);
    let mut a = Agent::start(&["--allow-network", "--enable-javascript"]);
    a.call("open_url", json!({"url": format!("{origin}/late")}));
    let start = std::time::Instant::now();
    while !a.read().0.contains("late") {
        assert!(start.elapsed().as_secs() < 15, "the timer never ran");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    a.finish();
}

#[test]
fn an_agent_sees_what_is_missing_in_a_form() {
    let origin = serve(site);
    let mut a = Agent::start(&["--allow-network", "--enable-javascript"]);
    a.call("open_url", json!({"url": format!("{origin}/need")}));
    let send = a.control("Send");
    a.call("click", json!({"control": send}));
    let (text, controls) = a.read();
    assert!(text.contains("[message at the field] "), "{text}");
    assert!(controls.contains("(focused, required"), "{controls}");
    // It goes when the person answers.
    let mail = a.control("textbox \"Mail\"");
    a.call("type", json!({"control": mail, "text": "x"}));
    assert!(!a.read().0.contains("[message"));
    a.call("click", json!({"control": send}));
    assert!(a.read().0.contains("Got"));
    a.finish();
}

#[test]
fn an_agent_clicks_a_control_that_moves_when_it_scrolls_to_it() {
    let origin = serve(|path| {
        (path == "/" || path == "/there").then(|| {
            let page = "<!doctype html><style>body{margin:0}*{overflow-anchor:none}#top{position:sticky;top:0;height:120px;\
                background:#eee}.small{height:20px!important}a{display:block;height:24px}</style>\
                <div id=top>Top</div><div style='height:1200px'>Text</div><a href='/wrong'>Before</a>\
                <a href='/there'>Target</a><a href='/wrong'>After</a><div style='height:900px'></div>\
                <script>addEventListener('scroll',()=>\
                document.getElementById('top').className='small')</script>";
            ("text/html", if path == "/" { page.into() } else { "<title>There</title>".into() })
        })
    });
    let mut agent = Agent::start(&["--allow-network", "--enable-javascript", &origin]);
    let parts = agent.call("read_page", json!({"whole": true}));
    let line = parts[2].lines().find(|l| l.contains("Target")).unwrap();
    let n: u64 = line[1..line.find(']').unwrap()].parse().unwrap();
    let facts = agent.call("click", json!({"control": n}));
    assert!(facts[0].contains("/there"), "{facts:?}");
    agent.finish();
}

/// The window asks for a GPU unless it is told not to, and shows the page without one.
#[test]
fn a_window_without_a_gpu_driver_falls_back_to_the_cpu() {
    let origin = serve(site);
    let mut shell = Command::new(env!("CARGO_BIN_EXE_lode-shell"));
    shell
        .args(["--mcp", "--allow-network", &format!("{origin}/")])
        // Neither a Vulkan driver nor one for OpenGL.
        .env("VK_ICD_FILENAMES", "/nonexistent.json")
        .env("VK_DRIVER_FILES", "/nonexistent.json")
        .env("LIBGL_DRIVERS_PATH", "/nonexistent")
        .env("GBM_BACKENDS_PATH", "/nonexistent")
        .env("__EGL_VENDOR_LIBRARY_FILENAMES", "/nonexistent.json")
        .stderr(Stdio::piped());
    let mut a = Agent::run(shell);
    let mut errors = BufReader::new(a.browser.stderr.take().unwrap());
    let mut line = String::new();
    while !line.contains("using isolated CPU display") {
        line.clear();
        assert_ne!(errors.read_line(&mut line).unwrap(), 0, "no word of it");
    }
    let top = a.screenshot();
    a.call("scroll", json!({"down": 5000}));
    assert_ne!(a.screenshot(), top);
    assert!(a.read().0.contains("The end"));
    a.finish();
}

#[test]
fn an_agent_uses_tabs_and_answers_a_download() {
    let origin = serve(site);
    let dir = folder("save");
    let mut a = Agent::start(&["--allow-network", "--download-dir", dir.to_str().unwrap()]);
    assert!(a.call("list_tabs", json!({}))[0].starts_with("*1 "));
    a.call("open_url", json!({"url": format!("{origin}/get")}));
    let place = a.call("new_tab", json!({"url": format!("{origin}/form")}));
    assert!(place[0].starts_with("Tab 2 of 2"), "{place:?}");
    a.call("switch_tab", json!({"tab": 1}));
    assert!(a.read().1.contains("Get file"));
    a.call("close_tab", json!({"tab": 2}));
    assert!(a.fails("close_tab", json!({})).contains("last tab"));
    assert!(
        a.fails("switch_tab", json!({"tab": 3}))
            .contains("no tab 3")
    );

    assert!(
        a.fails("download", json!({"accept": true}))
            .contains("no download")
    );
    for accept in [false, true] {
        let link = a.control("Get file");
        let mut place = a.call("click", json!({"control": link}));
        for _ in 0..20 {
            if place[0].contains("Download offered") {
                break;
            }
            place = a.call("wait", json!({"seconds": 0.1}));
        }
        assert!(
            place[0].contains("Download offered: lodestone-notes.txt"),
            "{place:?}"
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let done = a.call("download", json!({"accept": accept}));
        assert_eq!(done[0].contains("Download saved"), accept, "{done:?}");
    }
    let saved = dir.join("lodestone-notes.txt.download");
    assert_eq!(std::fs::read(saved).unwrap(), b"payload");
    a.finish();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_agent_logs_in_and_stays_logged_in_across_a_restart_when_cookies_are_kept() {
    let url = accounts();
    let dir = folder("cookies");
    let file = dir.join("cookies.txt");
    let kept = ["--allow-network", "--cookie-file", file.to_str().unwrap()];
    let mut a = Agent::start(&kept);
    a.call("open_url", json!({"url": url}));
    let user = a.control("\"User\"");
    a.call("type", json!({"control": user, "text": "eva"}));
    let word = a.control("\"Password\"");
    a.call("type", json!({"control": word, "text": "hemligt"}));
    // The password is not read back.
    assert!(!a.read().1.contains("hemligt"));
    let button = a.control("button \"Log in\"");
    a.call("click", json!({"control": button}));
    assert!(a.read().0.contains("Hello eva"));
    // A new tab has the same cookies.
    a.call("new_tab", json!({"url": url}));
    assert!(a.read().0.contains("Hello eva"));
    a.finish();

    let mut a = Agent::start(&kept);
    a.call("open_url", json!({"url": url}));
    assert!(a.read().0.contains("Hello eva"));
    a.finish();
    // Without the file nothing is kept.
    let mut a = Agent::start(&["--allow-network"]);
    let place = a.call("open_url", json!({"url": url}));
    assert!(place[0].contains("Log in"), "{place:?}");
    a.finish();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_agent_has_no_more_power_than_a_person() {
    let mut a = Agent::start(&[]);
    // No network without the flag, and no local files or other schemes at all.
    assert!(
        a.fails("open_url", json!({"url": "example.org"}))
            .contains("--allow-network")
    );
    assert!(
        a.fails("search", json!({"query": "x"}))
            .contains("--allow-network")
    );
    a.finish();
    let mut a = Agent::start(&["--allow-network"]);
    for url in [
        "file:///etc/passwd",
        "/etc/passwd",
        "javascript:alert(1)",
        "data:text/html,x",
        "view-source:http://a.test/",
        "http://user@a.test/",
        "",
    ] {
        assert!(
            a.fails("open_url", json!({"url": url}))
                .contains("not an http"),
            "{url}"
        );
    }
    for (tool, args) in [
        ("click", json!({})),
        ("click", json!({"control": 0})),
        ("click", json!({"x": 5})),
        ("click", json!({"x": 5000, "y": 5})),
        ("click", json!({"x": "5", "y": 5})),
        ("click", json!({"x": 5, "y": -1})),
        ("press_key", json!({"key": "Nope"})),
        ("press_key", json!({"key": "Control+Q"})),
        ("press_key", json!({"key": "ctrl+w"})),
        ("press_key", json!({"key": "Control+L"})),
        ("zoom", json!({"to": "big"})),
        ("paste", json!({})),
        ("type", json!({"text": "a\u{0}"})),
        ("switch_tab", json!({"tab": 0})),
    ] {
        a.fails(tool, args);
    }
    // It still works after every refusal.
    assert!(a.call("list_tabs", json!({}))[0].starts_with("*1 "));
    a.finish();
}
