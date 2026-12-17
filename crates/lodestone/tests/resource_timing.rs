//! Resource Timing through every subresource loader, against local `TcpListener` servers on
//! several ports (every port is its own origin): the Timing-Allow-Origin check over every
//! redirect hop, the phase times and the sizes.
//!
//! Every resource is reached through a redirect chain or directly:
//! - `opaque`: page origin, then another origin whose redirect has no `Timing-Allow-Origin`, then
//!   the page origin again with `Timing-Allow-Origin: *`. The middle hop fails the check, so the
//!   entry keeps only its start and end, whatever the last hop says.
//! - `allowed`: the same chain with `Timing-Allow-Origin: *` on every hop: detailed times.
//! - `direct`: one same-origin response: detailed times and sizes.
//!
//! Every hop waits [`DELAY`] before it answers, so that redirect and response phases have a
//! measurable length on the page clock.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    View, ViewConfig, ViewEvent, ViewServices,
};

const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");
const DELAY: Duration = Duration::from_millis(25);

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&[255; 16]).unwrap();
    }
    out
}

/// One resource of a test server.
#[derive(Clone)]
struct Route {
    path: String,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

/// A server on its own port: its origin and the routes it answers.
struct Server {
    origin: String,
    routes: Arc<Mutex<Vec<Route>>>,
}

fn answer(mut s: TcpStream, routes: &Mutex<Vec<Route>>) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && matches!(s.read(&mut b), Ok(1)) {
        head.push(b[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split(' ').nth(1).unwrap_or("").to_owned();
    let found = routes
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.path == path)
        .cloned();
    let (status, headers, body) = match found {
        Some(r) => (r.status, r.headers, r.body),
        None => (404, Vec::new(), Vec::new()),
    };
    std::thread::sleep(DELAY);
    let mut out = format!("HTTP/1.0 {status} X\r\n");
    for (n, v) in headers {
        out.push_str(&format!("{n}: {v}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let _ = s.write_all(out.as_bytes());
    let _ = s.write_all(&body);
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes: Arc<Mutex<Vec<Route>>> = Arc::default();
        let shared = Arc::clone(&routes);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(s) = stream else { return };
                let routes = Arc::clone(&shared);
                std::thread::spawn(move || answer(s, &routes));
            }
        });
        Server {
            origin: format!("http://127.0.0.1:{port}"),
            routes,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    fn add(&self, path: &str, status: u16, headers: &[(&str, &str)], body: &[u8]) {
        self.routes.lock().unwrap().push(Route {
            path: path.to_owned(),
            status,
            headers: headers
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.to_vec(),
        });
    }
}

/// An HTTP/1.0 transport over local sockets that sends `Origin` when the request asks for it.
struct Transport;

impl Fetcher for Transport {
    fn fetch(
        &self,
        req: &FetchRequest,
        _cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let host = req.url.host_str().unwrap_or("127.0.0.1");
        let port = req.url.port().unwrap_or(80);
        let mut s = TcpStream::connect((host, port)).map_err(|_| FetchError::TimedOut)?;
        let mut head = format!("GET {} HTTP/1.0\r\nHost: {host}\r\n", req.url.path());
        if let Some(origin) = req.origin_header() {
            head.push_str(&format!("Origin: {origin}\r\n"));
        }
        head.push_str("\r\n");
        s.write_all(head.as_bytes())
            .map_err(|_| FetchError::TimedOut)?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).map_err(|_| FetchError::TimedOut)?;
        let at = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or(FetchError::TimedOut)?;
        let text = String::from_utf8_lossy(&raw[..at]).into_owned();
        let mut lines = text.lines();
        let status: u16 = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(500);
        let headers = lines
            .filter_map(|l| l.split_once(": "))
            .map(|(n, v)| (n.to_owned(), v.to_owned()))
            .collect();
        Ok(FetchResponse::new(
            status,
            headers,
            Box::new(std::io::Cursor::new(raw[at + 4..].to_vec())),
        ))
    }
}

fn view() -> View {
    Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    })
    .create_view_with(
        ViewConfig {
            width: 320,
            height: 120,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(Arc::new(Transport)),
            policy: None,
        },
    )
}

/// Pumps `v` until `count` console lines arrived.
fn wait(v: &mut View, count: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut lines = Vec::new();
    loop {
        for e in v.drain_events() {
            match e {
                ViewEvent::Console { message, .. } => lines.push(message),
                ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
                _ => {}
            }
        }
        if lines.len() >= count {
            return lines;
        }
        assert!(Instant::now() < deadline, "timed out: {lines:?}");
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// How a loader requests: `no-cors` (an opaque response after a cross-origin hop) or `cors`.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    NoCors,
    Cors,
}

/// One loader kind: its `initiatorType`, mode, MIME type, body and the markup or script that
/// loads `url` (`{}`).
struct Kind {
    initiator: &'static str,
    mode: Mode,
    mime: &'static str,
    body: Vec<u8>,
    markup: fn(&str) -> String,
}

/// Serves the three chains of `kind` for a page on `a`, with `b` as the other origin, and
/// returns the URL the page requests for each, by tag.
fn serve(a: &Server, b: &Server, kind: &Kind, ext: &str) -> Vec<(&'static str, String)> {
    // After the redirect back from `b` the request origin is `null`: only `*` matches.
    let cors = kind.mode == Mode::Cors;
    fn with<'a>(cors: bool, extra: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        let mut h = Vec::new();
        if cors {
            h.push(("Access-Control-Allow-Origin", "*"));
        }
        h.extend_from_slice(extra);
        h
    }
    let tao = ("Timing-Allow-Origin", "*");
    let mime = ("Content-Type", kind.mime);
    for tag in ["opaque", "allowed"] {
        let last = format!("/{tag}-end.{ext}");
        let middle = format!("/{tag}-mid.{ext}");
        let first = format!("/{tag}.{ext}");
        a.add(&last, 200, &with(cors, &[mime, tao]), &kind.body);
        let back = a.url(&last);
        let mut hop = with(cors, &[("Location", &back)]);
        if tag == "allowed" {
            hop.push(tao);
        }
        b.add(&middle, 302, &hop, b"");
        let away = b.url(&middle);
        a.add(&first, 302, &with(cors, &[("Location", &away)]), b"");
    }
    let direct = format!("/direct.{ext}");
    a.add(&direct, 200, &with(cors, &[mime]), &kind.body);
    ["opaque", "allowed", "direct"]
        .into_iter()
        .map(|tag| {
            let path = if tag == "direct" {
                direct.clone()
            } else {
                format!("/{tag}.{ext}")
            };
            (tag, a.url(&path))
        })
        .collect()
}

/// The script that waits for the entries of `urls` and logs one line per entry: its tag, its
/// initiator type, whether its phases are `opaque` (all zero), `redirected` or `direct` (the
/// detailed shape with or without redirects), then transferSize, encodedBodySize,
/// decodedBodySize and responseStatus.
fn reporter(urls: &[(&str, String)]) -> String {
    let list: Vec<String> = urls
        .iter()
        .map(|(tag, url)| format!("[{tag:?},{url:?}]"))
        .collect();
    format!(
        r#"<script>
        const want=[{}];
        const zero=["redirectStart","redirectEnd","domainLookupStart","domainLookupEnd","connectStart",
            "connectEnd","secureConnectionStart","requestStart","responseStart","firstInterimResponseStart",
            "finalResponseHeadersStart","transferSize","encodedBodySize","decodedBodySize"];
        function shape(e){{
            if(zero.every(k=>e[k]===0)&&e.fetchStart===e.startTime&&e.responseEnd>e.startTime)return "opaque";
            const f=e.fetchStart;
            const connection=e.domainLookupStart===f&&e.domainLookupEnd===f&&e.connectStart===f&&e.connectEnd===f
                &&e.secureConnectionStart===0;
            const response=e.requestStart>=f&&e.responseStart>e.requestStart&&e.responseEnd>=e.responseStart
                &&e.finalResponseHeadersStart===e.responseStart&&e.firstInterimResponseStart===0
                &&e.duration===e.responseEnd-e.startTime;
            if(!connection||!response)return "mixed "+JSON.stringify(e);
            if(e.redirectStart===e.startTime&&e.redirectEnd>e.redirectStart&&f===e.redirectEnd)return "redirected";
            if(e.redirectStart===0&&e.redirectEnd===0&&f>=e.startTime)return "direct";
            return "mixed "+JSON.stringify(e);
        }}
        function report(){{
            const lines=[];
            for(const [tag,url] of want){{
                const e=performance.getEntriesByName(url)[0];
                if(!e)return setTimeout(report,5);
                lines.push([tag,e.initiatorType,shape(e),e.transferSize,e.encodedBodySize,
                    e.decodedBodySize,e.responseStatus].join(" "));
            }}
            for(const l of lines)console.log(l);
        }}
        setTimeout(report,0);
        </script>"#,
        list.join(",")
    )
}

/// Script that runs `code` from a task once the page runs. A load started while the document
/// is parsed can end before the page clock starts (the first pump after the commit), and its
/// times are then all 0; every load here starts later, so that each phase is on the clock.
fn later(code: &str) -> String {
    format!("<script>setTimeout(()=>{{{code}}},0)</script>")
}

/// Loads a page on its own origin that loads the three chains of `kind` and checks the
/// reported entries.
fn run(kind: Kind, ext: &'static str) {
    big_stack(move || {
        let a = Server::start();
        let b = Server::start();
        let urls = serve(&a, &b, &kind, ext);
        let mut html = String::from("<!DOCTYPE html><body>");
        for (_, url) in &urls {
            html.push_str(&(kind.markup)(url));
        }
        html.push_str(&reporter(&urls));
        a.add("/", 200, &[("Content-Type", "text/html")], html.as_bytes());
        let mut v = view();
        v.load_url(&a.url("/"));
        let mut lines = wait(&mut v, 3);
        lines.sort();
        let len = kind.body.len();
        let sized = format!("{} {len} {len} 200", len + 300);
        let chain_sizes = if kind.mode == Mode::Cors {
            // A CORS response keeps its sizes and status once every hop allowed timing.
            sized.clone()
        } else {
            // An opaque response has no body info and status 0 (Fetch), whatever the check;
            // with timing allowed, transferSize is Resource Timing's 300 for the headers.
            "300 0 0 0".to_owned()
        };
        let opaque_status = if kind.mode == Mode::Cors { 200 } else { 0 };
        let i = kind.initiator;
        assert_eq!(
            lines,
            [
                format!("allowed {i} redirected {chain_sizes}"),
                format!("direct {i} direct {sized}"),
                format!("opaque {i} opaque 0 0 0 {opaque_status}"),
            ]
        );
    });
}

#[test]
fn images_report_timing_only_after_every_hop_allowed_it() {
    run(
        Kind {
            initiator: "img",
            mode: Mode::NoCors,
            mime: "image/png",
            body: png(),
            markup: |u| {
                later(&format!(
                    "document.body.insertAdjacentHTML('beforeend',\"<img src='{u}'>\")"
                ))
            },
        },
        "png",
    );
}

#[test]
fn stylesheets_report_timing_only_after_every_hop_allowed_it() {
    run(
        Kind {
            initiator: "link",
            mode: Mode::NoCors,
            mime: "text/css",
            body: b"p{color:blue}".to_vec(),
            markup: |u| {
                later(&format!(
                    "const l=document.createElement('link');l.rel='stylesheet';l.href='{u}';document.head.append(l)"
                ))
            },
        },
        "css",
    );
}

#[test]
fn classic_scripts_report_timing_only_after_every_hop_allowed_it() {
    run(
        Kind {
            initiator: "script",
            mode: Mode::NoCors,
            mime: "text/javascript",
            body: b"void 0;".to_vec(),
            markup: |u| {
                later(&format!(
                    "const s=document.createElement('script');s.src='{u}';document.body.append(s)"
                ))
            },
        },
        "js",
    );
}

#[test]
fn module_scripts_report_timing_only_after_every_hop_allowed_it() {
    run(
        Kind {
            initiator: "script",
            mode: Mode::Cors,
            mime: "text/javascript",
            body: b"export const x=1;".to_vec(),
            markup: |u| {
                later(&format!(
                    "const s=document.createElement('script');s.type='module';s.src='{u}';document.body.append(s)"
                ))
            },
        },
        "mjs",
    );
}

#[test]
fn fonts_report_timing_only_after_every_hop_allowed_it() {
    run(
        Kind {
            initiator: "css",
            mode: Mode::Cors,
            mime: "font/ttf",
            body: SERIF.to_vec(),
            markup: |u| {
                let family = u.rsplit('/').next().unwrap_or("f").replace('.', "-");
                later(&format!(
                    "document.body.insertAdjacentHTML('beforeend',\"<style>@font-face\
                     {{font-family:{family};src:url('{u}')}}</style>\
                     <p style='font-family:{family}'>Text</p>\")"
                ))
            },
        },
        "ttf",
    );
}

#[test]
fn fetch_reports_timing_only_after_every_hop_allowed_it() {
    run(
        Kind {
            initiator: "fetch",
            mode: Mode::Cors,
            mime: "text/plain",
            body: b"fetched body".to_vec(),
            markup: |u| later(&format!("fetch('{u}').then(r=>r.text())")),
        },
        "txt",
    );
}

#[test]
fn xhr_reports_timing_only_after_every_hop_allowed_it() {
    run(
        Kind {
            initiator: "xmlhttprequest",
            mode: Mode::Cors,
            mime: "text/plain",
            body: b"xhr body".to_vec(),
            markup: |u| {
                later(&format!(
                    "const x=new XMLHttpRequest();x.open('GET','{u}');x.send()"
                ))
            },
        },
        "xhr",
    );
}

#[test]
fn modulepreload_entries_are_link_fetches_named_by_the_requested_url() {
    big_stack(|| {
        let a = Server::start();
        a.add(
            "/m.js",
            200,
            &[("Content-Type", "text/javascript")],
            b"export {};",
        );
        let url = a.url("/m.js");
        let html = format!(
            "<!DOCTYPE html><link rel=modulepreload href='{url}'><script>\
             function report(){{const e=performance.getEntriesByType('resource');\
             if(!e.length)return setTimeout(report,5);\
             console.log(e.map(e=>[e.name,e.initiatorType,e.encodedBodySize].join(' ')).join())}}\
             setTimeout(report,0)</script>"
        );
        a.add("/", 200, &[("Content-Type", "text/html")], html.as_bytes());
        let mut v = view();
        v.load_url(&a.url("/"));
        assert_eq!(wait(&mut v, 1), [format!("{url} link 10")]);
    });
}

#[test]
fn a_page_with_an_opaque_origin_sees_no_detail_of_its_base_urls_origin() {
    big_stack(|| {
        // HTML given to `load_html` has an opaque origin, whatever its base URL. Its image,
        // sheet and font requests still name the base URL's origin, which must not make these
        // same-origin responses look timing-allowed.
        let a = Server::start();
        a.add("/i.png", 200, &[("Content-Type", "image/png")], &png());
        a.add(
            "/s.css",
            200,
            &[("Content-Type", "text/css")],
            b"p{color:red}",
        );
        let urls = [("img", a.url("/i.png")), ("link", a.url("/s.css"))];
        let mut html = String::from("<!DOCTYPE html><body>");
        html.push_str(&later(&format!(
            "document.body.insertAdjacentHTML('beforeend',\"<img src='{}'>\");\
             const l=document.createElement('link');l.rel='stylesheet';l.href='{}';\
             document.head.append(l)",
            urls[0].1, urls[1].1
        )));
        html.push_str(&reporter(&urls));
        let mut v = view();
        v.load_html(&html, lodestone::Url::parse(&a.url("/")).unwrap());
        let mut lines = wait(&mut v, 2);
        lines.sort();
        assert_eq!(
            lines,
            ["img img opaque 0 0 0 0", "link link opaque 0 0 0 0"]
        );
    });
}

#[test]
fn an_observer_gets_an_image_entry_in_the_pump_that_applies_the_image() {
    big_stack(|| {
        let a = Server::start();
        a.add("/i.png", 200, &[("Content-Type", "image/png")], &png());
        let url = a.url("/i.png");
        let mut html = String::from(
            "<!DOCTYPE html><body><script>new PerformanceObserver(l=>{for(const e of l.getEntries())\
             console.log(e.name,e.initiatorType,e.encodedBodySize)}).observe({type:'resource'})\
             </script>",
        );
        html.push_str(&later(&format!(
            "document.body.insertAdjacentHTML('beforeend',\"<img src='{url}'>\");console.log('inserted')"
        )));
        a.add("/", 200, &[("Content-Type", "text/html")], html.as_bytes());
        let mut v = view();
        v.load_url(&a.url("/"));
        assert_eq!(wait(&mut v, 1), ["inserted"]);
        // Pump until the image is applied; the observer must have run in that same pump,
        // because nothing asks the embedder for another one. The load can start and finish
        // between two checks of `pending_subresources`, so the entry itself also ends the loop.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut started = false;
        let mut lines: Vec<String> = Vec::new();
        loop {
            assert!(Instant::now() < deadline, "the image did not load");
            started |= v.pending_subresources() > 0;
            v.pump(Instant::now());
            lines.extend(v.drain_events().into_iter().filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            }));
            if v.pending_subresources() > 0 {
                started = true;
            } else if started || !lines.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(lines, [format!("{url} img {}", png().len())]);
    });
}
