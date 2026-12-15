//! Shims never hand an internal object (a proxy target, a state record, an internal array or map)
//! to a built-in that page code can replace after the shims were installed: a page that replaces
//! `Array.prototype` methods, its iterator, `Function.prototype.bind`/`call`/`apply`, the
//! `Reflect` and `Object` statics, `Map` and `WeakMap` methods, or puts accessors on
//! `Object.prototype` and `Array.prototype`, sees only objects it could reach anyway, and the
//! bindings keep working and keep their checks.

use std::{cell::RefCell, rc::Rc};

use lode_dom::Document;
use lode_js::{JsContext, Limits, Value};

fn on_big_stack<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn context() -> (JsContext, Rc<RefCell<Document>>) {
    let d = lode_html::parse_document(
        "<!doctype html><style>p { color: red } @media screen { b { color: blue } }</style>\
         <body><p id=p class='a b' data-x=1 title=t>x</p><ul><li>1<li>2</ul>\
         <canvas width=4 height=3></canvas>",
    )
    .document;
    let doc = Rc::new(RefCell::new(d));
    let mut c = JsContext::new(Limits::default());
    c.attach_document(doc.clone()).unwrap();
    (c, doc)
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
        "entries", "find", "reduce"]);
    wrap(Array.prototype, Symbol.iterator, "Array.prototype[Symbol.iterator]");
    wrap(Array, "from", "Array.from");
    each(Function.prototype, "Function.prototype.", ["bind", "call", "apply"]);
    each(Reflect, "Reflect.", ["get", "set", "apply", "has", "ownKeys", "defineProperty", "deleteProperty",
        "getOwnPropertyDescriptor", "getPrototypeOf", "setPrototypeOf", "construct"]);
    each(Object, "Object.", ["freeze", "keys", "defineProperty", "getOwnPropertyDescriptor", "create",
        "getPrototypeOf", "setPrototypeOf", "assign", "entries", "hasOwn"]);
    each(Map.prototype, "Map.prototype.", ["get", "set", "has", "delete"]);
    each(WeakMap.prototype, "WeakMap.prototype.", ["get", "set", "has", "delete"]);
    each(Set.prototype, "Set.prototype.", ["add", "has", "delete"]);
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
        "list", "read", "write", "parent", "head", "body", "depth", "descriptors", "mediaText", "node",
        "target", "proxy", "state", "data"];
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
        s.replaceSync("p { color: green } @font-face { font-family: x; src: url(a) } @media print { q { color: red } }");
        const r = keep(s.cssRules), font = keep(r[1]), media = keep(r[2]);
        keep(r[0]); keep(media.cssRules); keep(media.cssRules[0]);
        let a = J(r.length, keep(font.style).getPropertyValue("font-family"), keep(media.media).mediaText,
            keep(s.media).mediaText, keep(r[0].style).color);
        media.media.mediaText = "screen";
        s.media.mediaText = "all";
        s.disabled = true; s.disabled = false;
        a = J(a, s.insertRule("b { color: red }", 1), r.length, media.cssText);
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
        text(&mut clean, FIRST_USE);
        text(&mut page, FIRST_USE);
    }
    let want = text(&mut clean, EXERCISE);
    assert_eq!(text(&mut page, PATCH), "ok");
    page.eval("__rec.start()").unwrap();
    let got = text(&mut page, EXERCISE);
    page.eval("__rec.stop()").unwrap();
    let leaks = text(&mut page, &format!("__rec.leaks({PUBLIC})"));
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
            &mut c,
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
            &mut c,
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
                Object.defineProperty(Object.prototype, Symbol.toStringTag, { configurable: true,
                    get() { receivers.push(this); return "Tag"; } });
                r.push(list.probe, nodes.probe, String(list), Object.prototype.toString.call(nodes));
                delete Object.prototype[Symbol.toStringTag];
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
            &mut c,
            r#"(() => {
                Array.prototype.includes = () => true;
                Array.prototype.some = () => true; Array.prototype.every = () => true;
                String.prototype.endsWith = () => false; RegExp.prototype.test = () => true;
                RegExp.prototype.exec = () => [];
                const ctx = document.querySelector("canvas").getContext("2d");
                ctx.lineCap = "bogus"; ctx.textAlign = "nowhere"; ctx.globalCompositeOperation = "xor";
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
            &mut c,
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
