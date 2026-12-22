//! Worker admission and delivery through the page, with the same mock
//! transport and event loop as the module tests.
use super::script_modules::{big_stack, console, errors, page, run, start};
use std::time::{Duration, Instant};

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
                "undefined,undefined,undefined,undefined,undefined,undefined,undefined,true,https://a.test",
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
            "watch(new Worker(url(code,'text/plain')));",
            "watch(new Worker(url(code,'')));",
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
        attempt(()=>new Worker(u,{type:"module"}));
        attempt(()=>new Worker("https://"));
        const all=[0,1,2,3].map(()=>watch(new Worker(u)));
        attempt(()=>new Worker(u));
        const a=all[0];
        attempt(()=>a.postMessage(()=>1));
        attempt(()=>a.postMessage(0,[{}]));
        for(let i=0;i<64;i++) a.postMessage(i);
        attempt(()=>all[1].postMessage(0));
        a.terminate();
        all[1].postMessage(1);
        for(const x of all)x.terminate();
        const w=watch(new Worker(url("postMessage('recovered')")));
        const b=new ArrayBuffer(65528);
        for(let i=0;i<16;i++)w.postMessage(b);
        attempt(()=>w.postMessage(1));
        w.terminate();
        watch(new Worker(url("postMessage('done');close()")));
    "#,
            "",
            &[
                "NotSupportedError",
                "SyntaxError",
                "QuotaExceededError",
                "DataCloneError",
                "DataCloneError",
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
        check(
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
            &[
                "made 4",
                "Script error.",
                "Script error.",
                "Script error.",
                "Script error.",
                "done",
            ],
        )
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
            &["both"],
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
        try { w.postMessage("c", [new MessageChannel().port1]); } catch (x) { console.log(x.name); }
    "#,
            "",
            &[
                "DataCloneError",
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
