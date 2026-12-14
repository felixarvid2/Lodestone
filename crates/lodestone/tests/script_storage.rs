//! Public-API storage isolation, persistence and CookieJar tests.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use lode_net::{CachingFetcher, CookieJar, MockFetcher, SiteContext};
use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    Origin, StorageBackend, StorageChange, StorageConfig, StorageEntry, StorageError, Url, View,
    ViewConfig, ViewEvent, ViewServices,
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
