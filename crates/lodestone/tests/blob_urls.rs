//! `blob:` URLs: `URL.createObjectURL` / `revokeObjectURL` on the per-document core store
//! (`lode_net::blob`), and the loaders that accept them (Fetch, XHR, `<img>`, CSS images).
//! Foreign, opaque, revoked and CSP-refused URLs fail; navigation to `blob:` is refused.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const HTML: (&str, &str) = ("Content-Type", "text/html");
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view(mock: Arc<MockFetcher>, deferred: bool) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = e.create_view_with(
        ViewConfig {
            width: 200,
            height: 200,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    if deferred {
        v.set_load_mode(LoadMode::Deferred);
    }
    v.load_url(PAGE);
    v
}

fn page(html: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    mock
}

fn console(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
            _ => None,
        })
        .collect()
}

/// Pumps until `lines` console lines arrived (or a few seconds passed), then a little longer.
fn wait(v: &mut View, lines: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut out = console(&v.drain_events());
    while out.len() < lines && Instant::now() < deadline {
        v.pump(Instant::now());
        out.extend(console(&v.drain_events()));
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..20 {
        v.pump(Instant::now());
        out.extend(console(&v.drain_events()));
        std::thread::sleep(Duration::from_millis(1));
    }
    out
}

fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_unstable();
    lines
}

fn png(c: [u8; 4]) -> String {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 4, 4);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..16).flat_map(|_| c).collect();
        writer.write_image_data(&data).unwrap();
    }
    BASE64_STANDARD.encode(out)
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 4] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    f.rgba[i..i + 4].try_into().unwrap()
}

#[test]
fn fetch_and_xhr_read_live_urls_and_fail_revoked_and_foreign_ones() {
    big_stack(|| {
        let mut v = view(page("<p>page"), false);
        wait(&mut v, 0);
        assert!(v.evaluate_script(
            r#"const u=URL.createObjectURL(new Blob(["hello"],{type:"Text/Plain"}));
            console.log("url", u.startsWith("blob:https://a.test/"), u.length);
            const fail=tag=>e=>console.log(tag, e.name);
            fetch(u+'#frag').then(r=>r.text().then(t=>
                console.log("fetch", r.status, r.headers.get("content-type"), r.url===u, t)));
            const x=new XMLHttpRequest();
            x.open("GET",u);
            x.onload=()=>console.log("xhr", x.status, x.responseText);
            x.send();
            // Revoked before the fetch.
            const r1=URL.createObjectURL(new Blob(["x"]));
            URL.revokeObjectURL(r1);
            fetch(r1).then(()=>console.log("revoked ok"),fail("revoked"));
            // Revoked after the fetch was queued, before it was delivered.
            const r2=URL.createObjectURL(new Blob(["x"]));
            const queued=fetch(r2);
            URL.revokeObjectURL(r2);
            queued.then(()=>console.log("queued ok"),fail("queued"));
            // The same UUID under another origin, and an unknown UUID.
            fetch("blob:https://b.test/"+u.slice(20)).then(()=>console.log("foreign ok"),fail("foreign"));
            fetch("blob:https://a.test/00000000-0000-4000-8000-000000000000")
                .then(()=>console.log("unknown ok"),fail("unknown"));
            // Only GET.
            fetch(u,{method:"POST",body:"x"}).then(()=>console.log("post ok"),fail("post"));
            URL.revokeObjectURL("not a url"); URL.revokeObjectURL("https://a.test/");
            try{URL.createObjectURL("text")}catch(e){console.log("not a blob", e.name)}"#
        ));
        assert_eq!(
            sorted(wait(&mut v, 9)),
            [
                "fetch 200 text/plain true hello",
                "foreign TypeError",
                "not a blob TypeError",
                "post TypeError",
                "queued TypeError",
                "revoked TypeError",
                "unknown TypeError",
                "url true 56",
                "xhr 200 hello",
            ]
        );
    })
}

#[test]
fn the_store_is_capped_and_freed_by_revocation() {
    big_stack(|| {
        let mut v = view(page("<p>page"), false);
        wait(&mut v, 0);
        assert!(v.evaluate_script(
            r#"const b=new Blob(["x"]), urls=[];
            try{for(;;)urls.push(URL.createObjectURL(b))}catch(e){console.log(urls.length, e.name)}
            URL.revokeObjectURL(urls[0]);
            console.log(typeof URL.createObjectURL(b));"#
        ));
        assert_eq!(wait(&mut v, 2), ["256 QuotaExceededError", "string"]);
        // A navigation drops the store: the old document's URLs are gone.
        assert!(v.evaluate_script(r#"console.log(urls[1])"#));
        let old = wait(&mut v, 1).remove(0);
        v.load_url(PAGE);
        wait(&mut v, 0);
        assert!(v.evaluate_script(&format!(
            r#"fetch("{old}").then(()=>console.log("ok"),e=>console.log(e.name));
            const urls=[];for(let i=0;i<256;i++)urls.push(URL.createObjectURL(new Blob(["y"])));
            console.log(urls.length)"#
        )));
        assert_eq!(sorted(wait(&mut v, 2)), ["256", "TypeError"]);
    })
}

const IMG_PAGE: &str = r#"<style>body{margin:0}img,div{display:block;width:50px;height:50px}</style>
<img id=i><div id=d></div>
<script>
const bytes=Uint8Array.from(atob("PNG"),c=>c.charCodeAt(0));
const u=URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
document.getElementById("i").setAttribute("src",u);
document.getElementById("d").style.backgroundImage="url("+u+")";
fetch(u).then(()=>console.log("fetched"),e=>console.log("fetch", e.name));
</script>"#;

fn image_page(csp: &str) -> View {
    let html = format!(
        r#"<meta http-equiv="Content-Security-Policy" content="{csp}">{}"#,
        IMG_PAGE.replace("PNG", &png(BLUE))
    );
    view(page(&html), true)
}

#[test]
fn blob_images_render_in_img_and_css() {
    big_stack(|| {
        let mut v = image_page("img-src blob:; connect-src blob:");
        assert_eq!(wait(&mut v, 1), ["fetched"]);
        assert_eq!(pixel(&mut v, 10, 10), BLUE, "<img src=blob:>");
        assert_eq!(pixel(&mut v, 10, 60), BLUE, "background-image: url(blob:)");
        // New uses: a fresh URL renders; the decoded URL once revoked, and a URL revoked
        // before any use, do not. The image already showing keeps its picture.
        assert!(v.evaluate_script(
            r#"const add=(src,top)=>{const i=document.createElement("img");
                i.setAttribute("src",src);
                i.setAttribute("style","position:absolute;left:100px;top:"+top+"px");
                document.body.append(i);};
            const fresh=URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
            const early=URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
            URL.revokeObjectURL(early);
            URL.revokeObjectURL(u);
            add(fresh,0);add(u,60);add(early,120);"#
        ));
        wait(&mut v, 0);
        assert_eq!(pixel(&mut v, 110, 10), BLUE, "a fresh URL");
        assert_eq!(pixel(&mut v, 110, 70), WHITE, "revoked after its first use");
        assert_eq!(pixel(&mut v, 110, 130), WHITE, "revoked before any use");
        assert_eq!(
            pixel(&mut v, 10, 10),
            BLUE,
            "the first image keeps its picture"
        );
    })
}

#[test]
fn csp_refuses_blob_urls_without_an_explicit_blob_source() {
    big_stack(|| {
        // `'self'` and `*` do not match `blob:`.
        let mut v = image_page("img-src 'self' *; connect-src 'self' *");
        assert_eq!(wait(&mut v, 1), ["fetch TypeError"]);
        assert_eq!(pixel(&mut v, 10, 10), WHITE);
        assert_eq!(pixel(&mut v, 10, 60), WHITE);
    })
}

#[test]
fn frames_have_their_own_stores_and_opaque_frames_none() {
    big_stack(|| {
        let mock = page(
            r#"<iframe id=b src="https://b.test/frame"></iframe>
            <iframe id=s sandbox="allow-scripts" srcdoc="<script>
                try{URL.createObjectURL(new Blob(['x']))}catch(e){console.log('sandbox create', e.name)}
                onmessage=e=>fetch(e.data).then(()=>console.log('sandbox ok'),e=>console.log('sandbox fetch', e.name));
            </script>"></iframe>
            <iframe id=same srcdoc="<script>
                onmessage=e=>fetch(e.data).then(()=>console.log('same-origin frame ok'),e=>console.log('same-origin frame fetch', e.name));
            </script>"></iframe>
            <script>
            const mine=URL.createObjectURL(new Blob(["page"]));
            onmessage=e=>fetch(e.data).then(()=>console.log("page ok"),e=>console.log("page fetch", e.name));
            for(const f of document.querySelectorAll("iframe"))
                f.onload=()=>f.contentWindow.postMessage(mine,"*");
            </script>"#,
        );
        mock.respond(
            "https://b.test/frame",
            200,
            &[HTML],
            br#"<script>
            const own=URL.createObjectURL(new Blob(["frame"]));
            fetch(own).then(r=>r.text()).then(t=>console.log("frame own", t));
            onmessage=e=>{
                fetch(e.data).then(()=>console.log("frame ok"),e=>console.log("frame fetch", e.name));
                parent.postMessage(own,"*");
            };
            </script>"#,
        );
        let mut v = view(mock, true);
        assert_eq!(
            sorted(wait(&mut v, 6)),
            [
                "frame fetch TypeError",
                "frame own frame",
                "page fetch TypeError",
                "same-origin frame fetch TypeError",
                "sandbox create SecurityError",
                "sandbox fetch TypeError",
            ]
        );
    })
}

#[test]
fn navigation_to_blob_urls_is_refused() {
    big_stack(|| {
        let mock = page("<p>page");
        mock.respond("https://a.test/other", 200, &[HTML], b"<p>other");
        let mut v = view(mock, false);
        wait(&mut v, 0);
        assert!(v.evaluate_script(
            r#"const u=URL.createObjectURL(new Blob(["<p>x"],{type:"text/html"}));
            location.href=u;"#
        ));
        wait(&mut v, 0);
        assert_eq!(v.url().map(|u| u.as_str()), Some(PAGE));
        assert!(v.evaluate_script(r#"console.log(location.href)"#));
        assert_eq!(wait(&mut v, 1), [PAGE]);
        // The control: the same navigation to an http(s) URL goes ahead.
        assert!(v.evaluate_script(r#"location.href="/other""#));
        wait(&mut v, 0);
        assert_eq!(v.url().map(|u| u.as_str()), Some("https://a.test/other"));
    })
}

/// Inserts a script, a stylesheet and a frame whose URLs `make(text, type, name)` returns.
const INSERT: &str = r#"const s=document.createElement("script");
s.setAttribute("src",make("console.log('script ran')","text/javascript","s.js"));
document.body.append(s);
const l=document.createElement("link");
l.setAttribute("rel","stylesheet");
l.setAttribute("href",make("html,body{background:blue}","text/css","s.css"));
document.head.append(l);
const f=document.createElement("iframe");
f.setAttribute("style","width:10px;height:10px;border:0");
f.setAttribute("src",make("<script>console.log('frame ran')<\/script>","text/html","f.html"));
document.body.append(f);"#;

fn insert(make: &str) -> (Vec<String>, [u8; 4]) {
    let mock = page(r#"<style>body{margin:0}</style><p>page"#);
    let css = ("Content-Type", "text/css");
    let js = ("Content-Type", "text/javascript");
    mock.respond(
        "https://a.test/s.js",
        200,
        &[js],
        b"console.log('script ran')",
    )
    .respond(
        "https://a.test/s.css",
        200,
        &[css],
        b"html,body{background:blue}",
    )
    .respond(
        "https://a.test/f.html",
        200,
        &[HTML],
        b"<script>console.log('frame ran')</script>",
    );
    let mut v = view(mock, true);
    wait(&mut v, 0);
    assert!(v.evaluate_script(&format!("const make={make};{INSERT}")));
    let mut lines = wait(&mut v, 2);
    lines.sort_unstable();
    (lines, pixel(&mut v, 150, 190))
}

#[test]
fn scripts_stylesheets_and_frames_refuse_blob_urls() {
    big_stack(|| {
        // The control: the same insertions with same-origin http(s) URLs load.
        let (lines, color) = insert("(text,type,name)=>name");
        assert_eq!(lines, ["frame ran", "script ran"]);
        assert_eq!(color, BLUE);
        // With `blob:` URLs of the document's own store, none of them loads.
        let (lines, color) = insert("(text,type)=>URL.createObjectURL(new Blob([text],{type}))");
        assert!(lines.is_empty(), "{lines:?}");
        assert_eq!(color, WHITE);
    })
}
