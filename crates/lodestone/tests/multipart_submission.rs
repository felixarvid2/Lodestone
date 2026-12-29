//! Native `multipart/form-data` form submission, end to end through `View` with a
//! `MockFetcher`: the method, the `Content-Type` with its random boundary, the exact body for
//! text fields, selected files (from the host picker) and file controls without a selection,
//! escaped names, `formenctype`, the part-count and size caps, CSP `form-action`, and that
//! history never re-submits. With scripting, the three ways in: a real click (the native
//! path), `requestSubmit()` / `submit()` from script, and a `formdata` listener's edits.

use std::sync::Arc;
use std::time::Instant;

use lode_net::{Method, MockFetcher, limits::MAX_REQUEST_BODY_BYTES};
use lodestone::{
    EmbedderDelegate, Engine, EngineConfig, FetchRequest, InputEvent, LoadMode, Modifiers,
    PermissionDecision, PickedFile, PointerButton, SubmissionBlocked, View, ViewConfig, ViewEvent,
    ViewServices, WebDecision, WebRequest,
};

const PAGE: &str = "https://a.test/page";
const ACTION: &str = "https://a.test/upload";

/// A delegate that allows navigations and permission requests; the picker handler still
/// answers each request.
struct Permissions;

impl EmbedderDelegate for Permissions {
    fn permission_request(&self, _origin: &str, _request: &WebRequest) -> PermissionDecision {
        PermissionDecision::Allow
    }
}
/// Every element of the test pages is a 50 px high block: the n-th is at y = 50 * n.
const STYLE: &str = "<style>body{margin:0}input:not([type=hidden]),button,textarea{display:block;\
                     height:50px;margin:0;padding:0;border:0;box-sizing:border-box;width:150px}</style>";

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn ok_page(mock: &MockFetcher, url: &str) {
    mock.respond(
        url,
        200,
        &[("Content-Type", "text/html")],
        b"<!DOCTYPE html><title>Done</title>",
    );
}

/// A view on `html` (served from [`PAGE`]); the picker answers with `files`.
fn page(scripting: bool, html: &str, files: Vec<PickedFile>) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 200,
            height: 400,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(Permissions),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.set_permission_handler(move |event| match event {
        ViewEvent::WebPermission {
            request: WebRequest::Picker { kind, .. },
            ..
        } if kind == "file" => WebDecision::Files(files.clone()),
        _ => WebDecision::Deny,
    });
    v.set_load_mode(LoadMode::Immediate);
    mock.respond(
        PAGE,
        200,
        &[("Content-Type", "text/html")],
        // A script makes the page's realm exist (it is created by the first script).
        format!("<!DOCTYPE html>{STYLE}{html}<script>0</script>").as_bytes(),
    );
    ok_page(&mock, ACTION);
    v.load_url(PAGE);
    settle(&mut v);
    (v, mock)
}

fn settle(v: &mut View) -> Vec<ViewEvent> {
    v.pump(Instant::now());
    v.drain_events()
}

/// Clicks the n-th (0-based) 50 px row.
fn click_row(v: &mut View, n: u32) {
    let (x, y) = (10.0, 50.0 * n as f32 + 25.0);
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
}

fn posts(mock: &MockFetcher) -> Vec<FetchRequest> {
    mock.calls()
        .into_iter()
        .filter(|r| r.url.as_str() == ACTION)
        .collect()
}

fn blocked(events: &[ViewEvent]) -> Vec<SubmissionBlocked> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::FormSubmissionBlocked { reason, .. } => Some(reason.clone()),
            _ => None,
        })
        .collect()
}

/// The boundary of a `multipart/form-data` request, checked for shape.
fn boundary(req: &FetchRequest) -> String {
    let ty = req.content_type.as_deref().expect("a content type");
    let b = ty
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap_or_else(|| panic!("not multipart: {ty}"));
    assert!(
        (1..=70).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'),
        "{b}"
    );
    b.to_owned()
}

/// `parts` framed with `b` (each `(headers, content)`), as the encoding algorithm writes them.
fn framed(b: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (headers, content) in parts {
        out.extend_from_slice(format!("--{b}\r\n{headers}\r\n\r\n").as_bytes());
        out.extend_from_slice(content);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{b}--\r\n").as_bytes());
    out
}

fn text(name: &str) -> String {
    format!("Content-Disposition: form-data; name=\"{name}\"")
}

fn file(name: &str, filename: &str, ty: &str) -> String {
    format!(
        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n\
         Content-Type: {ty}"
    )
}

fn picked(name: &str, ty: &str, bytes: &[u8]) -> PickedFile {
    PickedFile {
        name: name.into(),
        content_type: ty.into(),
        bytes: bytes.to_vec(),
        last_modified: 0,
    }
}

#[test]
fn text_fields_and_an_unselected_file_control_make_the_exact_body() {
    let (mut v, mock) = page(
        false,
        "<form action=/upload method=post enctype='MULTIPART/form-data '>\
         <input type=hidden name=a value='x y'>\
         <input type=hidden name=_charset_ value=latin1>\
         <input type=hidden name=off value=1 disabled>\
         <input type=file name=up value='/etc/passwd'>\
         <textarea name=t>1\n2</textarea>\
         <button id=go name=b value=go>Go</button></form>\
         <input type=hidden name=outside value=no>",
        vec![],
    );
    // The submit button is the third row (the hidden inputs take no space).
    click_row(&mut v, 2);
    let events = settle(&mut v);
    assert!(blocked(&events).is_empty(), "{events:?}");
    let seen = posts(&mock);
    assert_eq!(seen.len(), 1, "{events:?}");
    let req = &seen[0];
    assert_eq!(req.method, Method::Post);
    let b = boundary(req);
    // No selection: one empty part with an empty file name, whatever `value` says; the
    // filesystem is never read.
    let want = framed(
        &b,
        &[
            (&text("a"), b"x y"),
            (&text("_charset_"), b"UTF-8"),
            (&file("up", "", "application/octet-stream"), b""),
            (&text("t"), b"1\r\n2"),
            (&text("b"), b"go"),
        ],
    );
    assert_eq!(
        String::from_utf8_lossy(req.body.as_deref().unwrap()),
        String::from_utf8_lossy(&want)
    );
    assert_eq!(
        req.initiator.as_ref().map(|o| o.ascii_serialization()),
        Some("https://a.test".to_owned())
    );
    assert_eq!(v.title().as_deref(), Some("Done"));
    // Reload and traversal never re-submit: the body is not in history.
    v.reload().unwrap();
    settle(&mut v);
    let seen = posts(&mock);
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].method, Method::Get);
    assert!(seen[1].body.is_none());
}

#[test]
fn names_are_escaped_and_formenctype_on_the_submitter_selects_multipart() {
    let (mut v, mock) = page(
        false,
        "<form action=/upload method=get enctype=text/plain>\
         <input type=hidden name='q\"u&#13;o&#10;te' value='v\"x'>\
         <input type=file name='f\"&#10;'>\
         <button name=plain>Plain</button>\
         <button formmethod=post formenctype=multipart/form-data>Multi</button></form>",
        vec![],
    );
    click_row(&mut v, 2);
    settle(&mut v);
    let seen = posts(&mock);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, Method::Post);
    let b = boundary(&seen[0]);
    // Names: newlines become CRLF, then `"`, CR and LF are percent-escaped. A text value is
    // sent as it is.
    let want = framed(
        &b,
        &[
            (&text("q%22u%0D%0Ao%0D%0Ate"), b"v\"x"),
            (&file("f%22%0D%0A", "", "application/octet-stream"), b""),
        ],
    );
    assert_eq!(seen[0].body.as_deref(), Some(&want[..]));
    // A fresh random boundary per submission.
    v.go_back().unwrap();
    settle(&mut v);
    click_row(&mut v, 2);
    settle(&mut v);
    let seen = posts(&mock);
    assert_eq!(seen.len(), 2);
    assert_ne!(boundary(&seen[0]), boundary(&seen[1]));
    // Without the override the form's own GET applies.
    v.go_back().unwrap();
    settle(&mut v);
    click_row(&mut v, 1);
    settle(&mut v);
    let last = mock.calls().pop().unwrap();
    assert_eq!(last.method, Method::Get);
    assert_eq!(last.url.query(), Some("q%22u%0D%0Ao%0D%0Ate=v%22x&plain="));
}

#[test]
fn too_many_parts_or_a_body_over_the_cap_is_refused_before_transport() {
    // 1,025 parts: over the multipart part cap (urlencoded would allow 10,000 controls).
    let mut many = String::new();
    for i in 0..1025 {
        many.push_str(&format!("<input type=hidden name=n{i} value=v>"));
    }
    // A name under the cap once its newlines are CRLF, but over it once escaped and framed.
    let name = "\n".repeat(MAX_REQUEST_BODY_BYTES / 2 - 40);
    let big = format!("<input type=hidden name=\"{name}\" value=v>");
    let limit = MAX_REQUEST_BODY_BYTES;
    for (inputs, reason) in [
        (many, SubmissionBlocked::TooManyEntries),
        (big, SubmissionBlocked::TooLarge { limit }),
    ] {
        let (mut v, mock) = page(
            false,
            &format!(
                "<form action=/upload method=post enctype=multipart/form-data>{inputs}\
                 <button>Go</button></form>"
            ),
            vec![],
        );
        click_row(&mut v, 0);
        let events = settle(&mut v);
        assert_eq!(blocked(&events), vec![reason]);
        assert!(posts(&mock).is_empty());
        assert_eq!(v.url().unwrap().as_str(), PAGE);
    }
}

#[test]
fn csp_form_action_blocks_a_multipart_submission() {
    let (mut v, mock) = page(
        false,
        "<meta http-equiv=content-security-policy content=\"form-action 'none'\">\
         <form action=/upload method=post enctype=multipart/form-data>\
         <input type=hidden name=a value=1><button>Go</button></form>",
        vec![],
    );
    click_row(&mut v, 0);
    let events = settle(&mut v);
    assert_eq!(
        blocked(&events),
        vec![SubmissionBlocked::ContentSecurityPolicy]
    );
    assert!(posts(&mock).is_empty());
}

/// A page whose first row is a file input (clicking it opens the host picker) and second row a
/// submit button of a multipart form.
const UPLOAD: &str = "<form action=/upload method=post enctype=multipart/form-data>\
    <input type=file name=up multiple><button name=b value=1>Go</button>\
    <input type=hidden name=after value=z></form>";

#[test]
fn a_click_sends_the_selected_files_bytes_names_and_types() {
    big_stack(|| {
        let files = vec![
            picked("a\"b\r\n.png", "IMAGE/png", &[0, 255, b'\r', 0x80]),
            picked("two.bin", "", b"--x--"),
        ];
        let (mut v, mock) = page(true, UPLOAD, files);
        click_row(&mut v, 0);
        settle(&mut v);
        click_row(&mut v, 1);
        let events = settle(&mut v);
        assert!(blocked(&events).is_empty(), "{events:?}");
        let seen = posts(&mock);
        assert_eq!(seen.len(), 1, "{events:?}");
        let b = boundary(&seen[0]);
        let want = framed(
            &b,
            &[
                (
                    &file("up", "a%22b%0D%0A.png", "image/png"),
                    &[0, 255, b'\r', 0x80],
                ),
                (&file("up", "two.bin", "application/octet-stream"), b"--x--"),
                (&text("b"), b"1"),
                (&text("after"), b"z"),
            ],
        );
        assert_eq!(seen[0].body.as_deref(), Some(&want[..]));
    });
}

#[test]
fn script_submissions_and_formdata_edits_send_the_same_files() {
    big_stack(|| {
        for (script, extra) in [
            ("f.requestSubmit(f.querySelector('button'))", false),
            ("f.querySelector('button').click()", false),
            ("f.submit()", false),
            (
                "f.onformdata=e=>e.formData.append('added','yes');f.requestSubmit(f.querySelector('button'))",
                true,
            ),
        ] {
            let (mut v, mock) = page(true, UPLOAD, vec![picked("one.txt", "text/plain", b"hi")]);
            click_row(&mut v, 0);
            settle(&mut v);
            assert!(v.evaluate_script(&format!("const f=document.forms[0];{script}")));
            let events = settle(&mut v);
            let seen = posts(&mock);
            assert_eq!(seen.len(), 1, "{script}: {events:?}");
            let b = boundary(&seen[0]);
            let mut parts: Vec<(String, &[u8])> =
                vec![(file("up", "one.txt", "text/plain"), b"hi")];
            if !script.starts_with("f.submit") {
                parts.push((text("b"), b"1"));
            }
            parts.push((text("after"), b"z"));
            if extra {
                parts.push((text("added"), b"yes"));
            }
            let parts: Vec<(&str, &[u8])> = parts.iter().map(|(h, c)| (h.as_str(), *c)).collect();
            let want = framed(&b, &parts);
            assert_eq!(
                String::from_utf8_lossy(seen[0].body.as_deref().unwrap()),
                String::from_utf8_lossy(&want),
                "{script}"
            );
        }
    });
}

#[test]
fn a_formdata_listener_can_add_a_file_and_replace_a_selection() {
    big_stack(|| {
        let (mut v, mock) = page(true, UPLOAD, vec![picked("one.txt", "text/plain", b"hi")]);
        click_row(&mut v, 0);
        settle(&mut v);
        assert!(v.evaluate_script(
            "const f=document.forms[0];\
             f.onformdata=e=>{e.formData.set('up',new File([new Uint8Array([1,2])],'n.bin',{type:'x/y'}));\
             e.formData.append('blob',new Blob(['b']))};\
             f.requestSubmit()"
        ));
        settle(&mut v);
        let seen = posts(&mock);
        assert_eq!(seen.len(), 1);
        let b = boundary(&seen[0]);
        let want = framed(
            &b,
            &[
                (&file("up", "n.bin", "x/y"), &[1, 2]),
                (&text("after"), b"z"),
                (&file("blob", "blob", "application/octet-stream"), b"b"),
            ],
        );
        assert_eq!(seen[0].body.as_deref(), Some(&want[..]));
    });
}

#[test]
fn replaced_public_file_apis_change_nothing_and_run_nothing() {
    big_stack(|| {
        let (mut v, mock) = page(true, UPLOAD, vec![picked("real.txt", "text/plain", b"ok")]);
        click_row(&mut v, 0);
        settle(&mut v);
        assert!(v.evaluate_script(
            r#"globalThis.traps=0;
            const input=document.querySelector("input"), list=input.files;
            const trap=()=>{traps++;throw new Error("public API")};
            Object.defineProperty(File.prototype,"name",{get:trap});
            Object.defineProperty(Blob.prototype,"type",{get:trap});
            Object.defineProperty(Blob.prototype,"size",{get:trap});
            Object.defineProperty(list,"length",{get:trap});
            list[Symbol.iterator]=trap;
            Array.prototype[Symbol.iterator]=trap;
            Object.defineProperty(input,"files",{get:trap});
            for(const k of ["files","length",0,1,2,3,4])
                for(const o of [Array.prototype,Object.prototype])
                    Object.defineProperty(o,k,{get:trap,set:trap,configurable:true});"#
        ));
        settle(&mut v);
        // A real click: the native path.
        click_row(&mut v, 1);
        let events = settle(&mut v);
        let seen = posts(&mock);
        assert_eq!(seen.len(), 1, "{events:?}");
        let b = boundary(&seen[0]);
        let want = framed(
            &b,
            &[
                (&file("up", "real.txt", "text/plain"), b"ok"),
                (&text("b"), b"1"),
                (&text("after"), b"z"),
            ],
        );
        assert_eq!(seen[0].body.as_deref(), Some(&want[..]));
        // The new page's realm cannot see the old one; nothing logged an error either.
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ViewEvent::ScriptError { .. }))
        );
    });
}

#[test]
fn selected_files_over_the_body_cap_are_refused_before_transport() {
    big_stack(|| {
        // The file fits the picker (16 MiB per selection) but not the body with the other field.
        let bytes = vec![7u8; MAX_REQUEST_BODY_BYTES - 512];
        let html = format!(
            "<form action=/upload method=post enctype=multipart/form-data>\
             <input type=file name=up><button>Go</button>\
             <input type=hidden name=pad value={}></form>",
            "p".repeat(1000)
        );
        let (mut v, mock) = page(true, &html, vec![picked("big.bin", "", &bytes)]);
        click_row(&mut v, 0);
        settle(&mut v);
        for submit in [None, Some("document.forms[0].requestSubmit()")] {
            match submit {
                None => click_row(&mut v, 1),
                Some(s) => assert!(v.evaluate_script(s)),
            }
            let events = settle(&mut v);
            assert_eq!(
                blocked(&events),
                vec![SubmissionBlocked::TooLarge {
                    limit: MAX_REQUEST_BODY_BYTES
                }],
                "{submit:?}"
            );
            assert!(posts(&mock).is_empty());
        }
        assert_eq!(v.url().unwrap().as_str(), PAGE);
    });
}

#[test]
fn csp_form_action_blocks_a_scripted_multipart_submission_with_files() {
    big_stack(|| {
        let html = format!(
            "<meta http-equiv=content-security-policy content=\"form-action 'none'\">{UPLOAD}"
        );
        let (mut v, mock) = page(true, &html, vec![picked("one.txt", "text/plain", b"hi")]);
        click_row(&mut v, 0);
        settle(&mut v);
        assert!(v.evaluate_script("document.forms[0].requestSubmit()"));
        let mut events = settle(&mut v);
        click_row(&mut v, 1);
        events.extend(settle(&mut v));
        assert_eq!(
            blocked(&events),
            vec![
                SubmissionBlocked::ContentSecurityPolicy,
                SubmissionBlocked::ContentSecurityPolicy
            ]
        );
        assert!(posts(&mock).is_empty());
    });
}

#[test]
fn files_of_several_controls_share_one_budget() {
    big_stack(|| {
        // Each selection fits the picker and the Blob cap; together they are over the body cap,
        // and reading stops at the second one.
        let bytes = vec![1u8; 9 * 1024 * 1024];
        let html = "<form action=/upload method=post enctype=multipart/form-data>\
             <input type=file name=a><input type=file name=b><button>Go</button></form>";
        let (mut v, mock) = page(true, html, vec![picked("x.bin", "", &bytes)]);
        click_row(&mut v, 0);
        settle(&mut v);
        click_row(&mut v, 1);
        settle(&mut v);
        assert!(v.evaluate_script(
            "console.log(document.forms[0].elements[0].files.length,document.forms[0].elements[1].files.length)"
        ));
        assert!(
            settle(&mut v)
                .iter()
                .any(|e| matches!(e, ViewEvent::Console { message, .. } if message == "1 1"))
        );
        click_row(&mut v, 2);
        let events = settle(&mut v);
        assert_eq!(
            blocked(&events),
            vec![SubmissionBlocked::TooLarge {
                limit: MAX_REQUEST_BODY_BYTES
            }]
        );
        assert!(posts(&mock).is_empty());
    });
}

#[test]
fn a_selection_out_of_reach_refuses_the_submission() {
    big_stack(|| {
        let (mut v, mock) = page(true, UPLOAD, vec![picked("one.txt", "text/plain", b"hi")]);
        click_row(&mut v, 0);
        settle(&mut v);
        // A runaway script ends scripting for the page; the selection stays in the document's
        // state but its bytes are gone with the realm.
        assert!(v.evaluate_script("for(;;){}"));
        settle(&mut v);
        assert!(!v.evaluate_script("0"), "scripting must have ended");
        click_row(&mut v, 1);
        let events = settle(&mut v);
        assert_eq!(
            blocked(&events),
            vec![SubmissionBlocked::FilesUnavailable],
            "{events:?}"
        );
        assert!(posts(&mock).is_empty());
        assert!(!SubmissionBlocked::FilesUnavailable.to_string().is_empty());
    });
}

#[test]
fn a_photo_of_ten_mebibytes_is_uploaded_by_a_form() {
    big_stack(|| {
        let bytes: Vec<u8> = (0..10 << 20).map(|i: u32| (i % 251) as u8).collect();
        let html = "<form action=/upload method=post enctype=multipart/form-data>\
             <input type=file name=photo><button>Go</button></form>";
        let (mut v, mock) = page(true, html, vec![picked("p.jpg", "image/jpeg", &bytes)]);
        click_row(&mut v, 0);
        settle(&mut v);
        click_row(&mut v, 1);
        settle(&mut v);
        let seen = posts(&mock);
        assert_eq!(seen.len(), 1);
        let b = boundary(&seen[0]);
        let want = framed(&b, &[(&file("photo", "p.jpg", "image/jpeg"), &bytes)]);
        assert!(
            seen[0].body.as_deref() == Some(&want[..]),
            "the body differs"
        );
    });
}
