//! A `<meta>` CSP a script inserts after the build applies to the subresources and frames the
//! document loads from then on (`img-src`, `style-src`, `frame-src`), in the page and in a frame
//! document. Removing the `<meta>` again does not relax it; what loaded before it stays.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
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
