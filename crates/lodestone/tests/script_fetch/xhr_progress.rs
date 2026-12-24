//! XHR upload and download progress: the upload listener flag forces a CORS preflight before
//! any body byte is sent, and no progress, head or upload completion reaches script for a
//! response that failed its checks.

use std::{io::Read, sync::atomic::AtomicUsize};

use super::*;

type Handler = dyn Fn(&FetchRequest, &CancelToken) -> Option<FetchResponse> + Send + Sync;

/// A transport answering from a closure, after serving the page.
struct Served {
    handler: Box<Handler>,
    calls: Mutex<Vec<FetchRequest>>,
}

impl Served {
    fn new(
        handler: impl Fn(&FetchRequest, &CancelToken) -> Option<FetchResponse> + Send + Sync + 'static,
    ) -> Arc<Served> {
        Arc::new(Served {
            handler: Box::new(handler),
            calls: Mutex::default(),
        })
    }

    /// The requests after the page, as `METHOD url credentials body`.
    fn calls(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.destination != Destination::Document)
            .map(|r| {
                format!(
                    "{} {} {:?} {}",
                    r.method.as_str(),
                    r.url,
                    r.credentials,
                    r.body
                        .as_deref()
                        .map_or("-".into(), |b| String::from_utf8_lossy(b).into_owned())
                )
            })
            .collect()
    }
}

impl Fetcher for Served {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        self.calls.lock().unwrap().push(req.clone());
        if req.destination == Destination::Document {
            return Ok(response(
                200,
                &[("Content-Type", "text/html")],
                b"<!doctype html>",
            ));
        }
        (self.handler)(req, cancel).ok_or(FetchError::Cancelled)
    }
}

fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> FetchResponse {
    FetchResponse::new(
        status,
        headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        Box::new(Cursor::new(body.to_vec())),
    )
}

/// `chunks` chunks of `size` bytes, each after `delay`; counts the chunks it served and stops
/// once the fetch is cancelled.
struct Slow {
    chunks: usize,
    size: usize,
    delay: Duration,
    cancel: CancelToken,
    served: Arc<AtomicUsize>,
}

impl Read for Slow {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.chunks == 0 {
            return Ok(0);
        }
        std::thread::sleep(self.delay);
        if self.cancel.is_cancelled() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        self.chunks -= 1;
        self.served.fetch_add(1, Ordering::SeqCst);
        let n = self.size.min(buf.len());
        buf[..n].fill(b'x');
        Ok(n)
    }
}

fn slow(
    headers: &[(&str, &str)],
    chunks: usize,
    delay: u64,
    cancel: &CancelToken,
    served: &Arc<AtomicUsize>,
) -> FetchResponse {
    let mut all: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    all.push(("Content-Length".into(), (chunks * 1000).to_string()));
    FetchResponse::new(
        200,
        all,
        Box::new(Slow {
            chunks,
            size: 1000,
            delay: Duration::from_millis(delay),
            cancel: cancel.clone(),
            served: served.clone(),
        }),
    )
}

/// Logs every event of `xhr` and, with `upload`, of `xhr.upload` (registered before `send`),
/// and prints the log at the XHR's `loadend`.
const TRACE: &str = r#"
    var log=[];
    function trace(t,name){
        for(const type of ['loadstart','progress','load','error','abort','timeout','loadend'])
            t.addEventListener(type,e=>{
                log.push(name+':'+e.type+':'+e.loaded+':'+e.total+':'+e.lengthComputable);
                if(name==='xhr'&&e.type==='loadend') console.log(log.join(' '));
            });
    }
    function request(method,url,body,upload,setup){
        log=[];
        const xhr=new XMLHttpRequest();
        xhr.open(method,url);
        trace(xhr,'xhr');
        xhr.onreadystatechange=()=>log.push('rs'+xhr.readyState+':'+xhr.status);
        if(upload) trace(xhr.upload,'up');
        if(setup) setup(xhr);
        xhr.send(body);
        return xhr;
    }
"#;

const UPLOADED: &str =
    "up:loadstart:0:3:true up:progress:3:3:true up:load:3:3:true up:loadend:3:3:true";
const UPLOAD_FAILED: &str = "up:loadstart:0:3:true rs4:0 up:error:0:0:false up:loadend:0:0:false xhr:error:0:0:false xhr:loadend:0:0:false";

fn page(fetcher: Arc<dyn Fetcher>) -> View {
    let mut v = view(fetcher, None);
    assert!(v.evaluate_script(TRACE));
    v
}

#[test]
fn upload_listeners_force_a_preflight_before_any_body_byte_is_sent() {
    big_stack(|| {
        let allow = Arc::new(AtomicBool::new(true));
        let gate = allow.clone();
        let served = Served::new(move |_, _| {
            Some(if gate.load(Ordering::SeqCst) {
                response(200, &[ORIGIN], b"ok")
            } else {
                response(200, &[], b"denied")
            })
        });
        let mut v = page(served.clone());
        // No upload listener: a safelisted POST goes out without a preflight.
        assert_eq!(
            run(&mut v, "request('POST','https://b.test/api','abc',false)"),
            [
                "xhr:loadstart:0:0:false rs2:200 rs3:200 xhr:progress:2:0:false rs4:200 xhr:load:2:0:false xhr:loadend:2:0:false"
            ]
        );
        assert_eq!(served.calls(), ["POST https://b.test/api SameOrigin abc"]);
        // A listener on `upload` at send(): OPTIONS first, credential-less and without a body.
        served.calls.lock().unwrap().clear();
        assert_eq!(
            run(&mut v, "request('POST','https://b.test/api','abc',true)"),
            [format!(
                "xhr:loadstart:0:0:false {UPLOADED} rs2:200 rs3:200 xhr:progress:2:0:false rs4:200 xhr:load:2:0:false xhr:loadend:2:0:false"
            )]
        );
        assert_eq!(
            served.calls(),
            [
                "OPTIONS https://b.test/api Omit -",
                "POST https://b.test/api SameOrigin abc"
            ]
        );
        {
            let calls = served.calls.lock().unwrap();
            let pre = calls.iter().find(|r| r.method == Method::Options).unwrap();
            assert_eq!(header(pre, "access-control-request-method"), Some("POST"));
            assert_eq!(header(pre, "access-control-request-headers"), None);
        }
        // A denied preflight: the body is never sent and no upload completion is reported.
        served.calls.lock().unwrap().clear();
        allow.store(false, Ordering::SeqCst);
        assert_eq!(
            run(&mut v, "request('POST','https://b.test/api','abc',true)"),
            [format!("xhr:loadstart:0:0:false {UPLOAD_FAILED}")]
        );
        assert_eq!(served.calls(), ["OPTIONS https://b.test/api Omit -"]);
        // Even a GET is preflighted (the flag does not depend on a body), but has no upload events.
        served.calls.lock().unwrap().clear();
        assert_eq!(
            run(&mut v, "request('GET','https://b.test/api',null,true)"),
            ["xhr:loadstart:0:0:false rs4:0 xhr:error:0:0:false xhr:loadend:0:0:false"]
        );
        assert_eq!(served.calls(), ["OPTIONS https://b.test/api Omit -"]);
        // A listener added after send() neither forces a preflight nor gets events; a
        // same-origin request is never preflighted.
        served.calls.lock().unwrap().clear();
        allow.store(true, Ordering::SeqCst);
        assert_eq!(
            run(
                &mut v,
                "const late=request('POST','https://b.test/api','abc',false);trace(late.upload,'up');"
            ),
            [
                "xhr:loadstart:0:0:false rs2:200 rs3:200 xhr:progress:2:0:false rs4:200 xhr:load:2:0:false xhr:loadend:2:0:false"
            ]
        );
        assert_eq!(
            run(&mut v, "request('POST','/same','abc',true)"),
            [format!(
                "xhr:loadstart:0:0:false {UPLOADED} rs2:200 rs3:200 xhr:progress:2:0:false rs4:200 xhr:load:2:0:false xhr:loadend:2:0:false"
            )]
        );
        assert_eq!(
            served.calls(),
            [
                "POST https://b.test/api SameOrigin abc",
                "POST https://a.test/same SameOrigin abc"
            ]
        );
    });
}

#[test]
fn download_progress_follows_the_head_and_is_bounded() {
    big_stack(|| {
        let served_chunks = Arc::new(AtomicUsize::new(0));
        let counter = served_chunks.clone();
        let served = Served::new(move |_, cancel| Some(slow(&[], 4, 80, cancel, &counter)));
        let mut v = page(served.clone());
        let line = run(&mut v, "request('GET','/slow',null,false)").remove(0);
        let events: Vec<&str> = line.split(' ').collect();
        assert_eq!(events[..2], ["xhr:loadstart:0:0:false", "rs2:200"]);
        assert_eq!(events[2], "rs3:200");
        assert_eq!(
            events[events.len() - 4..],
            [
                "xhr:progress:4000:4000:true",
                "rs4:200",
                "xhr:load:4000:4000:true",
                "xhr:loadend:4000:4000:true"
            ],
            "{line}"
        );
        // Intermediate progress: increasing, below the total, at LOADING.
        let partial: Vec<u64> = events[3..events.len() - 4]
            .iter()
            .map(|e| {
                let parts: Vec<&str> = e.split(':').collect();
                assert_eq!(parts[..2], ["xhr", "progress"], "{line}");
                assert_eq!(parts[3], "4000");
                parts[2].parse().unwrap()
            })
            .collect();
        assert!(partial.len() >= 2, "{line}");
        assert!(partial.windows(2).all(|w| w[0] <= w[1]), "{line}");
        assert!(partial.iter().all(|&n| n > 0 && n < 4000), "{line}");
        assert_eq!(served_chunks.load(Ordering::SeqCst), 4);
        // Many fast chunks: the 50 ms interval bounds the events.
        let served = Served::new(|_, cancel| {
            Some(slow(&[], 400, 0, cancel, &Arc::new(AtomicUsize::new(0))))
        });
        let mut v = page(served);
        let line = run(&mut v, "request('GET','/fast',null,false)").remove(0);
        let count = line.matches("xhr:progress").count();
        assert!((1..=10).contains(&count), "{line}");
    });
}

#[test]
fn responses_that_fail_cors_report_no_head_size_or_upload_completion() {
    big_stack(|| {
        let served_chunks = Arc::new(AtomicUsize::new(0));
        let counter = served_chunks.clone();
        // The preflight passes; the actual response does not carry CORS headers.
        let served = Served::new(move |req, cancel| {
            Some(if req.method == Method::Options {
                response(200, &[ORIGIN], b"")
            } else {
                slow(&[("X-Secret", "1")], 3, 60, cancel, &counter)
            })
        });
        let mut v = page(served.clone());
        assert_eq!(
            run(&mut v, "request('GET','https://b.test/api',null,false)"),
            ["xhr:loadstart:0:0:false rs4:0 xhr:error:0:0:false xhr:loadend:0:0:false"]
        );
        assert_eq!(
            run(&mut v, "request('POST','https://b.test/api','abc',true)"),
            [format!("xhr:loadstart:0:0:false {UPLOAD_FAILED}")]
        );
        assert_eq!(
            served.calls(),
            [
                "GET https://b.test/api SameOrigin -",
                "OPTIONS https://b.test/api Omit -",
                "POST https://b.test/api SameOrigin abc"
            ]
        );
    });
}

#[test]
fn oversized_responses_report_no_head_or_progress() {
    big_stack(|| {
        // Declared over the 16 MiB cap: refused before the head is announced.
        let served = Served::new(|_, _| {
            Some(FetchResponse::new(
                200,
                vec![("Content-Length".into(), (17 << 20).to_string())],
                Box::new(Cursor::new(vec![b'x'; 1000])),
            ))
        });
        let mut v = page(served);
        assert_eq!(
            run(&mut v, "request('GET','/declared',null,false)"),
            ["xhr:loadstart:0:0:false rs4:0 xhr:error:0:0:false xhr:loadend:0:0:false"]
        );
    });
}

#[test]
fn redirects_preflight_each_cross_origin_hop_and_deny_without_progress() {
    big_stack(|| {
        let served = Served::new(|req, _| {
            let url = req.url.as_str();
            Some(match url {
                "https://a.test/jump" => response(307, &[("Location", API)], b""),
                "https://a.test/away" => response(307, &[("Location", "https://c.test/x")], b""),
                API => response(200, &[ORIGIN], b"ok"),
                _ => response(200, &[], b"private"),
            })
        });
        let mut v = page(served.clone());
        assert_eq!(
            run(&mut v, "request('POST','/jump','abc',true)"),
            [format!(
                "xhr:loadstart:0:0:false {UPLOADED} rs2:200 rs3:200 xhr:progress:2:0:false rs4:200 xhr:load:2:0:false xhr:loadend:2:0:false"
            )]
        );
        assert_eq!(
            served.calls(),
            [
                "POST https://a.test/jump SameOrigin abc",
                "OPTIONS https://b.test/api Omit -",
                "POST https://b.test/api SameOrigin abc"
            ]
        );
        served.calls.lock().unwrap().clear();
        assert_eq!(
            run(&mut v, "request('POST','/away','abc',true)"),
            [format!("xhr:loadstart:0:0:false {UPLOAD_FAILED}")]
        );
        // The redirect target's preflight failed: no body went to c.test.
        assert_eq!(
            served.calls(),
            [
                "POST https://a.test/away SameOrigin abc",
                "OPTIONS https://c.test/x Omit -"
            ]
        );
    });
}

#[test]
fn credentialed_uploads_need_credentialed_cors_on_the_preflight_and_the_response() {
    big_stack(|| {
        const CREDS: (&str, &str) = ("Access-Control-Allow-Credentials", "true");
        let mode = Arc::new(AtomicUsize::new(0));
        let current = mode.clone();
        let served = Served::new(move |req, _| {
            let preflight = req.method == Method::Options;
            Some(match (current.load(Ordering::SeqCst), preflight) {
                (0, _) => response(200, &[ORIGIN, CREDS], b"ok"),
                (1, true) => response(200, &[ORIGIN], b""),
                (_, true) => response(200, &[ORIGIN, CREDS], b""),
                (_, false) => response(200, &[ORIGIN], b"ok"),
            })
        });
        let mut v = page(served.clone());
        let send = "request('POST','https://b.test/api','abc',true,x=>{x.withCredentials=true})";
        assert_eq!(
            run(&mut v, send),
            [format!(
                "xhr:loadstart:0:0:false {UPLOADED} rs2:200 rs3:200 xhr:progress:2:0:false rs4:200 xhr:load:2:0:false xhr:loadend:2:0:false"
            )]
        );
        assert_eq!(
            served.calls(),
            [
                "OPTIONS https://b.test/api Omit -",
                "POST https://b.test/api Include abc"
            ]
        );
        // The preflight lacks Allow-Credentials: nothing else is sent.
        served.calls.lock().unwrap().clear();
        mode.store(1, Ordering::SeqCst);
        assert_eq!(
            run(&mut v, send),
            [format!("xhr:loadstart:0:0:false {UPLOAD_FAILED}")]
        );
        assert_eq!(served.calls(), ["OPTIONS https://b.test/api Omit -"]);
        // The response lacks it: the body was sent, but script learns only of an error.
        served.calls.lock().unwrap().clear();
        mode.store(2, Ordering::SeqCst);
        assert_eq!(
            run(&mut v, send),
            [format!("xhr:loadstart:0:0:false {UPLOAD_FAILED}")]
        );
        assert_eq!(
            served.calls(),
            [
                "OPTIONS https://b.test/api Omit -",
                "POST https://b.test/api Include abc"
            ]
        );
    });
}

#[test]
fn abort_and_timeout_during_upload_report_upload_failure_once() {
    big_stack(|| {
        for timed in [false, true] {
            let transport = Arc::new(Blocked::default());
            let mut v = page(transport.clone());
            let setup = if timed { "x=>{x.timeout=20}" } else { "null" };
            assert!(v.evaluate_script(&format!(
                "var x=request('POST','/blocked','abc',true,{setup});"
            )));
            wait_flag(&transport.entered);
            let lines = if timed {
                let t = Instant::now();
                v.pump(t);
                v.pump(t + Duration::from_secs(1));
                messages(&mut v)
            } else {
                run(&mut v, "x.abort();x.abort();")
            };
            let ty = if timed { "timeout" } else { "abort" };
            assert_eq!(
                lines,
                [format!(
                    "xhr:loadstart:0:0:false up:loadstart:0:3:true rs4:0 up:{ty}:0:0:false up:loadend:0:0:false xhr:{ty}:0:0:false xhr:loadend:0:0:false"
                )]
            );
            wait_flag(&transport.cancelled);
            v.pump(Instant::now());
            assert!(messages(&mut v).is_empty());
        }
    });
}

#[test]
fn abort_during_download_stops_the_reader_and_later_progress() {
    big_stack(|| {
        let served_chunks = Arc::new(AtomicUsize::new(0));
        let counter = served_chunks.clone();
        let served = Served::new(move |_, cancel| Some(slow(&[], 20, 60, cancel, &counter)));
        let mut v = page(served);
        let line = run(
            &mut v,
            "request('GET','/slow',null,false,x=>{x.onprogress=()=>x.abort()})",
        )
        .remove(0);
        assert!(
            line.starts_with("xhr:loadstart:0:0:false rs2:200 rs3:200 xhr:progress:1000:20000:true rs4:0 xhr:abort:0:0:false xhr:loadend:0:0:false"),
            "{line}"
        );
        let deadline = Instant::now() + Duration::from_millis(400);
        while Instant::now() < deadline {
            v.pump(Instant::now());
            assert!(messages(&mut v).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(served_chunks.load(Ordering::SeqCst) < 20);
    });
}

#[test]
fn upload_target_interfaces_are_branded_and_not_constructible() {
    big_stack(|| {
        let (mut v, _) = setup("");
        assert_eq!(
            run(
                &mut v,
                r#"
            const x=new XMLHttpRequest(), u=x.upload, out=[];
            out.push(u===x.upload, u instanceof XMLHttpRequestUpload, u instanceof XMLHttpRequestEventTarget,
                x instanceof XMLHttpRequestEventTarget, u instanceof EventTarget, 'onreadystatechange' in u);
            for (const C of [XMLHttpRequestUpload, XMLHttpRequestEventTarget])
                try { new C(); out.push('constructed') } catch (e) { out.push(e.name) }
            try { class S extends XMLHttpRequestEventTarget {} new S(); out.push('sub') } catch (e) { out.push(e.name) }
            class Mine extends XMLHttpRequest {} out.push(new Mine().upload instanceof XMLHttpRequestUpload);
            const f=()=>{}; u.onprogress=f; out.push(u.onprogress===f);
            try { Object.getOwnPropertyDescriptor(XMLHttpRequestEventTarget.prototype,'onload').get.call({}) }
            catch (e) { out.push(e.name) }
            console.log(out.join(' '));
        "#
            ),
            ["true true true true true false TypeError TypeError TypeError true true TypeError"]
        );
    });
}

#[test]
fn an_abort_while_the_body_is_converted_fires_no_upload_loadstart() {
    big_stack(|| {
        let transport = Arc::new(Blocked::default());
        let mut v = page(transport.clone());
        // Converting the body runs page code, which aborts the request before it starts.
        assert!(v.evaluate_script(
            "var x; request('POST','/blocked',{toString(){x.abort();return 'abc'}},true,r=>{x=r});"
        ));
        v.pump(Instant::now());
        messages(&mut v);
        let lines = run(&mut v, "console.log(log.join(' '))");
        assert_eq!(lines.len(), 1, "{lines:?}");
        let after_abort = lines[0].split("xhr:abort").nth(1).unwrap_or("");
        assert!(!after_abort.contains("up:loadstart"), "{lines:?}");
        assert!(!transport.entered.load(Ordering::SeqCst), "{lines:?}");
    });
}
