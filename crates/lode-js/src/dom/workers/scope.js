// Turns a window's context into a worker's, before the worker's script. What only windows have goes;
// what is left reaches at most an empty document that nothing shows.
(function (post, close, load) {
    "use strict";
    const g = globalThis, O = Object, define = O.defineProperty, isArray = Array.isArray, str = String;
    const target = EventTarget;
    // What the language itself defines was there before the document (see `runtime.rs`).
    const keep = new Set(g.__lodeKeep);
    delete g.__lodeKeep;
    for (const name of [
        "SharedArrayBuffer", "Atomics", "requestAnimationFrame", "cancelAnimationFrame",
    ]) keep.delete(name);
    for (const name of [
        "self", "isSecureContext", "crossOriginIsolated", "origin", "navigator", "performance", "Performance", "reportError", "console",
        "onmessage", "onerror", "onrejectionhandled", "onunhandledrejection", "onoffline", "ononline",
        "EventTarget", "Event", "ErrorEvent", "CustomEvent", "CloseEvent", "MessageEvent", "ProgressEvent",
        "PromiseRejectionEvent", "MessagePort", "MessageChannel",
        "DOMMatrixReadOnly", "DOMMatrix", "DOMPointReadOnly", "DOMPoint", "DOMRectReadOnly", "DOMRect", "DOMQuad",
        "ImageData", "OffscreenCanvas", "OffscreenCanvasRenderingContext2D", "CanvasGradient",
        "CanvasPattern", "Path2D", "TextMetrics", "ImageBitmap", "createImageBitmap",
        "FileList", "FileReader", "CryptoKey", "SubtleCrypto", "AbortController", "AbortSignal",
        "TaskController", "TaskSignal", "Scheduler", "scheduler",
        "Headers", "FormData", "Request", "Response", "fetch",
        "Cache", "CacheStorage", "caches",
        "XMLHttpRequest", "XMLHttpRequestEventTarget", "XMLHttpRequestUpload",
        "PerformanceObserver", "PerformanceObserverEntryList", "PerformanceEntry", "PerformanceMark",
        "PerformanceMeasure", "PerformanceResourceTiming",
        "CSS", "CSSStyleValue", "CSSKeywordValue", "CSSNumericValue", "CSSUnitValue", "CSSMathValue",
        "CSSMathSum", "CSSMathProduct", "CSSMathNegate", "CSSMathInvert", "CSSMathMin", "CSSMathMax",
        "CSSMathClamp", "CSSNumericArray", "CSSUnparsedValue", "CSSVariableReferenceValue",
        "CSSImageValue", "CSSTransformValue", "CSSTransformComponent", "CSSMatrixComponent",
        "CSSTranslate", "CSSScale", "CSSRotate", "CSSSkew", "CSSSkewX", "CSSSkewY", "CSSPerspective",
        "StylePropertyMapReadOnly", "FontFace", "FontFaceSet", "FontFaceSetLoadEvent",
        "WebSocket", "EventSource",
        "indexedDB", "IDBKeyRange", "IDBFactory", "IDBVersionChangeEvent", "IDBDatabase", "IDBTransaction",
        "IDBObjectStore", "IDBIndex", "IDBRequest", "IDBOpenDBRequest", "IDBCursor", "IDBCursorWithValue",
        "IDBRecord",
    ]) keep.add(name);
    const page = document;
    const here = new URL(location.href), origin = g.__lodeOrigin, agent = navigator;
    delete g.__lodeOrigin;
    for (const name of O.getOwnPropertyNames(g))
        if (!keep.has(name) && !name.startsWith("__lode")) delete g[name];
    // Of `CSS`, only the units of Typed OM are for workers.
    for (const name of ["highlights", "supports", "escape", "registerProperty"]) delete CSS[name];

    const key = {};
    class WorkerGlobalScope extends target {
        constructor(k) { if (k !== key) throw new TypeError("Illegal constructor"); super(); }
    }
    class DedicatedWorkerGlobalScope extends WorkerGlobalScope {}
    class WorkerLocation {
        constructor(k) { if (k !== key) throw new TypeError("Illegal constructor"); }
        toString() { return here.href; }
    }
    for (const part of ["href", "protocol", "host", "hostname", "port", "pathname", "search", "hash"]) {
        const value = here[part];
        define(WorkerLocation.prototype, part, {__proto__: null, enumerable: true, configurable: true,
            get() { return value; }});
    }
    define(WorkerLocation.prototype, "origin", {__proto__: null, enumerable: true, configurable: true,
        get() { return origin; }});
    // The navigator of a worker has what identifies the browser and nothing of the page.
    class WorkerNavigator {
        constructor(k) { if (k !== key) throw new TypeError("Illegal constructor"); }
    }
    for (const name of ["appCodeName", "appName", "appVersion", "platform", "product", "userAgent",
        "language", "languages", "onLine", "hardwareConcurrency", "deviceMemory"]) {
        if (!(name in agent)) continue;
        define(WorkerNavigator.prototype, name, {__proto__: null, enumerable: true, configurable: true,
            get() { return agent[name]; }});
    }
    for (const c of [WorkerGlobalScope, DedicatedWorkerGlobalScope, WorkerLocation, WorkerNavigator]) {
        define(c.prototype, Symbol.toStringTag, {__proto__: null, value: c.name, configurable: true});
        define(g, c.name, {__proto__: null, value: c, writable: true, configurable: true});
    }
    const read = (name, value) => define(g, name, {__proto__: null, configurable: true, enumerable: true,
        get() { return value; }, set(v) { define(g, name, {__proto__: null, value: v, writable: true,
            configurable: true, enumerable: true}); }});
    read("location", new WorkerLocation(key));
    read("navigator", new WorkerNavigator(key));
    // Read only when it is asked for: the binding installs then.
    define(g, "fonts", {__proto__: null, configurable: true, enumerable: true, get() { return page.fonts; },
        set: undefined});
    define(g, "origin", {__proto__: null, configurable: true, enumerable: true, writable: true,
        value: origin});
    read("name", g.__lodeName);
    delete g.__lodeName;
    O.setPrototypeOf(g, DedicatedWorkerGlobalScope.prototype);

    const method = (name, f) => define(g, name, {__proto__: null, value: f, writable: true, configurable: true,
        enumerable: true});
    method("postMessage", function postMessage(message, transfer) {
        if (!arguments.length) throw new TypeError("Expected data");
        post(message, typeof transfer === "object" && transfer !== null && !isArray(transfer)
            ? transfer.transfer : transfer);
    });
    method("close", function () { close(); });
    method("importScripts", function importScripts(...urls) {
        for (let i = 0; i < urls.length; i++) urls[i] = str(urls[i]);
        load(...urls);
    });
})
