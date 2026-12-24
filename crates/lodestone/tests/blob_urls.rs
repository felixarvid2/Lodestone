//! `blob:` URLs: `URL.createObjectURL` / `revokeObjectURL` on the per-document core store
//! (`lode_net::blob`), and the loaders that accept them (Fetch, XHR, `<img>`, CSS images,
//! classic and module scripts, stylesheets, fonts and `FontFace` objects; frames are in
//! `blob_frames.rs`). Foreign, opaque, revoked and CSP-refused URLs fail; navigation of the
//! view to `blob:` is refused.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, LoadMode, Url, View, ViewConfig, ViewEvent, ViewServices,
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
fn scripts_stylesheets_and_frames_load_own_blob_urls() {
    big_stack(|| {
        // The control: the same insertions with same-origin http(s) URLs load.
        let (lines, color) = insert("(text,type,name)=>name");
        assert_eq!(lines, ["frame ran", "script ran"]);
        assert_eq!(color, BLUE);
        // With `blob:` URLs of the document's own store, the script runs, the sheet applies
        // and the frame loads (see `blob_frames.rs` for the frame rules).
        let (lines, color) = insert("(text,type)=>URL.createObjectURL(new Blob([text],{type}))");
        assert_eq!(lines, ["frame ran", "script ran"]);
        assert_eq!(color, BLUE);
    })
}

/// `sha256` of `console.log('ok')`.
const HASH: &str = "sha256-z45zR03J8fjhB+XZI75tfFNuEulXqY6Qn0ZMYwFwVws=";

/// Inserts classic and module scripts with `blob:` URLs (live, revoked, typed or not, with
/// SRI); each logs its name when it runs and `error <id>` when it fails.
const BLOB_SCRIPTS: &str = r#"<body><script>
const js=(t,type="text/javascript")=>URL.createObjectURL(new Blob([t],{type}));
const add=(id,src,attrs={})=>{
    const s=document.createElement("script");
    for(const k in attrs)s.setAttribute(k,attrs[k]);
    s.onerror=()=>console.log("error "+id);
    s.setAttribute("src",src);
    document.body.append(s);
};
add("classic",js("console.log('classic')"));
add("untyped",js("console.log('untyped')",""));
add("plain",js("console.log('plain')","text/plain"));
add("module",js("console.log('module',import.meta.url.startsWith('blob:https://a.test/'))"),{type:"module"});
add("untyped-module",js("console.log('untyped module')",""),{type:"module"});
add("sri",js("console.log('ok')"),{integrity:"HASH"});
add("bad-sri",js("console.log('bad')"),{integrity:"HASH"});
const gone=js("console.log('revoked')");URL.revokeObjectURL(gone);
add("revoked",gone);
add("errors",js("try{null.x}catch(e){console.log('caught')}throw new Error('own')"));
const dep=js("export const v='dep'");
add("importer",js(`import {v} from "${dep}";console.log("static "+v);
    import("${dep}").then(m=>console.log("dynamic "+m.v))`),{type:"module"});
onerror=(m,f,l,c)=>{console.log("window "+m+" "+l+":"+c+" "+f.startsWith("blob:https://a.test/"));return true};
</script>"#;

fn blob_scripts(csp: &str, lines: usize) -> Vec<String> {
    let html = format!(
        r#"<meta http-equiv="Content-Security-Policy" content="{csp}">{}"#,
        BLOB_SCRIPTS.replace("HASH", HASH)
    );
    let mut v = view(page(&html), true);
    sorted(wait(&mut v, lines))
}

#[test]
fn blob_scripts_run_from_the_own_store_under_csp_types_and_sri() {
    big_stack(|| {
        assert_eq!(
            blob_scripts("script-src 'unsafe-inline' blob:", 12),
            [
                "caught",
                "classic",
                "dynamic dep",
                "error bad-sri",
                "error plain",
                "error revoked",
                "error untyped-module",
                "module true",
                "ok",
                "static dep",
                "untyped",
                // Same-origin with the document: the error is not muted, and its position
                // names the script's `blob:` URL (its `filename`).
                "window Error: own 1:58 true",
            ]
        );
        // `'self'`, `*` and `default-src` without `blob:` refuse every one of them.
        for csp in [
            "script-src 'unsafe-inline' 'self' *",
            "default-src 'unsafe-inline' 'self' https://a.test",
        ] {
            assert_eq!(
                blob_scripts(csp, 10),
                [
                    "error bad-sri",
                    "error classic",
                    "error errors",
                    "error importer",
                    "error module",
                    "error plain",
                    "error revoked",
                    "error sri",
                    "error untyped",
                    "error untyped-module",
                ],
                "{csp}"
            );
        }
    })
}

#[test]
fn frames_cannot_run_blob_scripts_of_their_parent() {
    big_stack(|| {
        let mock = page(
            r#"<body><script>
            const mine=URL.createObjectURL(new Blob(["console.log('parent script in frame')"],{type:"text/javascript"}));
            const f=document.createElement("iframe");
            f.setAttribute("srcdoc",`<script>
                const run=(tag,src)=>{const s=document.createElement('script');
                    s.onerror=()=>console.log(tag+' error');s.src=src;document.documentElement.append(s);};
                run('own',URL.createObjectURL(new Blob(["console.log('frame own')"],{type:'text/javascript'})));
                console.log('${mine}'.slice(0,20));run('parent','${mine}');
            <\/script>`);
            document.body.append(f);
            </script>"#,
        );
        let mut v = view(mock, true);
        assert_eq!(
            sorted(wait(&mut v, 3)),
            ["blob:https://a.test/", "frame own", "parent error"]
        );
    })
}

/// A page whose rows `#a`, `#b` and `#c` (20 px high each) a `blob:` sheet may colour.
const BLOB_SHEETS: &str = r##"<style>body{margin:0}div{height:20px}</style>
<div id=a></div><div id=b></div><div id=c></div><div id=d></div>
<script>
const css=(t,type="text/css")=>URL.createObjectURL(new Blob([t],{type}));
const link=href=>{const l=document.createElement("link");
    l.setAttribute("rel","stylesheet");l.setAttribute("href",href);
    document.head.append(l);return l;};
const u=css("#a{background:blue}");
const first=link(u);
link(css("#b{background:blue}","text/plain"));
link(css("#c{background:blue}",""));
link(css("@import url("+css("#d{background:blue}")+");"));
</script>"##;

fn sheet_page(csp: &str) -> View {
    let html =
        format!(r#"<meta http-equiv="Content-Security-Policy" content="{csp}">{BLOB_SHEETS}"#);
    view(page(&html), true)
}

#[test]
fn blob_stylesheets_apply_from_the_own_store_under_csp() {
    big_stack(|| {
        let mut v = sheet_page("style-src 'unsafe-inline' blob:");
        wait(&mut v, 0);
        assert_eq!(pixel(&mut v, 10, 10), BLUE, "text/css");
        assert_eq!(pixel(&mut v, 10, 30), WHITE, "text/plain");
        assert_eq!(pixel(&mut v, 10, 50), BLUE, "no type");
        assert_eq!(pixel(&mut v, 10, 70), BLUE, "@import");
        // Same-origin with the document: script reads the rules.
        assert!(v.evaluate_script(r#"console.log(first.sheet.cssRules[0].cssText)"#));
        assert_eq!(wait(&mut v, 1), ["#a { background: blue; }"]);
        // Revoked: the link that loaded it keeps its sheet through a new collection, a new
        // link of the same URL gets nothing.
        assert!(v.evaluate_script(
            r##"URL.revokeObjectURL(u);
            const s=document.createElement("style");s.textContent="#b{color:red}";
            document.head.append(s);"##
        ));
        wait(&mut v, 0);
        assert_eq!(pixel(&mut v, 10, 10), BLUE, "kept after revocation");
        assert!(v.evaluate_script(r#"first.remove();link(u);"#));
        wait(&mut v, 0);
        assert_eq!(pixel(&mut v, 10, 10), WHITE, "a new use of a revoked URL");
        // `'self'`, `*` and `default-src` without `blob:` refuse them.
        for csp in [
            "style-src 'unsafe-inline' 'self' *",
            "default-src 'unsafe-inline' 'self' https://a.test",
        ] {
            let mut v = sheet_page(csp);
            wait(&mut v, 0);
            assert_eq!(pixel(&mut v, 10, 10), WHITE, "{csp}");
            assert_eq!(pixel(&mut v, 10, 50), WHITE, "{csp}");
            assert_eq!(pixel(&mut v, 10, 70), WHITE, "{csp}");
        }
    })
}

/// A frame document that makes a `blob:` image of its own (if it can), shows it, sends the URL
/// to its parent, and shows a URL sent to it in a second image; the third image gets the
/// frame's own URL in the same handler (the control: a source set there is loaded).
const FRAME_IMG: &str = r#"<style>body{margin:0}img{display:block;width:50px;height:50px}</style>
<img id=own><img id=sent><img id=late>
<script>
const bytes=Uint8Array.from(atob("PNG"),c=>c.charCodeAt(0));
let u="";
try{
    u=URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
    document.getElementById("own").setAttribute("src",u);
    parent.postMessage(u,"*");
    console.log(document.title, "created");
}catch(e){console.log(document.title, "create", e.name)}
onmessage=e=>{
    document.getElementById("sent").setAttribute("src",e.data);
    if(u)document.getElementById("late").setAttribute("src",u);
    console.log(document.title, "sent");
};
</script>"#;

#[test]
fn frames_show_blob_images_of_their_own_store_only() {
    big_stack(|| {
        // Frames side by side (50 px wide, 150 px high: their own image, the one the page
        // sent, their own again), the page's images below them.
        let mock = page(
            r#"<style>body{margin:0}iframe{border:0;width:50px;height:150px;float:left}
            img{display:block;width:50px;height:50px;float:left}</style>
            <iframe src="/f1"></iframe><iframe src="/f2"></iframe>
            <iframe sandbox="allow-scripts" src="/f3"></iframe>
            <div style="clear:both"></div><img id=a><img id=b>
            <script>
            const bytes=Uint8Array.from(atob("PNG"),c=>c.charCodeAt(0));
            const mine=URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
            document.getElementById("a").setAttribute("src",mine);
            onmessage=e=>{
                document.getElementById("b").setAttribute("src",e.data);
                console.log("page got", e.data.startsWith("blob:https://a.test/"));
            };
            for(const f of document.querySelectorAll("iframe"))
                f.onload=()=>f.contentWindow.postMessage(mine,"*");
            </script>"#
                .replace("PNG", &png(BLUE))
                .as_str(),
        );
        let blue = png(BLUE);
        for (path, title, csp) in [
            ("/f1", "f1", ""),
            // Its own URL, refused by the frame's CSP (`'self'` does not match `blob:`).
            (
                "/f2",
                "f2",
                "<meta http-equiv=Content-Security-Policy content=\"img-src 'self'\">",
            ),
            ("/f3", "f3", ""),
        ] {
            mock.respond(
                &format!("https://a.test{path}"),
                200,
                &[HTML],
                format!(
                    "{csp}<title>{title}</title>{}",
                    FRAME_IMG.replace("PNG", &blue)
                )
                .as_bytes(),
            );
        }
        let mut v = view(mock, true);
        let lines = sorted(wait(&mut v, 8));
        assert!(lines.contains(&"page got true".to_owned()), "{lines:?}");
        assert!(
            lines.contains(&"f3 create SecurityError".to_owned()),
            "{lines:?}"
        );
        for f in ["f1", "f2", "f3"] {
            assert!(lines.contains(&format!("{f} sent")), "{lines:?}");
        }
        assert_eq!(pixel(&mut v, 10, 10), BLUE, "a frame's own blob: URL");
        assert_eq!(pixel(&mut v, 10, 60), WHITE, "the page's URL in a frame");
        assert_eq!(
            pixel(&mut v, 60, 10),
            WHITE,
            "the frame's CSP refuses blob:"
        );
        assert_eq!(pixel(&mut v, 60, 60), WHITE, "the page's URL in a frame");
        assert_eq!(
            pixel(&mut v, 110, 10),
            WHITE,
            "a sandboxed frame has no store"
        );
        assert_eq!(
            pixel(&mut v, 110, 60),
            WHITE,
            "the page's URL in a sandboxed frame"
        );
        assert_eq!(
            pixel(&mut v, 10, 110),
            BLUE,
            "the frame's own URL set by its script"
        );
        assert_eq!(
            pixel(&mut v, 60, 110),
            WHITE,
            "the frame's CSP, set by its script"
        );
        assert_eq!(pixel(&mut v, 10, 160), BLUE, "the page's own URL");
        assert_eq!(pixel(&mut v, 60, 160), WHITE, "a frame's URL in the page");
    })
}

#[test]
fn own_blob_images_keep_a_canvas_origin_clean() {
    big_stack(|| {
        let mock = page(IMG_PAGE.replace("PNG", &png(BLUE)).as_str());
        mock.respond(
            "https://b.test/x.png",
            200,
            &[("Content-Type", "image/png")],
            &BASE64_STANDARD.decode(png(BLUE)).unwrap(),
        );
        let mut v = view(mock, true);
        assert_eq!(wait(&mut v, 1), ["fetched"]);
        const DRAW: &str = r#"function draw(img){
            const a=document.createElement("canvas"),b=document.createElement("canvas");
            a.width=a.height=b.width=b.height=2;
            const out=[];
            try{a.getContext("2d").drawImage(img,0,0)}catch(e){return e.name}
            b.getContext("2d").drawImage(a,0,0);
            for(const c of [a,b]){
                try{out.push(c.getContext("2d").getImageData(0,0,1,1).data.join("/"))}catch(e){out.push(e.name)}
                try{out.push(c.toDataURL().startsWith("data:image/png"))}catch(e){out.push(e.name)}
            }
            return out.join(" ");
        }
        const img=document.getElementById("i");"#;
        assert!(v.evaluate_script(&format!(r#"{DRAW} console.log(draw(img))"#)));
        let clean = "0/0/255/255 true 0/0/255/255 true";
        assert_eq!(wait(&mut v, 1), [clean]);
        // Revoked after the decode: the image showing it was still decoded from the
        // document's own store, so it stays clean. A new image of the revoked URL is broken.
        assert!(v.evaluate_script(
            r#"URL.revokeObjectURL(u);
            const again=document.createElement("img");
            again.setAttribute("src",u);
            document.body.append(again);"#
        ));
        wait(&mut v, 0);
        assert!(v.evaluate_script(r#"console.log(draw(img));console.log(draw(again))"#));
        assert_eq!(wait(&mut v, 2), [clean, "InvalidStateError"]);
        // The control: a cross-origin image still taints.
        assert!(v.evaluate_script(
            r#"const x=document.createElement("img");
            x.onload=()=>console.log("loaded");
            x.setAttribute("src","https://b.test/x.png");
            document.body.append(x);"#
        ));
        // Wait for the load event: the fetch may not have started by the first pump.
        assert_eq!(wait(&mut v, 1), ["loaded"]);
        assert!(v.evaluate_script(r#"console.log(draw(x))"#));
        assert_eq!(
            wait(&mut v, 1),
            ["SecurityError SecurityError SecurityError SecurityError"]
        );
    })
}

const FONT: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");

/// A page that fetches a font, declares it from a `blob:` URL (revoked first when `revoke`)
/// and uses it; returns the font loader's (loaded, failed) counts.
fn blob_font(csp: &str, revoke: bool) -> (usize, usize) {
    let html = format!(
        r#"<meta http-equiv="Content-Security-Policy" content="{csp}">
        <body><p style="font-family:W">text</p><script>
        fetch("/f.ttf").then(r=>r.blob()).then(b=>{{
            const u=URL.createObjectURL(b);
            if({revoke})URL.revokeObjectURL(u);
            const s=document.createElement("style");
            s.textContent="@font-face{{font-family:W;src:url("+u+")}}";
            document.head.append(s);
            console.log("declared");
        }});
        </script>"#
    );
    let mock = page(&html);
    mock.respond(
        "https://a.test/f.ttf",
        200,
        &[("Content-Type", "font/ttf")],
        FONT,
    );
    let mut v = view(mock, true);
    assert_eq!(wait(&mut v, 1), ["declared"]);
    let stats = v.font_stats();
    (stats.loaded, stats.failed)
}

#[test]
fn blob_fonts_load_from_the_own_store_under_csp() {
    big_stack(|| {
        let allow = "script-src 'unsafe-inline'; connect-src 'self'; font-src blob:";
        assert_eq!(blob_font(allow, false), (1, 0));
        assert_eq!(blob_font(allow, true), (0, 1), "revoked");
        let refuse = "script-src 'unsafe-inline'; connect-src 'self'; font-src 'self' *";
        assert_eq!(
            blob_font(refuse, false),
            (0, 1),
            "'self' and * do not match blob:"
        );
    })
}

#[test]
fn frames_do_not_apply_blob_stylesheets_of_their_parent() {
    big_stack(|| {
        // The page applies its own sheet (its top 100 px turn blue); the frame below gets the
        // same URL in a `<link>` of its markup and stays white (the control, a second frame
        // whose own `<style>` makes it blue, shows the frame is painted there).
        let mock = page(
            r##"<style>body{margin:0}iframe{position:absolute;top:100px;width:100px;height:100px;border:0}</style>
            <div id=a style="height:100px"></div><script>
            const mine=URL.createObjectURL(new Blob(["#a{background:blue}body{background:blue}"],{type:"text/css"}));
            const l=document.createElement("link");l.setAttribute("rel","stylesheet");l.setAttribute("href",mine);
            document.head.append(l);
            for(const [left,style] of [[0,"html{background:white}body{height:100px}"],[100,"body{background:blue}"]]){
                const f=document.createElement("iframe");f.style.left=left+"px";
                f.setAttribute("srcdoc",`<link rel=stylesheet href="${mine}"><style>body{margin:0}${style}</style><p>frame`);
                document.body.append(f);
            }
            </script>"##,
        );
        let mut v = view(mock, true);
        wait(&mut v, 0);
        assert_eq!(pixel(&mut v, 10, 10), BLUE, "the page's own sheet");
        assert_eq!(pixel(&mut v, 50, 180), WHITE, "the parent's URL in a frame");
        assert_eq!(pixel(&mut v, 150, 180), BLUE, "the control frame");
    })
}

/// A page that fetches a font, makes `FontFace` objects of `blob:` URLs (a live one, one
/// revoked before the face loads, one of a forged UUID) and logs how each load ends.
fn blob_font_faces(csp: &str) -> (Vec<String>, (usize, usize)) {
    let html = format!(
        r#"<meta http-equiv="Content-Security-Policy" content="{csp}">
        <body><script>
        fetch("/f.ttf").then(r=>r.blob()).then(async b=>{{
            const u=URL.createObjectURL(b), gone=URL.createObjectURL(b);
            const live=new FontFace("Live","url("+u+")");
            // Constructed while live, revoked before the load: the URL resolves when the
            // source is tried.
            const late=new FontFace("Late","url("+gone+")");
            URL.revokeObjectURL(gone);
            const forged=new FontFace("Forged","url(blob:https://a.test/00000000-0000-4000-8000-000000000000)");
            const out=[];
            for(const f of [live,late,forged]){{
                document.fonts.add(f);
                await f.load().then(()=>out.push(f.family+" "+f.status),e=>out.push(f.family+" "+e.name));
            }}
            console.log(out.join(", "));
        }});
        </script>"#
    );
    let mock = page(&html);
    mock.respond(
        "https://a.test/f.ttf",
        200,
        &[("Content-Type", "font/ttf")],
        FONT,
    );
    let mut v = view(mock, true);
    let lines = wait(&mut v, 1);
    let stats = v.font_stats();
    (lines, (stats.loaded, stats.failed))
}

#[test]
fn font_face_objects_load_blob_urls_of_the_own_store_under_csp() {
    big_stack(|| {
        let allow = "script-src 'unsafe-inline'; connect-src 'self'; font-src blob:";
        assert_eq!(
            blob_font_faces(allow),
            (
                vec!["Live loaded, Late NetworkError, Forged NetworkError".to_owned()],
                (1, 2)
            )
        );
        let refuse = "script-src 'unsafe-inline'; connect-src 'self'; font-src 'self' *";
        assert_eq!(
            blob_font_faces(refuse),
            (
                vec!["Live NetworkError, Late NetworkError, Forged NetworkError".to_owned()],
                (0, 3)
            )
        );
    })
}

#[test]
fn a_view_without_a_transport_has_no_blob_urls() {
    big_stack(|| {
        // Without a transport no document has a tuple origin (markup loaded with
        // `load_html` is opaque, `file:` origins are opaque, `http(s)` needs the fetcher), so
        // no `blob:` URL can be created there and no loader has one to resolve; `http(s)`
        // scripts fail as before.
        let e = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = e.create_view(
            ViewConfig {
                width: 200,
                height: 200,
                scale_factor: 1.0,
            },
            Box::new(AllowAll),
        );
        v.load_html(
            r#"<body><script>
            try{URL.createObjectURL(new Blob(["x"]))}catch(e){console.log("create", e.name)}
            const s=document.createElement("script");
            s.onerror=()=>console.log("http script error");
            s.setAttribute("src","https://a.test/s.js");
            document.body.append(s);
            </script>"#,
            Url::parse(PAGE).unwrap(),
        );
        let mut lines = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(4);
        while lines.len() < 3 && Instant::now() < deadline {
            v.pump(Instant::now());
            lines.extend(v.drain_events().into_iter().filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message),
                _ => None,
            }));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            sorted(lines),
            [
                "create SecurityError",
                "external script needs a network document and a fetcher",
                "http script error",
            ]
        );
    })
}
