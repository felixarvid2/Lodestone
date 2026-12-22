//! What scripts of older pages do with the parser, links and windows: `document.write()`,
//! `link.click()`, `window.open()`, and `innerText`.

use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, LoadMode, Modifiers, OpenDisposition,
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
             console.log(document.getElementById('w'))</script>in</i><u>z</u>\
             <script>console.log(document.body.innerHTML.split('<script>').slice(0, 2).map(p => p.split('</scr' + 'ipt>').pop()).join('|'))</script>",
            // The parser reads it only when the script is done.
            &["null", "<p>a</p>|<b id=\"w\">x</b><i>in</i><u>z</u>"],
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
            "a.href = 'javascript:console.log(1)'",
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
