//! What scripts of older pages do with the parser, links and windows: `document.write()`,
//! `link.click()`, `window.open()`, and `innerText`.

use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, LoadMode, Modifiers, OpenDisposition,
    PointerButton, View, ViewConfig, ViewEvent, ViewServices,
};

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn load(html: &str) -> (View, Vec<ViewEvent>) {
    let mock = Arc::new(MockFetcher::new());
    let headers = [("Content-Type", "text/html")];
    mock.respond("https://a.test/dir/page", 200, &headers, html.as_bytes());
    for url in [
        "https://a.test/dir/next",
        "https://a.test/n",
        "https://a.test/dir/n",
    ] {
        mock.respond(url, 200, &headers, b"<!DOCTYPE html>");
    }
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Immediate);
    v.load_url("https://a.test/dir/page");
    let events = settle(&mut v);
    (v, events)
}

fn settle(v: &mut View) -> Vec<ViewEvent> {
    // A script's navigation is asked for on one pump and starts on the next.
    for _ in 0..40 {
        v.pump(std::time::Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    v.drain_events()
}

/// The console messages and script errors.
fn log(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            ViewEvent::ScriptError { message } => Some(format!("error: {message}")),
            _ => None,
        })
        .collect()
}

#[track_caller]
fn logs(html: &str, want: &[&str]) {
    let (_, events) = load(html);
    assert_eq!(log(&events), want, "{html}");
}

fn started(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::NavigationStarted { url, .. } => Some(url.to_string()),
            _ => None,
        })
        .filter(|u| u != "https://a.test/dir/page")
        .collect()
}

fn opened(events: &[ViewEvent]) -> Vec<(String, OpenDisposition)> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::OpenInNewViewRequested { url, disposition } => {
                Some((url.to_string(), *disposition))
            }
            _ => None,
        })
        .collect()
}

fn click(v: &mut View) -> Vec<ViewEvent> {
    let (x, y) = (10.0, 10.0);
    let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button,
        modifiers,
    });
    settle(v)
}

#[test]
fn written_markup_is_parsed_where_the_script_is() {
    big_stack(|| {
        logs(
            "<!DOCTYPE html><body><p>a</p><script>document.write('<b id=w>x</', 'b>'); document.write('<i>');\
             console.log(document.getElementById('w').textContent, document.body.lastChild.localName)</script>in</i><u>z</u>\
             <script>console.log(document.body.innerHTML.split('<script>').slice(0, 2).map(p => p.split('</scr' + 'ipt>').pop()).join('|'))</script>",
            &["x i", "<p>a</p>|<b id=\"w\">x</b><i>in</i><u>z</u>"],
        );
    });
}

#[test]
fn a_written_script_runs_before_what_follows_and_can_write_too() {
    big_stack(|| {
        logs(
            "<!DOCTYPE html><body><script>document.write(\"<script>console.log(1);document.write('<b>n</b>')</scr\" + \"ipt><i>after</i>\")</script>\
             <script>console.log(2, document.querySelector('b').nextSibling.localName)</script>",
            &["1", "2 i"],
        );
    });
}

#[test]
fn a_written_script_runs_at_once_and_what_follows_waits_for_it() {
    big_stack(|| {
        logs(
            "<!DOCTYPE html><body><script>document.write('<p id=p>1<script id=s>console.log(3)</scr' + 'ipt><b>');\
             document.write('2</b>'); console.log(document.getElementById('p').firstChild.data, !!document.querySelector('b'));\
             document.write('3')</script>4<script>console.log(document.getElementById('p').innerHTML)</script>",
            &[
                "3",
                "1 true",
                "1<script id=\"s\">console.log(3)</script><b>2</b>34<script>console.log(document.getElementById('p').innerHTML)</script>",
            ],
        );
        // Each writes where it is, before the rest of what the one around it wrote.
        logs(
            "<!DOCTYPE html><body><script>document.write('a<script>document.write(\"b<script>document.write(1);console.log(document.currentScript.id)</scr\" + \"ipt>c\")</scr' + 'ipt>d');\
             console.log(document.body.lastChild.data, document.currentScript.id); document.write('e')</script>f\
             <script id=z>console.log([...document.body.childNodes].filter(n => n.data).map(n => n.data).join('').trim(), document.currentScript.id)</script>",
            &["", "1cd ", "ab1cdef z"],
        );
        // A script that the policy lets no parser run is not run because script wrote it.
        let (_, events) = load(
            "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"script-src 'nonce-n' 'strict-dynamic'\"><body>\
             <script nonce=n>document.write('<script>console.log(\"bad\")</scr' + 'ipt><script nonce=n>console.log(\"good\")</scr' + 'ipt>')</script>",
        );
        let logged = log(&events);
        assert!(logged.contains(&"good".into()), "{logged:?}");
        assert!(!logged.contains(&"bad".into()), "{logged:?}");
        // What the policy leaves to the host runs later, as the parser made it.
        let (_, events) = load(
            "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"require-trusted-types-for 'script'\"><body>\
             <script>const p = trustedTypes.createPolicy('p', {createHTML: s => s});\
             document.write(p.createHTML('<script id=s>console.log(1)</scr' + 'ipt><script>console.log(2)</scr' + 'ipt>'));\
             document.getElementById('s').firstChild.data = 'console.log(\"bad\")'</script>",
        );
        let log = log(&events);
        assert!(log.contains(&"2".into()), "{log:?}");
        assert!(!log.contains(&"bad".into()), "{log:?}");
    });
}

#[test]
fn a_script_that_left_the_document_can_write() {
    big_stack(|| {
        // It is in no tree and the parser is past it, while much else is freed.
        let leave = "document.currentScript.remove(); document.write('<p>w<script>document.currentScript.remove();\
             document.write(1)</scr' + 'ipt>'); for (let i = 0; i < 20000; i++) document.createElement('b'); \
             document.body.offsetHeight; document.write('2')";
        let mock = super::script_modules::page(
            &format!(
                "<!DOCTYPE html><body><script>{leave}</script><script src=a.js></script>\
                 <script>console.log(document.body.innerText.replace(/\\n+/g, '|'))</script>"
            ),
            "",
        );
        mock.respond(
            "https://a.test/app/a.js",
            200,
            &[("Content-Type", "text/javascript")],
            leave.as_bytes(),
        );
        assert_eq!(log(&super::script_modules::run(mock)), ["w12|w12"]);
    });
}

#[test]
fn a_tag_can_be_written_in_parts() {
    big_stack(|| {
        logs(
            "<!DOCTYPE html><body><script>document.write('<a hr'); document.writeln('ef=x>'); </script>t</a>\
             <script>console.log(document.querySelector('a').outerHTML.replace('\\n', '~'))</script>",
            &["<a href=\"x\">~t</a>"],
        );
    });
}

#[test]
fn error_positions_stay_those_of_the_source() {
    big_stack(|| {
        let (_, events) = load(
            "<!DOCTYPE html><body>\n<script>document.write('<p>\\n\\n\\n</p>');\nwindow.onerror = (m, u, line) => console.log(line)</script>\n\
             <script>console.log('at'); let n = null; n.f(); 5</script>",
        );
        assert!(log(&events).contains(&"4".to_owned()), "{:?}", log(&events));
    });
}

#[test]
fn nothing_is_written_outside_the_parser() {
    big_stack(|| {
        logs(
            "<!DOCTYPE html><body><p>a</p><script>addEventListener('load', () => { document.write('gone'); \
             console.log(document.querySelectorAll('p').length, document.body.textContent.includes('gone\\n')) })</script>",
            &["1 false"],
        );
        // A script that writes too much is stopped by the limit, and the page goes on.
        let (_, events) = load(
            "<!DOCTYPE html><body><script>let s = 'x'; for (let i = 0; i < 20; i++) s += s; try { for (let i = 0; i < 9; i++) document.write(s) } \
             catch (e) { console.log(e.name) }</script><script>console.log('on')</script>",
        );
        assert_eq!(log(&events), ["QuotaExceededError", "on"]);
    });
}

#[test]
fn trusted_types_guard_document_write() {
    big_stack(|| {
        let (_, events) = load(
            "<!DOCTYPE html><meta http-equiv=Content-Security-Policy content=\"require-trusted-types-for 'script'\"><body>\
             <script>try { document.write('<b>') } catch (e) { console.log(e.name) }\
             const p = trustedTypes.createPolicy('p', {createHTML: s => s});\
             document.write(p.createHTML('<i>ok</i>'))</script>\
             <script>console.log(document.querySelectorAll('b').length, document.querySelector('i').textContent)</script>",
        );
        let log = log(&events);
        assert!(log.contains(&"TypeError".into()), "{log:?}");
        assert!(log.contains(&"0 ok".into()), "{log:?}");
    });
}

#[test]
fn a_script_click_follows_a_link() {
    big_stack(|| {
        let (_, events) = load(
            "<!DOCTYPE html><body><script>const a = document.createElement('a'); a.href = 'next'; a.click()</script>",
        );
        assert_eq!(started(&events), ["https://a.test/dir/next"]);
        // A child of a link follows it, a canceled click does not.
        let (_, events) = load(
            "<!DOCTYPE html><body><a href=/n><b>x</b></a><script>document.querySelector('b').click()</script>",
        );
        assert_eq!(started(&events), ["https://a.test/n"]);
        for quiet in [
            "a.onclick = () => false",
            "a.removeAttribute('href')",
            "a.href = 'file:///etc/passwd'",
            "a.target = '_blank'",
        ] {
            let (_, events) = load(&format!(
                "<!DOCTYPE html><body><a href=/n>x</a><script>const a = document.querySelector('a'); {quiet}; a.click()</script>"
            ));
            assert_eq!(started(&events), [""; 0], "{quiet}");
            assert_eq!(opened(&events), [], "{quiet}");
            assert_eq!(log(&events), [""; 0], "{quiet}");
        }
    });
}

const SCRIPT_LINK: &str =
    "<!DOCTYPE html><style>body{margin:0}a{display:block;height:40px}</style>";

fn script_link(link: &str) -> Vec<ViewEvent> {
    let (mut v, _) = load(&format!(
        "{SCRIPT_LINK}{link}<script>var n = 1; addEventListener('securitypolicyviolation', \
         e => console.log(e.effectiveDirective, e.blockedURI))</script>"
    ));
    click(&mut v)
}

#[test]
fn a_javascript_link_runs_in_its_page() {
    big_stack(|| {
        for link in [
            "<a href=\"javascript:console.log('ran', ++n, document.links.length)\"><b>x</b></a>",
            // Percent-decoded, and any case, space or target that names the page itself.
            "<a target=_SELF href=\" JavaScript:console.log(%27ran%27,++n,document.links.length)\">x</a>",
        ] {
            let events = script_link(link);
            assert_eq!(log(&events), ["ran 2 1"], "{link}");
            assert_eq!(started(&events), [""; 0], "{link}");
        }
        // What it evaluates to does not replace the page, and an error is the page's.
        let (mut v, _) = load(&format!(
            "{SCRIPT_LINK}<a href=\"javascript:'gone'\">x</a><p id=p>here</p>\
             <script>onerror = m => {{ console.log(m); return true }}</script>"
        ));
        assert_eq!(log(&click(&mut v)), [""; 0]);
        v.evaluate_script(
            "console.log(p.textContent); document.links[0].href = 'javascript:throw 7'",
        );
        assert_eq!(log(&click(&mut v)), ["here", "7"]);
    });
}

#[test]
fn a_javascript_link_runs_after_the_script_that_clicks_it() {
    big_stack(|| {
        let (_, events) = load(
            "<!DOCTYPE html><body><a href='javascript:console.log(1)'>x</a><a href='javascript:console.log(2)'>y</a>\
             <script>for (const a of document.links) a.click(); document.body.textContent = ''; console.log(0)</script>",
        );
        assert_eq!(log(&events), ["0", "1", "2"]);
    });
}

#[test]
fn a_javascript_link_runs_only_where_an_inline_script_could() {
    big_stack(|| {
        let href = "href='javascript:console.log(1)'";
        for link in [
            format!("<a {href} onclick='return false'>x</a>"),
            format!("<a {href} target=_blank>x</a>"),
            format!("<a {href} target=other>x</a>"),
            format!("<base target=_blank><a {href}>x</a>"),
            format!("<a {href} download>x</a>"),
            // The nearest link decides, and a control inside a link is not the link.
            format!("<a {href}><button style='width:99px;height:30px'>x</button></a>"),
        ] {
            let events = script_link(&link);
            assert_eq!(log(&events), [""; 0], "{link}");
            assert_eq!(opened(&events), [], "{link}");
        }
        // A policy: `'unsafe-inline'` allows it unless a nonce or a hash makes that moot.
        for (policy, expected) in [
            ("script-src 'unsafe-inline'", "1"),
            ("script-src-attr 'none'; script-src 'unsafe-inline'", "1"),
            (
                "script-src 'unsafe-inline' 'nonce-a'",
                "script-src-elem inline",
            ),
        ] {
            let html = format!(
                "{SCRIPT_LINK}<meta http-equiv=content-security-policy content=\"{policy}\"><a {href}>x</a>\
                 <script nonce=a>addEventListener('securitypolicyviolation', \
                 e => console.log(e.effectiveDirective, e.blockedURI))</script>"
            );
            let (mut v, _) = load(&html);
            assert_eq!(log(&click(&mut v)), [expected], "{policy}");
        }
        let (mut v, _) = load(&format!(
            "{SCRIPT_LINK}<meta http-equiv=content-security-policy content=\"require-trusted-types-for 'script'\">\
             <a {href}>x</a>"
        ));
        let events = click(&mut v);
        assert_eq!(log(&events).len(), 1, "{:?}", log(&events));
        assert!(log(&events)[0].contains("Trusted Types"));
    });
}

#[test]
fn enter_runs_a_focused_javascript_link() {
    big_stack(|| {
        let press = |v: &mut View, key: Key| {
            v.send_input(InputEvent::Key {
                key,
                pressed: true,
                modifiers: Modifiers::default(),
            });
            settle(v)
        };
        let link = "<a href='javascript:console.log(self === top, 1)'>x</a>";
        let (mut v, _) = load(&format!("<!DOCTYPE html>{link}<script></script>"));
        press(&mut v, Key::Tab);
        assert_eq!(log(&press(&mut v, Key::Enter)), ["true 1"]);
        // In a frame's own context, and in no frame that may not run scripts.
        for (sandbox, expected) in [
            ("", &["false 1"][..]),
            ("sandbox=allow-scripts", &["false 1"][..]),
            ("sandbox", &[][..]),
        ] {
            let (mut v, _) = load(&format!(
                "<!DOCTYPE html><iframe {sandbox} srcdoc=\"{link}<script></script>\"></iframe>"
            ));
            let (x, y) = (22.0, 28.0);
            let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
            v.send_input(InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            });
            v.send_input(InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            });
            assert_eq!(log(&settle(&mut v)), expected, "click, {sandbox:?}");
            assert_eq!(
                log(&press(&mut v, Key::Enter)),
                expected,
                "Enter, {sandbox:?}"
            );
        }
    });
}

#[test]
fn window_open_needs_a_user_click() {
    big_stack(|| {
        let (_, events) = load(
            "<!DOCTYPE html><body><script>console.log(open('/n'), open('/n', 'name'))</script>",
        );
        assert_eq!(log(&events), ["null null"]);
        assert_eq!(opened(&events), []);
        assert_eq!(started(&events), [""; 0]);

        let (mut v, _) = load(
            "<!DOCTYPE html><style>button{position:absolute;left:0;top:0;width:50px;height:50px}</style><body><button>x</button><script>\
             document.querySelector('button').onclick = () => { const w = open('/n', '_blank'); \
             console.log(w.closed, w === window, open('/two')) }</script>",
        );
        let events = click(&mut v);
        // One view for one click.
        assert_eq!(log(&events), ["true false null"]);
        assert_eq!(
            opened(&events),
            [(
                "https://a.test/n".to_owned(),
                OpenDisposition::NewForegroundView
            )]
        );
        assert_eq!(started(&events), [""; 0]);
    });
}

#[test]
fn window_open_of_the_page_itself_navigates_it() {
    big_stack(|| {
        let (_, events) = load(
            "<!DOCTYPE html><body><script>console.log(open('n', '_self') === window)</script>",
        );
        assert_eq!(log(&events), ["true"]);
        assert_eq!(started(&events), ["https://a.test/dir/n"]);
    });
}

#[test]
fn inner_text_is_the_rendered_text() {
    big_stack(|| {
        for (html, want) in [
            ("a   b\\n c", "a b c"),
            ("<div>a</div><div>b</div>", "a\\nb"),
            ("<p>a</p><p>b</p>c", "a\\n\\nb\\n\\nc"),
            ("a<br>b", "a\\nb"),
            ("a<b> b </b> c", "a b c"),
            (
                "a<b hidden>x</b><i style='visibility:hidden'>y<u style='visibility:visible'>z</u></i>",
                "az",
            ),
            ("<pre>a  b\\n c</pre>", "a  b\\n c"),
            ("<span style='text-transform:uppercase'>ab</span>c", "ABc"),
            (
                "<span style='text-transform:capitalize'>ab cd</span>",
                "Ab Cd",
            ),
            (
                "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>d",
                "a\\tb\\nc\\nd",
            ),
            (
                "a<script>1</script><style>b{}</style><textarea>t</textarea>b",
                "ab",
            ),
            ("a <span style='display:block'> b </span> c", "a\\nb\\nc"),
        ] {
            logs(
                &format!(
                    "<!DOCTYPE html><body><div id=t></div><script>const t = document.getElementById('t'); \
                     t.innerHTML = \"{}\"; console.log(t.innerText === '{want}' || JSON.stringify(t.innerText))</script>",
                    html.replace("</script>", "</scr\" + \"ipt>")
                ),
                &["true"],
            );
        }
        // An element without a box, or outside the document, gives all its text.
        logs(
            "<!DOCTYPE html><body><p hidden>a <b>b</b>\n</p><script>const d = document.createElement('div'); d.innerHTML = 'x<br> y'; \
             console.log(JSON.stringify([document.querySelector('p').innerText, d.innerText]))</script>",
            &["[\"a b\\n\",\"x y\"]"],
        );
    });
}

#[test]
fn a_parsed_script_stays_inert_when_an_insertion_adopts_it() {
    big_stack(|| {
        let (_, events) = load(
            "<body><script>\
             const doc = new DOMParser().parseFromString('<div><script>console.log(\"ran\")<\\/script></div>\
             <script>console.log(\"ran too\")<\\/script>', 'text/html');\
             document.body.appendChild(doc.querySelector('div'));\
             document.body.append(...doc.querySelectorAll('script'));\
             console.log(document.querySelectorAll('script').length, document.scripts[1].ownerDocument === document);\
             </script>",
        );
        assert_eq!(log(&events), ["3 true"]);
    });
}
