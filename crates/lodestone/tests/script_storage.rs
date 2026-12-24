//! Public-API storage isolation, persistence and CookieJar tests.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use lode_net::{CachingFetcher, CookieJar, MockFetcher, SiteContext};
use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    Origin, ScriptLimits, StorageBackend, StorageChange, StorageConfig, StorageEntry, StorageError,
    Url, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/dir/page";

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn engine(config: StorageConfig) -> Engine {
    Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    })
    .with_web_storage(config)
}

fn view(engine: &Engine, fetcher: Arc<dyn Fetcher>) -> View {
    engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy: None,
        },
    )
}

fn pages(urls: &[&str]) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    for url in urls {
        mock.respond(
            url,
            200,
            &[("Content-Type", "text/html")],
            b"<!doctype html>",
        );
    }
    mock
}

fn messages(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
            ViewEvent::LoadFailed { error, .. } => panic!("load failed: {error:?}"),
            _ => None,
        })
        .collect()
}

fn run(v: &mut View, script: &str) -> Vec<String> {
    assert!(v.evaluate_script(script));
    messages(v)
}

const READ: &str = "console.log(localStorage.getItem('k'),sessionStorage.getItem('k'))";

#[test]
fn web_storage_is_partitioned_by_origin_and_session_by_view() {
    big_stack(|| {
        let e = engine(StorageConfig::default());
        let urls = [
            PAGE,
            "https://a.test/",
            "http://a.test/",
            "https://a.test:8080/",
            "https://b.test/",
        ];
        let mock = pages(&urls);
        let mut a = view(&e, mock.clone());
        a.load_url(PAGE);
        assert!(
            run(
                &mut a,
                "localStorage.setItem('k','one'); sessionStorage.setItem('k','tab')"
            )
            .is_empty()
        );
        a.reload();
        assert_eq!(run(&mut a, READ), ["one tab"]);
        a.load_url(urls[1]);
        assert_eq!(run(&mut a, READ), ["one tab"]);
        for url in &urls[2..] {
            a.load_url(url);
            assert_eq!(run(&mut a, READ), ["null null"]);
            run(
                &mut a,
                "localStorage.setItem('k','other');sessionStorage.setItem('k','another')",
            );
        }
        let mut b = view(&e, mock.clone());
        b.load_url(PAGE);
        assert_eq!(run(&mut b, READ), ["one null"]);
        run(&mut b, "localStorage.setItem('k','two')");
        a.load_url(PAGE);
        assert_eq!(run(&mut a, READ), ["two tab"]);
        let mut c = view(&engine(StorageConfig::default()), mock);
        c.load_url(PAGE);
        assert_eq!(run(&mut c, READ), ["null null"]);
    });
}

#[test]
fn keys_preserve_domstrings_and_order_and_conversions_can_reenter() {
    big_stack(|| {
        let mut v = view(&engine(StorageConfig::default()), pages(&[PAGE]));
        v.load_url(PAGE);
        let result = run(
            &mut v,
            r#"
            const s=localStorage;
            console.log(s===window.localStorage,s instanceof Storage,s!==sessionStorage);
            s.setItem("a",1);
            s.setItem("b", {toString(){s.setItem("inner",0);return "v"}});
            s.setItem("a",null);
            console.log(s.length,s.key(0),s.key(1),s.key(2),s.key(3),typeof s.getItem("a"),s.getItem("b"));
            s.setItem("\ud800", "\udfff"); s.setItem("", "");
            console.log(s.getItem("\ud800")==="\udfff",s.getItem("")==="");
            s.removeItem("a"); s.removeItem("missing");
            console.log(s.key(0),s.length);
            sessionStorage.setItem("key","s"); s.clear();
            console.log(s.length,sessionStorage.length);
            for (const bad of [()=>s.getItem(),()=>s.setItem("x"),()=>s.removeItem(),()=>s.key(),()=>s.clear.call({})]) {
                try {bad()} catch(e){console.log(e.name)}
            }
        "#,
        );
        assert_eq!(
            result,
            [
                "true true true",
                "3 a inner b null string v",
                "true true",
                "inner 4",
                "0 1",
                "TypeError",
                "TypeError",
                "TypeError",
                "TypeError",
                "TypeError"
            ]
        );
    });
}

#[test]
fn quota_counts_utf16_bytes_and_failed_writes_do_not_modify_the_previous_value() {
    big_stack(|| {
        let e = engine(StorageConfig {
            quota_bytes: 10,
            ..Default::default()
        });
        let mut v = view(&e, pages(&[PAGE]));
        v.load_url(PAGE);
        let result = run(
            &mut v,
            r#"
            const s=localStorage;
            s.setItem("k","🦊🦊");
            for(const [k,v] of [["k","12345"],["z",""]]){
                try{s.setItem(k,v)}catch(e){console.log(e.name)}
            }
            console.log(s.length,s.getItem("k"));
            s.setItem("k","1");
            s.setItem("z","23");
            sessionStorage.setItem("k","1234");
            console.log(s.length,sessionStorage.length);
            s.removeItem("z"); s.setItem("k","abc");
            console.log(s.getItem("k"));
        "#,
        );
        assert_eq!(
            result,
            [
                "QuotaExceededError",
                "QuotaExceededError",
                "1 🦊🦊",
                "2 1",
                "abc"
            ]
        );
    });
}

#[derive(Debug, Default)]
struct Backend {
    loads: Cell<usize>,
    writes: RefCell<Vec<String>>,
    fail: Cell<bool>,
}

impl StorageBackend for Backend {
    fn load(&self, origin: &Origin) -> Result<Vec<StorageEntry>, StorageError> {
        self.loads.set(self.loads.get() + 1);
        assert_eq!(origin.ascii_serialization(), "https://a.test");
        Ok(vec![StorageEntry {
            key: vec![107],
            value: vec![118],
        }])
    }

    fn apply(&self, origin: &Origin, change: StorageChange<'_>) -> Result<(), StorageError> {
        if self.fail.get() {
            return Err(StorageError::Unavailable);
        }
        let action = match change {
            StorageChange::Set { .. } => "set",
            StorageChange::Remove { .. } => "remove",
            StorageChange::Clear => "clear",
        };
        self.writes.borrow_mut().push(format!("{origin} {action}"));
        Ok(())
    }
}

#[test]
fn backend_receives_only_validated_local_changes_and_failures_are_atomic() {
    big_stack(|| {
        let backend = Rc::new(Backend::default());
        let e = engine(StorageConfig {
            backend: Some(backend.clone()),
            quota_bytes: 10,
            private: false,
        });
        let mut v = view(&e, pages(&[PAGE]));
        v.load_url(PAGE);
        assert_eq!(run(&mut v, READ), ["v null"]);
        assert_eq!(
            run(
                &mut v,
                r#"
            const s=localStorage; s.setItem("k","v"); s.removeItem("missing");
            sessionStorage.setItem("a","b");
            try {s.setItem("k","123456")} catch(e){console.log(e.name)}
            s.setItem("x","y");s.removeItem("x")
        "#
            ),
            ["QuotaExceededError"]
        );
        assert_eq!(backend.loads.get(), 1);
        assert_eq!(
            &*backend.writes.borrow(),
            &["https://a.test set", "https://a.test remove"]
        );
        backend.fail.set(true);
        assert_eq!(
            run(
                &mut v,
                r#"
            for (const f of [()=>s.clear(),()=>s.removeItem("k"),()=>s.setItem("k","x")]){
              try {f()} catch(e){console.log(e.name,s.getItem("k"))}
            }
        "#
            ),
            ["SecurityError v"; 3]
        );
        backend.fail.set(false);
        run(&mut v, "s.clear()");
        assert_eq!(
            backend.writes.borrow().last().unwrap(),
            "https://a.test clear"
        );
    });
}

#[test]
fn private_engine_never_reads_or_writes_the_supplied_backend() {
    big_stack(|| {
        let backend = Rc::new(Backend::default());
        let e = engine(StorageConfig {
            private: true,
            backend: Some(backend.clone()),
            ..Default::default()
        });
        let mut v = view(&e, pages(&[PAGE]));
        v.load_url(PAGE);
        assert_eq!(run(&mut v, READ), ["null null"]);
        run(
            &mut v,
            "localStorage.setItem('k','one');sessionStorage.setItem('k','two')",
        );
        v.reload();
        assert_eq!(run(&mut v, READ), ["one two"]);
        assert_eq!(backend.loads.get(), 0);
        assert!(backend.writes.borrow().is_empty());
    });
}

struct Transport(CookieJar);
impl Fetcher for Transport {
    fn cookie_jar(&self) -> Option<&CookieJar> {
        Some(&self.0)
    }
    fn fetch(&self, _: &FetchRequest, _: &CancelToken) -> Result<FetchResponse, FetchError> {
        Ok(FetchResponse::new(
            200,
            vec![("Content-Type".into(), "text/html".into())],
            Box::new(std::io::Cursor::new(
                b"<!doctype html><script>console.log(document.cookie)</script>",
            )),
        ))
    }
}

#[test]
fn cookie_access_uses_the_transport_jar_and_current_path_through_the_cache() {
    big_stack(|| {
        let jar = CookieJar::new();
        let url = Url::parse(PAGE).unwrap();
        jar.store_response(&url, &["secret=private; HttpOnly", "color=blue"]);
        let mut v = view(
            &engine(StorageConfig::default()),
            Arc::new(CachingFetcher::new(Transport(jar.clone()))),
        );
        v.load_url(PAGE);
        assert_eq!(messages(&mut v), ["color=blue"]);
        let result = run(
            &mut v,
            r#"
            document.cookie="theme=dark; Path=/; Secure";
            document.cookie="secret=overwrite";
            document.cookie="secret=x; Max-Age=0";
            document.cookie="forged=1; HttpOnly";
            console.log(document.cookie);
            history.pushState(null,"","/else");
            console.log(document.cookie);
            document.cookie="theme=; Path=/; Max-Age=0";
            console.log(document.cookie==="");
        "#,
        );
        assert_eq!(result, ["color=blue; theme=dark", "theme=dark", "true"]);
        assert_eq!(
            jar.cookie_header(&url, SiteContext::SameSite).as_deref(),
            Some("secret=private; color=blue")
        );
    });
}

#[test]
fn opaque_documents_cannot_access_site_data_even_during_parse() {
    big_stack(|| {
        let jar = CookieJar::new();
        let url = Url::parse(PAGE).unwrap();
        jar.store_response(&url, &["id=secret"]);
        let backend = Rc::new(Backend::default());
        let e = engine(StorageConfig {
            backend: Some(backend.clone()),
            ..Default::default()
        });
        let mut v = view(&e, Arc::new(Transport(jar.clone())));
        let html = r#"<script>
            for (const f of [()=>localStorage,()=>sessionStorage,()=>document.cookie,()=>{document.cookie="id=changed"}]){
                try {f()} catch(e){console.log(e.name)}
            }
        </script>"#;
        v.load_html(html, url.clone());
        assert_eq!(messages(&mut v), ["SecurityError"; 4]);
        v.load_error_page(html, url.clone());
        assert_eq!(messages(&mut v), ["SecurityError"; 4]);
        assert_eq!(backend.loads.get(), 0);
        assert_eq!(jar.document_cookie(&url), "id=secret");
        v.load_url(PAGE);
        assert_eq!(messages(&mut v), ["id=secret"]);
        assert_eq!(
            run(
                &mut v,
                r#"
            const d=new DOMParser().parseFromString("<p>x</p>","text/html");
            d.cookie="id=forged";
            console.log(d.cookie==="",document.cookie);
        "#
            ),
            ["true id=secret"]
        );
    });
}

struct Site(Arc<MockFetcher>, CookieJar);

impl Fetcher for Site {
    fn cookie_jar(&self) -> Option<&CookieJar> {
        Some(&self.1)
    }

    fn fetch(
        &self,
        request: &FetchRequest,
        cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        self.0.fetch(request, cancel)
    }
}

/// The origins a backend was asked for, in order.
#[derive(Debug, Default)]
struct Seen(RefCell<Vec<String>>);

impl StorageBackend for Seen {
    fn load(&self, origin: &Origin) -> Result<Vec<StorageEntry>, StorageError> {
        let name = origin.to_string();
        let mut seen = self.0.borrow_mut();
        if !seen.contains(&name) {
            seen.push(name);
        }
        Ok(Vec::new())
    }

    fn apply(&self, _: &Origin, _: StorageChange<'_>) -> Result<(), StorageError> {
        Ok(())
    }
}

/// A frame shares the page's storage only when every document above it is of its origin. One of
/// another origin has its own under each page, which ends with the page's stay at the top.
#[test]
fn frames_have_the_pages_storage_or_their_own_under_each_page() {
    const COUNT: &str = "<script>try {
        localStorage.n = (+localStorage.n || 0) + 1; sessionStorage.n = (+sessionStorage.n || 0) + 1;
        console.log(new URLSearchParams(location.search).get('n'), localStorage.n, sessionStorage.n,
            document.cookie || '-');
        document.cookie = 'by=' + location.host;
        indexedDB.databases().then(d => {
            console.log(new URLSearchParams(location.search).get('n') + ' db', d.length);
            indexedDB.open('x');
        });
    } catch (e) { console.log(location.search, e.name) }</script>";
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let html = |url: &str, body: String| {
            mock.respond(url, 200, &[("Content-Type", "text/html")], body.as_bytes());
        };
        let frames = |list: &[&str]| -> String {
            list.iter()
                .map(|src| format!("<iframe src={src}></iframe>"))
                .collect()
        };
        for top in ["a", "c"] {
            html(
                &format!("https://{top}.test/?n=page"),
                format!(
                    "{COUNT}{}<iframe sandbox=allow-scripts src=https://b.test/?n=closed></iframe>",
                    frames(&["https://a.test/?n=same", "https://b.test/?n=other"])
                ),
            );
        }
        html("https://a.test/?n=same", COUNT.into());
        html("https://a.test/?n=inner", COUNT.into());
        html("https://b.test/?n=closed", COUNT.into());
        html("https://b.test/?n=top", COUNT.into());
        html(
            "https://b.test/?n=other",
            format!("{COUNT}{}", frames(&["https://a.test/?n=inner"])),
        );
        let backend = Rc::new(Seen::default());
        let e = engine(StorageConfig {
            backend: Some(backend.clone()),
            ..Default::default()
        });
        let jar = CookieJar::new();
        jar.store_response(&Url::parse(PAGE).unwrap(), &["id=a; Path=/"]);
        jar.store_response(&Url::parse("https://b.test/").unwrap(), &["id=b"]);
        let mut v = view(&e, Arc::new(Site(mock.clone(), jar.clone())));
        let mut load = |url: &str| {
            v.load_url(url);
            let mut lines = messages(&mut v);
            for _ in 0..5 {
                v.pump(std::time::Instant::now());
                lines.extend(messages(&mut v));
            }
            lines.sort_unstable();
            lines
        };
        assert_eq!(
            load("https://a.test/?n=page"),
            [
                "?n=closed SecurityError",
                "inner 1 1 -",
                "inner db 0",
                "other 1 1 -",
                "other db 0",
                "page 1 1 id=a",
                "page db 0",
                "same 2 2 id=a; by=a.test",
                "same db 1",
            ]
        );
        // The same page again: what the frames stored is there.
        let again = load("https://a.test/?n=page");
        assert!(again.contains(&"other 2 2 -".into()), "{again:?}");
        assert!(again.contains(&"other db 1".into()), "{again:?}");
        assert!(again.contains(&"inner 2 2 -".into()), "{again:?}");
        assert!(
            again.contains(&"same 4 4 id=a; by=a.test".into()),
            "{again:?}"
        );
        // Under another page they start empty, and so does the origin itself at the top.
        let other = load("https://c.test/?n=page");
        assert!(other.contains(&"other 1 1 -".into()), "{other:?}");
        assert!(other.contains(&"same 1 1 -".into()), "{other:?}");
        assert!(other.contains(&"same db 0".into()), "{other:?}");
        assert_eq!(*backend.0.borrow(), ["https://a.test", "https://c.test"]);
        assert_eq!(load("https://b.test/?n=top"), ["top 1 1 id=b", "top db 0"]);
        // The first page's frames were forgotten when another page was at the top.
        let later = load("https://a.test/?n=page");
        assert!(later.contains(&"other 1 1 -".into()), "{later:?}");
        assert!(
            later.contains(&"page 5 5 id=a; by=a.test".into()),
            "{later:?}"
        );
    });
}

#[test]
fn invalid_or_oversized_backend_data_cannot_bypass_the_partition_limits() {
    #[derive(Debug)]
    struct Invalid(bool);
    impl StorageBackend for Invalid {
        fn load(&self, _: &Origin) -> Result<Vec<StorageEntry>, StorageError> {
            let item = StorageEntry {
                key: vec![1],
                value: vec![2],
            };
            Ok(if self.0 {
                vec![StorageEntry {
                    key: vec![1],
                    value: vec![2; 20],
                }]
            } else {
                vec![item.clone(), item]
            })
        }
        fn apply(&self, _: &Origin, _: StorageChange<'_>) -> Result<(), StorageError> {
            panic!("invalid initial state must never be written back")
        }
    }
    big_stack(|| {
        for (oversized, name) in [(true, "QuotaExceededError"), (false, "SecurityError")] {
            let engine = engine(StorageConfig {
                backend: Some(Rc::new(Invalid(oversized))),
                quota_bytes: 10,
                private: false,
            });
            let mut v = view(&engine, pages(&[PAGE]));
            v.load_url(PAGE);
            assert_eq!(
                run(
                    &mut v,
                    "try {localStorage.setItem('x','y')} catch(e) {console.log(e.name)}"
                ),
                [name]
            );
            assert_eq!(run(&mut v, "console.log(sessionStorage.length)"), ["0"]);
        }
    });
}

#[test]
fn a_transport_without_a_jar_never_grows_a_separate_script_cookie_store() {
    big_stack(|| {
        let mut v = view(&engine(StorageConfig::default()), pages(&[PAGE]));
        v.load_url(PAGE);
        assert_eq!(
            run(
                &mut v,
                "document.cookie='x=y'; console.log(document.cookie==='')"
            ),
            ["true"]
        );
    });
}

#[test]
fn named_storage_is_live_enumerable_and_cannot_shadow_methods() {
    big_stack(|| {
        let mut v = view(&engine(StorageConfig::default()), pages(&[PAGE]));
        v.load_url(PAGE);
        let result = run(
            &mut v,
            r#"
            const s=localStorage;
            s.a=42;
            s['second key']=null;
            sessionStorage.a='tab';
            console.log(s.getItem('a'),s['second key']==='null',sessionStorage.a);
            s.setItem('a','updated');
            s.setItem('getItem','reserved');
            s.setItem('__proto__','safe');
            console.log(Storage.prototype.getItem.call(s,'getItem'),s.a,s instanceof Storage);
            console.log(Object.keys(s).join(','),'a' in s,s.length);
            delete s.a;
            console.log(s.a===undefined,s.getItem('a')===null,Object.entries(s).length);
            s.clear();
            console.log(Object.keys(s).length,sessionStorage.a);
        "#,
        );
        assert_eq!(
            result,
            [
                "42 true tab",
                "reserved updated true",
                "a,second key true 4",
                "true true 1",
                "0 tab"
            ]
        );
    });
}

#[test]
fn named_properties_preserve_origin_view_and_quota_boundaries() {
    big_stack(|| {
        let e = engine(StorageConfig {
            quota_bytes: 10,
            ..Default::default()
        });
        let other = "https://b.test/";
        let mock = pages(&[PAGE, other]);
        let mut a = view(&e, mock.clone());
        let mut b = view(&e, mock);
        a.load_url(PAGE);
        assert_eq!(
            run(
                &mut a,
                r#"
            for (const s of [localStorage,sessionStorage]) {
                s.k='1234';
                try { s.k='too long' } catch (e) { console.log(e.name,s.k) }
            }
        "#
            ),
            ["QuotaExceededError 1234"; 2]
        );
        b.load_url(PAGE);
        assert_eq!(
            run(
                &mut b,
                "console.log(localStorage.k,sessionStorage.k,Object.keys(sessionStorage).length)"
            ),
            ["1234 undefined 0"]
        );
        a.load_url(other);
        assert_eq!(
            run(
                &mut a,
                r#"
            console.log(localStorage.k,sessionStorage.k,delete localStorage.k,delete sessionStorage.k);
        "#
            ),
            ["undefined undefined true true"]
        );
        a.load_url(PAGE);
        assert_eq!(
            run(&mut a, "console.log(localStorage.k,sessionStorage.k)"),
            ["1234 1234"]
        );
    });
}

#[test]
fn cookie_store_respects_the_script_filter_and_observes_committed_changes() {
    big_stack(|| {
        let jar = CookieJar::new();
        let url = Url::parse(PAGE).unwrap();
        jar.store_response(
            &url,
            &["secret=private; HttpOnly", "color=blue; Path=/dir; Secure"],
        );
        let mut v = view(
            &engine(StorageConfig::default()),
            Arc::new(CachingFetcher::new(Transport(jar.clone()))),
        );
        v.load_url(PAGE);
        messages(&mut v);
        let out = run(
            &mut v,
            r#"
 (async()=>{
 const log=[];cookieStore.onchange=e=>log.push(e.changed[0]?.value??"-"+e.deleted[0].name);
 const c=await cookieStore.get({name:"color",url:location.href});
 console.log(c.path,c.secure,(await cookieStore.getAll()).length,await cookieStore.get("secret")===null);
 await cookieStore.set({name:"secret",value:"no",path:"/dir"});
 await cookieStore.set("theme","blue");
 await cookieStore.delete("theme");
 console.log(log.join(),await cookieStore.get("theme")===null);
 try{await cookieStore.getAll({url:"/other"})}catch(e){console.log(e.name)}
 })().catch(e=>console.log(e.name,e.message));
 "#,
        );
        assert_eq!(out, ["/dir true 1 true", "blue,-theme true", "TypeError"]);
        assert!(
            jar.cookie_header(&url, SiteContext::SameSite)
                .unwrap()
                .contains("secret=private")
        );
    });
}

#[test]
fn indexeddb_upgrades_indexes_cursors_abort_and_origin_lifetime() {
    big_stack(|| {
        let e = engine(StorageConfig::default());
        let mock = pages(&[PAGE, "https://b.test/"]);
        let mut a = view(&e, mock.clone());
        a.load_url(PAGE);
        let first = run(
            &mut a,
            r#"
 const req=indexedDB.open("catalog",2);
 req.onerror=()=>console.log(req.error.name);
 req.onupgradeneeded=e=>{
   console.log(e.oldVersion,e.newVersion,req.transaction.mode);
   const s=req.result.createObjectStore("items",{keyPath:"id",autoIncrement:true});
   s.createIndex("tags","tags",{multiEntry:true});
   s.createIndex("name","name",{unique:true});
   const v={name:"first",tags:["a","a","b"],data:new Map([["k",7]])};
   s.add(v);v.name="mutated";s.put({name:"second",tags:["b"]});
 };
 req.onsuccess=()=>{
   const db=req.result;console.log(db.version,db.objectStoreNames.contains("items"));
   db.onversionchange=()=>db.close();
   const tx=db.transaction("items"),s=tx.objectStore("items");
   s.index("tags").count("b").onsuccess=e=>console.log(e.target.result);
   s.index("name").get("first").onsuccess=e=>console.log(e.target.result.id,e.target.result.data.get("k"));
   const q=s.openCursor(IDBKeyRange.bound(1,2),"prev");
   q.onsuccess=()=>{const c=q.result;if(c){console.log(c.key,c.value.name);c.continue()}};
   tx.oncomplete=()=>{
      const t=db.transaction(["items"],"readwrite");
      t.objectStore("items").clear();t.abort();t.onabort=()=>console.log("abort");
      const x=db.transaction("items","readwrite");
      x.objectStore("items").add({name:"first"});
      x.onabort=()=>console.log(x.error.name);
   };
 };
 "#,
        );
        assert_eq!(
            first,
            [
                "0 2 versionchange",
                "2 true",
                "2",
                "1 7",
                "2 second",
                "1 first",
                "abort",
                "ConstraintError"
            ]
        );
        let mut other = view(&e, mock);
        other.load_url(PAGE);
        assert_eq!(
            run(
                &mut other,
                r#"
 const q=indexedDB.open("catalog");
 q.onsuccess=()=>{
   const t=q.result.transaction("items"),s=t.objectStore("items");
   s.getAllKeys().onsuccess=e=>console.log(e.target.result.join());
   try{s.put({})}catch(e){console.log(e.name)}
 };
 const old=indexedDB.open("catalog",1);old.onerror=()=>console.log(old.error.name);
 "#
            ),
            ["ReadOnlyError", "VersionError", "1,2"]
        );
        other.load_url("https://b.test/");
        assert_eq!(
            run(
                &mut other,
                "indexedDB.databases().then(d=>console.log(d.length))"
            ),
            ["0"]
        );
        assert_eq!(
            run(
                &mut a,
                r#"indexedDB.deleteDatabase("catalog").onsuccess=e=>console.log(e.oldVersion)"#
            ),
            ["2"]
        );
        other.load_html(
            "<script>try{indexedDB.open('db')}catch(e){console.log(e.name)}</script>",
            Url::parse(PAGE).unwrap(),
        );
        assert_eq!(messages(&mut other), ["SecurityError"]);
    });
}
#[test]
fn an_indexeddb_record_holds_sixteen_mebibytes() {
    check_handles(
        r#"
const q=indexedDB.open("large");
q.onupgradeneeded=()=>q.result.createObjectStore("s");
q.onsuccess=()=>{
  const t=q.result.transaction("s","readwrite"),s=t.objectStore("s");
  const data=new ArrayBuffer((16<<20)-64);
  s.put(data,"k");
  // The key counts too.
  s.put(data,"k".repeat(100)).onerror=e=>{console.log(e.target.error.name);e.preventDefault()};
  console.log(attempt(()=>s.put(new ArrayBuffer(16<<20),"over")));
  t.oncomplete=()=>q.result.transaction("s").objectStore("s").getAll().onsuccess=
    e=>console.log(e.target.result.map(b=>b.byteLength).join());
};
q.onerror=()=>console.log(q.error.name);
"#,
        &["QuotaExceededError", "QuotaExceededError", "16777152"],
    );
}

#[test]
fn indexeddb_failed_upgrade_is_atomic_and_does_not_spend_web_storage() {
    big_stack(|| {
        let e = engine(StorageConfig {
            quota_bytes: 2048,
            ..Default::default()
        });
        let mut v = view(&e, pages(&[PAGE]));
        v.load_url(PAGE);
        let lines = run(
            &mut v,
            r#"
 const q=indexedDB.open("too-big");
 q.onupgradeneeded=()=>q.result.createObjectStore("s").put("a".repeat(2000),"k");
 q.onerror=()=>{localStorage.setItem("other","ok");indexedDB.databases().then(d=>console.log(q.error.name,d.length,localStorage.other))};
 "#,
        );
        assert_eq!(lines, ["QuotaExceededError 0 ok"]);
    });
}

#[test]
fn estimate_counts_utf16_bytes_for_the_active_origin() {
    big_stack(|| {
        let mut v = view(&engine(StorageConfig::default()), pages(&[PAGE]));
        v.load_url(PAGE);
        assert_eq!(
            run(
                &mut v,
                "localStorage.a='12';sessionStorage.z='3';navigator.storage.estimate().then(r=>console.log(r.usage,r.quota>r.usage));void 0"
            ),
            ["10 true"]
        );
    })
}

#[test]
fn indexeddb_rejects_reentrant_schema_overflow_and_borrowed_mutators() {
    big_stack(|| {
        let e = engine(StorageConfig::default());
        let mut a = view(&e, pages(&[PAGE]));
        a.load_url(PAGE);
        let out = run(
            &mut a,
            r#"
 const attempt=fn=>{try{fn();return 'accepted'}catch(e){return e.name}};
 const q=indexedDB.open("schema");
 q.onupgradeneeded=()=>{
   const db=q.result,s=db.createObjectStore("items",{keyPath:"id"});
   const ix=s.createIndex("name","name");
   console.log(attempt(()=>IDBObjectStore.prototype.put.call(ix,{id:1})),
               attempt(()=>IDBTransaction.prototype.abort.call(q)),
               attempt(()=>IDBObjectStore.prototype.clear.call(q)));
   for(let i=1;i<15;i++){db.createObjectStore("s"+i);s.createIndex("i"+i,"title")}
   const stores=attempt(()=>db.createObjectStore("excess",{get keyPath(){db.createObjectStore("last");return null}}));
   const indices=attempt(()=>s.createIndex("excess","x",{get unique(){s.createIndex("last","x");return false}}));
   console.log(stores,indices,db.objectStoreNames.length,s.indexNames.length);
   s.add({id:1,name:"one"});s.add({id:2,name:"two"});s.add({id:3,name:"three"});
   s.delete(2);s.put({id:4,name:"four"});
 };
 q.onsuccess=()=>{
    const tx=q.result.transaction("items","readwrite");
    const s=tx.objectStore("items");
    s.getAllKeys().onsuccess=e=>console.log(e.target.result.join(","));
    s.clear();s.add({id:7,name:"seven"});
    s.index("name").getKey("seven").onsuccess=e=>console.log(e.target.result);
    tx.oncomplete=()=>console.log("committed");
 };
 "#,
        );
        assert_eq!(
            out,
            [
                "TypeError TypeError TypeError",
                "QuotaExceededError QuotaExceededError 16 16",
                "1,3,4",
                "7",
                "committed"
            ]
        );
    });
}

#[test]
fn indexeddb_handler_slots_are_distinct_from_listeners_and_check_their_interface() {
    big_stack(|| {
        let e = engine(StorageConfig::default());
        let mut v = view(&e, pages(&[PAGE]));
        v.load_url(PAGE);
        let logs = run(
            &mut v,
            r#"
          const q=indexedDB.open("slots",1), log=[];
          q.onupgradeneeded=()=>{
              const db=q.result, t=q.transaction, s=db.createObjectStore("store");
              const r=s.put("v",1);
              for(const [proto,name,wrong] of [
                  [IDBDatabase.prototype,"onversionchange",t],
                  [IDBTransaction.prototype,"oncomplete",db],
                  [IDBOpenDBRequest.prototype,"onblocked",r],
                  [IDBRequest.prototype,"onsuccess",new EventTarget()]]){
                  const d=Object.getOwnPropertyDescriptor(proto,name);
                  for(const fn of [d.get,d.set]){
                      try{fn.call(wrong,()=>{})}catch(e){log.push(e.name)}
                  }
              }
              const both=function(e){log.push(this===r && e.target===r?"request":"bad")};
              r.onsuccess=()=>log.push("old");
              r.addEventListener("success",()=>log.push("listener"));
              r.addEventListener("success",both);
              r.onsuccess=both;
              t.oncomplete=()=>log.push("complete");
          };
          q.onsuccess=()=>console.log(log.join());
        "#,
        );
        assert_eq!(
            logs,
            [format!(
                "{}request,listener,request,complete",
                "TypeError,".repeat(8)
            )]
        );
    });
}

#[test]
fn indexeddb_constraint_errors_can_be_canceled_without_losing_later_writes() {
    big_stack(|| {
        let e = engine(StorageConfig::default());
        let mut v = view(&e, pages(&[PAGE]));
        v.load_url(PAGE);
        let logs = run(
            &mut v,
            r#"
          const q=indexedDB.open("errors");
          q.onupgradeneeded=()=>{
              const s=q.result.createObjectStore("store");
              s.add("kept",1);
              const dup=s.add("duplicate",1);
              dup.onerror=e=>{console.log(dup.error.name,e.cancelable);return false};
              s.add("later",2);
          };
          q.onerror=()=>console.log("unexpected abort");
          q.onsuccess=()=>{
              const s=q.result.transaction("store").objectStore("store");
              s.getAll().onsuccess=e=>console.log(e.target.result.join());
          };
        "#,
        );
        assert_eq!(logs, ["ConstraintError true", "kept,later"]);
    });
}

#[test]
fn indexeddb_false_from_a_normal_listener_does_not_cancel_the_default_abort() {
    big_stack(|| {
        let e = engine(StorageConfig::default());
        let mut v = view(&e, pages(&[PAGE]));
        v.load_url(PAGE);
        let logs = run(
            &mut v,
            r#"
          const q=indexedDB.open("rollback");
          q.onupgradeneeded=()=>{
              const s=q.result.createObjectStore("store");
              s.add("first",1);
              const dup=s.add("duplicate",1);
              dup.addEventListener("error",()=>false);
              dup.onerror=()=>false;
              dup.onerror=null;
          };
          q.onsuccess=()=>console.log("unexpected success");
          q.onerror=()=>{
              console.log(q.error.name);
              indexedDB.databases().then(list=>console.log(list.length));
          };
        "#,
        );
        assert_eq!(logs, ["ConstraintError", "0"]);
    });
}

fn check_handles(source: &'static str, expected: &'static [&'static str]) {
    check_handles_within(ScriptLimits::default().task_deadline, source, expected);
}

fn check_handles_within(
    task_deadline: Duration,
    source: &'static str,
    expected: &'static [&'static str],
) {
    big_stack(move || {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            script_limits: ScriptLimits {
                task_deadline,
                ..Default::default()
            },
            ..Default::default()
        })
        .with_web_storage(StorageConfig::default());
        let mut page = view(&engine, pages(&[PAGE]));
        page.load_url(PAGE);
        let script = format!(
            "const attempt=f=>{{try{{f();return 'accepted'}}catch(e){{return e.name}}}};\n{source}"
        );
        assert_eq!(run(&mut page, &script), expected);
    });
}

#[test]
fn indexeddb_handles_are_local_to_a_transaction_and_survive_snapshot_loading() {
    check_handles(
        r#"
const open=indexedDB.open("identity");
let initial;
open.onupgradeneeded=()=>{
    const s=initial=open.result.createObjectStore("items",{autoIncrement:true});
    const ix=s.createIndex("names","name");
    console.log(open.transaction.objectStore("items")===s,s.index("names")===ix,ix.objectStore===s);
    s.add({name:"Ada"});
};
open.onsuccess=()=>{
    const db=open.result,tx=db.transaction("items","readwrite"),s=tx.objectStore("items"),ix=s.index("names");
    const next=db.transaction("items","readwrite"),other=next.objectStore("items");
    console.log(s!==initial,s!==other,ix!==other.index("names"));
    const request=ix.get("Ada");
    request.onsuccess=()=>{
        console.log(request.source===ix,tx.objectStore("items")===s,s.index("names")===ix,request.result.name);
        s.add({name:"Bo"}).onsuccess=e=>console.log(e.target.result);
    };
    next.oncomplete=()=>console.log(attempt(()=>next.objectStore("items")),attempt(()=>other.index("names")));
    other.add({name:"Cy"}).onsuccess=e=>console.log(e.target.result);
};
"#,
        &[
            "true true true",
            "true true true",
            "true true true Ada",
            "2",
            "3",
            "InvalidStateError InvalidStateError",
        ],
    );
}

#[test]
fn indexeddb_deleted_stores_do_not_retarget_queued_or_future_requests() {
    check_handles(
        r#"
const open=indexedDB.open("replace-store");
open.onupgradeneeded=()=>{
    const db=open.result,old=db.createObjectStore("items",{keyPath:"key"});
    const index=old.createIndex("byTitle","title");
    old.add({key:1,title:"old"});
    const prior=index.get("old");
    prior.onsuccess=()=>console.log(prior.source===index,prior.result?.title);
    db.deleteObjectStore("items");
    const live=db.createObjectStore("items");
    live.createIndex("byTitle","newTitle");
    live.add({newTitle:"new"},1);
    console.log(old!==live,old.keyPath,index.keyPath,old.indexNames.length,open.transaction.objectStore("items")===live);
    console.log(attempt(()=>old.clear()),attempt(()=>old.count()),attempt(()=>old.index("byTitle")));
    console.log(attempt(()=>index.get("new")),attempt(()=>index.openCursor()),attempt(()=>old.deleteIndex("byTitle")));
};
open.onerror=()=>console.log(open.error.name);
open.onsuccess=()=>{
    const tx=open.result.transaction("items"),s=tx.objectStore("items");
    s.getAll().onsuccess=e=>console.log(e.target.result.map(v=>v.newTitle).join());
};
"#,
        &[
            "true key title 0 true",
            "InvalidStateError InvalidStateError InvalidStateError",
            "InvalidStateError InvalidStateError InvalidStateError",
            "true old",
            "new",
        ],
    );
}

#[test]
fn indexeddb_recreated_indexes_cannot_revive_a_deleted_index_or_cursor() {
    check_handles(
        r#"
const open=indexedDB.open("replace-index");
open.onupgradeneeded=()=>{
    const s=open.result.createObjectStore("items"),old=s.createIndex("by","oldField");
    s.add({oldField:"old",newField:"new"},7);
    const rows=old.openCursor();
    rows.onsuccess=()=>{
        if(!rows.result)return;
        const cursor=rows.result,prior=old.getKey("old");
        prior.onsuccess=()=>console.log(prior.source===old,prior.result);
        s.deleteIndex("by");
        const current=s.createIndex("by","newField",{unique:true});
        console.log(current===s.index("by"),old!==current,old.keyPath,current.keyPath,old.unique,current.unique);
        console.log(attempt(()=>old.count()),attempt(()=>cursor.continue()),attempt(()=>cursor.update({})),attempt(()=>cursor.delete()));
        current.getKey("new").onsuccess=e=>console.log(e.target.result);
    };
};
"#,
        &[
            "true true oldField newField false true",
            "InvalidStateError InvalidStateError InvalidStateError InvalidStateError",
            "true 7",
            "7",
        ],
    );
}

#[test]
fn indexeddb_rename_keeps_handles_scope_and_data_together() {
    check_handles(
        r#"
const open=indexedDB.open("rename");
open.onupgradeneeded=()=>{
    const db=open.result,tx=open.transaction,store=db.createObjectStore("one",{autoIncrement:true});
    db.createObjectStore("other");
    const index=store.createIndex("name","key");
    store.createIndex("other","value");
    store.put({key:"x"});
    const queued=index.getKey("x");
    queued.onsuccess=()=>console.log(queued.source===index,queued.result);
    console.log(attempt(()=>{store.name="other"}),attempt(()=>{index.name="other"}));
    store.name="two";index.name="lookup";
    console.log([...db.objectStoreNames].join(),[...tx.objectStoreNames].join(),[...store.indexNames].join());
    console.log(tx.objectStore("two")===store,store.index("lookup")===index,index.objectStore===store);
    console.log(attempt(()=>tx.objectStore("one")),attempt(()=>store.index("name")));
    store.put({key:"y"});
};
open.onsuccess=()=>{
    open.result.close();
    const again=indexedDB.open("rename");
    again.onsuccess=()=>{
        const tx=again.result.transaction("two"),s=tx.objectStore("two"),ix=s.index("lookup");
        console.log(attempt(()=>{s.name="x"}),attempt(()=>{ix.name="x"}));
        ix.getAllKeys().onsuccess=e=>console.log(e.target.result.join());
    };
};
"#,
        &[
            "ConstraintError ConstraintError",
            "other,two other,two lookup,other",
            "true true true",
            "NotFoundError NotFoundError",
            "true 1",
            "InvalidStateError InvalidStateError",
            "1,2",
        ],
    );
}

#[test]
fn indexeddb_aborted_upgrades_restore_the_original_handle_metadata() {
    check_handles(
        r#"
const open=indexedDB.open("rollback",1);
open.onupgradeneeded=()=>{
    const s=open.result.createObjectStore("base");
    s.createIndex("old","a");s.put({a:"first"},1);
};
open.onsuccess=()=>{
    open.result.close();
    const upgrade=indexedDB.open("rollback",2);
    upgrade.onupgradeneeded=()=>{
        const db=upgrade.result,tx=upgrade.transaction,s=tx.objectStore("base"),ix=s.index("old");
        s.name="temp";ix.name="new";s.createIndex("extra","b");
        db.deleteObjectStore("temp");
        const added=db.createObjectStore("temp");
        const created=added.createIndex("used","c");
        added.name="replacement";created.name="latest";
        const report=phase=>console.log(phase,db.version,[...db.objectStoreNames].join(),[...tx.objectStoreNames].join(),
                                     s.name,ix.name,[...s.indexNames].join(),added.name,created.name,added.indexNames.length);
        tx.onabort=()=>report("event");
        tx.abort();
        report("sync");
        console.log(attempt(()=>s.get(1)),attempt(()=>created.get(1)),attempt(()=>tx.abort()),attempt(()=>tx.commit()));
    };
    upgrade.onerror=()=>{
        console.log(upgrade.error.name);
        const again=indexedDB.open("rollback");
        again.onsuccess=()=>{
            const s=again.result.transaction("base").objectStore("base");
            s.index("old").getKey("first").onsuccess=e=>console.log(again.result.version,e.target.result);
        };
    };
};
"#,
        &[
            "sync 1 base base base old old replacement latest 0",
            "TransactionInactiveError InvalidStateError InvalidStateError InvalidStateError",
            "event 1 base base base old old replacement latest 0",
            "AbortError",
            "1 1",
        ],
    );
}

#[test]
fn indexeddb_cursor_mutation_requests_keep_the_cursor_as_their_source() {
    check_handles(
        r#"
const open=indexedDB.open("cursor-source");
open.onupgradeneeded=()=>{
    const s=open.result.createObjectStore("items");
    s.createIndex("name","name");s.put({name:"old"},1);
};
open.onsuccess=()=>{
    const tx=open.result.transaction("items","readwrite"),s=tx.objectStore("items"),ix=s.index("name");
    const q=ix.openCursor();
    q.onsuccess=()=>{
        const c=q.result;
        if(!c)return;
        const change=c.update({name:"new"}),drop=c.delete();
        console.log(c.source===ix,c.request===q,change.source===c,drop.source===c);
        console.log(change.transaction===tx,drop.transaction===tx);
        s.count().onsuccess=e=>console.log(e.target.result);
    };
};
"#,
        &["true true true true", "true true", "0"],
    );
}

#[test]
fn indexeddb_reentrant_schema_changes_cannot_steal_a_handle() {
    check_handles(
        r#"
const open=indexedDB.open("conversions");
open.onupgradeneeded=()=>{
    const db=open.result,s=db.createObjectStore("s"),ix=s.createIndex("i","old");
    const rename=attempt(()=>{ix.name={toString(){
        s.deleteIndex("i");s.createIndex("i","new");return "stolen";
    }}});
    console.log(rename,s.index("i").keyPath,ix.name);
    const create=attempt(()=>s.createIndex("late","id",{get unique(){
        db.deleteObjectStore("s");db.createObjectStore("s");return false;
    }}));
    const replacement=open.transaction.objectStore("s");
    console.log(create,replacement.indexNames.length,attempt(()=>{s.name="old"}));
    console.log(attempt(()=>{replacement.name=Symbol()}),attempt(()=>{replacement.name="x".repeat(257)}),replacement.name);
};
"#,
        &[
            "InvalidStateError new i",
            "InvalidStateError 0 InvalidStateError",
            "TypeError QuotaExceededError s",
        ],
    );
}

#[test]
fn indexeddb_rename_handles_arbitrary_names_without_page_map_hooks() {
    check_handles(
        r#"
const open=indexedDB.open("names");
open.onupgradeneeded=()=>{
    const db=open.result,tx=open.transaction;
    const trap=()=>{throw Error("page hook")};
    const oldMap=Map.prototype.set,oldWeakMap=WeakMap.prototype.get;
    Map.prototype.set=WeakMap.prototype.get=trap;
    try{
        const s=db.createObjectStore("__proto__"),ix=s.createIndex("constructor","field");
        s.name="";ix.name="__proto__";s.put({field:"value"},1);
        console.log(s===tx.objectStore(""),ix===s.index("__proto__"),ix.objectStore===s);
    }finally{Map.prototype.set=oldMap;WeakMap.prototype.get=oldWeakMap}
};
open.onsuccess=()=>{
    const ix=open.result.transaction("").objectStore("").index("__proto__");
    ix.getKey("value").onsuccess=e=>console.log(e.target.result);
};
"#,
        &["true true true", "1"],
    );
}

#[test]
fn indexeddb_rename_checks_deleted_handles_before_transaction_activity() {
    check_handles(
        r#"
const open=indexedDB.open("activity");
let kept,dropped,ix,gone;
open.onupgradeneeded=()=>{
    const db=open.result;
    kept=db.createObjectStore("keep");dropped=db.createObjectStore("drop");
    ix=kept.createIndex("kept","id");gone=kept.createIndex("gone","id");
    const setter=o=>Object.getOwnPropertyDescriptor(Object.getPrototypeOf(o),"name").set;
    console.log(attempt(()=>setter(kept).call(ix,"x")),attempt(()=>setter(ix).call(kept,"x")));
    db.deleteObjectStore("drop");kept.deleteIndex("gone");
    const tx=open.transaction;
    tx.oncomplete=()=>console.log(open.transaction===tx,attempt(()=>db.createObjectStore("late")),attempt(()=>tx.abort()));
};
open.onsuccess=()=>{
    console.log(open.transaction===null);
    const rename=o=>attempt(()=>{o.name="late"});
    console.log(rename(kept),rename(ix),rename(dropped),rename(gone));
    console.log(attempt(()=>kept.deleteIndex("gone")),attempt(()=>dropped.deleteIndex("gone")));
};
"#,
        &[
            "TypeError TypeError",
            "true InvalidStateError InvalidStateError",
            "true",
            "TransactionInactiveError TransactionInactiveError InvalidStateError InvalidStateError",
            "TransactionInactiveError InvalidStateError",
        ],
    );
}

#[test]
fn indexeddb_constraint_abort_restores_swapped_store_and_index_names() {
    check_handles(
        r#"
const first=indexedDB.open("implicit",1);
first.onupgradeneeded=()=>{
    const s=first.result.createObjectStore("a");
    s.createIndex("x","label",{unique:true});s.createIndex("y","score");
    s.add({label:"occupied",score:42},1);
    first.result.createObjectStore("b");
};
first.onsuccess=()=>{
    first.result.close();
    const next=indexedDB.open("implicit",2);
    next.onupgradeneeded=()=>{
        const db=next.result,tx=next.transaction,a=tx.objectStore("a"),b=tx.objectStore("b");
        const x=a.index("x"),y=a.index("y");
        a.name="tmp";b.name="a";a.name="b";
        x.name="tmp";y.name="x";x.name="y";
        console.log(tx.objectStore("b")===a,a.index("y")===x);
        a.add({label:"occupied"},2);
        b.put("pending",3).onerror=e=>console.log(e.target.error.name,db.version,a.name,b.name,x.name,y.name);
        tx.onabort=()=>console.log(tx.error.name,next.transaction===tx,attempt(()=>tx.abort()));
    };
    next.onerror=()=>{
        const again=indexedDB.open("implicit");
        again.onsuccess=()=>{
            const tx=again.result.transaction(["a","b"]);
            tx.objectStore("a").index("x").getKey("occupied").onsuccess=e=>console.log(again.result.version,e.target.result);
            tx.objectStore("b").count().onsuccess=e=>console.log(e.target.result);
        };
    };
};
"#,
        &[
            "true true",
            "AbortError 1 a b x y",
            "ConstraintError true InvalidStateError",
            "1 1",
            "0",
        ],
    );
}

#[test]
fn indexeddb_create_store_checks_upgrade_state_and_name_in_spec_order() {
    check_handles(
        r#"
const open=indexedDB.open("checks");
open.onupgradeneeded=()=>{
    const db=open.result,tx=open.transaction;
    db.createObjectStore("taken");
    console.log(attempt(()=>db.createObjectStore("taken",{keyPath:"-"})),
                attempt(()=>db.createObjectStore("taken",{autoIncrement:true,keyPath:""})));
    console.log(attempt(()=>db.createObjectStore("late",{keyPath:{toString(){tx.abort();return "key"}}})),
                attempt(()=>db.createObjectStore("later",{keyPath:"-"})),db.objectStoreNames.length);
};
open.onerror=()=>console.log(open.error.name);
"#,
        &[
            "SyntaxError ConstraintError",
            "TransactionInactiveError TransactionInactiveError 0",
            "AbortError",
        ],
    );
}

#[test]
fn part_30_against_chromium() {
    check_handles(
        include_str!("../../../tests/compat/part30.js"),
        &[
            "pass patterns",
            "pass namespaces",
            "pass bodies",
            "pass iteration",
            "pass versions",
        ],
    );
}

#[test]
fn blocked_upgrade_preserves_order_but_allows_old_writes_and_other_databases() {
    check_handles(
        r#"
const first=indexedDB.open("queue");
first.onupgradeneeded=()=>first.result.createObjectStore("rows");
first.onsuccess=()=>{
    const old=first.result, upgrade=indexedDB.open("queue",2);
    const later=indexedDB.open("queue",1);
    old.onversionchange=e=>console.log("change",e.oldVersion,e.newVersion);
    upgrade.onblocked=e=>{
        console.log("blocked",e.oldVersion,e.newVersion,attempt(()=>upgrade.result));
        const other=indexedDB.open("other");
        other.onsuccess=()=>{
            other.result.close();
            const t=old.transaction("rows","readwrite");
            t.objectStore("rows").put("committed",1);
            old.close();
            console.log("other",attempt(()=>old.transaction("rows")));
            t.oncomplete=()=>console.log("complete");
        };
    };
    upgrade.onupgradeneeded=()=>{
        upgrade.transaction.objectStore("rows").get(1).onsuccess=e=>console.log(e.target.result);
    };
    upgrade.onsuccess=()=>{console.log("opened",upgrade.result.version);upgrade.result.close()};
    later.onerror=()=>console.log(later.error.name);
};
"#,
        &[
            "change 1 2",
            "blocked 1 2 InvalidStateError",
            "other InvalidStateError",
            "complete",
            "committed",
            "opened 2",
            "VersionError",
        ],
    );
}

#[test]
fn blocked_delete_resumes_once_and_connections_release_their_quota() {
    check_handles(
        r#"
const live=[];
function add(){
    const q=indexedDB.open("held","1");
    q.onsuccess=()=>{live.push(q.result);add()};
    q.onerror=()=>{
        console.log("limit",live.length,q.error.name);
        for(let i=1;i<live.length;i++)live[i].close();
        const del=indexedDB.deleteDatabase("held"),next=indexedDB.open("held");
        del.onblocked=e=>{
            console.log("blocked",e.oldVersion,e.newVersion);
            live[0].close();live[0].close();
        };
        del.onsuccess=e=>console.log("deleted",e.oldVersion,e.newVersion);
        next.onupgradeneeded=e=>console.log("fresh",e.oldVersion,e.newVersion);
        next.onsuccess=()=>next.result.close();
    };
}
add();
"#,
        &[
            "limit 256 QuotaExceededError",
            "blocked 1 null",
            "deleted 1 null",
            "fresh 0 1",
        ],
    );
}

#[test]
fn indexeddb_bulk_reads_and_cursor_positions_match_chromium() {
    check_handles(
        include_str!("../../../tests/compat/indexed-reads.js"),
        &[
            "bulk true true 2:5:2,2:3:2",
            "snapshot 2 1",
            "unique 3,1 1,2",
            "counts 1,2,4 4,2 3",
            "next 1:1,1:4,2:5",
            "prev 2:5,2:3,1:2,1:1",
            "dedup 2:3,1:1",
        ],
    );
}

#[test]
fn indexeddb_read_options_validate_in_order_and_keep_positional_keys() {
    check_handles(
        r#"
        const q=indexedDB.open("options");
        q.onupgradeneeded=()=>{
            const s=q.result.createObjectStore('t');
            const buf=new Uint8Array([5,6,7]).subarray(1,2);
            s.put("bin",buf); s.put("date",new Date(5)); s.put("arr",[1]); s.put("n",4);
            for(const k of [buf,new Date(5),[1],IDBKeyRange.only(4)]){
                Object.defineProperty(k,"query",{get(){throw Error("options read")}});
                s.getAll(k,1).onsuccess=e=>console.log(e.target.result.join());
            }
            const seq=[];
            const opts=new Proxy({direction:"prev",count:2,query:null},{
                get(t,k){seq.push(k);return t[k]}
            });
            s.getAll(opts,1).onsuccess=e=>console.log(seq.join(),e.target.result.join());
            console.log([NaN,Infinity,-1,4294967296].map(n=>attempt(()=>s.getAll(null,n))).join());
            console.log(attempt(()=>s.getAllRecords(1)),attempt(()=>s.getAllKeys({direction:"invalid"})),
                attempt(()=>new IDBRecord()),attempt(()=>Object.getOwnPropertyDescriptor(IDBRecord.prototype,"value").get.call({})));
            s.getAll(null,"1.7").onsuccess=e=>console.log(e.target.result.join());
        }"#,
        &[
            "TypeError,TypeError,TypeError,TypeError",
            "TypeError TypeError TypeError TypeError",
            "bin",
            "date",
            "arr",
            "n",
            "count,direction,query arr,bin",
            "n",
        ],
    );
}

#[test]
fn indexeddb_cursor_pair_guards_and_reentrant_conversion() {
    check_handles(
        r#"
        const q=indexedDB.open("guard");
        q.onupgradeneeded=()=>{
            const s=q.result.createObjectStore("items"), i=s.createIndex("type","type");
            for(let k=1;k<=3;k++)s.put({type:1},k);
            for(const r of [s.openKeyCursor(), i.openCursor(null,"nextunique")])
                r.onsuccess=()=>console.log(attempt(()=>r.result.continuePrimaryKey(2,2)));
            const r=i.openKeyCursor();
            r.onsuccess=()=>{
                const c=r.result;
                if(c.primaryKey!==1){console.log(c.primaryKey);return}
                console.log(attempt(()=>c.continuePrimaryKey(1)),
                    attempt(()=>c.continuePrimaryKey(1,1)),attempt(()=>c.continuePrimaryKey(0,5)),
                    attempt(()=>c.continuePrimaryKey(2,undefined)));
                const key=[2];
                Object.defineProperty(key,0,{get(){c.continuePrimaryKey(1,3);return 2}});
                console.log(attempt(()=>c.continuePrimaryKey(key,2)));
            };
        }"#,
        &[
            "InvalidAccessError",
            "InvalidAccessError",
            "TypeError DataError DataError DataError",
            "InvalidStateError",
            "3",
        ],
    );
}

#[test]
fn indexeddb_cursor_fields_are_stable_but_do_not_control_seeks() {
    check_handles(
        r#"
        const q=indexedDB.open("identity");
        q.onupgradeneeded=()=>{
            const s=q.result.createObjectStore('t'), ix=s.createIndex('by','a');
            for(const k of [3,1,2])s.add({a:[5]},[k]);
            const r=ix.openCursor();
            let last;
            r.onsuccess=()=>{
                const c=r.result;
                if(!c){
                    console.log(last.key[0],last.primaryKey[0],last.value.a[0],attempt(()=>last.continue()));
                    return;
                }
                console.log(c.key===c.key, c.primaryKey===c.primaryKey, c.value===c.value,
                    c.primaryKey[0],c.value.a[0],c.value.a===c.key);
                c.key[0]=42; c.primaryKey[0]=67; c.value.a[0]=88;
                last=c;
                c.continue();
            };
        }"#,
        &[
            "true true true 1 5 false",
            "true true true 2 5 false",
            "true true true 3 5 false",
            "42 67 88 InvalidStateError",
        ],
    );
}

#[test]
fn indexeddb_records_hold_distinct_values_from_the_read_snapshot() {
    check_handles(
        r#"
        const q=indexedDB.open("record-snapshot");
        q.onupgradeneeded=()=>{
            const s=q.result.createObjectStore('t'), ix=s.createIndex("tags","tags",{multiEntry:true});
            s.put({tags:["b","a","a"],object:{x:1}},[7]);
            const batch=ix.getAllRecords({count:4294967295});
            s.put({tags:["c"],object:{x:2}},[7]).onsuccess=()=>{
                const [a,b]=batch.result;
                a.primaryKey[0]=8; a.value.object.x=3;
                console.log(batch.result.length,a.key,b.key,a.primaryKey===a.primaryKey,
                    b.primaryKey[0],a.value.object.x,b.value.object.x);
                s.get([7]).onsuccess=e=>console.log(e.target.result.object.x);
            };
        }"#,
        &["2 a b true 7 3 1", "2"],
    );
}

#[test]
fn indexeddb_native_key_order_agrees_with_cmp() {
    check_handles(
        r#"
const units=[0,1,0x7e,0x7f,0x80,0x3ffe,0x3fff,0xd7ff,0xd800,0xdc00,0xffff,97];
const numbers=[-Infinity,-1e300,-256,-1.5,-1,-5e-324,-0,0,5e-324,.5,1,2,255,256,1e300,Infinity];
let seed=1;
const rnd=n=>{seed=(seed*48271)%2147483647;return seed%n};
function key(depth){
  switch(rnd(depth<3?5:4)){
    case 0:return numbers[rnd(numbers.length)];
    case 1:return new Date([-1e12,-1,0,1,1e12][rnd(5)]);
    case 2:return String.fromCharCode(...Array.from({length:rnd(4)},()=>units[rnd(units.length)]));
    case 3:return new Uint8Array(Array.from({length:rnd(4)},()=>[0,1,127,128,255][rnd(5)])).buffer;
    default:return Array.from({length:rnd(4)},()=>key(depth+1));
  }
}
const made=Array.from({length:1500},()=>key(0));
const sorted=made.slice().sort((a,b)=>indexedDB.cmp(a,b));
const distinct=sorted.filter((k,i)=>!i||indexedDB.cmp(sorted[i-1],k));
const q=indexedDB.open("order");
q.onupgradeneeded=()=>{
  const s=q.result.createObjectStore("s");
  s.createIndex("i","k");
  for(const k of made)s.put({k},k);
};
q.onsuccess=()=>{
  const s=q.result.transaction("s").objectStore("s");
  const agree=found=>found.length===distinct.length&&found.every((k,i)=>!indexedDB.cmp(k,distinct[i]));
  s.getAllKeys().onsuccess=e=>console.log(distinct.length>300,agree(e.target.result));
  s.index("i").getAllRecords().onsuccess=e=>console.log(agree(e.target.result.map(r=>r.key)));
};
q.onerror=()=>console.log(q.error.name);
"#,
        &["true true", "true"],
    );
}

#[test]
fn indexeddb_transactions_read_their_changes_over_the_database() {
    check_handles(
        r#"
const q=indexedDB.open("overlay");
q.onupgradeneeded=()=>{
  const s=q.result.createObjectStore("s");
  s.createIndex("tag","tag",{unique:true});
  for(const k of [1,3,5,7])s.put({tag:"t"+k},k);
};
const all=(s,line,then)=>s.getAllKeys().onsuccess=e=>{
  const keys=e.target.result.join();
  s.index("tag").getAllKeys().onsuccess=f=>{console.log(line,keys,"|",f.target.result.join());then&&then()};
};
q.onsuccess=()=>{
  const db=q.result,t=db.transaction("s","readwrite"),s=t.objectStore("s");
  s.delete(3);s.put({tag:"t0"},0);s.put({tag:"a5"},5);
  // A unique key is free again once its record is gone or changed.
  s.put({tag:"t3"},8);s.add({tag:"t5"},9);
  s.add({tag:"t8"},10);
  s.add({tag:"t0"},11).onerror=e=>{console.log(e.target.error.name);e.preventDefault()};
  all(s,"changed");
  s.count(IDBKeyRange.bound(1,8,true,true)).onsuccess=e=>console.log(e.target.result);
  t.oncomplete=()=>{
    const u=db.transaction("s","readwrite"),r=u.objectStore("s");
    r.clear();r.put({tag:"t1"},2);r.put({tag:"t0"},4);
    all(r,"cleared",()=>u.abort());
    u.onabort=()=>all(db.transaction("s").objectStore("s"),"aborted",walk);
  };
  // A cursor sees what is written and deleted ahead of it, in both directions.
  function walk(){
    const u=db.transaction("s","readwrite"),r=u.objectStore("s");
    const seen=[],back=[];
    r.openCursor().onsuccess=e=>{
      const c=e.target.result;
      if(!c){
        console.log(seen.join());
        r.openCursor(null,"prev").onsuccess=f=>{
          const p=f.target.result;
          if(!p){console.log(back.join());return}
          back.push(p.key);
          if(p.key===9){r.delete(8);r.put({tag:"t6"},6)}
          p.continue();
        };
        return;
      }
      seen.push(c.key);
      if(c.key===1){r.delete(5);r.put({tag:"t2"},2);r.put({tag:"tx"},-1)}
      c.continue();
    };
  }
};
"#,
        &[
            "ConstraintError",
            "2",
            "changed 0,1,5,7,8,9,10 | 5,0,1,8,9,7,10",
            "cleared 2,4 | 4,2",
            "aborted 0,1,5,7,8,9,10 | 5,0,1,8,9,7,10",
            "0,1,2,7,8,9,10",
            "10,9,7,6,2,1,0,-1",
        ],
    );
}

#[test]
fn indexeddb_upgrades_change_stores_and_indexes_that_hold_records() {
    check_handles(
        r#"
const long="x".repeat(5000);
const q=indexedDB.open("upgrade",1);
q.onupgradeneeded=()=>{
  const s=q.result.createObjectStore("s");
  s.put({a:1,b:"same",c:long},1);s.put({a:2,b:"same"},2);
  q.result.createObjectStore("gone").put("x",1);
};
q.onsuccess=()=>{
  q.result.close();
  const up=indexedDB.open("upgrade",2);
  up.onupgradeneeded=()=>{
    const db=up.result,s=up.transaction.objectStore("s");
    const a=s.createIndex("a","a",{unique:true});
    console.log(attempt(()=>s.createIndex("b","b",{unique:true})),
                attempt(()=>s.createIndex("c","c",{unique:true})),s.indexNames.length);
    // Keys over a limit fail the index that would hold them, not the record.
    s.createIndex("c","c");
    const gone=up.transaction.objectStore("gone"),queued=gone.getAll();
    queued.onsuccess=()=>console.log(queued.result.join());
    db.deleteObjectStore("gone");
    s.put({a:3,b:"new"},3);
    const before=a.getAllKeys();
    before.onsuccess=()=>console.log(before.result.join());
    s.deleteIndex("a");
    s.createIndex("a","b");
  };
  up.onsuccess=()=>{
    const s=up.result.transaction("s","readwrite").objectStore("s");
    s.index("a").getAllKeys().onsuccess=e=>console.log(e.target.result.join());
    s.index("c").count().onerror=e=>{console.log(e.target.error.name);e.preventDefault()};
    s.delete(1);
    s.index("c").count().onsuccess=e=>console.log(e.target.result,up.result.objectStoreNames.length);
  };
};
"#,
        &[
            "ConstraintError QuotaExceededError 1",
            "x",
            "1,2,3",
            "3,1,2",
            "QuotaExceededError",
            "0 1",
        ],
    );
}

#[test]
fn indexeddb_bounds_databases_queued_transactions_and_requests() {
    // Some 8,000 requests in one task: half of the default deadline in a debug build.
    check_handles_within(
        Duration::from_secs(20),
        r#"
let made=0;
(function next(){
  const q=indexedDB.open("db"+made);
  q.onsuccess=()=>{
    q.result.close();
    if(++made<32)return next();
    const over=indexedDB.open("over");
    over.onerror=()=>console.log(made,over.error.name,queue());
  };
})();
function queue(){
  const q=indexedDB.open("db0",2);
  q.onupgradeneeded=()=>{
    const s=q.result.createObjectStore("s");
    for(let i=0;i<4096;i++)s.get(i);
    console.log(attempt(()=>s.get(0)));
  };
  q.onsuccess=()=>{
    const db=q.result;
    let done=0;
    const count=()=>{if(++done===4095)console.log("all")};
    // The open request holds one of the 4,096 jobs until this handler returns.
    for(let i=0;i<4095;i++)db.transaction("s").oncomplete=count;
    console.log(attempt(()=>db.transaction("s")));
  };
  return "";
}
"#,
        &[
            "32 QuotaExceededError ",
            "QuotaExceededError",
            "QuotaExceededError",
            "all",
        ],
    );
}

#[test]
fn indexeddb_bounds_the_results_of_one_read() {
    big_stack(|| {
        let mut v = view(&engine(StorageConfig::default()), pages(&[PAGE]));
        v.load_url(PAGE);
        // 2,048 records with 32 keys each, and one more, give over 65,536 results. Each script
        // has its own deadline.
        run(
            &mut v,
            r#"
globalThis.open=indexedDB.open("wide");
open.onupgradeneeded=()=>open.result.createObjectStore("s").createIndex("i","k",{multiEntry:true});
"#,
        );
        for part in 0..5 {
            run(
                &mut v,
                &format!(
                    r#"{{
const s=open.result.transaction("s","readwrite").objectStore("s");
const k=Array.from({{length:32}},(_,i)=>i);
for(let n={part}*512;n<Math.min(2049,({part}+1)*512);n++)s.put({{k}},n);
}}"#
                ),
            );
        }
        let few = run(
            &mut v,
            r#"{
const i=open.result.transaction("s").objectStore("s").index("i");
i.getAllKeys(null,2).onsuccess=e=>console.log(e.target.result.join());
i.get(IDBKeyRange.lowerBound(0)).onsuccess=e=>console.log(e.target.result.k.length);
i.count().onsuccess=e=>console.log(e.target.result);
}"#,
        );
        assert_eq!(few, ["0,1", "32", "65568"]);
        let all = run(
            &mut v,
            r#"{
const i=open.result.transaction("s").objectStore("s").index("i");
i.getAllKeys().onerror=e=>{console.log(e.target.error.name);e.preventDefault()};
}"#,
        );
        assert_eq!(all, ["QuotaExceededError"]);
    });
}

#[test]
fn indexeddb_bounds_the_bytes_of_an_origin() {
    big_stack(|| {
        let mut v = view(&engine(StorageConfig::default()), pages(&[PAGE]));
        v.load_url(PAGE);
        run(
            &mut v,
            r#"
globalThis.open=indexedDB.open("big");
open.onupgradeneeded=()=>open.result.createObjectStore("s");
"#,
        );
        // Four records of 15 MiB fit in 64 MiB; a fifth does not.
        let lines: Vec<_> = (0..5)
            .flat_map(|n| {
                run(
                    &mut v,
                    &format!(
                        r#"{{
const t=open.result.transaction("s","readwrite");
t.objectStore("s").put(new ArrayBuffer(15<<20),{n});
t.oncomplete=()=>console.log("fits");
t.onabort=()=>console.log(t.error.name);
}}"#
                    ),
                )
            })
            .collect();
        assert_eq!(
            lines,
            ["fits", "fits", "fits", "fits", "QuotaExceededError"]
        );
    });
}

#[test]
fn indexeddb_stays_quick_with_thousands_of_records_and_hundreds_of_transactions() {
    big_stack(|| {
        let mut v = view(&engine(StorageConfig::default()), pages(&[PAGE]));
        v.load_url(PAGE);
        let start = std::time::Instant::now();
        let lines = run(
            &mut v,
            r#"
const q=indexedDB.open("many");
q.onupgradeneeded=()=>q.result.createObjectStore("s",{keyPath:"id"}).createIndex("group","group");
q.onsuccess=()=>{
  const db=q.result,fill=db.transaction("s","readwrite"),s=fill.objectStore("s");
  let n=0;
  (function batch(){
    let last;
    for(let i=0;i<1000;i++,n++)last=s.put({id:n,group:n%10,text:"record "+n});
    if(n<5000)last.onsuccess=batch;
  })();
  fill.oncomplete=()=>{
    const r=db.transaction("s").objectStore("s");
    let got=0;
    for(let i=0;i<1000;i++)r.get(i*5).onsuccess=e=>{got+=e.target.result.id===i*5};
    r.transaction.oncomplete=()=>{
      console.log(got);
      let done=0;
      for(let i=0;i<300;i++){
        const t=db.transaction("s",i%3?"readonly":"readwrite");
        t.objectStore("s").get(i);
        t.oncomplete=()=>{if(++done===300)walk()};
      }
    };
  };
  function walk(){
    console.log("opened");
    let seen=0;
    db.transaction("s").objectStore("s").index("group").openCursor().onsuccess=e=>{
      const c=e.target.result;
      if(!c){console.log(seen);return}
      seen++;c.continue();
    };
  }
};
q.onerror=()=>console.log(q.error.name);
"#,
        );
        println!(
            "5000 records, 1000 reads, 300 transactions: {:?}",
            start.elapsed()
        );
        assert_eq!(lines, ["1000", "opened", "5000"]);
    });
}
