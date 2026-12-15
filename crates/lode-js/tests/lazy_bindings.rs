//! Lazily installed bindings (`lode_js::dom::lazy`): the same surface as an eager install, no page
//! code during the install, and the install under limits and a CSP without `unsafe-eval`.

use std::{cell::RefCell, rc::Rc, time::Duration};

use lode_js::{JsContext, JsError, Limits, Value};

fn on_big_stack<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn context(eager: bool, limits: Limits) -> JsContext {
    lode_js::dom::lazy::set_eager_bindings(eager);
    let d = lode_html::parse_document(
        "<!doctype html><style>p { color: red }</style><body><canvas width=4 height=3></canvas>",
    )
    .document;
    let mut c = JsContext::new(limits);
    c.attach_document(Rc::new(RefCell::new(d))).unwrap();
    lode_js::dom::lazy::set_eager_bindings(false);
    c
}

fn text(c: &mut JsContext, src: &str) -> String {
    match c.eval(src) {
        Ok(Value::String(s)) => s,
        other => panic!("{src}: {other:?}"),
    }
}

/// Own property names, in order, of the global object and of the prototype of every global
/// constructor reachable through a data property, without reading any accessor.
const NAMES: &str = r#"(() => {
    const lazy = ["CanvasRenderingContext2D", "ImageData", "CanvasGradient", "Path2D", "CanvasPattern",
        "ImageBitmap", "CSSGroupingRule", "CSSSupportsRule", "CSSLayerBlockRule", "CSSLayerStatementRule", "CSSContainerRule", "CSSPageRule", "OffscreenCanvas", "OffscreenCanvasRenderingContext2D", "CSSRule", "CSSRuleList",
        "StyleSheetList", "CSSStyleSheet", "CSSStyleRule", "CSSMediaRule", "CSSImportRule",
        "CSSFontFaceRule", "CSSKeyframesRule", "MediaList"];
    const flags = o => k => k + (Object.getOwnPropertyDescriptor(o, k).enumerable ? "+" : "-");
    const out = [], g = Object.getOwnPropertyNames(globalThis);
    out.push("global:" + g.map(flags(globalThis)).join(","));
    for (const n of g) {
        const d = Object.getOwnPropertyDescriptor(globalThis, n);
        // The classes of lazy bindings exist only once installed.
        if (!("value" in d) || typeof d.value !== "function" || lazy.includes(n)) continue;
        const p = Object.getOwnPropertyDescriptor(d.value, "prototype");
        if (p && p.value && typeof p.value === "object")
            out.push(n + ":" + Object.getOwnPropertyNames(p.value).map(flags(p.value)).join(","));
    }
    return out.join("\n");
})()"#;

/// `NAMES` plus each property's kind and attributes and the type and name of a data value.
const SHAPES: &str = r#"(() => {
    const shape = (o, k) => {
        const d = Object.getOwnPropertyDescriptor(o, k);
        const v = "value" in d ? typeof d.value + (typeof d.value === "function" ? d.value.name : "") +
            "w" + d.writable : "get" + typeof d.get + "set" + typeof d.set;
        return k + "=" + v + "e" + d.enumerable + "c" + d.configurable;
    };
    const out = [], g = Object.getOwnPropertyNames(globalThis);
    out.push("global:" + g.map(k => shape(globalThis, k)).join(","));
    for (const n of g) {
        const d = Object.getOwnPropertyDescriptor(globalThis, n);
        if (!("value" in d) || typeof d.value !== "function") continue;
        const p = Object.getOwnPropertyDescriptor(d.value, "prototype");
        if (p && p.value && typeof p.value === "object")
            out.push(n + ":" + Object.getOwnPropertyNames(p.value).map(k => shape(p.value, k)).join(","));
    }
    return out.join("\n");
})()"#;

/// Uses every lazy binding once, so that all of them are installed.
const TOUCH: &str = "typeof ImageData + typeof CSSRule";

#[test]
fn a_lazy_install_gives_the_surface_of_an_eager_install() {
    on_big_stack(|| {
        let mut eager = context(true, Limits::default());
        let mut lazy = context(false, Limits::default());
        // Before the first use: the same names in the same order.
        assert_eq!(text(&mut lazy, NAMES), text(&mut eager, NAMES));
        // The placeholders are accessors until then.
        assert_eq!(
            text(
                &mut lazy,
                "typeof Object.getOwnPropertyDescriptor(globalThis, 'ImageData').get"
            ),
            "function"
        );
        assert_eq!(
            text(&mut lazy, "String('ImageData' in window)"),
            "true",
            "`in` does not install"
        );
        assert_eq!(
            text(
                &mut lazy,
                "typeof Object.getOwnPropertyDescriptor(globalThis, 'ImageData').get"
            ),
            "function"
        );
        lazy.eval(TOUCH).unwrap();
        eager.eval(TOUCH).unwrap();
        assert_eq!(text(&mut lazy, SHAPES), text(&mut eager, SHAPES));
    });
}

#[test]
fn every_lazy_property_installs_and_forwards_on_get_and_set() {
    on_big_stack(|| {
        let cases = [
            "typeof ImageData + typeof CanvasGradient",
            "String(new ImageData(2, 1).data.length)",
            "String(document.querySelector('canvas').width)",
            "document.querySelector('canvas').height = 7; String(document.querySelector('canvas').getAttribute('height'))",
            "typeof document.querySelector('canvas').getContext('2d').fillRect",
            "typeof HTMLCanvasElement.prototype.toDataURL",
            "String(typeof CanvasRenderingContext2D === 'function' && document.querySelector('canvas').getContext('2d') instanceof CanvasRenderingContext2D)",
            "window.ImageData = 5; String(ImageData) + Object.getOwnPropertyDescriptor(window, 'ImageData').writable",
            "HTMLCanvasElement.prototype.getContext = 1; String(document.querySelector('canvas').getContext)",
            "const c = document.querySelector('canvas'); c.getContext = 2; String(c.getContext) + Object.hasOwn(c, 'getContext') + typeof HTMLCanvasElement.prototype.getContext",
            "delete window.ImageData; typeof CanvasGradient + ('ImageData' in window)",
            "function ImageData() { return 1 } typeof CanvasGradient + String(ImageData())",
            "var ImageData; typeof ImageData",
            "String(document.styleSheets.length) + document.styleSheets[0].cssRules[0].selectorText",
            "typeof CSSStyleSheet + new CSSStyleSheet().cssRules.length",
            "document.adoptedStyleSheets = [new CSSStyleSheet()]; String(document.adoptedStyleSheets.length)",
            "String(CSSRule.MEDIA_RULE) + typeof MediaList",
            "const s = document.createElement('style'); s.textContent = 'a{}b{}'; document.body.append(s); String(s.sheet.cssRules.length) + s.disabled",
            "String(document.querySelector('style').sheet instanceof CSSStyleSheet)",
            "delete Document.prototype.styleSheets; typeof CSSRule + typeof document.styleSheets",
            "const g = Object.getOwnPropertyDescriptor(globalThis, 'ImageData').get; typeof g.call(globalThis) + typeof g.call(globalThis)",
        ];
        for src in cases {
            let mut eager = context(true, Limits::default());
            let mut lazy = context(false, Limits::default());
            let want = eager.eval(src);
            // Reading the placeholder's getter only works in the lazy context.
            if !src.starts_with("const g") {
                assert_eq!(lazy.eval(src), want, "{src}");
                lazy.eval(TOUCH).unwrap();
                eager.eval(TOUCH).unwrap();
                assert_eq!(text(&mut lazy, SHAPES), text(&mut eager, SHAPES), "{src}");
            } else {
                assert_eq!(lazy.eval(src), Ok(Value::String("functionfunction".into())));
            }
        }
    });
}

#[test]
fn placeholders_the_page_froze_or_sealed_still_serve_the_binding() {
    on_big_stack(|| {
        let cases = [
            "Object.freeze(HTMLCanvasElement.prototype); const c = document.querySelector('canvas'); \
             typeof c.getContext('2d') + c.width",
            "Object.seal(Document.prototype); String(document.styleSheets.length) + document.styleSheets[0].cssRules.length",
            "Object.freeze(HTMLCanvasElement.prototype); const c = document.querySelector('canvas'); \
             c.getContext = 1; typeof c.getContext + Object.hasOwn(c, 'getContext')",
            "Object.seal(HTMLCanvasElement.prototype); const c = document.querySelector('canvas'); \
             c.getContext = 1; typeof c.getContext + Object.hasOwn(c, 'getContext')",
            "Object.seal(HTMLCanvasElement.prototype); HTMLCanvasElement.prototype.toDataURL = 3; \
             String(HTMLCanvasElement.prototype.toDataURL)",
            "Object.freeze(HTMLCanvasElement.prototype); HTMLCanvasElement.prototype.toDataURL = 3; \
             typeof HTMLCanvasElement.prototype.toDataURL",
            "Object.seal(HTMLCanvasElement.prototype); const c = document.querySelector('canvas'); \
             c.height = 9; c.getAttribute('height') + typeof CanvasGradient",
            "Object.freeze(globalThis); typeof ImageData + typeof new CSSStyleSheet().insertRule",
        ];
        for src in cases {
            let mut eager = context(true, Limits::default());
            let mut lazy = context(false, Limits::default());
            assert_eq!(lazy.eval(src), eager.eval(src), "{src}");
        }
    });
}

/// Page code that replaces built-ins the bindings use, records any call, and puts accessors on
/// `Object.prototype` and `Array.prototype` for the names a descriptor or an array write reads.
const HOSTILE: &str = r#"
    globalThis.hits = { __proto__: null, n: 0, last: "" };
    const hit = n => function () { hits.n++; hits.last = n; throw new Error("page code ran: " + n) };
    const P = Object.prototype, A = Array.prototype, F = Function.prototype, M = WeakMap.prototype;
    const define = Object.defineProperty, names = ["get", "set", "value", "writable", "enumerable",
        "configurable", "0", "1", "2", "3", "4", "5", "6", "7", "length"];
    for (let i = 0; i < names.length; i++) {
        const k = names[i];
        define(P, k, { __proto__: null, get: hit("Object.prototype." + k), set: hit("set Object.prototype." + k), configurable: true });
    }
    for (let i = 0; i < 10; i++)
        define(A, i, { __proto__: null, get: hit("Array.prototype." + i), set: hit("set Array.prototype." + i), configurable: true });
    A.push = hit("push"); A[Symbol.iterator] = hit("Symbol.iterator"); A.concat = hit("concat");
    M.get = hit("WeakMap.get"); M.set = hit("WeakMap.set"); M.has = hit("WeakMap.has");
    const statics = ["defineProperty", "getOwnPropertyDescriptor", "keys", "freeze", "hasOwn",
        "setPrototypeOf", "getPrototypeOf", "defineProperties", "create", "assign"];
    for (let i = 0; i < statics.length; i++) Object[statics[i]] = hit("Object." + statics[i]);
    Reflect.get = hit("Reflect.get"); Reflect.set = hit("Reflect.set"); Reflect.apply = hit("Reflect.apply");
    Reflect.defineProperty = hit("Reflect.defineProperty");
    JSON.stringify = hit("JSON.stringify"); Number.isFinite = hit("Number.isFinite");
    globalThis.WeakMap = hit("WeakMap"); globalThis.String = hit("String"); globalThis.TypeError = hit("TypeError");
    globalThis.DOMException = hit("DOMException"); globalThis.Uint8ClampedArray = hit("Uint8ClampedArray");
    globalThis.HTMLCanvasElement = hit("HTMLCanvasElement");
    Map.prototype.set = hit("Map.set"); Map.prototype.get = hit("Map.get"); Array.from = hit("Array.from");
    const globals = ["Map", "Proxy", "Document", "HTMLStyleElement", "HTMLLinkElement", "Symbol"];
    for (let i = 0; i < globals.length; i++) {
        const fake = hit(globals[i]), statics = ["iterator", "from", "of"];
        for (let j = 0; j < statics.length; j++)
            define(fake, statics[j], { __proto__: null, get: hit(globals[i] + "." + statics[j]) });
        globalThis[globals[i]] = fake;
    }
    F.call = hit("call"); F.bind = hit("bind"); F.apply = hit("apply");
"#;

#[test]
fn installing_never_calls_page_code() {
    on_big_stack(|| {
        for trigger in [
            "typeof CSSGroupingRule",
            "typeof CSSSupportsRule",
            "typeof CSSLayerBlockRule",
            "typeof CSSLayerStatementRule",
            "typeof CSSContainerRule",
            "typeof CSSPageRule",
            "typeof OffscreenCanvas",
            "typeof OffscreenCanvasRenderingContext2D",
            "typeof canvas.transferControlToOffscreen",
            "typeof ImageData",
            "typeof CanvasGradient",
            "typeof canvas.getContext",
            "typeof canvas.width",
            "canvas.height = 2",
            "window.CanvasRenderingContext2D = 1",
            "typeof CSSStyleSheet",
            "typeof CSSRule.STYLE_RULE",
            "HTMLStyleElement.prototype.sheet = 1",
            "HTMLLinkElement.prototype.sheet = 1",
            "Document.prototype.styleSheets = 1",
        ] {
            let mut c = context(false, Limits::default());
            c.eval("globalThis.canvas = document.querySelector('canvas'); 1")
                .unwrap();
            c.eval(HOSTILE).unwrap();
            let r = c.eval(&format!("{trigger}; 1"));
            let hits = c.eval("hits.n");
            let last = c.eval("hits.last");
            assert_eq!(hits, Ok(Value::Number(0.0)), "{trigger}: {last:?}");
            assert_eq!(r, Ok(Value::Number(1.0)), "{trigger}");
            // The installs complete: the globals are the bindings' classes.
            assert_eq!(
                c.eval(
                    "typeof ImageData === 'function' && ImageData.name === 'ImageData' && \
                        typeof CSSRule === 'function' && CSSRule.name === 'CSSRule'"
                ),
                Ok(Value::Bool(true)),
                "{trigger}"
            );
            assert_eq!(c.eval("hits.n"), Ok(Value::Number(0.0)), "{trigger}");
        }
    });
}

#[test]
fn an_install_that_fails_runs_again_and_leaves_no_partial_surface() {
    on_big_stack(|| {
        let mut eager = context(true, Limits::default());
        eager.eval(TOUCH).unwrap();
        let mut lazy = context(false, Limits::default());
        // The deepest call that still fits the recursion limit without the binding...
        let declare = "function plain(n) { return n ? plain(n - 1) : 1 } \
                       function touch(n) { return n ? touch(n - 1) : typeof ImageData } 1";
        lazy.eval(declare).unwrap();
        eager.eval(declare).unwrap();
        let deepest = (0..400)
            .rev()
            .find(|k| lazy.eval(&format!("plain({k})")) == Ok(Value::Number(1.0)))
            .unwrap();
        // ... fails there when it has to install it (the install needs frames of its own), and
        // the install runs again, completely, from a shallower call.
        assert!(matches!(
            lazy.eval(&format!("touch({deepest})")),
            Err(JsError::LimitExceeded(_))
        ));
        let mut ok = None;
        for k in (0..deepest).rev() {
            if let Ok(v) = lazy.eval(&format!("touch({k})")) {
                ok = Some(v);
                break;
            }
        }
        assert_eq!(ok, Some(Value::String("function".into())));
        lazy.eval(TOUCH).unwrap();
        assert_eq!(text(&mut lazy, SHAPES), text(&mut eager, SHAPES));
        assert_eq!(
            text(
                &mut lazy,
                "const g = document.querySelector('canvas').getContext('2d'); g.fillRect(0, 0, 1, 1); \
                 String(g.getImageData(0, 0, 1, 1).data.length)"
            ),
            "4"
        );
    });
}

#[test]
fn installing_is_not_blocked_by_a_csp_without_unsafe_eval_or_by_a_deadline() {
    on_big_stack(|| {
        let mut c = context(false, Limits::default());
        c.set_eval_allowed(false);
        assert!(matches!(c.eval("eval('1')"), Err(JsError::Thrown(m)) if m.contains("EvalError")));
        assert_eq!(text(&mut c, "typeof ImageData"), "function");

        // A script past its deadline is stopped; the install it started does not hang or panic.
        // No loop cap: on a fast machine a million empty iterations finish before 50 ms, and
        // which limit fired first would depend on the load.
        let limits = Limits {
            deadline: Some(Duration::from_millis(50)),
            loop_iteration_limit: u64::MAX,
            ..Limits::default()
        };
        let mut c = context(false, limits);
        assert_eq!(
            c.eval("const t = Date.now(); while (Date.now() - t < 200) {} typeof ImageData"),
            Err(JsError::DeadlineExceeded)
        );
        let mut c = context(false, limits);
        assert_eq!(
            c.eval("typeof ImageData; const t = Date.now(); while (true) {}"),
            Err(JsError::DeadlineExceeded)
        );
    });
}
