//! A `<meta>` CSP a script inserts after the build applies to the subresources and frames the
//! document loads from then on (`img-src`, `style-src`, `frame-src`), in the page and in a frame
//! document. Removing the `<meta>` again does not relax it; what loaded before it stays.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use lode_net::{CancelToken, FetchError, FetchRequest, FetchResponse, Fetcher, MockFetcher};
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, LoadMode, Modifiers, View, ViewConfig,
    ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const HTML: (&str, &str) = ("Content-Type", "text/html");
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn png(c: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 4, 4);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..16).flat_map(|_| c).collect();
        writer.write_image_data(&data).unwrap();
    }
    out
}

/// The document's script, run in the page or in a frame document (`P` prefixes its URLs and
/// lines). At the first key press (a message in a frame) it inserts a `<meta>` with the policy
/// `META` (none when empty) and adds an image, a sheet and a frame; at the second it removes the
/// `<meta>` and adds three more.
const SCRIPT: &str = r#"
const P=self.P||"";
const add=(tag,attrs)=>{
    const e=document.createElement(tag);
    for(const k in attrs)e.setAttribute(k,attrs[k]);
    (tag==="link"?document.head:document.body).append(e);
};
const all=name=>{
    add("img",{src:"/"+P+name+".png"});
    add("link",{rel:"stylesheet",href:"/"+P+name+".css"});
    add("iframe",{src:"/"+P+name+".html"});
    console.log(P+name);
};
let meta=null,phase=0;
const step=()=>{
    if(phase++===0){
        if(self.META){
            meta=document.createElement("meta");
            meta.setAttribute("http-equiv","Content-Security-Policy");
            meta.setAttribute("content",self.META);
            document.head.append(meta);
        }
        all("after");
    }else{
        if(meta)meta.remove();
        all("removed");
    }
};
if(P)addEventListener("message",step);else document.addEventListener("keydown",step);
"#;

/// The document markup: a blue image and a sheet loaded at the build, then the script.
fn doc(prefix: &str, meta: &str) -> String {
    format!(
        "<head><style>body{{margin:0}}img{{display:block;width:20px;height:20px}}\
         iframe{{border:0;width:20px;height:20px}}</style>\
         <link rel=stylesheet href=/{prefix}before.css></head>\
         <body><img src=/{prefix}before.png>\
         <script>self.P='{prefix}';self.META=\"{meta}\";{SCRIPT}</script>"
    )
}

fn mock(html: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    let blue = png(BLUE);
    for p in ["", "f/"] {
        for name in ["before", "after", "removed"] {
            let base = format!("https://a.test/{p}{name}");
            mock.respond(
                &format!("{base}.png"),
                200,
                &[("Content-Type", "image/png")],
                &blue,
            );
            mock.respond(
                &format!("{base}.css"),
                200,
                &[("Content-Type", "text/css")],
                b"p{color:red}",
            );
            mock.respond(&format!("{base}.html"), 200, &[HTML], b"<p>x");
        }
    }
    mock
}

/// Pumps and paints until `line` was logged (if any) and the subresources settled.
fn settle(v: &mut View, line: Option<&str>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = line.is_none();
    let mut quiet = 0;
    while quiet < 20 && Instant::now() < deadline {
        v.pump(Instant::now());
        v.render();
        for e in v.drain_events() {
            match e {
                ViewEvent::Console { message, .. } => seen |= Some(message.as_str()) == line,
                ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
                _ => {}
            }
        }
        quiet = if seen && v.pending_subresources() == 0 {
            quiet + 1
        } else {
            0
        };
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(seen, "no {line:?}");
}

fn press(v: &mut View) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: Key::Char('a'),
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

/// Loads `html`; once it settled, presses a key twice, waiting each time for `prefix`'s script
/// to log and the loads to settle. Returns the paths requested (sorted, without duplicates).
fn run(html: &str, prefix: &str) -> (Vec<String>, View) {
    let mock = mock(html);
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut v = e.create_view_with(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    settle(&mut v, None);
    let before = format!("/{prefix}before.png");
    assert!(mock.calls().iter().any(|r| r.url.path() == before));
    for name in ["after", "removed"] {
        press(&mut v);
        settle(&mut v, Some(&format!("{prefix}{name}")));
    }
    let mut paths: Vec<String> = mock
        .calls()
        .iter()
        .map(|r| r.url.path().to_owned())
        .filter(|p| p != "/page")
        .collect();
    paths.sort();
    paths.dedup();
    (paths, v)
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 4] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    f.rgba[i..i + 4].try_into().unwrap()
}

/// The paths of `prefix`'s documents a run without a policy requests, minus the `skip` kinds.
fn expected(prefix: &str, skip: &str) -> Vec<String> {
    let mut want = vec![
        format!("/{prefix}before.css"),
        format!("/{prefix}before.png"),
    ];
    for name in ["after", "removed"] {
        for ext in ["png", "css", "html"] {
            if ext != skip {
                want.push(format!("/{prefix}{name}.{ext}"));
            }
        }
    }
    want.sort();
    want
}

const CASES: [(&str, &str); 4] = [
    ("", ""),
    ("img-src 'none'", "png"),
    ("style-src 'none'", "css"),
    ("frame-src 'none'", "html"),
];

#[test]
fn a_late_meta_csp_blocks_the_pages_later_images_sheets_and_frames() {
    big_stack(|| {
        // Every case runs; the mismatches are reported together.
        let mut wrong = Vec::new();
        for (meta, skip) in CASES {
            let (paths, mut v) = run(&doc("", meta), "");
            if paths != expected("", skip) {
                wrong.push(format!("{meta:?}: requested {paths:?}"));
            }
            // The image loaded before the `<meta>` is still shown.
            if pixel(&mut v, 5, 5) != BLUE {
                wrong.push(format!("{meta:?}: the first image is gone"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    })
}

#[test]
fn a_late_meta_csp_blocks_a_frame_documents_later_images_and_frames() {
    big_stack(|| {
        let mut wrong = Vec::new();
        for (meta, skip) in CASES {
            let inner = doc("f/", meta).replace("</script>", "<\\/script>");
            let html = format!(
                "<style>body{{margin:0}}iframe{{border:0;width:100px;height:100px}}</style>\
                 <body><script type=text/plain id=src>{inner}</script><script>\
                 const f=document.createElement('iframe');\
                 f.setAttribute('srcdoc',document.getElementById('src').textContent\
                 .replace('<\\\\/script>','<'+'/script>'));\
                 document.body.append(f);\
                 document.addEventListener('keydown',()=>f.contentWindow.postMessage('go','*'));\
                 </script>"
            );
            let (paths, mut v) = run(&html, "f/");
            // A frame collects its sheets again only after a CSSOM change, and fetches no
            // network sheet after its build (`frame_script::FrameSheets`): a `<link>` it adds
            // later is never requested, policy or not, so sheets are left out here.
            let sheets: Vec<_> = paths
                .iter()
                .filter(|p| p.ends_with(".css") && !p.contains("before"))
                .collect();
            assert!(
                sheets.is_empty(),
                "a frame fetched a later sheet: {sheets:?}"
            );
            let paths: Vec<_> = paths.into_iter().filter(|p| !p.ends_with(".css")).collect();
            let want: Vec<_> = expected("f/", skip)
                .into_iter()
                .filter(|p| !p.ends_with(".css"))
                .collect();
            if paths != want {
                wrong.push(format!("{meta:?}: requested {paths:?}"));
            }
            if pixel(&mut v, 5, 5) != BLUE {
                wrong.push(format!("{meta:?}: the first image is gone"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    })
}

/// The image cache answers a new `<img>` for a URL already decoded only while the policy in
/// force still allows it: before a late `img-src 'none'` the copy shows (and nothing is fetched
/// again), after it a new element gets no image although the bytes are cached.
#[test]
fn a_late_meta_csp_blocks_a_cached_image_for_a_new_element() {
    big_stack(|| {
        let html = "<head><style>body{margin:0}img{display:block;width:20px;height:20px}</style>\
             </head><body><img src=/before.png><script>\
             let phase=0;\
             const img=()=>{const i=document.createElement('img');\
             i.setAttribute('src','/before.png');document.body.append(i);};\
             document.addEventListener('keydown',()=>{\
             if(phase++===0){img();console.log('copy');return;}\
             const m=document.createElement('meta');\
             m.setAttribute('http-equiv','Content-Security-Policy');\
             m.setAttribute('content',\"img-src 'none'\");\
             document.head.append(m);img();console.log('blocked');});\
             </script>";
        let mock = mock(html);
        let e = Engine::new(EngineConfig {
            scripting: true,
            ..EngineConfig::default()
        });
        let mut v = e.create_view_with(
            ViewConfig {
                width: 200,
                height: 200,
                scale_factor: 1.0,
            },
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock.clone()),
                policy: None,
            },
        );
        v.set_load_mode(LoadMode::Deferred);
        v.load_url(PAGE);
        settle(&mut v, None);
        assert_eq!(pixel(&mut v, 5, 5), BLUE, "the first image");
        press(&mut v);
        settle(&mut v, Some("copy"));
        assert_eq!(
            pixel(&mut v, 5, 25),
            BLUE,
            "the cached copy before the meta"
        );
        press(&mut v);
        settle(&mut v, Some("blocked"));
        assert_eq!(pixel(&mut v, 5, 5), BLUE, "the first image stays");
        assert_eq!(pixel(&mut v, 5, 25), BLUE, "the copy stays");
        assert_ne!(pixel(&mut v, 5, 45), BLUE, "a new element after the meta");
        let fetched = mock
            .calls()
            .iter()
            .filter(|r| r.url.path() == "/before.png")
            .count();
        assert_eq!(fetched, 1, "the image is fetched once");
    })
}

/// A fetcher that answers from `inner`, holding requests for `held` until `open` is set.
struct Held {
    inner: Arc<MockFetcher>,
    held: &'static str,
    started: AtomicBool,
    open: AtomicBool,
}

impl Fetcher for Held {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path() == self.held {
            self.started.store(true, Ordering::SeqCst);
            let end = Instant::now() + Duration::from_secs(10);
            while !self.open.load(Ordering::SeqCst) && Instant::now() < end {
                if cancel.is_cancelled() {
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.inner.fetch(req, cancel)
    }
}

/// A page whose script runs `steps[i]` (JavaScript statements) at the i-th key press and then
/// logs `step i`. Helpers: `img(src)` appends an image, `video(poster)` a video with a poster,
/// `meta(policy)` a `<meta>` CSP. Images and videos are 20 x 20 blocks, top to bottom.
fn stepped(head: &str, body: &str, steps: &[&str]) -> String {
    let steps: Vec<String> = steps.iter().map(|s| format!("()=>{{{s}}}")).collect();
    format!(
        "<head>{head}<style>body{{margin:0}}img,video{{display:block;width:20px;height:20px}}</style>\
         </head><body>{body}<script>\
         const img=src=>{{const i=document.createElement('img');i.setAttribute('src',src);document.body.append(i);}};\
         const video=p=>{{const v=document.createElement('video');v.setAttribute('poster',p);document.body.append(v);}};\
         const meta=c=>{{const m=document.createElement('meta');m.setAttribute('http-equiv','Content-Security-Policy');\
         m.setAttribute('content',c);document.head.append(m);}};\
         const steps=[{}];let i=0;\
         document.addEventListener('keydown',()=>{{steps[i++]();console.log('step '+i);}});\
         </script>",
        steps.join(",")
    )
}

fn stepped_view(fetcher: Arc<dyn Fetcher>) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut v = e.create_view_with(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    v
}

/// The pixels of the first `n` 20 x 20 blocks.
fn blocks(v: &mut View, n: usize) -> Vec<[u8; 4]> {
    (0..n).map(|i| pixel(v, 5, i * 20 + 5)).collect()
}

fn blue_png(mock: &MockFetcher, url: &str) {
    mock.respond(url, 200, &[("Content-Type", "image/png")], &png(BLUE));
}

#[test]
fn a_cached_upgraded_image_is_checked_as_it_was_fetched() {
    big_stack(|| {
        // An `http:` image on the `https:` page is upgraded; `img-src https:` allowed the
        // upgraded fetch, so it allows a second element of the same URL too.
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML, ("Content-Security-Policy", "img-src https:")],
            stepped(
                "",
                "<img src=http://a.test/u.png>",
                &["img('http://a.test/u.png')"],
            )
            .as_bytes(),
        );
        blue_png(&mock, "https://a.test/u.png");
        let mut v = stepped_view(mock);
        settle(&mut v, None);
        assert_eq!(blocks(&mut v, 1), [BLUE], "the upgraded image");
        press(&mut v);
        settle(&mut v, Some("step 1"));
        assert_eq!(blocks(&mut v, 2), [BLUE, BLUE], "the second element");
    })
}

#[test]
fn a_late_meta_csp_refuses_a_new_element_joining_a_fetch_in_flight() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            stepped(
                "",
                "<img src=/slow.png>",
                &["meta(\"img-src 'none'\");img('/slow.png')"],
            )
            .as_bytes(),
        );
        blue_png(&mock, "https://a.test/slow.png");
        let held = Arc::new(Held {
            inner: Arc::clone(&mock),
            held: "/slow.png",
            started: AtomicBool::new(false),
            open: AtomicBool::new(false),
        });
        let mut v = stepped_view(held.clone());
        // The fetch starts (before the `<meta>`) and is held.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !held.started.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the image fetch never started");
            v.pump(Instant::now());
            v.render();
            std::thread::sleep(Duration::from_millis(2));
        }
        press(&mut v);
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = false;
        while !seen {
            assert!(Instant::now() < deadline, "no step");
            v.pump(Instant::now());
            v.render();
            seen = v
                .drain_events()
                .iter()
                .any(|e| matches!(e, ViewEvent::Console { message, .. } if message == "step 1"));
        }
        for _ in 0..10 {
            v.pump(Instant::now());
            v.render();
        }
        assert_eq!(v.pending_subresources(), 1, "still in flight");
        held.open.store(true, Ordering::SeqCst);
        settle(&mut v, None);
        assert_eq!(
            pixel(&mut v, 5, 5),
            BLUE,
            "the element that started the fetch"
        );
        assert_ne!(
            pixel(&mut v, 5, 25),
            BLUE,
            "the element that joined after the meta"
        );
    })
}

#[test]
fn a_late_meta_csp_refuses_a_new_poster_but_keeps_one_shown() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            stepped(
                "",
                "<img src=/p.png>",
                &[
                    "video('/p.png')",
                    "meta(\"img-src 'none'\");video('/p.png')",
                ],
            )
            .as_bytes(),
        );
        blue_png(&mock, "https://a.test/p.png");
        let mut v = stepped_view(mock);
        settle(&mut v, None);
        press(&mut v);
        settle(&mut v, Some("step 1"));
        assert_eq!(blocks(&mut v, 2), [BLUE, BLUE], "a poster before the meta");
        press(&mut v);
        settle(&mut v, Some("step 2"));
        let got = blocks(&mut v, 3);
        assert_eq!(
            got[..2],
            [BLUE, BLUE],
            "the image and the first poster stay"
        );
        assert_ne!(got[2], BLUE, "a poster after the meta");
    })
}

#[test]
fn a_late_meta_csp_checks_the_redirect_hops_of_a_cached_image() {
    big_stack(|| {
        // `/r.png` redirects to b.test, which the build-time policy allows and the late one
        // does not: a new element of `/r.png` gets nothing, while one of `/own.png` (never
        // redirected) still shows.
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            stepped(
                r#"<meta http-equiv=Content-Security-Policy content="img-src 'self' https://b.test">"#,
                "<img src=/r.png><img src=/own.png>",
                &["meta(\"img-src 'self'\");img('/r.png');img('/own.png')"],
            )
            .as_bytes(),
        );
        mock.respond(
            "https://a.test/r.png",
            302,
            &[("Location", "https://b.test/x.png")],
            b"",
        );
        blue_png(&mock, "https://b.test/x.png");
        blue_png(&mock, "https://a.test/own.png");
        let mut v = stepped_view(mock);
        settle(&mut v, None);
        assert_eq!(blocks(&mut v, 2), [BLUE, BLUE], "both before the meta");
        press(&mut v);
        settle(&mut v, Some("step 1"));
        let got = blocks(&mut v, 4);
        assert_eq!(got[..2], [BLUE, BLUE], "what was shown stays");
        assert_ne!(got[2], BLUE, "the redirected image after the meta");
        assert_eq!(got[3], BLUE, "the same-origin image after the meta");
    })
}
