//! Worker admission and delivery through the page, with the same mock
//! transport and event loop as the module tests.
use super::script_modules::{big_stack, console, errors, page, run, settle, start, start_in};
use lode_net::MockFetcher;
use lodestone::{
    CancelToken, FetchError, FetchRequest, FetchResponse, Fetcher, LoadMode, ScriptLimits,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

fn check(source: &str, policy: &str, expected: &[&str]) {
    let html = format!(
        r#"<!doctype html><script>
    function url(code, type="text/javascript") {{
        return URL.createObjectURL(new Blob([code],{{type}}));
    }}
    function watch(w) {{
        w.onmessage = e => console.log(e instanceof MessageEvent ? String(e.data) : "wrong event");
        w.onerror = e => console.log(e instanceof ErrorEvent ? e.message : "wrong error");
        return w;
    }}
    {source}
    </script>"#
    );
    let events = run(page(&html, policy));
    assert_eq!(errors(&events), Vec::<&str>::new(), "{source}");
    assert_eq!(console(&events), expected, "{policy} {source}");
}

#[test]
fn dedicated_clone_fifo_isolation_and_close() {
    big_stack(|| {
        check(
            r#"
        const u = url(`
            postMessage([typeof document,typeof window,typeof fetch,typeof importScripts,
                typeof Worker,typeof localStorage,typeof navigator,self===globalThis,origin].join(","));
            addEventListener("message",e=>{
                const v=e.data;
                postMessage(v===v.self && v.bytes[0]===17 && v.n===-99n ? v.index : "bad");
                if(v.index===2)close();
            });
        `);
        const w=watch(new Worker(u));
        const msg={index:1,bytes:new Uint8Array([17]),n:-99n};
        msg.self=msg;
        w.postMessage(msg);msg.index=2;w.postMessage(msg);msg.bytes[0]=10;
        w.postMessage(msg);
        console.log("created");
    "#,
            "",
            &[
                "created",
                "undefined,undefined,function,function,undefined,undefined,object,true,https://a.test",
                "1",
                "2",
            ],
        )
    });
}

#[test]
fn denied_startup_never_runs_the_sentinel() {
    big_stack(|| {
        for code in [
            "watch(new Worker(u));URL.revokeObjectURL(u);",
            "watch(new Worker(u+'bad'));",
            "watch(new Worker(u.replace('a.test','b.test')));",
            "watch(new Worker(u));const m=document.createElement('meta');m.httpEquiv='Content-Security-Policy';m.content=\"worker-src 'none'\";document.head.append(m);",
        ] {
            check(
                &format!(
                    "const code=\"postMessage('sentinel')\",u=url(code); {code} console.log('sync')"
                ),
                "",
                &["sync", "Script error."],
            );
        }
        // HTML asks for a JavaScript type only over HTTP.
        for kind in ["", "text/plain"] {
            check(
                &format!("watch(new Worker(url(\"postMessage('runs')\",'{kind}')))"),
                "",
                &["runs"],
            );
            check(
                &format!(
                    "watch(new Worker(url(\"postMessage('runs')\",'{kind}'),{{type:'module'}}))"
                ),
                "",
                &["Script error."],
            );
        }
        let source = "watch(new Worker(url(\"postMessage('sentinel')\")))";
        for policy in [
            "worker-src 'self'",
            "child-src *",
            "default-src 'unsafe-inline'",
            "script-src 'unsafe-inline'",
            "worker-src blob:, child-src 'none'",
        ] {
            check(source, policy, &["Script error."]);
        }
    });
}

#[test]
fn explicit_scheme_and_inherited_eval_policy() {
    big_stack(|| {
        let source = r#"watch(new Worker(url("try{postMessage(eval('1+1'))}catch(e){postMessage('blocked')}")))"#;
        check(
            source,
            "worker-src blob:; script-src 'unsafe-inline'",
            &["blocked"],
        );
        check(
            source,
            "script-src 'unsafe-inline' 'unsafe-eval' blob:",
            &["2"],
        );
    });
}

#[test]
fn reservations_overflow_and_termination_before_startup() {
    big_stack(|| {
        check(
            r#"
        const u=url("postMessage('sentinel')");
        function attempt(f) {try{f();console.log("unexpected")}catch(e){console.log(e.name)}}
        attempt(()=>new Worker(u,{type:"x"}));
        attempt(()=>new Worker("https://"));
        const all=[0,1,2,3].map(()=>watch(new Worker(u)));
        attempt(()=>new Worker(u));
        const a=all[0];
        attempt(()=>a.postMessage(()=>1));
        attempt(()=>a.postMessage(0,[{}]));
        for(let i=0;i<16384;i++) a.postMessage(i);
        attempt(()=>all[1].postMessage(0));
        a.terminate();
        all[1].postMessage(1);
        for(const x of all)x.terminate();
        const w=watch(new Worker(url("postMessage('recovered')")));
        attempt(()=>w.postMessage(new ArrayBuffer(1<<24)));
        const b=new ArrayBuffer((1<<24)-8);
        for(let i=0;i<4;i++)w.postMessage(b);
        attempt(()=>w.postMessage(1));
        w.terminate();
        watch(new Worker(url("postMessage('done');close()")));
    "#,
            "",
            &[
                "TypeError",
                "SyntaxError",
                "QuotaExceededError",
                "DataCloneError",
                "DataCloneError",
                "QuotaExceededError",
                "QuotaExceededError",
                "QuotaExceededError",
                "done",
            ],
        )
    });
}

#[test]
fn a_worker_that_cannot_load_gets_an_error_event_and_gives_its_place_back() {
    big_stack(|| {
        let shown = served(
            r#"
        const all=["https://a.test/x.js","/y.js","data:text/javascript,1","blob:https://a.test/no"]
            .map(u=>watch(new Worker(u)));
        let left=all.length;
        for (const w of all) w.addEventListener("error",()=>{
            if(--left===0) watch(new Worker(url("postMessage('done');close()")));
        });
        all[0].postMessage("early");
        console.log("made "+all.length);
    "#,
            "",
            &[],
            6,
        );
        let error = "error Script error.";
        assert_eq!(shown, ["made 4", error, error, error, error, "done"]);
    });
}

#[test]
fn separate_worker_globals_and_microtasks_survive_revocation_after_load() {
    big_stack(|| {
        check(
            r#"
        const u=url("let n=0; onmessage=e=>Promise.resolve().then(()=>postMessage(++n));postMessage('ready')");
        let ready=0, sum=0;
        const workers=[new Worker(u),new Worker(u)];
        for (const w of workers) w.addEventListener("message",e=>{
            if(e.data==="ready"){
                if(++ready===2){
                    URL.revokeObjectURL(u);
                    for (const x of workers) x.postMessage(0);
                }
            }else{
                console.log(String(e.data));
                w.terminate();
            }
        });
    "#,
            "",
            &["1", "1"],
        )
    });
}

#[test]
fn a_runaway_worker_isolated_from_its_sibling_and_owner() {
    big_stack(|| {
        check(
            r#"
        let count=0;
        function done(){if(++count===2)console.log("both")}
        new Worker(url("while(true){}")).onerror=done;
        new Worker(url("postMessage(1);close()")).onmessage=done;
    "#,
            "",
            &["both", "script deadline exceeded"],
        )
    });
}

#[test]
fn sandboxed_frame_cannot_start_a_worker_from_a_forged_url() {
    big_stack(|| {
        let events = run(page(
            r#"<iframe sandbox="allow-scripts" srcdoc="<script>
            let w=new Worker('blob:https://a.test/dead');
            w.onmessage=()=>console.log('unexpected');
            w.onerror=e=>console.log(e.message);
        </script>"></iframe>"#,
            "",
        ));
        assert_eq!(console(&events), ["Script error."]);
    });
}

#[test]
fn same_origin_frame_cannot_reuse_parent_store_or_exceed_view_budget() {
    big_stack(|| {
        let html = r#"<script>
            const u=URL.createObjectURL(new Blob(["postMessage('sentinel')"],{type:'text/javascript'}));
            const held=URL.createObjectURL(new Blob(["onmessage=()=>{}"],{type:'text/javascript'}));
            const workers=[1,2,3].map(()=>new Worker(held));
            onmessage=e=>e.source.postMessage(u,"*");
        </script>
        <iframe srcdoc="<script>
            onmessage=e=>{
                const w=new Worker(e.data);
                w.onmessage=e=>console.log(e.data);
                w.onerror=e=>console.log(e.message);
                try{new Worker(e.data)}catch(e){console.log(e.name)}
            };
            parent.postMessage('ready','*');
        </script>"></iframe>"#;
        let mut v = start(page(html, ""));
        let mut events = vec![];
        let deadline = Instant::now() + Duration::from_secs(5);
        while console(&events).len() < 2 && Instant::now() < deadline {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(console(&events), ["QuotaExceededError", "Script error."]);
        assert!(errors(&events).is_empty());
    });
}

#[test]
fn immediate_termination_discards_queued_replies_and_pending_errors() {
    big_stack(|| {
        check(
            r#"
        const w=new Worker(url("postMessage(1);postMessage(2)"));
        w.onmessage=e=>{console.log(String(e.data));w.terminate()};
        const bad=watch(new Worker("blob:https://a.test/dead"));
        Promise.resolve().then(()=>bad.terminate());
    "#,
            "",
            &["1"],
        )
    });
}

/// A worker and its owner keep a message outstanding until load. Counting
/// that message as a page resource would make both sides wait forever.
#[test]
fn active_worker_does_not_hold_load_or_lose_its_wakeup() {
    big_stack(|| {
        for nested in [false, true] {
            let code = r#"<script>
                const src = "onmessage=()=>postMessage(1);postMessage(1)";
                const w = new Worker(URL.createObjectURL(new Blob([src],{type:'text/javascript'})));
                let done = false;
                w.onmessage = () => {
                    if(done){w.terminate();console.log('done')}
                    else w.postMessage(0);
                };
                if (parent===self) addEventListener('load',()=>{done=true; console.log('load')});
                else onmessage=()=>{done=true};
            </script>"#;
            let html = if nested {
                format!(
                    r#"<iframe id=f srcdoc="{}"></iframe>
                    <script>addEventListener('load',()=>{{
                        console.log('load');
                        document.getElementById('f').contentWindow.postMessage('ok','*');
                    }})</script>"#,
                    code.replace('"', "&quot;")
                )
            } else {
                code.into()
            };
            let mut view = start(page(&html, ""));
            let mut events = view.drain_events();
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until && !console(&events).contains(&"done") {
                let status = view.pump(Instant::now());
                events.extend(view.drain_events());
                if !nested && !console(&events).contains(&"done") {
                    assert!(status.next_wakeup.is_some(), "lost worker wakeup");
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(errors(&events).is_empty(), "{:?}", errors(&events));
            assert_eq!(console(&events), ["load", "done"], "nested={nested}");
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, lodestone::ViewEvent::LoadFinished { .. }))
                    .count(),
                1
            );
        }
    });
}

#[test]
fn replacing_a_frame_discards_the_old_worker_route() {
    big_stack(|| {
        let html = r#"<iframe id=f srcdoc="<script>
            const src='onmessage=()=>postMessage(1);postMessage(1)';
            const w=new Worker(URL.createObjectURL(new Blob([src],{type:'text/javascript'})));
            w.onmessage=()=>{console.log('old');w.postMessage(1)};
        </script>"></iframe>"#;
        let mut v = start(page(html, ""));
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            v.pump(Instant::now());
            let e = v.drain_events();
            assert!(errors(&e).is_empty(), "{:?}", errors(&e));
            if console(&e).contains(&"old") {
                break;
            }
            assert!(Instant::now() < until, "missing first reply");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(v.evaluate_script(r#"document.getElementById('f').setAttribute('srcdoc',
            "<script>const w=new Worker(URL.createObjectURL(new Blob([\"postMessage(7);close()\"],{type:'text/javascript'})));w.onmessage=e=>console.log('new',e.data)</script>")"#));
        let mut events = vec![];
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && !console(&events).contains(&"new 7") {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(1));
        }
        for _ in 0..3 {
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        assert!(errors(&events).is_empty(), "{:?}", errors(&events));
        assert_eq!(console(&events), ["new 7"]);
    });
}

#[test]
fn a_worker_created_in_a_delayed_load_handler_schedules_its_first_turn() {
    big_stack(|| {
        let html = r#"<iframe srcdoc="<p>child</p>"></iframe>
            <script>addEventListener('load',()=>{
                const src='postMessage(42);close()';
                const w=new Worker(URL.createObjectURL(new Blob([src],{type:'text/javascript'})));
                w.onmessage=e=>console.log(e.data);
                console.log('created');
            })</script>"#;
        let mut v = start(page(html, ""));
        let mut events = v.drain_events();
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && !console(&events).contains(&"42") {
            let now = Instant::now();
            let status = v.pump(now);
            let fresh = v.drain_events();
            if console(&fresh).contains(&"created") {
                assert!(status.next_wakeup.is_some_and(|at| at <= now));
            }
            events.extend(fresh);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(errors(&events).is_empty(), "{:?}", errors(&events));
        assert_eq!(console(&events), ["created", "42"]);
    });
}

#[test]
fn an_empty_transfer_list_is_the_same_as_none() {
    big_stack(|| {
        check(
            r#"
        const u = url(`
            addEventListener("message",e=>{
                postMessage(e.data, []);
                postMessage(e.data + "+", {transfer: []});
                postMessage(e.data + "!", {});
                try { postMessage(1, [{}]); } catch (x) { postMessage(x.name); }
            });
        `);
        const w=watch(new Worker(u));
        w.postMessage("a", []);
        w.postMessage("b", {transfer: []});
    "#,
            "",
            &[
                "a",
                "a+",
                "a!",
                "DataCloneError",
                "b",
                "b+",
                "b!",
                "DataCloneError",
            ],
        )
    });
}

#[test]
fn image_data_and_errors_are_cloned_to_a_worker_and_back() {
    big_stack(|| {
        check(
            r#"
        const u = url(`
            onmessage = e => {
                const {image, error} = e.data;
                image.data[1] = image.data[0] + 1;
                postMessage({image, error, own: new DOMException("late", "TimeoutError"),
                    from: image instanceof ImageData}, [image.data.buffer]);
            };
        `);
        const w = new Worker(u), image = new ImageData(2, 1);
        image.data[0] = 7;
        class Failed extends Error { name = "Failed" }
        w.onmessage = ({data: d}) => console.log(d.from, d.image instanceof ImageData, d.image.width, d.image.height,
            [...d.image.data].join(), d.image.data.constructor.name, d.error.message, d.error instanceof Error,
            d.own.name, d.own instanceof DOMException);
        w.postMessage({image, error: new Failed("no")});
        const both = structuredClone([image, image]);
        console.log(both[0] === both[1], both[0] !== image, image.data.length);
        console.log(Object.keys(structuredClone(Object.create(ImageData.prototype))).length);
    "#,
            "",
            &[
                "true true 8",
                "0",
                "true true 2 1 7,8,0,0,0,0,0,0 Uint8ClampedArray no true TimeoutError true",
            ],
        )
    });
}

#[test]
fn a_worker_draws_on_an_offscreen_canvas() {
    big_stack(|| {
        check(
            r##"
        const u = url(`(async () => {
            const canvas = new OffscreenCanvas(4, 4), g = canvas.getContext("2d");
            g.fillStyle = "#102030"; g.fillRect(0, 0, 2, 2);
            const fill = g.createLinearGradient(0, 0, 4, 0);
            fill.addColorStop(0, "red"); fill.addColorStop(1, "red");
            g.fillStyle = fill; g.fill(new Path2D("M2 2H4V4H2Z"));
            const at = (g, x, y) => [...g.getImageData(x, y, 1, 1).data].join();
            postMessage([at(g, 0, 0), at(g, 3, 3), at(g, 3, 0)].join(" "));
            g.font = "20px sans-serif";
            postMessage(g.measureText("abc").width > 10);
            const blob = await canvas.convertToBlob();
            postMessage(blob.type + " " + (blob.size > 50));
            const bitmap = await createImageBitmap(blob);
            const other = new OffscreenCanvas(4, 4).getContext("2d");
            other.drawImage(bitmap, 0, 0);
            postMessage([bitmap.width, at(other, 0, 0)].join(" "));
            const whole = canvas.transferToImageBitmap();
            postMessage([whole.width, at(g, 0, 0), typeof document, typeof HTMLCanvasElement].join(" "));
        })().catch(e => postMessage(String(e && e.stack || e)))`);
        watch(new Worker(u));
    "##,
            "",
            &[
                "16,32,48,255 255,0,0,255 0,0,0,0",
                "true",
                "image/png true",
                "4 16,32,48,255",
                "4 0,0,0,0 undefined undefined",
            ],
        )
    });
}

#[test]
fn a_transferred_buffer_moves_to_the_worker_and_back() {
    big_stack(|| {
        check(
            r#"
        const u = url(`
            onmessage = e => {
                const bytes = new Uint8Array(e.data.bytes.buffer ?? e.data.bytes);
                bytes[0] += 1;
                postMessage([...bytes].join(), {transfer: [bytes.buffer]});
                postMessage("left " + bytes.length);
            };
        `);
        const w = watch(new Worker(u));
        const bytes = new Uint8Array([1, 2, 3]);
        w.postMessage({ bytes }, [bytes.buffer]);
        console.log("sent", bytes.length, bytes.buffer.detached);
        for (const list of [[bytes.buffer], [new ArrayBuffer(1), {}]]) {
            try { w.postMessage("never", list); } catch (e) { console.log(e.name); }
        }
        // A message that cannot be copied leaves the buffer alone.
        const kept = new ArrayBuffer(4);
        try { w.postMessage(() => 1, [kept]); } catch (e) { console.log(e.name, kept.byteLength); }
        try { w.postMessage(1, [kept, kept]); } catch (e) { console.log(e.name, kept.byteLength); }
    "#,
            "",
            &[
                "sent 0 true",
                "DataCloneError",
                "DataCloneError",
                "DataCloneError 4",
                "DataCloneError 4",
                "2,2,3",
                "left 0",
            ],
        )
    });
}

/// Runs `source` in a page with these files until it has written this many lines.
fn served(source: &str, policy: &str, files: &[(&str, &str, &str)], lines: usize) -> Vec<String> {
    let html = format!(
        r#"<!doctype html><script>
    function url(code) {{ return URL.createObjectURL(new Blob([code],{{type:"text/javascript"}})); }}
    function watch(w) {{
        w.onmessage = e => console.log(typeof e.data === "string" ? e.data : JSON.stringify(e.data));
        w.onerror = e => {{ e.preventDefault(); console.log("error", e.message); }};
        return w;
    }}
    {source}
    </script>"#
    );
    let mock = page(&html, policy);
    for (url, kind, body) in files {
        mock.respond(url, 200, &[("Content-Type", kind)], body.as_bytes());
    }
    let shown = lines_of(&mut start(mock), lines);
    shown.unwrap_or_else(|e| panic!("{e}: {source}"))
}

/// Runs `view` until it has written this many lines, then what it wrote; `Err` on script errors.
fn lines_of(view: &mut lodestone::View, lines: usize) -> Result<Vec<String>, String> {
    let mut events = vec![];
    let until = Instant::now() + Duration::from_secs(8);
    while console(&events).len() < lines && Instant::now() < until {
        view.pump(Instant::now());
        events.extend(view.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    match errors(&events).is_empty() {
        true => Ok(console(&events).into_iter().map(Into::into).collect()),
        false => Err(format!("{:?}", errors(&events))),
    }
}

const JS: &str = "text/javascript";

#[test]
fn a_worker_runs_a_script_from_the_network_and_imports_more() {
    big_stack(|| {
        let shown = served(
            r#"watch(new Worker("/w/main.js?1", {name: "helper"}))"#,
            "",
            &[
                (
                    "https://a.test/w/main.js?1",
                    JS,
                    r#"importScripts("one.js", "https://cdn.test/two.js");
                    postMessage([one, two, name, location.href, location.pathname, String(self),
                        self instanceof DedicatedWorkerGlobalScope, self instanceof EventTarget]);
                    try { importScripts("missing.js"); } catch (e) { postMessage(e.name); }
                    try { importScripts("page.html"); } catch (e) { postMessage(e.name); }
                    try { importScripts("bad.js"); } catch (e) { postMessage(e.name + e.message); }
                    try { importScripts("https://cdn.test/bad.js"); } catch (e) { postMessage(e.name); }
                    close();"#,
                ),
                ("https://a.test/w/one.js", JS, "const one = 1"),
                ("https://cdn.test/two.js", JS, "var two = one + 1"),
                ("https://a.test/w/page.html", "text/html", "var x = 1"),
                ("https://a.test/w/bad.js", JS, "throw new RangeError('own')"),
                (
                    "https://cdn.test/bad.js",
                    JS,
                    "throw new RangeError('secret')",
                ),
            ],
            5,
        );
        assert_eq!(
            shown,
            [
                r#"[1,2,"helper","https://a.test/w/main.js?1","/w/main.js","[object DedicatedWorkerGlobalScope]",true,true]"#,
                "NetworkError",
                "NetworkError",
                "RangeErrorown",
                "NetworkError",
            ]
        );
    });
}

#[test]
fn a_worker_script_has_to_be_the_pages_own_javascript_and_allowed() {
    big_stack(|| {
        let files = [
            ("https://a.test/w.js", JS, "postMessage('ran')"),
            ("https://b.test/w.js", JS, "postMessage('ran')"),
            ("https://a.test/w.txt", "text/plain", "postMessage('ran')"),
            (
                "https://a.test/import.js",
                JS,
                "try { importScripts('/w.js'); } catch (e) { postMessage(e.name); }",
            ),
            (
                "https://a.test/fetch.js",
                JS,
                "fetch('/w.txt').then(() => postMessage('got'), e => postMessage(e.name))",
            ),
        ];
        let shown = |url: &str, policy: &str| {
            served(&format!("watch(new Worker('{url}'))"), policy, &files, 1)
        };
        assert_eq!(shown("/w.js", ""), ["ran"]);
        assert_eq!(shown("https://b.test/w.js", ""), ["error Script error."]);
        assert_eq!(shown("/w.txt", ""), ["error Script error."]);
        let inline = "script-src 'unsafe-inline'";
        assert_eq!(shown("/w.js", inline), ["error Script error."]);
        assert_eq!(
            shown("/w.js", &format!("{inline}; worker-src 'self'")),
            ["ran"]
        );
        assert_eq!(shown("/w.js", "worker-src blob:"), ["error Script error."]);
        assert_eq!(shown("/w.js", "child-src 'none'"), ["error Script error."]);
        // Its imports and requests are under the page's policy too.
        assert_eq!(
            shown("/import.js", &format!("{inline}; worker-src 'self'")),
            ["NetworkError"]
        );
        assert_eq!(shown("/fetch.js", "connect-src 'none'"), ["TypeError"]);
        assert_eq!(shown("/fetch.js", ""), ["got"]);
        let typed = "require-trusted-types-for 'script'; trusted-types p";
        let source = "watch(new Worker(trustedTypes.createPolicy('p', {createScriptURL: s => s})
            .createScriptURL('/import.js')))";
        assert_eq!(served(source, typed, &files, 1), ["TypeError"]);
    });
}

#[test]
fn local_worker_requests_are_checked_again_when_sent() {
    big_stack(|| {
        let shown = served(
            r#"watch(new Worker(url(`(async () => {
                const r = new Request("about:blank", {method:"CUSTOM",body:"worker"});
                const copy = r.clone();
                copy.headers.set("Cookie","forbidden");
                let result = "sent";
                try { await fetch(copy); } catch(e) { result = e.name; }
                postMessage([await r.text(),copy.headers.has("cookie"),result].join("/"));
            })().catch(e=>postMessage(e.name))`)))"#,
            "",
            &[],
            1,
        );
        assert_eq!(shown, ["worker/false/TypeError"]);
    });
}

#[test]
fn a_worker_fetches_through_its_page() {
    big_stack(|| {
        let shown = served(
            r#"watch(new Worker(url(`(async () => {
                const r = await fetch("https://a.test/data.json");
                postMessage([r.status, r.headers.get("content-type"), await r.json()]);
                await fetch("https://b.test/data.json").catch(e => postMessage(e.name));
                await fetch("https://a.test/data.json", {signal: AbortSignal.abort()})
                    .catch(e => postMessage(e.name));
                const c = new AbortController();
                const late = fetch("https://a.test/data.json", {signal: c.signal});
                c.abort();
                await late.catch(e => postMessage(e.name));
                const x = new XMLHttpRequest();
                x.open("GET", "https://a.test/data.json");
                x.responseType = "json";
                x.onload = () => { postMessage(["xhr", x.status, x.response]); close(); };
                x.send();
            })()`)))"#,
            "",
            &[
                (
                    "https://a.test/data.json",
                    "application/json",
                    r#"{"a":[1]}"#,
                ),
                ("https://b.test/data.json", "application/json", "{}"),
            ],
            5,
        );
        assert_eq!(
            shown,
            [
                r#"[200,"application/json",{"a":[1]}]"#,
                "TypeError",
                "AbortError",
                "AbortError",
                r#"["xhr",200,{"a":[1]}]"#,
            ]
        );
    });
}

#[test]
fn a_timer_in_a_worker_calls_its_callback_on_the_worker() {
    big_stack(|| {
        let shown = served(
            r#"const w = watch(new Worker(url(`"use strict";
                setTimeout(function () { postMessage(this === self); }, 0);
            `)));"#,
            "",
            &[],
            1,
        );
        assert_eq!(shown, ["true"]);
    });
}

#[test]
fn timers_run_in_a_worker_and_an_error_does_not_end_it() {
    big_stack(|| {
        let shown = served(
            r#"const w = watch(new Worker(url(`
                let n = 0;
                const t = setInterval(() => { postMessage(++n); if (n === 3) clearInterval(t); }, 1);
                setTimeout(() => { throw new Error("late"); }, 20);
                setTimeout(() => { postMessage(performance.now() >= 30); close(); postMessage("last"); }, 30);
                self.onerror = m => { postMessage("saw " + m); };
                onmessage = () => { throw new Error("handled"); };
                queueMicrotask(() => postMessage("first"));
                console.log("from the worker", 1);
            `)));
            w.postMessage(0);"#,
            "",
            &[],
            11,
        );
        let mut sorted = shown.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            [
                "1",
                "2",
                "3",
                "error Error: handled",
                "error Error: late",
                "first",
                "from the worker 1",
                "last",
                "saw Error: handled",
                "saw Error: late",
                "true",
            ],
            "{shown:?}"
        );
    });
}

#[test]
fn a_worker_starts_from_a_large_blob() {
    big_stack(|| {
        let html = r#"<!doctype html><script>
            const code = "/*" + "x".repeat(3 << 20) + "*/postMessage(self.constructor.name)";
            const w = new Worker(URL.createObjectURL(new Blob([code], {type: "text/javascript"})));
            w.onmessage = e => console.log(e.data);
            w.onerror = e => console.log(e.message);
        </script>"#;
        let limits = ScriptLimits::renderer();
        let mut v = start_in(LoadMode::Immediate, page(html, ""), limits);
        assert_eq!(console(&settle(&mut v)), ["DedicatedWorkerGlobalScope"]);
    });
}

#[test]
fn a_large_message_reaches_a_worker_and_comes_back() {
    big_stack(|| {
        let shown = served(
            r#"const w = watch(new Worker(url(`onmessage = e => {
                if (e.data !== 0) { postMessage(e.data + "!"); return; }
                const p = e.ports[0];
                p.onmessage = m => p.postMessage(m.data + "?");
            }`)));
            const text = "a".repeat(400000), c = new MessageChannel(), d = new MessageChannel();
            w.onmessage = e => {
                console.log(e.data.length);
                c.port1.postMessage(text);
            };
            c.port1.onmessage = e => {
                console.log(e.data.length + e.data.slice(-1));
                d.port2.onmessage = e => console.log(e.data.length);
                d.port1.postMessage(text);
            };
            w.postMessage(0, [c.port2]);
            w.postMessage(text);"#,
            "",
            &[],
            3,
        );
        assert_eq!(shown, ["400001", "400001?", "400000"]);
    });
}

#[test]
fn ports_reach_into_a_worker_and_out_of_it() {
    big_stack(|| {
        let shown = served(
            r#"const w = watch(new Worker(url(`
                onmessage = e => {
                    const [p] = e.ports;
                    p.onmessage = m => {
                        p.postMessage("echo " + m.data);
                        if (m.ports[0]) m.ports[0].postMessage("nested");
                    };
                    const c = new MessageChannel();
                    c.port1.onmessage = m => { c.port1.postMessage(m.data + 1); };
                    c.port2.postMessage;
                    postMessage("made", [c.port2]);
                    const own = new MessageChannel();
                    own.port1.onmessage = m => postMessage("inside " + m.data);
                    own.port2.postMessage(7);
                };
            `)));
            const c = new MessageChannel(), d = new MessageChannel();
            const say = p => p.onmessage = e => console.log(String(e.data));
            c.port1.postMessage("early");
            w.postMessage(0, [c.port2]);
            say(c.port1); say(d.port1);
            c.port1.postMessage("late", [d.port2]);
            w.addEventListener("message", e => {
                if (e.data !== "made") return;
                say(e.ports[0]);
                e.ports[0].postMessage(41);
            });"#,
            "",
            &[],
            6,
        );
        let mut sorted = shown.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            [
                "42",
                "echo early",
                "echo late",
                "inside 7",
                "made",
                "nested"
            ],
            "{shown:?}"
        );
    });
}

#[test]
fn a_worker_has_no_window() {
    big_stack(|| {
        let shown = served(
            r#"watch(new Worker(url(`
                const known = new Set(["Object", "Function"]);
                const found = Object.getOwnPropertyNames(globalThis)
                    .filter(n => /^(HTML|SVG|CSS(?!$|StyleValue|Keyword|Num|Unit|Math|Unparsed|Variable|Image|Trans|Matrix|Scale|Rotate|Skew|Perspective)|Document|Node|Element|Window|History|Storage|Range|Shadow|Media|Audio|local|session|parent|top|frames|open|alert|screen|get[CS])(?!Error)/.test(n)
                        || /^(document|window|history|cookieStore|customElements|Worker|SharedArrayBuffer|Atomics)$/.test(n));
                postMessage(found);
                postMessage([typeof URL, typeof TextDecoder, typeof Blob, typeof crypto.subtle, typeof atob,
                    typeof structuredClone, typeof Intl, typeof Response, typeof AbortController,
                    typeof MessageChannel, typeof performance.now(), typeof navigator.userAgent,
                    navigator.onLine, isSecureContext, String(navigator), String(location)]);
                try { location = "https://b.test/"; } catch {}
                postMessage(self.constructor.name);
                close();
            `)))"#,
            "",
            &[],
            3,
        );
        assert_eq!(shown[0], "[]");
        assert!(
            shown[1].starts_with(
                r#"["function","function","function","object","function","function","object","function","function","function","number","string",true,true,"[object WorkerNavigator]","blob:https://a.test/"#
            ),
            "{}",
            shown[1]
        );
        assert_eq!(shown[2], "DedicatedWorkerGlobalScope");
    });
}

/// Holds `/hang*` until it is cancelled, and counts what it began and what was cancelled.
struct Hang(Arc<MockFetcher>, AtomicUsize, AtomicUsize);

impl Fetcher for Hang {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if !req.url.path().starts_with("/hang") {
            return self.0.fetch(req, cancel);
        }
        self.1.fetch_add(1, Ordering::SeqCst);
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until {
            if cancel.is_cancelled() {
                self.2.fetch_add(1, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(FetchError::Cancelled)
    }
}

#[test]
fn terminating_a_worker_ends_its_requests_and_wakes_it_from_an_import() {
    big_stack(|| {
        let html = r#"<script>
            const url = c => URL.createObjectURL(new Blob([c], {type: "text/javascript"}));
            const all = ["importScripts('https://a.test/hang1')",
                "fetch('https://a.test/hang2')"].map(c => new Worker(url(c)));
            all.push(new Worker("/hang3"));
            function stop() { for (const w of all) w.terminate(); }
            function again() {
                // Every place is free again.
                for (let i = 0; i < 4; i++) {
                    const w = new Worker(url("postMessage('ready')"));
                    w.onmessage = e => console.log(e.data);
                }
            }
        </script>"#;
        let net = Arc::new(Hang(
            page(html, ""),
            AtomicUsize::new(0),
            AtomicUsize::new(0),
        ));
        let mut view = start(net.clone());
        let mut events = vec![];
        let mut pump = |view: &mut lodestone::View,
                        done: &dyn Fn(&[lodestone::ViewEvent]) -> bool| {
            let until = Instant::now() + Duration::from_secs(5);
            while !done(&events) {
                assert!(Instant::now() < until, "{events:?}");
                view.pump(Instant::now());
                events.extend(view.drain_events());
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(errors(&events).is_empty(), "{:?}", errors(&events));
        };
        pump(&mut view, &|_| net.1.load(Ordering::SeqCst) == 3);
        assert!(view.evaluate_script("stop()"));
        pump(&mut view, &|_| net.2.load(Ordering::SeqCst) == 3);
        // The threads give their places back on their own time.
        std::thread::sleep(Duration::from_millis(200));
        assert!(view.evaluate_script("again()"));
        pump(&mut view, &|events| console(events) == ["ready"; 4]);
    });
}

/// A page that starts module workers. `files` are served to every origin that may ask (CORS).
fn module_page(source: &str, policy: &str, files: &[(&str, &str, &str)]) -> Arc<MockFetcher> {
    let html = format!(
        r#"<!doctype html><script>
    function url(code) {{ return URL.createObjectURL(new Blob([code],{{type:"text/javascript"}})); }}
    function watch(w) {{
        w.onmessage = e => console.log(typeof e.data === "string" ? e.data : JSON.stringify(e.data));
        w.onerror = e => {{ e.preventDefault(); console.log("error", e.message); }};
        return w;
    }}
    function start(u, options) {{ return watch(new Worker(u, {{type: "module", ...options}})); }}
    {source}
    </script>"#
    );
    let mock = page(&html, policy);
    for (url, kind, body) in files {
        let headers = [
            ("Content-Type", *kind),
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Credentials", "true"),
        ];
        mock.respond(url, 200, &headers, body.as_bytes());
    }
    mock
}

/// The first `lines` lines of such a page.
fn moduled(source: &str, policy: &str, files: &[(&str, &str, &str)], lines: usize) -> Vec<String> {
    let shown = lines_of(&mut start(module_page(source, policy, files)), lines);
    shown.unwrap_or_else(|e| panic!("{e}: {source}"))
}

#[test]
fn a_module_worker_loads_its_graph_once_with_module_semantics() {
    big_stack(|| {
        let shown = moduled(
            r#"start("/w/main.js#part", {name: "m"})"#,
            "",
            &[
                (
                    "https://a.test/w/main.js",
                    JS,
                    r#"import {a, seen} from "./a.js";
                    import twice from "https://cdn.test/lib.js";
                    export const main = "main";
                    var own = 1;
                    postMessage([a(), seen, twice(2), this === undefined, "own" in globalThis,
                        name, import.meta.url, import.meta.resolve("./x.js"), location.pathname]);
                    const same = await import("./a.js");
                    const late = await import("./late.js");
                    postMessage([same.a === a, late.default, globalThis.runs]);
                    for (const bad of ["bare", "./gone.js", "data:text/javascript,1", "./page.html"])
                        await import(bad).catch(e => postMessage(e.name));
                    try { importScripts(); } catch (e) { postMessage(e.name); }"#,
                ),
                (
                    "https://a.test/w/a.js",
                    JS,
                    r#"import {b} from "./b.js";
                    globalThis.runs = (globalThis.runs ?? "") + "a";
                    export const seen = b();
                    export function a() { return "a"; }"#,
                ),
                // A cycle: b imports a, which imports it.
                (
                    "https://a.test/w/b.js",
                    JS,
                    r#"import {a} from "./a.js";
                    globalThis.runs = (globalThis.runs ?? "") + "b";
                    export function b() { return "b" + a(); }"#,
                ),
                (
                    "https://cdn.test/lib.js",
                    JS,
                    r#"export {default} from "./two.js""#,
                ),
                ("https://cdn.test/two.js", JS, "export default n => n * 2"),
                (
                    "https://a.test/w/late.js",
                    JS,
                    r#"import "./a.js"; export default "late""#,
                ),
                ("https://a.test/w/page.html", "text/html", "var x = 1"),
            ],
            7,
        );
        assert_eq!(
            shown,
            [
                r#"["a","ba",4,true,false,"m","https://a.test/w/main.js","https://a.test/w/x.js","/w/main.js"]"#,
                r#"[true,"late","ba"]"#,
                "TypeError",
                "TypeError",
                "TypeError",
                "TypeError",
                "TypeError",
            ]
        );
    });
}

#[test]
fn a_redirected_module_keeps_its_name_and_imports_from_where_it_is() {
    big_stack(|| {
        let mock = module_page(
            "start('/main.js')",
            "",
            &[
                (
                    "https://a.test/deep/main.js",
                    JS,
                    r#"import a from "./a.js"; import again from "../main.js";
                    export default "main"; postMessage([a, import.meta.url, location.pathname]);"#,
                ),
                ("https://a.test/deep/a.js", JS, "export default 'a'"),
            ],
        );
        let to = [("Location", "/deep/main.js")];
        mock.respond("https://a.test/main.js", 302, &to, b"");
        let shown = lines_of(&mut start(mock), 1).unwrap();
        assert_eq!(
            shown,
            [r#"["a","https://a.test/deep/main.js","/deep/main.js"]"#]
        );
    });
}

#[test]
fn a_blob_module_worker_imports_blobs_and_the_network() {
    big_stack(|| {
        let shown = moduled(
            r#"const dep = url("export default 'blob'");
            start(url(`import a from "${dep}";
                import b from "https://a.test/b.js";
                postMessage([a, b, import.meta.url === location.href, typeof this]);
                await import("./relative.js").catch(e => postMessage(e.name));`))"#,
            "",
            &[("https://a.test/b.js", JS, "export default 'net'")],
            2,
        );
        assert_eq!(shown, [r#"["blob","net",true,"undefined"]"#, "TypeError"]);
    });
}

#[test]
fn a_module_worker_that_cannot_load_or_link_gets_one_error_and_runs_nothing() {
    big_stack(|| {
        let main = |import: &str| format!("{import}; postMessage('ran')");
        let gone = main("import './gone.js'");
        let typed = main("import './page.html'");
        let data = main("import 'data:text/javascript,1'");
        let opaque = main("import 'https://no-cors.test/x.js'");
        let json = main("import x from './x.json' with {type: 'json'}");
        let bare = main("import 'bare'");
        let parse = main("import './broken.js'");
        let link = main("import {missing} from './ok.js'");
        let files = [
            ("https://a.test/gone-main.js", JS, gone.as_str()),
            ("https://a.test/typed.js", JS, &typed),
            ("https://a.test/data.js", JS, &data),
            ("https://a.test/opaque.js", JS, &opaque),
            ("https://a.test/json.js", JS, &json),
            ("https://a.test/bare.js", JS, &bare),
            ("https://a.test/parse.js", JS, &parse),
            ("https://a.test/link.js", JS, &link),
            (
                "https://a.test/plain.js",
                "text/plain",
                "postMessage('ran')",
            ),
            ("https://a.test/page.html", "text/html", "1"),
            ("https://a.test/x.json", "application/json", "{}"),
            ("https://a.test/broken.js", JS, "export const = ;"),
            ("https://a.test/ok.js", JS, "export const here = 1"),
        ];
        let shown = |name: &str| {
            let source = format!("start('/{name}.js')");
            let mock = module_page(&source, "", &files);
            mock.respond(
                "https://no-cors.test/x.js",
                200,
                &[("Content-Type", JS)],
                b"1",
            );
            let mut view = start(mock);
            let mut shown = lines_of(&mut view, 1).unwrap();
            // Nothing more comes.
            shown.extend(console(&settle(&mut view)).into_iter().map(String::from));
            assert_eq!(shown.len(), 1, "{name}: {shown:?}");
            shown.remove(0)
        };
        for name in [
            "gone-main",
            "typed",
            "data",
            "opaque",
            "json",
            "plain",
            "none",
        ] {
            let line = shown(name);
            // A static import that does not resolve is found when the graph links.
            let expected = match name {
                "data" => "error TypeError",
                _ => "error Script error.",
            };
            assert!(line.starts_with(expected), "{name}: {line}");
        }
        for (name, kind) in [
            ("bare", "error TypeError"),
            ("parse", "error SyntaxError"),
            ("link", "error SyntaxError"),
        ] {
            let line = shown(name);
            assert!(line.starts_with(kind), "{name}: {line}");
        }
    });
}

#[test]
fn a_module_workers_imports_are_under_the_pages_policy() {
    big_stack(|| {
        let files = [
            (
                "https://a.test/main.js",
                JS,
                "import 'https://cdn.test/dep.js'; postMessage('ran')",
            ),
            (
                "https://a.test/dynamic.js",
                JS,
                "import('https://cdn.test/dep.js').then(() => postMessage('ran'), e => postMessage(e.name))",
            ),
            ("https://cdn.test/dep.js", JS, "1"),
        ];
        let shown = |name: &str, policy: &str| {
            let policy = format!("script-src 'unsafe-inline'{policy}");
            moduled(&format!("start('/{name}.js')"), &policy, &files, 1)
        };
        let own = "; worker-src 'self'";
        let both = " https://cdn.test; worker-src 'self'";
        assert_eq!(shown("main", own), ["error Script error."]);
        assert_eq!(shown("dynamic", own), ["TypeError"]);
        assert_eq!(shown("main", both), ["ran"]);
        assert_eq!(shown("dynamic", both), ["ran"]);
        assert_eq!(shown("main", ""), ["error Script error."]);
    });
}

#[test]
fn the_credentials_option_goes_with_a_module_workers_requests() {
    big_stack(|| {
        use lodestone::CredentialsMode::{Include, Omit, SameOrigin};
        for (options, mode) in [
            ("{}", SameOrigin),
            ("{credentials: 'omit'}", Omit),
            ("{credentials: 'include'}", Include),
        ] {
            let mock = module_page(
                &format!("start('/main.js', {options})"),
                "",
                &[
                    (
                        "https://a.test/main.js",
                        JS,
                        "import './a.js'; await import('./b.js'); postMessage('ran')",
                    ),
                    ("https://a.test/a.js", JS, "1"),
                    ("https://a.test/b.js", JS, "2"),
                ],
            );
            assert_eq!(lines_of(&mut start(mock.clone()), 1).unwrap(), ["ran"]);
            let seen: Vec<_> = mock
                .calls()
                .iter()
                .filter(|r| r.url.path().ends_with(".js"))
                .map(|r| r.credentials)
                .collect();
            assert_eq!(seen, [mode; 3], "{options}");
        }
    });
}

#[test]
fn messages_reach_a_module_worker_once_it_has_run_also_while_it_awaits() {
    big_stack(|| {
        let shown = moduled(
            r#"const w = start("/main.js"), c = new MessageChannel();
            w.postMessage("one");
            w.postMessage("port", [c.port2]);
            c.port1.postMessage("through the port");
            w.postMessage("two");"#,
            "",
            &[
                (
                    "https://a.test/main.js",
                    JS,
                    r#"import "./dep.js";
                    onmessage = e => {
                        postMessage(e.data);
                        if (e.ports[0]) e.ports[0].onmessage = m => postMessage(m.data);
                        if (e.data === "two") go();
                    };
                    let go;
                    const all = new Promise(resolve => go = resolve);
                    postMessage("run");
                    // Only the messages that wait can end this.
                    await all;
                    postMessage("resumed");"#,
                ),
                ("https://a.test/dep.js", JS, "1"),
            ],
            6,
        );
        let mut sorted = shown.clone();
        assert_eq!(sorted[0], "run", "{shown:?}");
        sorted.sort();
        assert_eq!(
            sorted,
            ["one", "port", "resumed", "run", "through the port", "two"],
            "{shown:?}"
        );
    });
}

#[test]
fn an_error_of_a_module_worker_reaches_both_sides_and_it_goes_on() {
    big_stack(|| {
        for code in [
            "throw new RangeError('boom')",
            "await new Promise(r => setTimeout(r, 1)); throw new RangeError('boom')",
        ] {
            let source = format!(
                "const w = start(url(`onerror = (m, f, l, c, e) => {{ postMessage('saw ' + e.name) }};
                    onmessage = e => postMessage(e.data);
                    {code}`)); w.postMessage('alive')"
            );
            let mut shown = moduled(&source, "", &[], 3);
            shown.sort();
            assert_eq!(shown, ["alive", "error RangeError: boom", "saw RangeError"]);
        }
    });
}

#[test]
fn import_works_in_a_classic_worker() {
    big_stack(|| {
        let shown = moduled(
            r#"watch(new Worker("/w/classic.js"))"#,
            "",
            &[
                (
                    "https://a.test/w/classic.js",
                    JS,
                    r#"importScripts("../old.js");
                    import("./a.js").then(async m => postMessage([m.default, await later()]));
                    import("bare").catch(e => postMessage(e.name));"#,
                ),
                (
                    "https://a.test/old.js",
                    JS,
                    "function later() { return import('./b.js').then(m => m.default); }",
                ),
                (
                    "https://a.test/w/a.js",
                    JS,
                    "import b from '/b.js'; export default 'a' + b",
                ),
                ("https://a.test/b.js", JS, "export default 'b'"),
            ],
            2,
        );
        assert_eq!(shown, ["TypeError", r#"["ab","b"]"#]);
    });
}

#[test]
fn a_module_workers_graph_and_tasks_are_bounded() {
    big_stack(|| {
        let shown = moduled(r#"start(url("while (true) {}"))"#, "", &[], 1);
        assert_eq!(shown, ["error script deadline exceeded"]);
        // More source than the page's script budget, over the whole graph.
        let big = format!("export default 1; //{}", "x".repeat(3000));
        let mock = module_page(
            r#"start("/main.js"); "#,
            "",
            &[
                (
                    "https://a.test/main.js",
                    JS,
                    "import './a.js'; import './b.js'; postMessage('ran')",
                ),
                ("https://a.test/a.js", JS, &big),
                ("https://a.test/b.js", JS, &big),
            ],
        );
        let limits = ScriptLimits {
            script_bytes: 4096,
            ..Default::default()
        };
        let mut view = start_in(LoadMode::Immediate, mock, limits);
        assert_eq!(lines_of(&mut view, 1).unwrap(), ["error Script error."]);
    });
}

#[test]
fn terminating_or_leaving_ends_a_module_workers_loading() {
    big_stack(|| {
        let html = r#"<iframe id=f srcdoc="<script>new Worker('/main.js', {type: 'module'})</script>"></iframe>
        <script>
            const url = c => URL.createObjectURL(new Blob([c], {type: "text/javascript"}));
            const all = ["import 'https://a.test/hang1'; postMessage('sentinel')",
                "await import('https://a.test/hang2'); postMessage('sentinel')"]
                .map(c => new Worker(url(c), {type: "module"}));
            for (const w of all) w.onmessage = w.onerror = () => console.log("sentinel");
            function stop() {
                for (const w of all) w.terminate();
                document.getElementById("f").remove();
            }
            function again() {
                // Every place is free again.
                for (let i = 0; i < 4; i++) {
                    const w = new Worker(url("postMessage('ready')"), {type: "module"});
                    w.onmessage = e => console.log(e.data);
                }
            }
        </script>"#;
        let mock = page(html, "");
        let main = b"import '/hang3'";
        mock.respond("https://a.test/main.js", 200, &[("Content-Type", JS)], main);
        let net = Arc::new(Hang(mock, AtomicUsize::new(0), AtomicUsize::new(0)));
        let mut view = start(net.clone());
        let mut events = vec![];
        let mut pump = |view: &mut lodestone::View,
                        done: &dyn Fn(&[lodestone::ViewEvent]) -> bool| {
            let until = Instant::now() + Duration::from_secs(5);
            while !done(&events) {
                assert!(Instant::now() < until, "{events:?}");
                view.pump(Instant::now());
                events.extend(view.drain_events());
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(errors(&events).is_empty(), "{:?}", errors(&events));
        };
        // The page is not held up: its scripts run while the three graphs hang.
        pump(&mut view, &|_| net.1.load(Ordering::SeqCst) == 3);
        assert!(view.evaluate_script("stop()"));
        pump(&mut view, &|_| net.2.load(Ordering::SeqCst) == 3);
        std::thread::sleep(Duration::from_millis(200));
        assert!(view.evaluate_script("again()"));
        pump(&mut view, &|events| console(events) == ["ready"; 4]);
    });
}

#[test]
fn webassembly_runs_in_a_worker_under_the_creators_policy() {
    let source = r#"
        const u=url(`onmessage=async e=>{
            try{postMessage((await WebAssembly.instantiate(e.data)).instance.exports.f())}catch(e){postMessage(e.name)}
        }`);
        watch(new Worker(u)).postMessage(new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,0,1,127,3,2,1,0,7,5,1,1,102,0,0,10,6,1,4,0,65,42,11]));
    "#;
    big_stack(move || {
        check(
            source,
            "script-src 'unsafe-inline' 'wasm-unsafe-eval' blob:",
            &["42"],
        );
        check(
            source,
            "script-src 'unsafe-inline' blob:",
            &["CompileError"],
        );
    });
}

#[test]
fn a_webassembly_module_goes_to_a_worker_and_back() {
    let source = r#"
        const u=url(`onmessage=e=>{
            const {module,again}=e.data;
            const f=new WebAssembly.Instance(module).exports.f();
            postMessage([module===again,module instanceof WebAssembly.Module,f].join());
            postMessage(module);
        }`);
        const bytes=new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,0,1,127,3,2,1,0,7,5,1,1,102,0,0,10,6,1,4,0,65,42,11]);
        const module=new WebAssembly.Module(bytes), w=watch(new Worker(u));
        w.addEventListener("message",e=>{
            if(typeof e.data!=="string")console.log(new WebAssembly.Instance(e.data).exports.f());
        });
        w.postMessage({module,again:module});
        const copy=structuredClone(module);
        console.log(copy!==module,WebAssembly.Module.exports(copy)[0].name);
        const refused=f=>{try{f();console.log("taken")}catch(e){console.log(e.name)}};
        refused(()=>history.pushState(module,""));
        refused(()=>structuredClone(new WebAssembly.Instance(module)));
        refused(()=>structuredClone(new WebAssembly.Memory({initial:1})));
    "#;
    big_stack(move || {
        check(
            source,
            "",
            &[
                "true f",
                "DataCloneError",
                "DataCloneError",
                "DataCloneError",
                "true,true,42",
                "[object WebAssembly.Module]",
                "42",
            ],
        );
    });
}

#[test]
fn a_webassembly_module_does_not_reach_another_origin() {
    big_stack(|| {
        let html = r#"<iframe id=f sandbox=allow-scripts srcdoc="<script>
            onmessage=e=>parent.postMessage(typeof e.data,'*');
            onmessageerror=()=>parent.postMessage('error','*')</script>"></iframe><script>
            onmessage=e=>console.log(e.data);
            f.onload=()=>{
                const bytes=new Uint8Array([0,97,115,109,1,0,0,0]);
                f.contentWindow.postMessage(1,"*");
                f.contentWindow.postMessage(new WebAssembly.Module(bytes),"*");
            }</script>"#;
        let mut v = start(page(html, ""));
        let mut events = settle(&mut v);
        for _ in 0..20 {
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        assert_eq!(errors(&events), Vec::<&str>::new());
        assert_eq!(console(&events), ["number", "error"]);
    });
}
