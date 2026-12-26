//! Page side of the loopback-only Classic driver in tests/conformance.
//! One process owns one session. Only the test server ports chosen at startup
//! can receive traffic, including redirects and subresource requests.
//!
//! `lode-webdriver PORT` serves pages from one HTTP port and connects every WPT
//! name to 127.0.0.1 itself. `lode-webdriver PORT --server PLAIN,.. SECURE,..`
//! uses the whole WPT server: its HTTP and WebSocket ports, the same with TLS,
//! and cookies. The system then resolves the WPT names, so the server sees the
//! real `Host`, and checks the certificates (`SSL_CERT_FILE` names WPT's own).
use base64::{Engine as _, engine::general_purpose::STANDARD};
use lode_net::websocket::{Socket, SocketSink};
use lode_net::{CookieJar, Destination, HttpFetcher, Origin};
use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    InputEvent, Key, Modifiers, PointerButton, ScriptLimits, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Local {
    ports: Ports,
    http: HttpFetcher,
}

/// Where the test server listens.
struct Ports {
    plain: Vec<u16>,
    /// With TLS.
    secure: Vec<u16>,
    /// Whether the system knows the names of the test server.
    named: bool,
}

impl Ports {
    fn one(port: u16) -> Ports {
        Ports {
            plain: vec![port],
            secure: vec![],
            named: false,
        }
    }

    /// The arguments after the program's name.
    fn parse(args: &[String]) -> Option<Ports> {
        let port = |s: &str| s.parse::<u16>().ok().filter(|p| *p > 0);
        let list = |s: &str| s.split(',').map(port).collect::<Option<Vec<u16>>>();
        match args {
            [first] => Some(Ports::one(port(first)?)),
            [first, flag, plain, secure] if flag == "--server" => {
                let (first, plain, secure) = (port(first)?, list(plain)?, list(secure)?);
                plain.contains(&first).then_some(Ports {
                    plain,
                    secure,
                    named: true,
                })
            }
            _ => None,
        }
    }
}

fn allowed(url: &Url, ports: &Ports) -> bool {
    let list = match url.scheme() {
        "http" => &ports.plain,
        "https" => &ports.secure,
        _ => return false,
    };
    url.port_or_known_default()
        .is_some_and(|p| list.contains(&p))
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| {
            let site = |name: &str| {
                h.strip_suffix(name)
                    .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
            };
            matches!(h, "127.0.0.1" | "localhost")
                || site("web-platform.test")
                || ports.named && site("not-web-platform.test")
        })
}

impl Fetcher for Local {
    fn cookie_jar(&self) -> Option<&CookieJar> {
        self.http.cookie_jar()
    }

    /// A page of the test server may connect to its other ports, which are on this machine. The
    /// fetcher keeps pages of a public name from that, so it is asked for the page's own origin.
    /// The server sees that as `Origin` too.
    fn open_socket(
        &self,
        req: &FetchRequest,
        protocols: &[String],
        sink: SocketSink,
    ) -> Option<Box<dyn Socket>> {
        if !self.ports.named || !allowed(&req.url, &self.ports) {
            return None;
        }
        let mut local = req.clone();
        local.initiator = Some(Origin::of(&req.url));
        self.http.open_socket(&local, protocols, sink)
    }

    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if !allowed(&req.url, &self.ports) {
            return Err(FetchError::Network("outside local WPT origin set".into()));
        }
        let response = if self.ports.named {
            self.http.fetch(req, cancel)?
        } else {
            // Only the transport address changes. The engine retains the logical
            // origin for the request, redirects, CSP and CORS.
            let mut local = req.clone();
            local
                .url
                .set_host(Some("127.0.0.1"))
                .map_err(|_| FetchError::Network("bad address".into()))?;
            self.http.fetch(&local, cancel)?
        };
        // A pair of identical error pages is not a successful reftest.
        if req.destination == Destination::Document && response.status >= 400 {
            return Err(FetchError::Network(format!("HTTP {}", response.status)));
        }
        Ok(response)
    }
}

fn page(engine: &Engine, local: Arc<Local>) -> View {
    engine.create_view_with(
        ViewConfig {
            width: 800,
            height: 600,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(local),
            policy: None,
        },
    )
}

/// Element geometry comes from the test page. Accept only integer
/// subrectangles of this exact framebuffer, including at the right/bottom.
fn crop(frame: &lodestone::Frame, clip: &Value) -> Result<lodestone::Frame, String> {
    let values = clip
        .as_array()
        .filter(|v| v.len() == 4)
        .ok_or("invalid clip")?;
    let read = |i: usize| {
        values[i]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or("invalid clip")
    };
    let (x, y, width, height) = (read(0)?, read(1)?, read(2)?, read(3)?);
    if width == 0
        || height == 0
        || x >= frame.width
        || y >= frame.height
        || width > frame.width - x
        || height > frame.height - y
    {
        return Err("clip outside viewport".into());
    }
    let stride = frame.width as usize * 4;
    let left = x as usize * 4;
    let right = left + width as usize * 4;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for row in frame
        .rgba
        .chunks_exact(stride)
        .skip(y as usize)
        .take(height as usize)
    {
        rgba.extend_from_slice(&row[left..right]);
    }
    Ok(lodestone::Frame {
        width,
        height,
        rgba,
    })
}

fn screenshot(view: &mut View, clip: Option<&Value>) -> Result<String, String> {
    let f = view.render();
    let f = if let Some(c) = clip { crop(&f, c)? } else { f };
    let mut out = vec![];
    let mut enc = png::Encoder::new(&mut out, f.width, f.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .map_err(|e| e.to_string())?
        .write_image_data(&f.rgba)
        .map_err(|e| e.to_string())?;
    Ok(STANDARD.encode(out))
}

fn command(
    engine: &Engine,
    local: &Arc<Local>,
    view: &mut View,
    req: &Value,
) -> Result<Value, String> {
    match req["op"].as_str().unwrap_or("") {
        "navigate" => {
            let url =
                Url::parse(req["url"].as_str().ok_or("missing URL")?).map_err(|_| "invalid URL")?;
            if !allowed(&url, &local.ports) && url.as_str() != "about:blank" {
                return Err("only local WPT URLs are allowed".into());
            }
            *view = page(engine, local.clone());
            if url.as_str() == "about:blank" {
                view.load_html("<!doctype html>", url);
            } else {
                view.load_url(url.as_str());
            }
            let start = Instant::now();
            loop {
                view.pump(Instant::now());
                for event in view.drain_events() {
                    match event {
                        ViewEvent::LoadFailed { error, .. } => {
                            return Err(format!("load: {error:?}"));
                        }
                        ViewEvent::ScriptError { message } => {
                            eprintln!("page: {}", message.chars().take(360).collect::<String>())
                        }
                        _ => {}
                    }
                }
                if view.pending_subresources() == 0 {
                    break;
                }
                if start.elapsed() > Duration::from_secs(12) {
                    return Err("page timeout".into());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(Value::Null)
        }
        // Test-only viewport input. The View performs hit testing, event dispatch
        // and default actions. No DOM node handles or privileged navigation.
        "click" | "drag" => {
            let axis = |key: &str, limit| {
                req[key]
                    .as_u64()
                    .filter(|v| *v < limit)
                    .map(|v| v as f32)
                    .ok_or("point outside viewport")
            };
            let (x, y) = (axis("x", 800)?, axis("y", 600)?);
            let drag = req["op"] == "drag";
            let end = if drag {
                (axis("toX", 800)?, axis("toY", 600)?)
            } else {
                (x, y)
            };
            view.render();
            let button = PointerButton::Primary;
            let modifiers = Modifiers::default();
            view.send_input(InputEvent::PointerMove { x, y });
            view.send_input(InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            });
            if drag {
                view.send_input(InputEvent::PointerMove { x: end.0, y: end.1 });
            }
            view.send_input(InputEvent::PointerUp {
                x: end.0,
                y: end.1,
                button,
                modifiers,
            });
            view.pump(Instant::now());
            if view
                .drain_events()
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFailed { .. }))
            {
                return Err("pointer navigation failed".into());
            }
            if drag {
                let text = view.selected_text();
                if text.len() > 256 {
                    return Err("selection exceeds 256 bytes".into());
                }
                return Ok(Value::String(text));
            }
            Ok(Value::Null)
        }
        "text" => {
            let text = req["text"]
                .as_str()
                .filter(|s| (1..=256).contains(&s.len()))
                .ok_or("expected 1 to 256 bytes of text")?;
            view.send_input(InputEvent::Text {
                text: text.to_owned(),
            });
            view.pump(Instant::now());
            Ok(Value::Null)
        }
        // Exercise the same activation path as the shell. Navigation still
        // goes through the delegate, the View and the loopback transport.
        "wheel" => {
            let delta_y = req["delta"]
                .as_i64()
                .filter(|n| (-600..=600).contains(n))
                .ok_or("invalid wheel delta")?;
            view.send_input(InputEvent::Wheel {
                delta_y: delta_y as f32,
            });
            view.pump(Instant::now());
            Ok(Value::Null)
        }
        "enter" | "tab" | "backspace" => {
            let key = match req["op"].as_str() {
                Some("tab") => Key::Tab,
                Some("backspace") => Key::Backspace,
                _ => Key::Enter,
            };
            for pressed in [true, false] {
                view.send_input(InputEvent::Key {
                    key,
                    modifiers: Modifiers::default(),
                    pressed,
                });
            }
            view.pump(Instant::now());
            if view
                .drain_events()
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFailed { .. }))
            {
                return Err("link navigation failed".into());
            }
            Ok(Value::Null)
        }
        "url" => Ok(json!(view.url().map_or("about:blank", Url::as_str))),
        "title" => Ok(json!(view.title().unwrap_or_default())),
        "screenshot" => screenshot(view, req.get("clip")).map(Value::String),
        "evaluate" => {
            let src = req["source"].as_str().ok_or("missing script")?;
            view.pump(Instant::now());
            let result = view.evaluate_script_string(src);
            let mut reason = "script produced no string".to_string();
            for e in view.drain_events() {
                if let ViewEvent::ScriptError { message } = e {
                    reason = message;
                }
            }
            let text = result.ok_or(reason)?;
            if text.len() > 8 << 20 {
                return Err("result too large".into());
            }
            serde_json::from_str(&text).map_err(|e| e.to_string())
        }
        _ => Err("unknown command".into()),
    }
}

fn serve(ports: Ports) -> io::Result<()> {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        // A task may run as long as in the browser's own renderer. The driver discards this
        // process when it does not answer in time.
        script_limits: ScriptLimits {
            task_deadline: ScriptLimits::renderer().task_deadline,
            ..ScriptLimits::default()
        },
        ..Default::default()
    });
    let mut http = HttpFetcher::new();
    if ports.named {
        http = http.with_cookie_jar(CookieJar::new());
    }
    let local = Arc::new(Local { ports, http });
    let mut view = page(&engine, local.clone());
    view.load_html("<!doctype html>", Url::parse("about:blank").unwrap());
    for line in io::stdin().lock().lines() {
        let req: Value = serde_json::from_str(&line?)?;
        let reply = match command(&engine, &local, &mut view, &req) {
            Ok(value) => json!({"value":value}),
            Err(error) => json!({"error":error}),
        };
        println!("{reply}");
        io::stdout().flush()?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ports = Ports::parse(&args).expect("PORT [--server PLAIN,.. SECURE,..]");
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || serve(ports))?
        .join()
        .expect("driver thread")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn element_clip_is_checked_and_copies_only_its_pixels() {
        let f = lodestone::Frame {
            width: 3,
            height: 2,
            rgba: (0..24).collect(),
        };
        let part = crop(&f, &json!([1, 0, 2, 2])).unwrap();
        assert_eq!((part.width, part.height), (2, 2));
        assert_eq!(part.rgba, [&f.rgba[4..12], &f.rgba[16..24]].concat());
        for rect in [
            json!([0, 0, 4, 1]),
            json!([0, 0, 0, 2]),
            json!([1, 0, u32::MAX, 1]),
            json!([0, 1, 1, 2]),
            json!([-1, 0, 1, 1]),
            json!([0, 0, 1.1, 1]),
            json!([0, 0, 1]),
            json!(null),
        ] {
            assert!(crop(&f, &rect).is_err());
        }
    }

    #[test]
    fn restrict_transport() {
        let ports = Ports::one(8000);
        for s in [
            "http://web-platform.test:8000/a",
            "http://www.web-platform.test:8000/",
            "http://127.0.0.1:8000/",
        ] {
            assert!(allowed(&Url::parse(s).unwrap(), &ports));
        }
        for s in [
            "file:///etc/hosts",
            "http://localhost:9000/",
            "http://notweb-platform.test:8000/",
            "http://web-platform.test:8000@elsewhere.test:8000/",
            "http://user@localhost:8000/",
            "https://localhost:8000/",
        ] {
            assert!(!allowed(&Url::parse(s).unwrap(), &ports));
        }
    }

    #[test]
    fn whole_server_adds_its_ports_and_names() {
        let args = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        for bad in [
            "",
            "0",
            "8000 --server 8001 8443",
            "8000 8001",
            "8000 --server 8000 x",
        ] {
            assert!(Ports::parse(&args(bad)).is_none(), "{bad}");
        }
        let ports = Ports::parse(&args("8000 --server 8000,8001 8443")).unwrap();
        for (s, ok) in [
            ("http://web-platform.test:8001/", true),
            ("https://www1.web-platform.test:8443/", true),
            ("https://www.not-web-platform.test:8443/", true),
            ("https://web-platform.test:8000/", false),
            ("http://web-platform.test:8443/", false),
            ("https://xnot-web-platform.test:8443/", false),
            ("https://example.com:8443/", false),
        ] {
            assert_eq!(allowed(&Url::parse(s).unwrap(), &ports), ok, "{s}");
        }
    }
}
