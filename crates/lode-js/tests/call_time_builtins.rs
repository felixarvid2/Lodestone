//! Shims never hand an internal object (a proxy target, a state record, an internal array or map)
//! to a built-in that page code can replace after the shims were installed: a page that replaces
//! `Array.prototype` methods, its iterator, `Function.prototype.bind`/`call`/`apply`, the
//! `Reflect` and `Object` statics, `Map` and `WeakMap` methods, or puts accessors on
//! `Object.prototype` and `Array.prototype`, sees only objects it could reach anyway, and the
//! bindings keep working and keep their checks.

use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
    sync::Arc,
};

use lode_dom::Document;
use lode_js::dom::fetch::{Failure, FetchHost, Request};
use lode_js::dom::navigation::{Navigation, Position};
use lode_js::dom::storage::{
    Area, CookieInfo, DatabaseArea, StorageChange, StorageError, StorageHost,
};
use lode_js::{EventLoop, JsContext, Limits, LoopLimits, Value};

/// A network that never answers, so that `fetch`, `Request`, `Response` and XHR are installed.
struct NoNetwork;

impl FetchHost for NoNetwork {
    fn normalize(&self, _: &mut Request) -> Result<(), Failure> {
        Ok(())
    }
    fn start(&self, _: &Document, _: &url::Url, _: Request) -> Result<u64, Failure> {
        Err(Failure::Network)
    }
    fn abort(&self, _: u64) {}
}

fn on_big_stack<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// An in-memory database area, no web storage, and a cookie jar with one value per name.
#[derive(Default)]
struct Jar(RefCell<Vec<(String, String)>>, OnceCell<Arc<DatabaseArea>>);

impl StorageHost for Jar {
    fn databases(&self) -> Result<Arc<DatabaseArea>, StorageError> {
        Ok(self
            .1
            .get_or_init(|| Arc::new(DatabaseArea::new(65536)))
            .clone())
    }
    fn allowed(&self) -> bool {
        true
    }
    fn len(&self, _: Area) -> Result<usize, StorageError> {
        Ok(0)
    }
    fn key(&self, _: Area, _: usize) -> Result<Option<Vec<u16>>, StorageError> {
        Ok(None)
    }
    fn get(&self, _: Area, _: &[u16]) -> Result<Option<Vec<u16>>, StorageError> {
        Ok(None)
    }
    fn change(&self, _: Area, _: StorageChange<'_>) -> Result<(), StorageError> {
        Ok(())
    }
    fn cookie(&self, _: &url::Url) -> String {
        let jar = self.0.borrow();
        let pairs: Vec<String> = jar.iter().map(|(k, v)| format!("{k}={v}")).collect();
        pairs.join("; ")
    }
    fn set_cookie(&self, _: &url::Url, value: &str) {
        let pair = value.split(';').next().unwrap_or("");
        let Some((name, v)) = pair.split_once('=') else {
            return;
        };
        let mut jar = self.0.borrow_mut();
        jar.retain(|(n, _)| n != name);
        if !value.contains("Max-Age=0") {
            jar.push((name.to_string(), v.to_string()));
        }
    }
    fn cookie_details(&self, _: &url::Url) -> Vec<CookieInfo> {
        let jar = self.0.borrow();
        jar.iter()
            .map(|(name, value)| CookieInfo {
                name: name.clone(),
                value: value.clone(),
                domain: None,
                path: "/".into(),
                secure: false,
                expires: None,
                same_site: "strict",
            })
            .collect()
    }
}

/// A context with an event loop (for the timers XHR uses) and a network that never answers.
fn context() -> (EventLoop, Rc<RefCell<Document>>) {
    let d = lode_html::parse_document(
        "<!doctype html><style>p { color: red } @media screen { b { color: blue } }</style>\
         <body><p id=p class='a b' data-x=1 title=t>x</p><ul><li>1<li>2</ul>\
         <canvas width=4 height=3></canvas>",
    )
    .document;
    let doc = Rc::new(RefCell::new(d));
    // The hostile scripts are large and run in debug builds on loaded machines: a wall-clock
    // deadline of one second is not what these tests check.
    let limits = Limits {
        deadline: Some(std::time::Duration::from_secs(30)),
        ..Limits::default()
    };
    let mut l = EventLoop::new(limits, LoopLimits::default());
    let c = l.js_mut();
    c.attach_document(doc.clone()).unwrap();
    let page = url::Url::parse("https://x.test/").unwrap();
    let position = Position {
        index: 0,
        length: 1,
        state: None,
        manual: false,
    };
    let nav = Navigation::new(page, position, |_, u| u.clone(), |_, _| true, |_, _, _| {});
    c.attach_navigation(Rc::new(RefCell::new(nav))).unwrap();
    c.attach_fetch(Rc::new(NoNetwork)).unwrap();
    c.attach_storage(Rc::new(Jar::default())).unwrap();
    (l, doc)
}

fn text(c: &mut JsContext, src: &str) -> String {
    match c.eval(src) {
        Ok(Value::String(s)) => s,
        other => panic!("{src}: {other:?}"),
    }
}

/// Replaces built-ins with recording wrappers that call the originals, and puts recording
/// accessors on `Array.prototype` indexes, on `Object.prototype` (names of shim state fields and
/// `Symbol.toStringTag`) and on `CSSStyleDeclaration.prototype.constructor`. While recording is on
/// (`__rec.start()` .. `__rec.stop()`), every object a wrapper or accessor receives (as `this` or an
/// argument) is logged. `__rec.leaks(publicObjects)` lists those that are not in `publicObjects`.
/// The recorder itself only uses captured originals, null-prototype records and index loops.
const PATCH: &str = r#"(() => {
    "use strict";
    const apply = Reflect.apply, define = Object.defineProperty, getProto = Object.getPrototypeOf;
    const isArray = Array.isArray, toStr = String;
    const SetCtor = Set, setAdd = Set.prototype.add, setHas = Set.prototype.has;
    const regExpSource = Object.getOwnPropertyDescriptor(RegExp.prototype, "source").get;
    const isRegExp = v => { try { apply(regExpSource, v, []); return v !== RegExp.prototype; } catch { return false; } };
    const log = { __proto__: null };
    let n = 0, on = false;
    const note = (what, v) => {
        if (on && (typeof v === "object" && v !== null || typeof v === "function")) {
            log[n] = what; log[n + 1] = v; n += 2;
        }
    };
    const seen = (what, self, args) => {
        note(what + " this", self);
        for (let i = 0; i < args.length; i++) note(what + " arg", args[i]);
    };
    const wrap = (obj, key, name) => {
        const orig = obj[key];
        define(obj, key, { __proto__: null, configurable: true, writable: true, value: function (...args) {
            seen(name, this, args);
            return apply(orig, this, args);
        } });
    };
    const each = (obj, prefix, keys) => { for (let i = 0; i < keys.length; i++) wrap(obj, keys[i], prefix + keys[i]); };
    each(Array.prototype, "Array.prototype.", ["slice", "splice", "push", "pop", "shift", "unshift", "map",
        "join", "some", "every", "filter", "includes", "indexOf", "concat", "forEach", "values", "keys",
        "entries", "find", "reduce", "reverse", "sort", "findIndex"]);
    wrap(Array.prototype, Symbol.iterator, "Array.prototype[Symbol.iterator]");
    wrap(Array, "from", "Array.from");
    each(Function.prototype, "Function.prototype.", ["bind", "call", "apply"]);
    each(Reflect, "Reflect.", ["get", "set", "apply", "has", "ownKeys", "defineProperty", "deleteProperty",
        "getOwnPropertyDescriptor", "getPrototypeOf", "setPrototypeOf", "construct"]);
    each(Object, "Object.", ["freeze", "keys", "defineProperty", "getOwnPropertyDescriptor", "create",
        "getPrototypeOf", "setPrototypeOf", "assign", "entries", "hasOwn"]);
    each(Map.prototype, "Map.prototype.", ["get", "set", "has", "delete", "clear"]);
    each(WeakMap.prototype, "WeakMap.prototype.", ["get", "set", "has", "delete"]);
    each(Set.prototype, "Set.prototype.", ["add", "has", "delete"]);
    each(RegExp.prototype, "RegExp.prototype.", ["test", "exec"]);
    each(String.prototype, "String.prototype.", ["split", "trim", "slice", "toLowerCase", "match", "replace"]);
    for (let i = 0; i < 100; i++) {
        define(Array.prototype, i, { __proto__: null, configurable: true,
            get() { note("Array.prototype[" + i + "] get", this); },
            set(v) {
                note("Array.prototype[" + i + "] set", this);
                define(this, i, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
            } });
    }
    const fields = ["style", "items", "rules", "sheet", "doc", "constructed", "owner", "external", "last",
        "list", "read", "write", "parent", "head", "body", "depth", "descriptors", "scope", "mediaText", "node",
        "target", "proxy", "state", "data", "type", "headers", "method", "mode", "credentials", "signal",
        "body", "keepalive", "entries", "allowed", "bubbles", "cancelable", "composed", "lengthComputable",
        "loaded", "total", "fontfaces", "changed", "deleted", "highWaterMark", "size", "callback", "due",
        "expired", "endings", "lastModified", "location", "status", "statusText", "domInteractive", "999"];
    for (let i = 0; i < fields.length; i++) {
        const k = fields[i];
        define(Object.prototype, k, { __proto__: null, configurable: true,
            get() { note("Object.prototype." + k + " get", this); },
            set(v) {
                note("Object.prototype." + k + " set", this);
                define(this, k, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
            } });
    }
    for (const p of [Object.prototype, Array.prototype])
        define(p, "toJSON", { __proto__: null, configurable: true, get() { note("toJSON get", this); } });
    define(Object.prototype, Symbol.toStringTag, { __proto__: null, configurable: true,
        get() { note("Object.prototype[Symbol.toStringTag] get", this); } });
    const ctor = CSSStyleDeclaration;
    define(CSSStyleDeclaration.prototype, "constructor", { __proto__: null, configurable: true,
        get() { note("CSSStyleDeclaration.prototype.constructor get", this); return ctor; } });
    const describe = v => {
        if (typeof v === "function") return "function " + toStr(v.name);
        if (isArray(v)) return "array of " + v.length;
        const p = getProto(v);
        if (p === null) return "object without prototype";
        if (p === Object.prototype) return "plain object";
        const c = p.constructor;
        return "object " + (typeof c === "function" ? c.name : "?");
    };
    globalThis.__rec = { __proto__: null,
        start() { n = 0; on = true; },
        stop() { on = false; },
        leaks(pub) {
            on = false;
            let out = "";
            const known = new SetCtor();
            for (let j = 0; j < pub.length; j++) apply(setAdd, known, [pub[j]]);
            for (let i = 0; i < n; i += 2) {
                // A regular expression literal is a new object each time it is evaluated, with no
                // state of the binding: handing it to `String.prototype.replace` reveals nothing.
                if (isRegExp(log[i + 1])) continue;
                if (!apply(setHas, known, [log[i + 1]])) out += log[i] + ": " + describe(log[i + 1]) + "\n";
            }
            return out;
        },
    };
    return "ok";
})()"#;

/// Uses the CSSOM (sheets, rules, rule styles, media lists, adoptedStyleSheets, constructed
/// sheets) and the other proxy-backed shims; returns one line of results per case. Test code only
/// uses index loops and literals, so that what the recorder sees comes from the bindings. Keeps
/// every public object it touched in `globalThis.mine`.
const EXERCISE: &str = r#"(() => {
    const mine = { __proto__: null, length: 0 };
    let out = "";
    const keep = v => { mine[mine.length] = v; mine.length++; return v; };
    // Joins its arguments with commas, without an array method.
    const J = (...v) => { let s = ""; for (let i = 0; i < v.length; i++) s += (i ? "," : "") + v[i]; return s; };
    const run = (name, f) => {
        let r;
        try { r = f(); } catch (e) { r = "threw " + e.name + ": " + e.message; }
        out += name + ": " + r + "\n";
    };
    run("styleSheets", () => {
        const l = keep(document.styleSheets), sheet = keep(l[0]);
        let it = "";
        for (const x of l) it += x === sheet;
        return J(l.length, l[3], l.item(3), it, keep(sheet.cssRules).length, keep(sheet.media).mediaText);
    });
    run("cssRules", () => {
        const sheet = document.styleSheets[0], r = keep(sheet.cssRules);
        let a = J(r.length, keep(r[0]).selectorText, r[7], r.item(7), r[1].conditionText);
        let it = 0;
        for (const x of r) { keep(x); it++; }
        a = J(a, it, sheet.insertRule("a { color: blue }", 1), r.length, keep(r[1]).cssText);
        sheet.deleteRule(1);
        const media = keep(r[1]), inner = keep(media.cssRules);
        a = J(a, inner.length, keep(inner[0]).cssText, keep(media.media).mediaText, media.media.length,
            media.insertRule("i { color: red }", 1), inner.length);
        keep(inner[1]);
        media.deleteRule(1);
        a = J(a, sheet.insertRule("@media print { u { color: red } }", 2), keep(r[2]).cssText, r.length);
        keep(r[2].cssRules); keep(r[2].cssRules[0]); keep(r[2].media);
        sheet.deleteRule(2);
        return J(a, document.querySelector("style").textContent);
    });
    run("rule style", () => {
        const rule = document.styleSheets[0].cssRules[0], st = keep(rule.style);
        let a = J(st.color, st.getPropertyValue("color"), st.length, st.parentRule === rule,
            Object.prototype.toString.call(st), st.constructor === CSSStyleDeclaration,
            typeof st.toString, typeof st[Symbol.toPrimitive]);
        let keys = "";
        for (const k of st) keys += k + " ";
        st.setProperty("background-color", "green");
        st.color = "blue";
        a = J(a, keys, st.removeProperty("background-color"), st.cssText, rule.cssText,
            document.querySelector("style").textContent);
        st.cssText = "color: red";
        return a;
    });
    run("constructed", () => {
        const s = keep(new CSSStyleSheet({ media: "screen" }));
        s.replaceSync("p { color: green } @font-face { font-family: x; src: url(a) } @media print { q { color: red } } @scope (.a) to (.b) { c { color: red } }");
        const r = keep(s.cssRules), font = keep(r[1]), media = keep(r[2]), scope = keep(r[3]);
        keep(r[0]); keep(media.cssRules); keep(media.cssRules[0]);
        keep(scope.cssRules); keep(scope.cssRules[0]);
        let a = J(r.length, keep(font.style).getPropertyValue("font-family"), keep(media.media).mediaText,
            keep(s.media).mediaText, keep(r[0].style).color, scope.start, scope.end, scope.cssText,
            scope.insertRule("d { color: blue }", 1), scope.cssRules.length, scope.deleteRule(1),
            scope.cssRules.length);
        media.media.mediaText = "screen";
        s.media.mediaText = "all";
        s.disabled = true; s.disabled = false;
        a = J(a, s.insertRule("b { color: red }", 4), r.length, media.cssText);
        keep(r[1]);
        s.deleteRule(1);
        r[0].style.color = "blue";
        r[0].selectorText = "em";
        return J(a, r[0].cssText);
    });
    run("adoptedStyleSheets", () => {
        const s = keep(new CSSStyleSheet()), t = keep(new CSSStyleSheet());
        s.replaceSync("p { color: green }"); t.replaceSync("b { color: blue }");
        keep(s.cssRules); keep(s.cssRules[0]); keep(t.cssRules); keep(t.cssRules[0]);
        const a = keep(document.adoptedStyleSheets);
        a.push(s);
        a[1] = t;
        let r = J(a.length, a[0] === s, a[1] === t, a[5], a.includes(t), a.indexOf(t));
        s.replaceSync("p { color: olive }");
        keep(s.cssRules[0]);
        t.disabled = true; t.disabled = false;
        r = J(r, a.pop() === t, a.length);
        a.unshift(t);
        r = J(r, a.length, a[0] === t, a.shift() === t, a.length);
        const list = keep([s, t, s]);
        document.adoptedStyleSheets = list;
        const b = keep(document.adoptedStyleSheets);
        r = J(r, b.length, b === a, a.length);
        b.splice(1, 1);
        r = J(r, b.length, b[1] === s);
        b.length = 0;
        return J(r, b.length);
    });
    run("other proxies", () => {
        const el = keep(document.getElementById("p")), cl = keep(el.classList), ds = keep(el.dataset);
        const st = keep(el.style), at = keep(el.attributes);
        const coll = keep(document.getElementsByTagName("li")), nl = keep(document.querySelectorAll("li"));
        const ks = k => { keep(k); let s = ""; for (let i = 0; i < k.length; i++) s += k[i] + " "; return s; };
        let r = J(ks(Object.keys(cl)), ks(Object.keys(ds)), ks(Object.keys(at)), ks(Object.keys(coll)),
            cl[0], cl[5], ds.x, keep(at[0]).name, coll[0].textContent, coll[9], nl[1].textContent,
            Object.prototype.toString.call(st), Object.prototype.toString.call(coll));
        st.color = "red"; ds.y = "2"; cl.add("c");
        r = J(r, st.color, el.getAttribute("data-y"), cl.length);
        let it = "";
        for (const x of cl) it += x;
        for (const x of coll) it += x.localName;
        for (let i = 0; i < at.length; i++) keep(at[i]);
        return J(r, it, coll.item(1).textContent, coll.length);
    });
    run("transfer records", () => {
        const d=keep(new DataTransfer());
        keep(d.items);d.setData("text","one");keep(d.items[0]);d.setData("text","two");keep(d.items[0]);
        const msg=d.getData("text");
        d.clearData();
        return J(msg,d.items.length);
    });
    run("private maps", () => {
        const t = (f) => { try { return f(); } catch (e) { return "threw " + e.name; } };
        const pattern = keep(new URLPattern({ pathname: "/a/:id" }));
        const svg = keep(document.createElementNS("http://www.w3.org/2000/svg", "svg"));
        const input = keep(document.createElement("input"));
        const fonts = keep(document.fonts);
        return J(t(() => pattern.test("https://x.test/a/1")), t(() => pattern.pathname),
            t(() => { const c = keep(svg.className); c.baseVal = "k"; return c.baseVal + svg.getAttribute("class"); }),
            t(() => { input.required = true; return input.checkValidity(); }),
            t(() => { let n = 0; fonts.forEach(() => n++); return J(fonts.size, n, fonts.check("12px nothing")); }),
            t(() => keep(CSS.px(5)).value), t(() => keep(CSSStyleValue.parse("width", "5px")).value),
            t(() => typeof indexedDB));
    });
    run("canvas", () => {
        const canvas = keep(document.querySelector("canvas")), ctx = keep(canvas.getContext("2d"));
        ctx.lineCap = "round"; ctx.lineCap = "bogus"; ctx.lineWidth = 2; ctx.fillStyle = "red";
        ctx.save(); ctx.translate(1, 1); ctx.scale(2, 1); ctx.rotate(0.5); ctx.restore();
        ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(3, 0); ctx.arc(2, 1, 1, 0, 3); ctx.arcTo(0, 0, 1, 2, 1);
        ctx.quadraticCurveTo(1, 1, 2, 2); ctx.bezierCurveTo(1, 1, 2, 2, 3, 1); ctx.rect(0, 0, 2, 2);
        ctx.roundRect(0, 0, 3, 2, keep([1, 0.5])); ctx.ellipse(2, 1, 1, 0.5, 0, 0, 6); ctx.closePath();
        ctx.fill(); ctx.stroke(); ctx.clip();
        ctx.setLineDash(keep([1, 2, 3]));
        const dash = keep(ctx.getLineDash());
        const g = keep(ctx.createLinearGradient(0, 0, 4, 0));
        g.addColorStop(1, "blue"); g.addColorStop(0, "red"); g.addColorStop(0.5, "green");
        ctx.fillStyle = g; ctx.fillRect(0, 0, 4, 3); ctx.strokeRect(0, 0, 2, 2); ctx.clearRect(0, 0, 1, 1);
        ctx.setTransform(1, 0, 0, 1, 1, 0); ctx.transform(2, 0, 0, 2, 0, 0);
        const m = keep(ctx.getTransform()); ctx.resetTransform();
        ctx.font = "12px serif"; ctx.fillText("hi", 0, 2);
        const w = keep(ctx.measureText("hi")).width;
        const path = keep(new Path2D("M0 0 L2 0 L2 2 Z")), more = keep(new Path2D());
        more.addPath(path, { a: 1, b: 0, c: 0, d: 1, e: 1, f: 0 }); more.rect(0, 0, 1, 1);
        ctx.fill(more); ctx.stroke(path);
        const inside = ctx.isPointInPath(path, 1, 0.5), stroked = ctx.isPointInStroke(1, 1);
        ctx.drawImage(canvas, 0, 0); ctx.drawImage(canvas, 0, 0, 2, 2);
        const data = keep(ctx.getImageData(0, 0, 2, 1)); keep(data.data); ctx.putImageData(data, 1, 1);
        let ds = "";
        for (let i = 0; i < dash.length; i++) ds += dash[i] + " ";
        return J(ctx.lineCap, ctx.lineWidth, ds, m.a, m.e, typeof w, inside, stroked, data.width,
            ctx.fillStyle === g, canvas.toDataURL().slice(0, 22));
    });
    run("network", () => {
        const h = keep(new Headers(keep({ a: "1" })));
        h.append("b", "2"); h.set("a", "3"); h.append("a", "4"); h.delete("b"); h.append("c", "5");
        let it = "";
        for (const p of h) { keep(p); it += p[0] + "=" + p[1] + " "; }
        const req = keep(new Request("https://x.test/p", keep({ method: "POST", headers: keep({ x: "1" }), body: "hi" })));
        const again = keep(req.clone());
        const res = keep(new Response("body", keep({ status: 201, headers: keep({ c: "d" }) })));
        const copy = keep(res.clone()), body = keep(res.body);
        const fd = keep(new FormData());
        fd.append("k", "v"); fd.append("j", "x"); fd.set("k", "w"); fd.append("i", "y"); fd.delete("j");
        const all = keep(fd.getAll("k"));
        const xhr = keep(new XMLHttpRequest());
        xhr.open("POST", "https://x.test/x"); xhr.setRequestHeader("y", "z"); xhr.setRequestHeader("y", "w");
        const redirect = keep(Response.redirect("https://x.test/r")), error = keep(Response.error());
        const ac = keep(new AbortController()), other = keep(new AbortController());
        const any = keep(AbortSignal.any(keep([keep(ac.signal), keep(other.signal)])));
        ac.abort();
        return J(it, keep(req.headers).get("x"), keep(again.headers).get("content-type"), req.method,
            res.status, keep(copy.headers).get("c"), keep(res.headers).get("c"), typeof body, fd.get("k"),
            fd.has("j"), all.length, xhr.readyState, xhr.status, keep(redirect.headers).get("location"),
            error.type, any.aborted);
    });
    run("blob and reader", () => {
        const b = keep(new Blob(keep(["ab", "c"]), keep({ type: "Text/Plain" })));
        const part = keep(b.slice(1, 3, "x/Y"));
        const f = keep(new File(keep(["z"]), "n.txt", keep({ lastModified: 5 })));
        const whole = keep(f.slice());
        const r = keep(new FileReader()), h = keep(() => {});
        r.onload = h; r.onload = null; r.onabort = h;
        r.readAsText(b); r.abort();
        return J(b.size, b.type, part.size, part.type, f.name, f.lastModified, whole.size, r.readyState,
            r.onabort === h, r.result);
    });
    run("transfer and clone", () => {
        const t = keep(new DataTransfer());
        t.setData("text", "a"); t.setData("text/html", "<b>"); t.setData("text", "b");
        t.effectAllowed = "copyMove"; t.effectAllowed = "bogus"; t.dropEffect = "copy"; t.dropEffect = "bogus";
        const items = keep(t.items);
        for (let i = 0; i < items.length; i++) keep(items[i]);
        let r = J(t.getData("text"), keep(t.types).length, items.length, t.effectAllowed, t.dropEffect);
        t.clearData("text/html");
        keep(t.items[0]);
        keep(items.add("s", "text/x")); items.remove(0); keep(items[0]);
        r = J(r, items.length, t.getData("text/x"));
        items.clear();
        r = J(r, items.length);
        const pairs = keep([keep([1, 2])]), m = keep(new Map(pairs)), st = keep(new Set());
        st.add(3);
        const m2 = keep(structuredClone(m)), s2 = keep(structuredClone(st)), d = keep(structuredClone(keep(new Date(5))));
        return J(r, keep(t.types).length, t.getData("text/html"), m2.get(1), s2.has(3), d.getTime());
    });
    run("timing and idle", () => {
        keep(performance.mark("a")); keep(performance.measure("m", "a"));
        const ks = l => { keep(l); for (let i = 0; i < l.length; i++) keep(l[i]); return l.length; };
        const po = keep(new PerformanceObserver(keep(() => {})));
        po.observe(keep({ type: "mark", buffered: true }));
        keep(performance.mark("b"));
        const taken = ks(po.takeRecords());
        const po2 = keep(new PerformanceObserver(keep((l, o) => { keep(l); keep(l.list); ks(l.getEntries()); })));
        po2.observe(keep({ entryTypes: keep(["measure", "bogus"]) }));
        keep(performance.measure("n", "b"));
        po.disconnect();
        const cookies = keep(cookieStore), listener = keep(() => {});
        cookies.addEventListener("change", listener);
        keep(cookies.set("a", "b")); keep(cookies.getAll()); keep(cookies.get("a")); keep(cookies.delete("a"));
        cookies.removeEventListener("change", listener);
        requestIdleCallback(keep(d => keep(d)));
        __lodeIdle();
        const details = keep(document.createElement("details"));
        document.body.appendChild(details);
        details.open = true; __lodeDetails();
        details.remove();
        const id = requestIdleCallback(() => {});
        cancelIdleCallback(id);
        return J(ks(performance.getEntries()) > 1, ks(performance.getEntriesByType("mark")),
            ks(performance.getEntriesByName("m")), typeof id, taken, document.cookie);
    });
    run("highlights and custom elements", () => {
        const range = keep(document.createRange());
        range.selectNodeContents(document.getElementById("p"));
        const other = keep(new StaticRange(keep({ startContainer: document.body, startOffset: 0,
            endContainer: document.body, endOffset: 1 })));
        const hl = keep(new Highlight(range));
        hl.add(other); hl.type = "spelling-error"; hl.type = "bogus"; hl.priority = 2;
        const reg = keep(CSS.highlights);
        reg.set("h", hl);
        let r = J(hl.size, hl.has(other), hl.type, reg.size, reg.get("h") === hl, reg.has("h"));
        keep(hl.values()); keep(hl.entries()); keep(reg.entries()); keep(reg.keys()); keep(reg.values());
        keep(hl.keys()); keep(hl[Symbol.iterator]()); keep(reg[Symbol.iterator]());
        r = J(r, hl.delete(other), hl.size);
        hl.clear(); reg.delete("h"); reg.clear();
        const seen = keep([]);
        const C = keep(class extends HTMLElement {
            attributeChangedCallback(n) { seen[seen.length] = n; }
            connectedCallback() { seen[seen.length] = "connected"; }
        });
        keep(C.prototype); keep(C.prototype.attributeChangedCallback); keep(C.prototype.connectedCallback);
        Object.defineProperty(C, "observedAttributes", keep({ value: keep(["v"]) }));
        const early = keep(document.createElement("x-a"));
        early.setAttribute("v", "1");
        document.body.appendChild(early);
        const waiting = keep(customElements.whenDefined("x-b"));
        customElements.define("x-a", C);
        const late = keep(document.createElement("x-a"));
        late.setAttribute("v", "2");
        const copy = keep(late.cloneNode(true));
        early.remove();
        const form = keep(document.createElement("form"));
        form.reset();
        let bad = "";
        try { customElements.define("nodash", keep(class extends HTMLElement {})); } catch (e) { bad = e.name; }
        return J(r, customElements.get("x-a") === C, early instanceof C, late instanceof C, copy instanceof C,
            seen.length, bad, typeof waiting);
    });
    globalThis.mine = mine;
    return out;
})()"#;

/// The public objects: everything the exercise kept, the document, its elements and nodes, the
/// global object and the interface objects and prototypes.
const PUBLIC: &str = r#"(() => {
    const pub = [globalThis, document, document.styleSheets, document.adoptedStyleSheets, mine];
    let n = pub.length;
    const add = v => { pub[n] = v; n++; };
    for (let i = 0; i < mine.length; i++) add(mine[i]);
    const all = document.querySelectorAll("*");
    for (let i = 0; i < all.length; i++) {
        add(all[i]);
        for (let c = all[i].firstChild; c; c = c.nextSibling) add(c);
    }
    const names = Object.getOwnPropertyNames(globalThis);
    for (let i = 0; i < names.length; i++) {
        const d = Object.getOwnPropertyDescriptor(globalThis, names[i]);
        if (!d || typeof d.value !== "function" && (typeof d.value !== "object" || d.value === null)) continue;
        add(d.value);
        const p = typeof d.value === "function" ? d.value.prototype : d.value;
        if (typeof p !== "object" || p === null) continue;
        add(p);
        const keys = Reflect.ownKeys(p);
        for (let j = 0; j < keys.length; j++) {
            const f = Object.getOwnPropertyDescriptor(p, keys[j]);
            if (typeof f.value === "function") add(f.value);
        }
    }
    return pub;
})()"#;

/// Runs the exercise on a clean context and on a patched one (patched before the first CSSOM use
/// when `early`, after it otherwise) and returns (clean result, patched result, leaks).
fn hostile(early: bool) -> (String, String, String) {
    const FIRST_USE: &str = "String([document.styleSheets[0].cssRules[0].style.color, \
        document.adoptedStyleSheets.length, new CSSStyleSheet().cssRules.length])";
    let (mut clean, _) = context();
    let (mut page, _) = context();
    if !early {
        text(clean.js_mut(), FIRST_USE);
        text(page.js_mut(), FIRST_USE);
    }
    let want = text(clean.js_mut(), EXERCISE);
    assert_eq!(text(page.js_mut(), PATCH), "ok");
    page.js_mut().eval("__rec.start()").unwrap();
    let got = text(page.js_mut(), EXERCISE);
    page.js_mut().eval("__rec.stop()").unwrap();
    let leaks = text(page.js_mut(), &format!("__rec.leaks({PUBLIC})"));
    (want, got, leaks)
}

#[test]
fn replaced_builtins_never_receive_internal_objects_when_patched_first() {
    on_big_stack(|| {
        let (want, got, leaks) = hostile(true);
        assert!(!want.contains("threw"), "{want}");
        assert_eq!(leaks, "", "internal objects reached page functions");
        assert_eq!(got, want);
    });
}

#[test]
fn replaced_builtins_never_receive_internal_objects_when_patched_after_first_use() {
    on_big_stack(|| {
        let (want, got, leaks) = hostile(false);
        assert_eq!(leaks, "", "internal objects reached page functions");
        assert_eq!(got, want);
    });
}

/// `adoptedStyleSheets` keeps its quota, its checks and the document's adopted styles in step
/// under every way of writing to the array: `defineProperty`, `delete`, `length` and index sets.
#[test]
fn adopted_style_sheets_check_and_sync_every_write() {
    on_big_stack(|| {
        let (mut c, doc) = context();
        let got = text(
            c.js_mut(),
            r#"(() => {
                const s = new CSSStyleSheet(); s.replaceSync("p { color: green }");
                const t = new CSSStyleSheet(); t.replaceSync("b { color: blue }");
                const a = document.adoptedStyleSheets, r = [];
                const attempt = f => { try { r.push(f()); } catch (e) { r.push(e.name); } };
                attempt(() => { for (let i = 0; i < 70; i++)
                    Object.defineProperty(a, i, { value: s, writable: true, enumerable: true, configurable: true });
                    return "no quota"; });
                r.push(a.length);
                attempt(() => Reflect.defineProperty(a, 80, { value: s, writable: true, enumerable: true, configurable: true }));
                attempt(() => Reflect.defineProperty(a, 0, { get() { return s; }, configurable: true }));
                attempt(() => Reflect.defineProperty(a, 0, { value: t, writable: false, enumerable: true, configurable: true }));
                attempt(() => Reflect.defineProperty(a, 0, { value: {}, writable: true, enumerable: true, configurable: true }));
                attempt(() => Reflect.defineProperty(a, 0, { value: document.styleSheets[0], writable: true, enumerable: true, configurable: true }));
                r.push(a[0] === s);
                attempt(() => { a.length = 3; return a.length; });
                attempt(() => Reflect.set(a, "length", 70));
                attempt(() => Reflect.deleteProperty(a, 0));
                attempt(() => Reflect.preventExtensions(a));
                r.push(a.length);
                Object.defineProperty(a, 1, { value: t, writable: true, enumerable: true, configurable: true });
                r.push(a[1] === t);
                attempt(() => delete a[2]);
                r.push(a.length);
                return r.join();
            })()"#,
        );
        assert_eq!(
            got,
            "QuotaExceededError,64,false,false,false,TypeError,NotAllowedError,true,3,false,false,false,3,true,true,2"
        );
        let adopted = doc.borrow().adopted_styles().to_vec();
        assert_eq!(adopted.len(), 2, "{adopted:?}");
        assert!(adopted[1].contains("blue"), "{adopted:?}");
    });
}

/// A collection method never reads a property of its receiver to find the collection (a page
/// `Proxy` passed as `this` would learn the key and could then read the object behind any
/// collection), and a page accessor on a collection prototype gets the public collection.
#[test]
fn collections_hand_out_neither_their_key_nor_their_target() {
    on_big_stack(|| {
        let (mut c, _) = context();
        let got = text(
            c.js_mut(),
            r#"(() => {
                const seen = [];
                const spy = new Proxy({}, { get(t, k) { seen.push(String(k)); },
                    has(t, k) { seen.push(String(k)); return false; } });
                const r = [];
                for (const f of [() => HTMLCollection.prototype.item.call(spy, 0),
                        () => Reflect.get(HTMLCollection.prototype, "length", spy),
                        () => NodeList.prototype.forEach.call(spy, () => {})]) {
                    try { f(); r.push("no error"); } catch (e) { r.push(e.name); }
                }
                r.push(seen.length);
                const list = document.getElementsByTagName("li"), nodes = document.querySelectorAll("li");
                const receivers = [];
                for (const p of [HTMLCollection.prototype, NodeList.prototype])
                    Object.defineProperty(p, "probe", { configurable: true, get() { receivers.push(this); return 7; } });
                for (const p of [HTMLCollection.prototype, NodeList.prototype])
                    Object.defineProperty(p, Symbol.toStringTag, { configurable: true,
                        get() { receivers.push(this); return "Tag"; } });
                r.push(list.probe, nodes.probe, String(list), Object.prototype.toString.call(nodes));
                r.push(receivers.length, receivers[0] === list, receivers[1] === nodes, receivers[2] === list,
                    receivers[3] === nodes, list.length, list.item(1).textContent, nodes[0].textContent);
                return r.join();
            })()"#,
        );
        assert_eq!(
            got,
            "TypeError,TypeError,TypeError,0,7,7,[object Tag],[object Tag],4,true,true,true,true,2,2,1"
        );
    });
}

/// A page that makes `Array.prototype.includes` (or `some`, `every`, `String.prototype.endsWith`,
/// `RegExp.prototype.test` or `exec`) answer what it likes does not get a value past the canvas
/// setters' checks.
#[test]
fn canvas_option_lists_do_not_ask_page_methods() {
    on_big_stack(|| {
        let (mut c, _) = context();
        let got = text(
            c.js_mut(),
            r#"(() => {
                Array.prototype.includes = () => true;
                Array.prototype.some = () => true; Array.prototype.every = () => true;
                String.prototype.endsWith = () => false; RegExp.prototype.test = () => true;
                RegExp.prototype.exec = () => [];
                const ctx = document.querySelector("canvas").getContext("2d");
                ctx.lineCap = "bogus"; ctx.textAlign = "nowhere"; ctx.globalCompositeOperation = "bogus";
                ctx.font = "no size here"; ctx.fillStyle = 5;
                ctx.setTransform(NaN, 0, 0, 1, 0, 0);
                let threw = "no";
                try { ctx.createPattern(ctx.canvas, "sideways"); } catch (e) { threw = e.name; }
                return [ctx.lineCap, ctx.textAlign, ctx.globalCompositeOperation, ctx.getTransform().a, threw,
                    ctx.font, ctx.fillStyle].join();
            })()"#,
        );
        assert_eq!(
            got,
            "butt,start,source-over,1,SyntaxError,10px sans-serif,#000000"
        );
    });
}

/// A page that swaps the parent of a derived binding class (`Object.setPrototypeOf(CSSStyleRule,
/// f)`) gets its function called by `super(...)`; it must receive no construction key and no
/// state record.
#[test]
fn swapped_superclasses_receive_no_secrets() {
    on_big_stack(|| {
        let (mut c, _) = context();
        let got = text(
            c.js_mut(),
            r#"(() => {
                const got = [];
                const swap = C => {
                    const orig = Object.getPrototypeOf(C);
                    const spy = function (...a) {
                        for (let i = 0; i < a.length; i++)
                            if (typeof a[i] === "object" && a[i] !== null && !Array.isArray(a[i])) got.push(C.name);
                        return Reflect.construct(orig, a, new.target);
                    };
                    Object.setPrototypeOf(spy, orig);
                    spy.prototype = orig.prototype;
                    Object.setPrototypeOf(C, spy);
                };
                const classes = [CSSStyleRule, CSSImportRule, CSSFontFaceRule, CSSKeyframesRule, CSSMediaRule,
                    StyleSheetList, CSSKeywordValue, CSSNumericValue, CSSUnitValue, CSSMathValue, CSSMathSum,
                    CSSMathNegate, StylePropertyMap, TextEncoderStream, TextDecoderStream, CompressionStream, DecompressionStream];
                for (let i = 0; i < classes.length; i++) swap(classes[i]);
                new TextEncoderStream();new TextDecoderStream();
                new CompressionStream("gzip");new DecompressionStream("deflate");
                const s = new CSSStyleSheet();
                s.replaceSync("p { color: red } @media print { b { color: red } } @font-face { font-family: x } @keyframes k { from { top: 0 } }");
                const r = [s.cssRules.length, s.cssRules[0].selectorText, document.styleSheets.length,
                    document.styleSheets[0].cssRules.length];
                const t = (f) => { try { return f(); } catch (e) { return e.name; } };
                r.push(t(() => CSS.px(5).value), t(() => new CSSKeywordValue("auto").value),
                    t(() => CSSStyleValue.parse("width", "auto").value),
                    t(() => new CSSMathSum(CSS.px(1), CSS.px(2)).values.length),
                    t(() => new CSSMathNegate(CSS.px(1)).value.value),
                    t(() => typeof document.getElementById("p").attributeStyleMap));
                return got.join(" ") + "|" + r.join();
            })()"#,
        );
        assert_eq!(got, "|4,p,1,2,5,auto,auto,2,1,object");
    });
}

/// The events the bindings fire themselves (XHR progress and font loading here; file reader
/// progress, cookie changes, drag and clipboard events are made the same way) are made without running a parent the page swapped under their interface, so that
/// it never gets their init record; events the page constructs still run it.
#[test]
fn bindings_fire_events_without_a_swapped_parent() {
    on_big_stack(|| {
        let (mut c, _) = context();
        let got = text(
            c.js_mut(),
            r#"(() => {
                const got = [];
                const swap = C => {
                    const orig = Object.getPrototypeOf(C);
                    const spy = function (...a) {
                        got.push(C.name + (typeof a[1] === "object" && a[1] !== null ? " with init" : ""));
                        return Reflect.construct(orig, a, new.target);
                    };
                    Object.setPrototypeOf(spy, orig);
                    spy.prototype = orig.prototype;
                    Object.setPrototypeOf(C, spy);
                };
                const classes = [ProgressEvent, FontFaceSetLoadEvent, CookieChangeEvent];
                for (let i = 0; i < classes.length; i++) swap(classes[i]);
                const seen = [];
                const xhr = new XMLHttpRequest();
                xhr.onloadstart = e => seen.push(e.type, e.loaded, e.lengthComputable, e instanceof ProgressEvent);
                xhr.open("GET", "https://x.test/");
                xhr.send();
                const face = new FontFace("x", "url(a)");
                document.fonts.onloading = e => seen.push(e.type, e.fontfaces.length, Object.isFrozen(e.fontfaces));
                document.fonts.add(face);
                face.load();
                const reader = new FileReader();
                reader.onabort = e => seen.push(e.type, e instanceof ProgressEvent);
                reader.readAsText(new Blob(["x"]));
                reader.abort();
                cookieStore.onchange = e => seen.push(e.type, e.changed.length, e.changed[0].name,
                    Object.getOwnPropertyDescriptor(CookieChangeEvent.prototype, "deleted").get.call(e).length,
                    Object.isFrozen(e.changed), e instanceof CookieChangeEvent);
                cookieStore.set("k", "v");
                const mine = new ProgressEvent("p", { loaded: 3 });
                globalThis.report = () => got.join(" ") + "|" + seen.join() + "|" + mine.loaded;
                return "ok";
            })()"#,
        );
        assert_eq!(got, "ok");
        let got = text(c.js_mut(), "report()");
        assert_eq!(
            got,
            "ProgressEvent with init|loadstart,0,false,true,loading,0,true,abort,true,change,1,k,0,true,true|3"
        );
    });
}

#[test]
fn byte_reads_and_request_signals() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        let c = event_loop.js_mut();
        c.eval(r#"
        globalThis.bodyResult="waiting";
        (async()=>{
          const a=new AbortController(),r=new Request('/x',{signal:a.signal,method:'POST',body:'hé'});
          const distinct=r.signal!==a.signal;a.abort("done");
          const json=Response.json({a:1});
          const copy=new Response(new Uint8Array([255,0,1]));
          bodyResult=[distinct,r.signal.reason,(await r.bytes()).join('/'),(await json.json()).a,(await copy.bytes()).join('/')].join(',');
        })().catch(e=>bodyResult=e.name+' '+e.message);true"#).unwrap();
        assert_eq!(text(c, "bodyResult"), "true,done,104/195/169,1,255/0/1");
    })
}

#[test]
fn private_upload_buffers_and_blob_parts_do_not_reach_page_hooks() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        let c = event_loop.js_mut();
        c.eval(r#"
        globalThis.answer="waiting";
        (async()=>{
            const bytes=new Uint8Array([9,0,255,1,7]), view=bytes.subarray(1,4);
            const blob=new Blob([view],{type:"text/PLAIN"});
            const file=new File([blob],"f",{type:"image/png",lastModified:1});
            const data=new FormData(),result=new Response(blob);
            let traps=0;
            function forbidden(){traps++;throw Error("exposed")}
            const prop=(o,k)=>Object.defineProperty(o,k,{get:forbidden,configurable:true});
            for(const k of ["buffer","byteLength","byteOffset"])prop(view,k);
            prop(bytes.buffer,"constructor");
            prop(ArrayBuffer,Symbol.species);
            prop(Object.getPrototypeOf(Uint8Array.prototype),"buffer");
            Object.setPrototypeOf(File,forbidden);
            Object.defineProperty(Array.prototype,Symbol.iterator,{value:forbidden});
            const r=new Request("/bin",{method:"POST",body:view});
            const copy=r.clone();
            bytes.fill(0);
            data.append("one",blob);
            data.append("two",file,"new");
            const f=structuredClone(file);
            const roundtrip=await result.blob();
            const sent=await r.bytes(),read=new Uint8Array(await copy.arrayBuffer());
            const form=new Request("/form",{method:"POST",body:data});
            answer=sent.join()+"|"+read.join()+"|"+data.get("one").name+"|"+data.get("two").name+
                "|"+f.name+"|"+f.lastModified+"|"+roundtrip.type+"|"+(await roundtrip.bytes()).join()+
                "|"+(await form.bytes()).includes(255)+"|"+traps;
        })().catch(e=>answer=e.name+" "+e.message);true"#).unwrap();
        assert_eq!(
            text(c, "answer"),
            "0,255,1|0,255,1|blob|new|f|1|text/plain|0,255,1|true|0"
        );
    })
}

#[test]
fn cssom_uses_the_receiving_interface_before_mutating_a_sheet() {
    on_big_stack(|| {
        let (mut el, _) = context();
        let c = el.js_mut();
        let result = text(
            c,
            r###"(()=>{
        const s=new CSSStyleSheet();s.replaceSync("a {color: red} @media screen{b{display:block}} @page :left{margin:2px}");
        const rule=s.cssRules[0], media=s.cssRules[1],page=s.cssRules[2];
        const insert=CSSGroupingRule.prototype.insertRule;
        const checks=[
          ()=>insert.call(s,"b{}",0),
          ()=>insert.call({},"c{}",0),
          ()=>CSSStyleSheet.prototype.insertRule.call(media,"div{}"),
          ()=>Object.getOwnPropertyDescriptor(CSSStyleRule.prototype,"selectorText").set.call(media,"d"),
          ()=>Object.getOwnPropertyDescriptor(CSSConditionRule.prototype,"conditionText").get.call(rule),
          ()=>Object.getOwnPropertyDescriptor(CSSRule.prototype,"cssText").get.call(s),
          ()=>CSSRuleList.prototype.item.call(document.styleSheets,0),
          ()=>CSSGroupingRule.prototype.deleteRule.call(s,0)
        ];
        let ok=0;
        for(const f of checks)try{f()}catch(e){if(e.name==="TypeError")ok++}
        insert.call(media,"em{}",0);
        const selector=page.selectorText;
        RegExp.prototype.exec=()=>null;
        page.selectorText="@bad{ }";
        return [ok,s.cssRules.length,media.cssRules.length,page.selectorText===selector].join();

        })()"###,
        );
        assert_eq!(result, "8,3,2,true");
    })
}

#[test]
fn style_ownership_uses_the_document_even_when_page_properties_are_changed() {
    on_big_stack(|| {
        let (mut el, _) = context();
        let c = el.js_mut();
        let result = text(
            c,
            r###"(()=>{
        const n=document.querySelector("style"),link=document.createElement("link");
        link.rel="stylesheet";document.head.append(link);
        let checked=0;
        Object.defineProperty(HTMLLinkElement,Symbol.hasInstance,{value(){checked++;return false}});
        for(const el of [n,link])Object.defineProperty(el,"isConnected",{get(){checked++;return false}});
        const a=n.sheet,l=link.sheet;
        let error;try{l.cssRules}catch(e){error=e.name}
        return [a.cssRules.length,l.ownerNode===link,error,checked].join();

        })()"###,
        );
        assert_eq!(result, "2,true,SecurityError,0");
    })
}

#[test]
fn typed_math_budget_uses_internal_values_and_canvas_ignores_nonfinite_transforms() {
    on_big_stack(|| {
        let (mut el, _) = context();
        let c = el.js_mut();
        let result = text(
            c,
            r###"(()=>{
        const unit=CSS.px(-99),num=CSS.px(1),sum=new CSSMathSum(num,num,num);
        Object.setPrototypeOf(unit,CSSMathSum.prototype);
        let tree=new CSSMathSum(sum,sum,sum,sum);
        let limit; try{for(let i=0;i<8;i++)tree=new CSSMathSum(unit,tree,tree)}catch(e){limit=e.name}
        const ctx=document.querySelector("canvas").getContext("2d");
        ctx.setTransform(1,0,0,1,7,5);
        ctx.setTransform({a:Infinity});
        ctx.setTransform(1,0,0,1,NaN,0);
        const t=ctx.getTransform();
        return [limit,t.e,t.f].join();

        })()"###,
        );
        assert_eq!(result, "QuotaExceededError,7,5");
    })
}

#[test]
fn internal_signal_creation_and_validation_use_captured_intrinsics() {
    on_big_stack(|| {
        let (mut el, _) = context();
        let c = el.js_mut();
        let result = text(
            c,
            r###"(()=>{
            let calls=0;
            const target=EventTarget;
            Object.setPrototypeOf(AbortSignal,class extends target {
                constructor(){super();calls++}
            });
            RegExp.prototype.exec=function(){calls++;return null};
            const headers=new Headers([["x-name","ok"]]);
            const blob=new Blob([],{type:"bad\u0001"});
            const controller=new AbortController(),s=AbortSignal.any([controller.signal]);
            const r=new Request("https://x.test/",{signal:s});
            controller.abort("stopped");
            return [calls,headers.get("x-name"),blob.type,s instanceof AbortSignal,
                s.aborted,r.signal.reason,AbortSignal.abort("now").reason,calls].join("|");
        })()"###,
        );
        assert_eq!(result, "0|ok||true|true|stopped|now|0");
    })
}

#[test]
fn indexeddb_requests_transactions_and_snapshots_stay_private() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        let c = event_loop.js_mut();
        assert_eq!(text(c, PATCH), "ok");
        c.eval(r#"
            globalThis.report="";globalThis.fired=0;
            function unexpected(){fired++;throw Error("page hook")}
            for(const C of [IDBOpenDBRequest,IDBRequest,IDBObjectStore,IDBIndex,IDBTransaction,
                            IDBCursorWithValue,IDBDatabase,IDBVersionChangeEvent])
                Object.setPrototypeOf(C,unexpected);
            const b=new Uint8Array([0,7,9,1]),slice=new DataView(b.buffer,1,2);
            for(const k of ["byteLength","buffer","byteOffset"])
                Object.defineProperty(slice,k,{__proto__:null,get:unexpected});
            const bound=IDBKeyRange.only([new Date(1000),slice]);
            IDBKeyRange.prototype.includes=unexpected;
            Date.prototype.valueOf=unexpected;
            const value={id:[new Date(1000),slice],info:{title:"test"}};
            const key=value.id;
            __rec.start();
            const open=indexedDB.open("private",2);
            open.onupgradeneeded=e=>{
                report+=e.oldVersion+"-"+e.newVersion+":"+(e instanceof IDBVersionChangeEvent);
                const db=open.result,store=db.createObjectStore("records",{keyPath:"id"});
                db.createObjectStore("tmp");db.deleteObjectStore("tmp");
                store.createIndex("tmp","tmp");store.deleteIndex("tmp");
                store.createIndex("titles","info.title",{unique:true});
                store.add(value);
            };
            open.onerror=()=>report+=open.error.name;
            open.onsuccess=()=>{
                const db=open.result,t=db.transaction("records","readwrite"),s=t.objectStore("records");
                report+=":"+db.objectStoreNames.item(0)+":"+s.indexNames.contains("titles");
                s.index("titles").getAll("test").onsuccess=e=>report+=":"+e.target.result[0].info.title;
                s.get(bound).onsuccess=e=>report+=":"+e.target.result.info.title;
                const c=s.openCursor(bound);
                c.onsuccess=()=>{
                    const row=c.result;
                    if(row){
                        report+=":"+(row instanceof IDBCursorWithValue);
                        row.delete();row.continue();
                    }
                };
                t.oncomplete=()=>{
                    const check=db.transaction("records");
                    check.objectStore("records").count().onsuccess=e=>report+=":"+e.target.result;
                    check.oncomplete=()=>{
                        db.close();
                        indexedDB.deleteDatabase("private").onsuccess=e=>{
                            __rec.stop();report+=":"+e.oldVersion;
                        };
                    };
                };
            };
            true"#).unwrap();
        event_loop.run_until_idle();
        let c = event_loop.js_mut();
        assert_eq!(text(c, "__rec.leaks([value,key,slice,b,bound])"), "");
        assert_eq!(
            text(c, "report+'|'+fired"),
            "0-2:true:records:true:test:test:true:0:2|0"
        );
    })
}

#[test]
fn tree_cursors_stacks_and_aria_lists_use_captured_operations() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        let c = event_loop.js_mut();
        c.eval(
            r#"
            const d=document, p=d.querySelector("p"), li=d.querySelector("li"), u=li.parentNode;
            const copy=u.cloneNode(true), t=p.firstChild, frag=d.createDocumentFragment();
            const a=d.createElement("input"), b=d.createElement("label");
            b.id="label";frag.append(a,b);
            const detached=d.createElement("div");
            const walkerFactory=d.createTreeWalker;
            const iteratorFactory=d.createNodeIterator;
            function replaced(){throw Error("replaced method")}
            Document.prototype.createTreeWalker=replaced;
            Document.prototype.getElementById=replaced;
            DocumentFragment.prototype.getElementById=replaced;
            const apply=Reflect.apply;
            for(const k of ["firstChild","lastChild","previousSibling","nextSibling"])
                Object.defineProperty(Node.prototype,k,{get:replaced});
            true"#,
        )
        .unwrap();
        assert_eq!(text(c, PATCH), "ok");
        let result = text(
            c,
            r#"
            __rec.start();
            const walker=apply(walkerFactory,d,[u,1]), iter=apply(iteratorFactory,d,[u,1]);
            let ok=walker.firstChild()===li&&walker.parentNode()===u&&
                walker.lastChild()!==li&&walker.previousSibling()===li;
            ok=ok&&iter.nextNode()===u&&iter.nextNode()===li&&iter.previousNode()===li;
            ok=ok&&u.isEqualNode(copy)&&p.compareDocumentPosition(u)===4;
            p.ariaActiveDescendantElement=li;
            p.ariaLabelledBy="p";a.ariaLabelledBy="\tlabel  label\n";
            ok=ok&&p.ariaActiveDescendantElement===li&&p.ariaLabelledByElements[0]===p&&
                a.ariaLabelledByElements[1]===b;
            __rec.stop();
            detached.append(frag);
            __rec.start();
            ok=ok&&a.ariaLabelledByElements[0]===b;
            __rec.stop();
            String(ok)+":"+__rec.leaks([p,u,li,a,b,frag,detached,d,walker,iter,copy,t])
        "#,
        );
        assert_eq!(result, "true:");
    })
}

#[test]
fn range_edit_plans_and_boundary_snapshots_are_private() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        let c = event_loop.js_mut();
        c.eval(
            r#"
            const box=document.createElement("div");
            box.innerHTML="<b>one</b><i>two</i><span>three</span>";
            document.body.appendChild(box);
            const a=box.firstChild.firstChild,b=box.lastChild.firstChild;
            const app=Reflect.apply,create=document.createRange,read=document.getSelection;
            function replaced(){throw Error("page hook")}
            Node.prototype.cloneNode=replaced;
            CharacterData.prototype.deleteData=replaced;
            Document.prototype.getSelection=replaced;
            Document.prototype.createRange=replaced;
            Promise.prototype.then=replaced;
            true"#,
        )
        .unwrap();
        assert_eq!(text(c, PATCH), "ok");
        let report = text(
            c,
            r#"
            __rec.start();
            const r=app(create,document,[]),s=app(read,document,[]);
            r.setStart(a,1);r.setEnd(b,2);
            const copy=r.cloneRange(), clone=r.cloneContents();
            const same=copy.compareBoundaryPoints(0,r)===0&&copy.intersectsNode(a)&&!r.collapsed;
            const val=String(r);
            s.setBaseAndExtent(b,2,a,1);
            const backwards=s.focusNode===a&&s.anchorNode===b&&s.containsNode(a,true);
            const fragment=r.extractContents();
            __rec.stop();
            [same,val,backwards,clone.textContent,fragment.textContent,box.textContent,
             r.collapsed,copy.collapsed,s.rangeCount].join("|")+"|"+
                __rec.leaks([document,a,b,box,r,copy,s,clone,fragment])
        "#,
        );
        assert_eq!(
            report,
            "true|netwoth|true|netwoth|netwoth|oree|true|false|1|"
        );
    })
}

#[test]
fn stream_pipe_budget_follows_the_root_signal_and_recovers_on_settlement() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            const ac=new AbortController(), signal=ac.signal;
            const follower=new Request("/follow",{signal}).signal;
            const sources=[],pipes=[];
            const start=()=>{for(let i=0;i<16;i++){
                const source=new ReadableStream({start(c){sources.push(c)}});
                const pipe=source.pipeTo(new WritableStream(),{signal});
                pipes.push(pipe);
            }};
            true"#,
        )
        .unwrap();
        for _ in 0..16 {
            c.eval("start(); true").unwrap();
        }
        c.eval(
            r#"
            let result="";
            const source=new ReadableStream({start(c){c.close()}});
            const sink=new WritableStream();
            source.pipeTo(sink,{signal:follower}).catch(e=>result=e.name);
            true"#,
        )
        .unwrap();
        assert_eq!(
            text(c, "result+':'+source.locked+':'+sink.locked"),
            "QuotaExceededError:false:false"
        );
        c.eval(
            r#"
            sources[128].close();
            pipes[128].then(()=>source.pipeTo(sink,{signal:follower})).then(()=>result="ok");
            true"#,
        )
        .unwrap();
        assert_eq!(text(c, "result"), "ok");
        for i in (0..256).step_by(16) {
            c.eval(&format!(
                "for(let k={i};k<{};k++)if(k!==128)sources[k].close();true",
                i + 16
            ))
            .unwrap();
        }
        c.eval(
            r#"
            let received;
            const pending=new ReadableStream().pipeTo(new WritableStream(),{signal:follower});
            pending.catch(e=>received=e);ac.abort('parent');true"#,
        )
        .unwrap();
        assert_eq!(text(c, "String(received)"), "parent");
    });
}

#[test]
fn stream_promise_chains_do_not_use_page_then_or_species() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            let result="pending",traps=0;
            function unexpected(){traps++;throw Error("unexpected promise hook")}
            (async()=>{
                await 0;
                try{
                    Object.defineProperty(Promise,Symbol.species,{get:unexpected});
                    Promise.prototype.then=unexpected;
                    const messages=[];
                    const r=ReadableStream.from(["a","b"]);
                    const t=new TransformStream({transform(c,k){k.enqueue(c+"!")}});
                    await r.pipeThrough(t).pipeTo(new WritableStream({write(v){messages.push(v)}}));
                    result=messages.join("");
                }catch(e){result=e.name+" "+e.message}
            })();
            true"#,
        )
        .unwrap();
        assert_eq!(text(c, "result+'|'+traps"), "a!b!|0");
    })
}

#[test]
fn private_stream_jobs_do_not_escape_to_a_promise_constructor_getter() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(r#"
            let out="",hooks=0;
            Object.defineProperty(Promise.prototype,"constructor",{configurable:true,
                get(){hooks++;return Promise}});
            const r=new ReadableStream({start(c){c.enqueue("x");c.close()}});
            const transform=new TransformStream();
            const w=new WritableStream({write(v){out+=v},close(){out+="/"}});
            const done=r.pipeThrough(transform).pipeTo(w);
            const a=new AbortController();
            new Blob(["!"]).stream().pipeTo(new WritableStream({write(v){out+=v[0]}}),{signal:a.signal});
            true"#).unwrap();
        assert_eq!(
            text(
                c,
                "[out.includes('x'),out.includes('33'),out.includes('/'),hooks,Object.hasOwn(done,'constructor')].join()"
            ),
            "true,true,true,0,false"
        );
    });
}

#[test]
fn trusted_type_factories_check_receivers_and_never_use_replaceable_parents() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(r#"
            const t=trustedTypes;
            let hits=0, calls=0;
            const policy=t.createPolicy("default",{
                createHTML(v, a, n){"use strict";if(this===undefined&&a===policy)calls++;return v+n},
                createScript:s=>s,createScriptURL:s=>s
            });
            const rejects=fn=>{try{fn();return false}catch(e){return e instanceof TypeError}};
            for(const C of [TrustedHTML,TrustedScript,TrustedScriptURL]) {
                Object.setPrototypeOf(C,class {constructor(){hits++}});
            }
            const a=policy.createHTML("a",policy,1), b=policy.createScript("b"), d=policy.createScriptURL("c");
            true"#).unwrap();
        assert_eq!(
            text(
                c,
                r#"[hits,calls,a instanceof TrustedHTML,t.isHTML(a),!t.isScript(a),
                t.isScript(b),t.isScriptURL(d),String(a),JSON.stringify(b),String(d),
                t.defaultPolicy===policy,t.isScript(t.emptyScript),t.isHTML(t.emptyHTML),
                rejects(()=>TrustedScript.prototype.toString.call(a)),rejects(()=>t.isHTML.call({},a)),
                rejects(()=>policy.createHTML()),rejects(()=>t.createPolicy("default",{})),
                rejects(()=>new TrustedHTML()),rejects(()=>new TrustedTypePolicy()),
                !t.isHTML(Object.create(a))].join("|")"#
            ),
            r#"0|1|true|true|true|true|true|a1|"b"|c|true|true|true|true|true|true|true|true|true|true"#
        );
    });
}

#[test]
fn trusted_type_info_uses_supported_handlers_and_checks_limits_after_reentry() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(r#"
            const t=trustedTypes;
            const rejects=fn=>{try{fn();return false}catch(e){return e instanceof TypeError}};
            const tooLarge=fn=>{try{fn();return false}catch(e){return e instanceof RangeError}};
            let full="a"; for(let i=0;i<20;i++)full+=full;
            const nested=rejects(()=>t.createPolicy("default",{get createHTML(){
                t.createPolicy("default",{createHTML:s=>s,createScript:s=>full+"z"});
                return s=>"changed";
            }}));
            for(let i=0;i<62;i++)t.createPolicy(String(i));
            const last=rejects(()=>t.createPolicy("outer",{get createScript(){t.createPolicy("last")}}));
            true"#).unwrap();
        assert_eq!(
            text(
                c,
                r#"[nested,last,String(t.defaultPolicy.createHTML("kept")),
                rejects(()=>t.createPolicy("extra")),tooLarge(()=>t.defaultPolicy.createScript("s")),
                tooLarge(()=>t.defaultPolicy.createHTML(full+"a")),
                String(t.defaultPolicy.createHTML(full)).length,t.getAttributeType("button","ONCLICK"),t.getAttributeType("span","only")===null,
                t.getPropertyType("IFRAME","srcdoc"),t.getPropertyType("script","textContent"),
                t.getPropertyType("script","SRC")===null,t.getAttributeType("script","SRC"),
                t.getAttributeType("script","src","urn:other")===null,
                t.getAttributeType("script","href","http://www.w3.org/2000/svg","http://www.w3.org/1999/xlink")].join("|")"#
            ),
            "true|true|kept|true|true|true|1048576|TrustedScript|true|TrustedHTML|TrustedScript|true|TrustedScriptURL|true|TrustedScriptURL"
        );
    });
}

#[test]
fn reader_avoids_page_promise_hooks_and_abandoned_progress() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            let log="", hooks=0;
            const replaced=()=>{hooks++;throw 1};
            Promise.prototype.then=replaced;
            Object.defineProperty(Promise.prototype,"constructor",{get:replaced});
            Object.defineProperty(Promise,Symbol.species,{get:replaced});
            Blob.prototype.arrayBuffer=replaced;
            const b=new Blob(["hi"]),r=new FileReader();
            Object.setPrototypeOf(ProgressEvent,class {constructor(){replaced()}});
            r.onloadstart=function(e){
                log+="S"+e.total;
                if(e.total===3)r.abort();
            };
            r.onabort=()=>{log+="A"; r.readAsText(b)};
            r.onprogress=e=>{log+="P"+e.loaded};
            r.onload=e=>{log+="L"+r.result+(e instanceof ProgressEvent)};
            r.onloadend=e=>{log+="E"+e.total};
            r.readAsDataURL(new Blob(["abc"]));
            true"#,
        )
        .unwrap();
        assert_eq!(
            text(c, "[log,hooks,r.readyState,r.error===null].join()"),
            "S3AS2P2LhitrueE2,0,2,true"
        );
    });
}

#[test]
fn reader_stops_after_progress_or_load_starts_another_read() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            const r=new FileReader(),b=new File(["!"],"a",{type:"text/plain"});
            let log="";
            r.onprogress=()=>{log+="P";r.onprogress=null;r.abort()};
            r.onabort=()=>{log+="A";r.readAsDataURL(b)};
            r.onload=()=>{log+="L"+r.result;r.onload=null;r.readAsArrayBuffer(b)};
            r.onloadend=()=>{log+="E"+new Uint8Array(r.result)[0]};
            r.readAsText(b);
            try{r.readAsText(b)}catch(e){log+=e.name+"/"}
            true"#,
        )
        .unwrap();
        assert_eq!(
            text(c, "log"),
            "InvalidStateError/PALdata:text/plain;base64,IQ==E33"
        );
    });
}

#[test]
fn only_a_progress_event_installs_the_reader_for_xhr() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        let probe = r#"["FileReader","ProgressEvent","XMLHttpRequest"].map(
            k=>typeof Object.getOwnPropertyDescriptor(globalThis,k).get
        ).join()"#;
        assert_eq!(text(c, probe), "function,function,function");
        c.eval("const x=new XMLHttpRequest();x.open('GET','https://a.test/x');true")
            .unwrap();
        assert_eq!(text(c, probe), "function,function,undefined");
        c.eval("x.onloadstart=()=>x.abort();x.send();true").unwrap();
        assert_eq!(text(c, probe), "undefined,undefined,undefined");
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval("new FileReader();true").unwrap();
        assert_eq!(text(c, probe), "undefined,undefined,function");
    });
}

#[test]
fn xpath_uses_original_navigation_and_attribute_slots() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(r#"
            const d=document,p=d.getElementById('p');
            p.setAttribute('lang','en-US');
            let calls=0;
            function trap(){calls++;throw Error("page hook")}
            function getter(o,k){Object.defineProperty(o,k,{configurable:true,get:trap})}
            for(const [o,keys] of [[Node.prototype,['nodeType','firstChild','previousSibling','nextSibling',
                    'ownerDocument','parentNode','textContent','nodeName']],
                    [Element.prototype,['attributes','localName']]]) {
                for(const k of keys)if(Object.getOwnPropertyDescriptor(o,k)?.configurable)getter(o,k);
            }
            for(const name of ["contains","getRootNode","compareDocumentPosition"])Node.prototype[name]=trap;
            for(const name of ["getAttribute","getAttributeNames","lookupNamespaceURI"])Element.prototype[name]=trap;
            Document.prototype.getElementById=trap;
            getter(Object.prototype,"ownerElement");
            const q=(s,n=d,t=0)=>d.evaluate(s,n,null,t);
            const id=q("//p/@id",d,9).singleNodeValue;
            getter(id,"name");getter(id,"localName");getter(id,"value");
            getter(id,"nodeType");getter(id,"ownerElement");
            true"#).unwrap();
        assert_eq!(
            text(
                c,
                r#"[q("count(//p[@id='p'])").numberValue,q("string(id('p'))").stringValue,
                q("name(.)",id).stringValue,q("string(.)",id).stringValue,
                q("name(..)",id).stringValue,q("lang('en')",id).booleanValue,
                q("name(following::*[1])",id).stringValue,
                q("name(//li[1]/preceding::p[1])").stringValue,
                q("count(//li[1]/preceding::ul)").numberValue,
                q("name(//li[1]/../preceding-sibling::*[1])").stringValue,
                q("string(//li[1]/following-sibling::li[1])").stringValue,
                q("//p/@id | //p/@title",p,7).snapshotItem(0)===id,calls].join("|")"#
            ),
            "1|x|id|p|p|true|ul|p|0|p|2|true|0"
        );
    });
}

#[test]
fn named_node_map_and_xpath_share_private_wrappers_on_first_use() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(r#"
            const d=document;
            const xml=new DOMParser().parseFromString('<r xmlns:f="urn:t"><p f:k="v"/></r>',"application/xml");
            const x=xml.documentElement.firstChild;
            const check=k=>typeof Object.getOwnPropertyDescriptor(globalThis,k).get;
            const before=check('Attr');
            const count=xml.evaluate("count(//p)",xml).numberValue;
            const after=check("NamedNodeMap");
            const a=xml.evaluate("//p/@f:k",xml,()=>"urn:t",9).singleNodeValue;
            true"#).unwrap();
        assert_eq!(
            text(
                c,
                r#"[before,count,after,check("Attr"),x.attributes instanceof NamedNodeMap,
                a instanceof Attr,a===x.attributes.item(0),a.ownerDocument===xml,
                a.nodeName,a.prefix,a.localName,a.nodeValue].join("|")"#
            ),
            "function|1|function|undefined|true|true|true|true|f:k|f|k|v"
        );
    });
}

#[test]
fn media_selection_and_text_tracks_use_original_getters_and_event_targets() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(r#"
            let calls=0;
            function trap(){calls++;throw Error("unexpected hook")}
            const v=document.createElement("video"),el=document.createElement("track");
            const source=document.createElement("source");
            source.src="https://b.test/a";v.append(source,el);
            el.textContent="WEBVTT\n\n1\n00:01.000 --> 00:03.000\nseen\n";
            el.kind="captions";
            for(const [o,keys] of [[v,["firstElementChild","ownerDocument"]],[source,["localName","nextElementSibling"]],
                [el,["localName","textContent","kind","label","srclang","id"]]]){
                for(const k of keys)Object.defineProperty(o,k,{get:trap});
            }
            Array.prototype.includes=URL.prototype.toString=trap;
            for(const C of [TextTrack,TextTrackList,VTTCue])Object.setPrototypeOf(C,trap);
            for(const [C,k] of [[VTTCue,"text"],[TextTrack,"kind"],[TextTrackList,"0"]]){
                const desc=Object.getOwnPropertyDescriptor(C.prototype,k);
                Object.defineProperty(C.prototype,k,{...desc,set:trap});
            }
            const list=v.textTracks,track=el.track,first=track.cues[0];
            true"#).unwrap();
        assert_eq!(
            text(
                c,
                r#"[v.currentSrc,v.preload,list[0]===track,track.kind,first instanceof VTTCue,
            first.text,first.track===track,calls].join("|")"#
            ),
            "https://b.test/a|metadata|true|captions|true|seen|true|0"
        );
    });
}

#[test]
fn typed_computation_and_maps_keep_internal_values_off_mutable_builtins() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(r#"
            let calls=0;
            const p=document.getElementById("p");
            function trap(){calls++;throw Error("unexpected hook")}
            Array.prototype.map=Array.prototype.reduce=Array.prototype.push=Array.prototype.unshift=trap;
            Array.prototype[Symbol.iterator]=WeakMap.prototype.get=WeakMap.prototype.set=trap;
            String.prototype.trim=String.prototype.toLowerCase=RegExp.prototype.exec=trap;
            Object.defineProperty(p,"style",{get:trap});
            Object.defineProperty(Array.prototype,"0",{set:trap,configurable:true});
            globalThis.getComputedStyle=CSSStyleDeclaration.prototype.getPropertyValue=trap;
            const unit=CSS.px(5);
            Object.setPrototypeOf(CSSMathSum,trap);
            Object.setPrototypeOf(CSSUnitValue,trap);
            Object.setPrototypeOf(CSSUnparsedValue,trap);
            Object.setPrototypeOf(CSSTransformValue,trap);
            const total=unit.add(CSS.in(1)).sub(CSS.px(1)).toSum("px");
            const map=p.attributeStyleMap;
            map.set("--raw","a,b");map.set("font-family","serif");map.append("font-family","monospace");
            const t=CSSStyleValue.parse("transform","translate(5px, 1px) scale(2)");
            const computed=p.computedStyleMap();
            true"#).unwrap();
        assert_eq!(
            text(
                c,
                r#"[total.values[0].value,String(map.get("--raw")),map.getAll("font-family").length,
             t.length,computed===p.computedStyleMap(),calls].join("|")"#
            ),
            "100|a,b|2|2|true|0"
        );
    });
}

#[test]
fn font_views_use_only_their_own_bytes_and_apply_the_shared_budget() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        let c = event_loop.js_mut();
        let registry = lode_js::dom::fonts::Registry::new(4, 4, 6);
        c.set_font_registry(registry.clone());
        assert_eq!(
            text(
                c,
                r#"(() => {
            const bytes = new Uint8Array([99,1,2,3,4,5,6,99]);
            const view = bytes.subarray(1,5), tail = new DataView(bytes.buffer,5,2);
            const fail=()=>{throw new Error("replaced view property")};
            for(const x of [view,tail]){
                for(const k of ["buffer","byteLength","byteOffset"])
                    Object.defineProperty(x,k,{get:fail});
            }
            ArrayBuffer.prototype.slice=fail;
            ArrayBuffer.isView=fail;
            const a=new FontFace("One",view);
            const rejected=[];
            try{new FontFace("Large",bytes)}catch(e){rejected.push(e.name)}
            const b=new FontFace("Two",tail);
            try{new FontFace("Extra",new Uint8Array([1]))}catch(e){rejected.push(e.name)}
            bytes.fill(0);
            return [a.status,b.status,...rejected].join();
        })()"#
            ),
            "loading,loading,QuotaExceededError,QuotaExceededError"
        );
        let set = registry.0.borrow();
        assert_eq!(set.faces.len(), 2);
        assert_eq!(set.faces[0].bytes.as_deref(), Some([1, 2, 3, 4].as_slice()));
        assert_eq!(set.faces[1].bytes.as_deref(), Some([5, 6].as_slice()));
    });
}

#[test]
fn first_font_and_idle_use_avoids_replaced_queues_promises_and_iterators() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        let c = event_loop.js_mut();
        assert_eq!(
            text(
                c,
                r#"(() => {
            let count=0;
            const fail=()=>{count++;throw Error("replaced")};
            Promise.prototype.catch=Promise.prototype.then=Promise.all=fail;
            Map.prototype.forEach=Map.prototype.delete=fail;
            const it=Object.getPrototypeOf(new Set().values());
            it.next=Set.prototype.values=Set.prototype.add=Set.prototype.has=fail;
            Array.prototype[Symbol.iterator]=RegExp.prototype.exec=fail;
            String.prototype.split=String.prototype.trim=fail;
            const id=requestIdleCallback(fail);
            cancelIdleCallback(id);
            const f=new FontFace("'Title'", "url(a)", {weight:"400 700"});
            const list=document.fonts.add(f);
            const match=list.check("500 15px Title");
            const pending=list.load("500 15px Title");
            const invalid=fn=>{try{fn()}catch(e){return e.name}};
            const brand=invalid(()=>FontFaceSet.prototype.clear.call({}));
            const deadline=invalid(()=>IdleDeadline.prototype.timeRemaining.call({}));
            return [count,list.size,f.family,f.status,match,pending instanceof Promise,brand,deadline].join();
        })()"#
            ),
            "0,1,Title,loading,false,true,TypeError,TypeError"
        );
        assert!(!c.pending_idle());
    });
}

#[test]
fn geometry_results_do_not_run_a_replaced_parent_or_reveal_intermediate_arrays() {
    on_big_stack(|| {
        let (mut event_loop, _) = context();
        assert_eq!(
            text(
                event_loop.js_mut(),
                r#"(() => {
            const m=new DOMMatrix().translate(2,3);
            const c=document.querySelector("canvas").getContext("2d");
            const list=new CSSTransformValue([new CSSMatrixComponent(m)]);
            const fail=()=>{throw new Error("replaced operation")};
            Object.setPrototypeOf(DOMPoint,fail);
            Object.setPrototypeOf(DOMMatrix,fail);
            DOMPoint.fromPoint=DOMMatrix.fromMatrix=DOMMatrix.prototype.multiply=fail;
            WeakMap.prototype.set=WeakMap.prototype.get=fail;
            Array.prototype[Symbol.iterator]=fail;
            DOMMatrixReadOnly.prototype.translate.call(m,2);
            const p=m.transformPoint({x:1,y:2});
            const q=DOMQuad.fromRect({x:-2,width:4});
            return [p.x,p.y,q.getBounds().left,m.inverse().e,c.getTransform().a,list.toMatrix().f].join();
        })()"#
            ),
            "3,5,-2,-2,1,3"
        );
    });
}

#[test]
fn navigation_preserves_the_initial_entry_on_a_first_history_write() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        let probe = r#"["Navigation","NavigationHistoryEntry","NavigateEvent","navigation"].map(
            k=>typeof Object.getOwnPropertyDescriptor(globalThis,k)?.get
        ).join()"#;
        assert_eq!(text(c, probe), "function,function,function,function");
        c.eval("delete window.Navigation;history.pushState({n:4},'','?two');true")
            .unwrap();
        // `navigation` is a [Replaceable] accessor of the window, installed or not.
        assert_eq!(text(c, probe), "undefined,undefined,undefined,function");
        assert_eq!(
            text(
                c,
                r#"[typeof window.Navigation,navigation.entries().length,navigation.entries()[0].url,
            navigation.currentEntry.index,navigation.currentEntry.getState().n].join()"#
            ),
            "undefined,2,https://x.test/,1,4"
        );
    });
}

#[test]
fn navigation_delivery_keeps_private_jobs_off_page_promise_hooks() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            let log="",hits=0;
            const trap=()=>{hits++;throw Error("unexpected hook")};
            Promise.prototype.then=trap;
            Object.defineProperty(Promise.prototype,"constructor",{get:trap});
            Object.defineProperty(Promise,Symbol.species,{get:trap});
            Array.prototype[Symbol.iterator]=WeakMap.prototype.get=WeakMap.prototype.set=trap;
            window.EventTarget=window.Event=window.AbortController=window.Promise=trap;
            const n=navigation;
            // This bare JS context has no layout host. The View test
            // exercises the automatic focus and scroll steps.
            n.onnavigate=e=>e.intercept({scroll:"manual",handler(){log+="h"}});
            n.onnavigatesuccess=()=>log+="s";
            n.onnavigateerror=()=>log+="e";
            n.navigate("/next");true
        "#,
        )
        .unwrap();
        assert_eq!(text(c, "log+hits"), "hs0");
    });
}

#[test]
fn trusted_type_omitted_options_supply_no_inherited_policy_functions() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            const t=trustedTypes;
            const rejects=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
            let reads=0;
            Object.defineProperty(Object.prototype,"createHTML",{
                configurable:true,get(){reads++;return text=>"inherited "+text}
            });
            const none=t.createPolicy("no options");
            const explicit=t.createPolicy("explicit",undefined);
            const supplied=t.createPolicy("supplied",Object.create({createHTML:v=>"given "+v}));
            delete Object.prototype.createHTML;
            true
        "#,
        )
        .unwrap();
        assert_eq!(
            text(
                c,
                r#"[reads,rejects(()=>none.createHTML("a")),rejects(()=>explicit.createHTML("b")),
            String(supplied.createHTML("c"))].join("|")"#
            ),
            "0|true|true|given c"
        );
    });
}

#[test]
fn trusted_type_interface_tags_and_url_output_use_captured_intrinsics() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            const toString=Function.call.bind(Object.prototype.toString);
            const trap=()=>{throw Error("replaced intrinsic")};
            String.prototype.toWellFormed=trap;
            globalThis.Symbol=trap;
            const tt=trustedTypes;
            const p=tt.createPolicy("test",{
                createHTML:s=>s, createScript:s=>s, createScriptURL:s=>s
            });
            const url=p.createScriptURL("a\ud800b");
            const html=p.createHTML("a\ud800b");
            const script=p.createScript("s");
            true
        "#,
        )
        .unwrap();
        assert_eq!(
            text(
                c,
                r#"[toString(tt),toString(p),toString(html),toString(script),toString(url),
             String(url)==="a\ufffdb",url.toJSON()==="a\ufffdb",
             String(html)==="a\ud800b",tt.isScriptURL(url),
             !tt.isScriptURL(Object.create(Object.getPrototypeOf(url)))].join("|")"#
            ),
            "[object TrustedTypePolicyFactory]|[object TrustedTypePolicy]|[object TrustedHTML]|[object TrustedScript]|[object TrustedScriptURL]|true|true|true|true|true"
        );
    });
}

#[test]
fn reader_text_prefers_a_byte_order_mark_then_label_then_blob_charset() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            const log=[];
            function read(data, type, label){
                const file=new Blob([new Uint8Array(data)],{type});
                const r=new FileReader();
                r.onload=()=>log.push(r.result);
                r.onerror=()=>log.push(r.error.name);
                r.readAsText(file,label);
            }
            const mime='text/plain;note="x;charset=ascii"; charset="windows-1252"';
            read([0x80],mime);
            read([0x80],mime,"not-a-label");
            read([0xc3,0xa5],mime,"utf-8");
            read([0xef,0xbb,0xbf,0xc3,0xa5],mime,"windows-1252");
            read([0xff,0xfe,0x61,0],mime,"utf-8");
            read([0xfe,0xff,0,0x62],"","utf-16le");
            read([0xc3,0xa5],"text/plain; charset=missing");
            read([0x80],"not-a-type; charset=windows-1252");
            true
        "#,
        )
        .unwrap();
        assert_eq!(text(c, "log.join('|')"), "€|€|å|å|a|b|å|�");
    });
}

#[test]
fn reader_binary_strings_preserve_all_byte_values_and_ignore_page_decoders() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            const b=new Blob([Uint8Array.from({length:256},(_,i)=>i)]);
            const a=new FileReader(),r=new FileReader(),log=[];
            const trap=()=>{throw Error("page hook")};
            Blob.prototype.arrayBuffer=Blob.prototype.bytes=TextDecoder.prototype.decode=trap;
            globalThis.atob=globalThis.TextDecoder=String.fromCharCode=trap;
            a.onprogress=e=>log.push(e.loaded);
            a.onload=()=>{
                let ok=a.result.length===256;
                for(let i=0;i<256;i++)ok=ok&&a.result.charCodeAt(i)===i;
                log.push(ok,a.readyState);
            };
            a.onloadend=e=>log.push(e.total);
            r.onload=()=>log.push(r.result);
            a.readAsBinaryString(b);
            r.readAsText(new Blob(["ok"]));
            true
        "#,
        )
        .unwrap();
        assert_eq!(text(c, "log.join(',')"), "256,true,2,256,ok");
    });
}

#[test]
fn reader_text_converts_a_label_only_after_reader_and_file_validation() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        assert_eq!(
            text(
                c,
                r#"
            const f=new Blob(["a"]),r=new FileReader(),log=[];
            const label={toString(){log.push("wrong order");return "utf-8"}};
            for(const test of [()=>r.readAsText.call({},f,label),()=>r.readAsText({},label),
                    ()=>r.readAsText(f,Symbol("bad"))]){
                try{test()}catch(e){log.push(e.name)}
            }
            [log.join("/"),r.readyState,FileReader.prototype.readAsText.length].join()
        "#
            ),
            "TypeError/TypeError/TypeError,0,1"
        );
    });
}

#[test]
fn reader_type_hints_are_bounded_and_decoder_input_includes_the_first_text_character() {
    on_big_stack(|| {
        let (mut l, _) = context();
        let c = l.js_mut();
        c.eval(
            r#"
            const log=[],head="text/plain;charset=windows-1252;padding=";
            for(const size of [65536,65537]){
                const r=new FileReader(),type=head+"a".repeat(size-head.length);
                r.onload=()=>log.push(r.result);
                r.readAsText(new Blob([new Uint8Array([128])],{type}));
            }
            const r=new FileReader();
            r.onload=()=>log.push(r.result.length,r.result.charCodeAt(0),r.result.charCodeAt(1));
            r.readAsText(new Blob([new Uint8Array([239,187,191,239,187,191,65])]));
            true
        "#,
        )
        .unwrap();
        assert_eq!(text(c, "log.join('|')"), "€|�|2|65279|65");
    });
}

/// Requires Trusted Types for `'script'` and allows the policy names `default` and `q`.
struct RequireTrustedTypes;

impl lode_js::dom::TrustedTypesPolicy for RequireTrustedTypes {
    fn sink_violations(&self) -> Vec<lode_js::dom::TrustedTypesReport> {
        vec![lode_js::dom::TrustedTypesReport::default()]
    }
    fn creation_violations(&self, name: &str, _: bool) -> Vec<lode_js::dom::TrustedTypesReport> {
        if name == "default" || name == "q" {
            vec![]
        } else {
            vec![lode_js::dom::TrustedTypesReport::default()]
        }
    }
}

/// The native sink checks reach the brands and the default policy through the binding's frozen
/// record: under enforcement, with the built-ins replaced before the first use, no internal
/// object reaches a page function and the results are those of an unpatched context.
#[test]
fn trusted_type_sink_checks_and_the_default_policy_use_captured_intrinsics() {
    const RUN: &str = r#"(() => {
        let out = "";
        const keep = v => { mine[mine.length] = v; mine.length++; return v; };
        const run = (name, f) => {
            let r;
            try { r = f(); } catch (e) { r = "threw " + e.name; }
            out += name + ": " + r + "\n";
        };
        keep(trustedTypes);
        const p = keep(trustedTypes.createPolicy("default", { createHTML: (s, t, k) => s + "|" + t + "|" + k,
            createScript: s => s, createScriptURL: s => s.length > 3 ? s : null }));
        const q = keep(trustedTypes.createPolicy("q", { createHTML: s => s, createScript: s => s }));
        run("other name", () => trustedTypes.createPolicy("r", {}));
        const d = keep(document.createElement("div")), s = keep(document.createElement("script"));
        run("html string", () => { d.innerHTML = "a"; return d.innerHTML; });
        run("html trusted", () => { d.innerHTML = keep(q.createHTML("<b>b</b>")); return d.innerHTML; });
        run("adjacent", () => { d.insertAdjacentHTML("beforeend", "c"); return d.innerHTML; });
        run("parser", () => keep(new DOMParser().parseFromString("<i>e</i>", "text/html")).body.innerHTML);
        run("script text", () => { s.text = keep(q.createScript("var f")); return s.text; });
        run("script text string", () => { s.textContent = "var g"; return s.text; });
        run("script url refused", () => { s.src = "a"; return s.src; });
        run("script url", () => { s.src = "https://x.test/h.js"; return s.src; });
        run("eval", () => eval("1 + 1"));
        run("function", () => Function(keep(q.createScript("return 3")))());
        return out;
    })()"#;
    on_big_stack(|| {
        let (mut clean, _) = context();
        clean
            .js_mut()
            .set_trusted_types(Some(Rc::new(RequireTrustedTypes)));
        clean
            .js_mut()
            .eval("globalThis.mine = { __proto__: null, length: 0 }")
            .unwrap();
        let want = text(clean.js_mut(), RUN);
        assert_eq!(
            want,
            "other name: threw TypeError\nhtml string: a|TrustedHTML|Element innerHTML\n\
             html trusted: <b>b</b>\nadjacent: <b>b</b>c|TrustedHTML|Element insertAdjacentHTML\n\
             parser: <i>e</i>|TrustedHTML|DOMParser parseFromString\nscript text: var f\n\
             script text string: var g\nscript url refused: threw TypeError\n\
             script url: https://x.test/h.js\neval: 2\nfunction: 3\n"
        );
        let (mut page, _) = context();
        page.js_mut()
            .set_trusted_types(Some(Rc::new(RequireTrustedTypes)));
        page.js_mut()
            .eval("globalThis.mine = { __proto__: null, length: 0 }")
            .unwrap();
        assert_eq!(text(page.js_mut(), PATCH), "ok");
        page.js_mut().eval("__rec.start()").unwrap();
        let got = text(page.js_mut(), RUN);
        page.js_mut().eval("__rec.stop()").unwrap();
        let leaks = text(page.js_mut(), &format!("__rec.leaks({PUBLIC})"));
        assert_eq!(leaks, "", "internal objects reached page functions");
        assert_eq!(got, want);
    });
}

#[test]
fn feature_maps_never_pass_a_private_list_to_patched_builtins() {
    on_big_stack(|| {
        let (mut el, _) = context();
        let c = el.js_mut();
        let result = text(
            c,
            r###"(()=>{
            const s=new CSSStyleSheet();
            s.replaceSync("@font-feature-values A{@styleset{a:1 2}}");
            const m=s.cssRules[0].styleset;
            const trap=()=>{throw new Error("private operation reached a hook")};
            WeakMap.prototype.get=WeakMap.prototype.set=Map.prototype.get=Map.prototype.set=trap;
            Array.prototype[Symbol.iterator]=Array.prototype.push=Array.prototype.map=trap;
            Object.defineProperty(Array.prototype,"0",{get:trap,set:trap,configurable:true});
            const copy=m.get("a");
            m.set("b",3);
            let sum=0;
            m.forEach(values=>{sum+=values[0]});
            return copy[1]+":"+sum+":"+m.size;
        })()"###,
        );
        assert_eq!(result, "2:4:2");
    });
}
