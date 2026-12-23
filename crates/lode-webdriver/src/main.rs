//! Page side of the loopback-only Classic driver in tests/conformance.
//! One process owns one session. Only the test server port chosen at startup
//! can receive traffic, including redirects and subresource requests.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use lode_net::{Destination, HttpFetcher};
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
    port: u16,
    http: HttpFetcher,
}

fn allowed(url: &Url, port: u16) -> bool {
    url.scheme() == "http"
        && url.port_or_known_default() == Some(port)
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| {
            matches!(h, "127.0.0.1" | "localhost" | "web-platform.test")
                || h.ends_with(".web-platform.test")
        })
}

impl Fetcher for Local {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if !allowed(&req.url, self.port) {
            return Err(FetchError::Network("outside local WPT origin set".into()));
        }
        // Only the transport address changes. The engine retains the logical
        // origin for the request, redirects, CSP and CORS.
        let mut local = req.clone();
        local
            .url
            .set_host(Some("127.0.0.1"))
            .map_err(|_| FetchError::Network("bad address".into()))?;
        let response = self.http.fetch(&local, cancel)?;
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
            if !allowed(&url, local.port) && url.as_str() != "about:blank" {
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

fn serve(port: u16) -> io::Result<()> {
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
    let local = Arc::new(Local {
        port,
        http: HttpFetcher::new(),
    });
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
    let port = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|p| *p > 0)
        .expect("WPT port");
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || serve(port))?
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
        for s in [
            "http://web-platform.test:8000/a",
            "http://www.web-platform.test:8000/",
            "http://127.0.0.1:8000/",
        ] {
            assert!(allowed(&Url::parse(s).unwrap(), 8000));
        }
        for s in [
            "file:///etc/hosts",
            "http://localhost:9000/",
            "http://notweb-platform.test:8000/",
            "http://web-platform.test:8000@elsewhere.test:8000/",
            "http://user@localhost:8000/",
            "https://localhost:8000/",
        ] {
            assert!(!allowed(&Url::parse(s).unwrap(), 8000));
        }
    }
}
