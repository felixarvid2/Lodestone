//! Objects the shims hand to the engine at call time (Proxy handlers, property descriptors,
//! option lists) have no prototype, so that a page that puts trap or descriptor names on
//! `Object.prototype` neither gets its functions called by a binding nor gets an internal proxy
//! target, and does not change what a binding defines or accepts.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use lode_js::dom::storage::{Area, StorageChange, StorageError, StorageHost};
use lode_js::{JsContext, Limits, Value};
use url::Url;

fn on_big_stack<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

#[derive(Default)]
struct MemoryStorage {
    local: RefCell<BTreeMap<Vec<u16>, Vec<u16>>>,
    session: RefCell<BTreeMap<Vec<u16>, Vec<u16>>>,
}

impl MemoryStorage {
    fn area(&self, area: Area) -> &RefCell<BTreeMap<Vec<u16>, Vec<u16>>> {
        match area {
            Area::Local => &self.local,
            Area::Session => &self.session,
        }
    }
}

impl StorageHost for MemoryStorage {
    fn allowed(&self) -> bool {
        true
    }
    fn len(&self, area: Area) -> Result<usize, StorageError> {
        Ok(self.area(area).borrow().len())
    }
    fn key(&self, area: Area, index: usize) -> Result<Option<Vec<u16>>, StorageError> {
        Ok(self.area(area).borrow().keys().nth(index).cloned())
    }
    fn get(&self, area: Area, key: &[u16]) -> Result<Option<Vec<u16>>, StorageError> {
        Ok(self.area(area).borrow().get(key).cloned())
    }
    fn change(&self, area: Area, change: StorageChange<'_>) -> Result<(), StorageError> {
        let mut map = self.area(area).borrow_mut();
        match change {
            StorageChange::Set { key, value } => {
                map.insert(key.to_vec(), value.to_vec());
            }
            StorageChange::Remove { key } => {
                map.remove(key);
            }
            StorageChange::Clear => map.clear(),
        }
        Ok(())
    }
    fn cookie(&self, _url: &Url) -> String {
        String::new()
    }
    fn set_cookie(&self, _url: &Url, _value: &str) {}
}

fn context() -> JsContext {
    let d = lode_html::parse_document(
        "<!doctype html><style>p { color: red }</style><body><p id=p title=t>x</p><canvas width=4 height=3></canvas>",
    )
    .document;
    let mut c = JsContext::new(Limits::default());
    c.attach_document(Rc::new(RefCell::new(d))).unwrap();
    c.attach_storage(Rc::new(MemoryStorage::default())).unwrap();
    c
}

fn text(c: &mut JsContext, src: &str) -> String {
    match c.eval(src) {
        Ok(Value::String(s)) => s,
        other => panic!("{src}: {other:?}"),
    }
}

/// Every Proxy trap name and every descriptor key on `Object.prototype`, recording each call or
/// read in `hits` (with the receiver and arguments in `leaks`). Descriptor keys are accessors whose
/// getter records and returns undefined, so that any descriptor or handler with
/// `Object.prototype` in its chain is seen. Nothing throws: recording keeps the page's own test
/// code working. `RESTORE` removes them again.
const HOSTILE: &str = r#"
    globalThis.hits = []; globalThis.leaks = [];
    const define = Object.defineProperty, O = Object.prototype;
    const traps = ["has", "deleteProperty", "defineProperty", "getOwnPropertyDescriptor",
        "ownKeys", "getPrototypeOf", "setPrototypeOf", "isExtensible", "preventExtensions",
        "apply", "construct"];
    for (let i = 0; i < traps.length; i++) {
        const k = traps[i];
        define(O, k, { __proto__: null, configurable: true, writable: true, value: function () {
            hits.push("trap " + k); leaks.push(this, ...arguments);
        } });
    }
    // `get` and `set` are both trap names and descriptor keys: a read returns a recording trap.
    const keys = ["get", "set", "value", "writable", "enumerable", "configurable"];
    for (let i = 0; i < keys.length; i++) {
        const k = keys[i];
        define(O, k, { __proto__: null, configurable: true,
            get() {
                hits.push("read " + k + " on {" + Reflect.ownKeys(this).map(String).join(" ") + "}"); leaks.push(this);
                if (k === "get" || k === "set") return function () {
                    hits.push("trap " + k); leaks.push(this, ...arguments);
                };
            },
            set(v) { define(this, k, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true }); },
        });
    }
    1
"#;

const RESTORE: &str = r#"
    for (const k of ["has", "deleteProperty", "defineProperty", "getOwnPropertyDescriptor",
        "ownKeys", "getPrototypeOf", "setPrototypeOf", "isExtensible", "preventExtensions",
        "apply", "construct", "get", "set", "value", "writable", "enumerable", "configurable"])
        delete Object.prototype[k];
    1
"#;

/// Uses every proxy-backed object and ImageData; one line of results per case, errors included.
const EXERCISE: &str = r#"(() => {
    const out = [];
    const cases = [
        ["form collections", () => {
            const f=document.createElement("form");
            f.innerHTML="<select name=pet><option>A</option></select><output for='a b'></output>";
            const l=f.elements;
            return [f.pet===l[0],l.namedItem("pet").options[0].text,l[1].htmlFor[0]].join();
        }],
        ["TouchEvent", () => {
            const point = new Touch({identifier: 4, target: document.body});
            const event = new TouchEvent("touchstart", {touches: [point], ctrlKey: true});
            return [event.touches.item(0).identifier, event.ctrlKey, navigator.maxTouchPoints].join();
        }],
        ["styleSheets", () => {
            const l = document.styleSheets;
            return [l.length, l[0] instanceof CSSStyleSheet, Object.keys(l).join(" "),
                typeof Object.getOwnPropertyDescriptor(l, "0"), "0" in l, "length" in l,
                delete l.foo, (l.foo = 1, l.foo), Object.getPrototypeOf(l) === StyleSheetList.prototype,
                Object.isExtensible(l)].join();
        }],
        ["cssRules", () => {
            const r = document.styleSheets[0].cssRules;
            return [r.length, r[0].selectorText, r[0].cssText, Object.keys(r).join(" "), "0" in r,
                typeof Object.getOwnPropertyDescriptor(r, "0"), delete r.foo, (r.foo = 1, r.foo),
                Object.getPrototypeOf(r) === CSSRuleList.prototype].join();
        }],
        ["rule style", () => {
            const rule = document.styleSheets[0].cssRules[0], st = rule.style;
            const a = [st.color, st.length, Object.keys(st).join(" "), "color" in st,
                typeof Object.getOwnPropertyDescriptor(st, "color"), Object.isExtensible(st),
                st.parentRule === rule];
            st.color = "blue"; st.setProperty("background", "green");
            a.push(delete st.foo, rule.cssText, document.querySelector("style").textContent);
            return a.join();
        }],
        ["adoptedStyleSheets", () => {
            const s = new CSSStyleSheet(); s.replaceSync("p { color: green }");
            const a = document.adoptedStyleSheets;
            a.push(s);
            const r = [a.length, a[0] === s, Object.keys(a).join(" "), 0 in a,
                typeof Object.getOwnPropertyDescriptor(a, "0"), Array.isArray(a),
                Object.getPrototypeOf(a) === Array.prototype, delete a.foo];
            document.adoptedStyleSheets = [s, s];
            r.push(document.adoptedStyleSheets.length, a.length);
            const b = document.adoptedStyleSheets;
            b.length = 1;
            try { for (let i = 0; i < 70; i++) b.push(s); r.push("no quota"); }
            catch (e) { r.push(e.name); }
            r.push(b.length);
            return r.join();
        }],
        ["inline style", () => {
            const el = document.getElementById("p"), st = el.style;
            st.color = "red"; st.setProperty("margin-top", "2px");
            return [st.color, st.length, st[0], Object.keys(st).join(" "), "color" in st,
                typeof Object.getOwnPropertyDescriptor(st, "color"), delete st.foo,
                Object.isExtensible(st), Object.getPrototypeOf(st) === CSSStyleDeclaration.prototype,
                el.getAttribute("style"), st.cssText].join();
        }],
        ["classList", () => {
            const el = document.getElementById("p"); el.className = "a b";
            const l = el.classList;
            const r = [l[0], l[1], l.length, Object.keys(l).join(" "), "1" in l, "2" in l,
                Object.getOwnPropertyDescriptor(l, "0").value, delete l[5], delete l[0],
                Object.getPrototypeOf(l) === DOMTokenList.prototype, Object.isExtensible(l),
                Reflect.preventExtensions(l), Reflect.setPrototypeOf(l, DOMTokenList.prototype)];
            Object.defineProperty(l, "x", { __proto__: null, value: 1, configurable: true });
            r.push(l.x, Object.getOwnPropertyDescriptor(l, "x").writable);
            l.y = 2; r.push(l.y, Object.keys(l).join(" "));
            return r.join();
        }],
        ["dataset", () => {
            const el = document.getElementById("p"), d = el.dataset;
            d.fooBar = "1";
            const r = [d.fooBar, Object.keys(d).join(" "), "fooBar" in d, "nope" in d,
                Object.getOwnPropertyDescriptor(d, "fooBar").value,
                Object.getPrototypeOf(d) === DOMStringMap.prototype, Object.isExtensible(d)];
            Object.defineProperty(d, "baz", { __proto__: null, value: "2" });
            const key = Symbol("k");
            Object.defineProperty(d, key, { __proto__: null, value: 3, configurable: true });
            r.push(el.getAttribute("data-baz"), delete d.fooBar, el.hasAttribute("data-foo-bar"),
                Object.keys(d).join(" "), Object.getOwnPropertyDescriptor(d, key).value, d[key]);
            return r.join();
        }],
        ["attributes", () => {
            const m = document.getElementById("p").attributes;
            return [m.length, m[0].name, m.title.value, Object.keys(m).join(" "), "0" in m,
                "title" in m, typeof Object.getOwnPropertyDescriptor(m, "0"), delete m[0],
                Object.getPrototypeOf(m) === NamedNodeMap.prototype].join();
        }],
        ["collections", () => {
            const r = [];
            for (const l of [document.getElementsByTagName("p"), document.querySelectorAll("p"),
                document.body.children]) {
                r.push(l.length, l[0].id, Object.keys(l).join(" "), "0" in l, "5" in l,
                    typeof Object.getOwnPropertyDescriptor(l, "0"), delete l.foo,
                    Object.getPrototypeOf(l) === (l instanceof NodeList ? NodeList : HTMLCollection).prototype,
                    Object.isExtensible(l));
            }
            return r.join();
        }],
        ["localStorage", () => storage(localStorage)],
        ["sessionStorage", () => storage(sessionStorage)],
        ["ImageData", () => {
            const d = new ImageData(2, 1), of = Object.getOwnPropertyDescriptor;
            const w = of(ImageData.prototype, "width"), data = of(ImageData.prototype, "data");
            return [d.width, d.height, d.data.length, w.enumerable, w.configurable, typeof w.set,
                Object.keys(d).length, typeof data.get, typeof data.set,
                new ImageData(new Uint8ClampedArray(8), 2).height].join();
        }],
    ];
    function storage(s) {
        s.setItem("a", "1"); s.b = "2";
        const r = [s.a, s.b, s.length, Object.keys(s).join(" "), "a" in s, "zz" in s,
            Object.getOwnPropertyDescriptor(s, "a").value, delete s.a, s.length,
            Object.getPrototypeOf(s) === Storage.prototype, Object.isExtensible(s)];
        Object.defineProperty(s, "c", { __proto__: null, value: "3" });
        const key = Symbol("k"); s[key] = 4;
        r.push(s.getItem("c"), Object.keys(s).join(" "), Object.getOwnPropertyDescriptor(s, key).value,
            s[key], delete s[key], key in s);
        s.clear();
        return r.join();
    }
    for (let i = 0; i < cases.length; i++) {
        let r;
        const before = globalThis.hits ? hits.length : 0;
        try { r = cases[i][1](); } catch (e) { r = "threw " + e.name + ": " + e.message; }
        if (globalThis.hits && hits.length > before) hits.push("^ in " + cases[i][0]);
        out.push(cases[i][0] + ": " + r);
    }
    return out.join("\n");
})()"#;

#[test]
fn bindings_never_call_traps_or_descriptor_keys_inherited_from_object_prototype() {
    on_big_stack(|| {
        let mut clean = context();
        let want = text(&mut clean, EXERCISE);
        assert!(!want.contains("threw"), "{want}");
        let mut page = context();
        page.eval(HOSTILE).unwrap();
        let got = text(&mut page, EXERCISE);
        page.eval(RESTORE).unwrap();
        let hits = text(&mut page, "hits.join('\\n')");
        // No internal object (a proxy target, a binding's descriptor) reached page code.
        let leaks = page.eval("leaks.length");
        assert_eq!(hits, "", "page functions were called");
        assert_eq!(leaks, Ok(Value::Number(0.0)));
        assert_eq!(got, want);
    });
}

#[test]
fn inherited_option_lists_do_not_skip_canvas_validation() {
    on_big_stack(|| {
        let mut c = context();
        let got = text(
            &mut c,
            r#"(() => {
                const ctx = document.querySelector("canvas").getContext("2d");
                Object.prototype.lineWidth = [-5]; Object.prototype.font = ["x".repeat(2000)];
                Object.prototype.fillStyle = ["not a colour"];
                ctx.lineWidth = -5; ctx.font = "x".repeat(2000); ctx.fillStyle = "not a colour";
                const r = [ctx.lineWidth, ctx.font, ctx.fillStyle].join();
                delete Object.prototype.lineWidth; delete Object.prototype.font;
                delete Object.prototype.fillStyle;
                return r;
            })()"#,
        );
        assert_eq!(got, "1,10px sans-serif,#000000");
    });
}

#[test]
fn symbol_writes_reach_setters_with_the_public_object() {
    on_big_stack(|| {
        let mut c = context();
        let got = text(
            &mut c,
            r#"(() => {
                const key = Symbol("k"), seen = [];
                for (const p of [Storage.prototype, DOMStringMap.prototype])
                    Object.defineProperty(p, key, { set(v) { seen.push(this); }, configurable: true });
                localStorage[key] = 1; sessionStorage[key] = 1;
                const d = document.getElementById("p").dataset; d[key] = 1;
                return [seen.length, seen[0] === localStorage, seen[1] === sessionStorage,
                    seen[2] === d].join();
            })()"#,
        );
        assert_eq!(got, "3,true,true,true");
    });
}
