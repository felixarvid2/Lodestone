//! Lazily installed bindings (`lode_js::dom::lazy`): the same surface as an eager install, no page
//! code during the install, and the install under limits and a CSP without `unsafe-eval`.

use std::{cell::RefCell, rc::Rc, time::Duration};

use lode_js::{EventLoop, JsError, Limits, LoopLimits, Value};

fn on_big_stack<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// Runs `case` on every `shards`th of `cases`, starting at `shard`, on one big stack.
fn run_shard<T: Copy + Send + Sync + 'static>(
    cases: &'static [T],
    shard: usize,
    shards: usize,
    case: fn(T),
) {
    assert!(shard < shards);
    on_big_stack(move || {
        for &c in cases.iter().skip(shard).step_by(shards) {
            case(c);
        }
    });
}

/// A module `$test` with one test per shard (`$test::s0`, ...) that runs `$case` on its share of
/// `$cases`: the long lists of pages run in parallel, and together on every page.
macro_rules! sharded_test {
    ($test:ident, $cases:ident, $case:ident, [$($shard:ident = $i:literal),+ $(,)?] $(,)?) => {
        mod $test {
            const SHARDS: usize = [$($i),+].len();

            $(#[test]
            fn $shard() {
                super::run_shard(super::$cases, $i, SHARDS, super::$case);
            })+

            #[test]
            fn shards_are_numbered_in_order() {
                assert_eq!([$($i),+], std::array::from_fn::<usize, SHARDS, _>(|i| i));
            }
        }
    };
}

/// A fetch host that refuses every request: enough for `Request`, `Response` and their bodies.
struct NoNetwork;

impl lode_js::dom::fetch::FetchHost for NoNetwork {
    fn normalize(
        &self,
        _: &mut lode_js::dom::fetch::Request,
    ) -> Result<(), lode_js::dom::fetch::Failure> {
        Ok(())
    }
    fn start(
        &self,
        _: &lode_dom::Document,
        _: &url::Url,
        _: lode_js::dom::fetch::Request,
    ) -> Result<u64, lode_js::dom::fetch::Failure> {
        Err(lode_js::dom::fetch::Failure::Network)
    }
    fn abort(&self, _: u64) {}
}

/// A page's context as `lodestone` makes it: an event loop, a document and fetch.
struct Page(EventLoop);

impl Page {
    fn eval(&mut self, src: &str) -> Result<Value, JsError> {
        self.0.js_mut().eval(src)
    }
    fn set_eval_allowed(&mut self, allowed: bool) {
        self.0.js_mut().set_eval_allowed(allowed)
    }
}

fn context(eager: bool, limits: Limits) -> Page {
    page_with_security(eager, limits, true)
}

fn page_with_security(eager: bool, limits: Limits, secure: bool) -> Page {
    lode_js::dom::lazy::set_eager_bindings(eager);
    let d = lode_html::parse_document(
        "<!doctype html><style>p { color: red }</style><body><canvas width=4 height=3></canvas>",
    )
    .document;
    let mut el = EventLoop::new(limits, LoopLimits::default());
    let c = el.js_mut();
    c.set_secure_context(secure);
    c.attach_document(Rc::new(RefCell::new(d))).unwrap();
    c.attach_fetch(Rc::new(NoNetwork)).unwrap();
    lode_js::dom::lazy::set_eager_bindings(false);
    Page(el)
}

fn text(c: &mut Page, src: &str) -> String {
    match c.eval(src) {
        Ok(Value::String(s)) => s,
        other => panic!("{src}: {other:?}"),
    }
}

/// Own property names, in order, of the global object and of the prototype of every global
/// constructor reachable through a data property, without reading any accessor.
const NAMES: &str = r#"(() => {
    const lazy = ["BarProp","External","webkitURL","WebKitMutationObserver","Animation","KeyframeEffect","AnimationEffect","CSSAnimation","CSSTransition","AnimationTimeline","DocumentTimeline","AnimationPlaybackEvent","HTMLOptionsCollection","RadioNodeList","HTMLFormControlsCollection","Option",
        "DOMTokenList","DOMStringMap","Image","Audio","MediaError","TimeRanges","DOMImplementation","XMLSerializer","ValidityState","CompositionEvent","TextEvent","ToggleEvent","CommandEvent","PromiseRejectionEvent", "Touch","TouchList","TouchEvent",
        "DragEvent","ClipboardEvent","DataTransfer","DataTransferItem","DataTransferItemList",
        "FileList","Notification",
        "Headers","FormData","FormDataEvent","Request","Response","fetch",
        "CustomElementRegistry","customElements",
        "PerformanceObserver","PerformanceObserverEntryList","PerformanceEntry","PerformanceMark","PerformanceMeasure","PerformanceResourceTiming",
        "PerformanceNavigationTiming","PerformancePaintTiming","VisualViewport","DOMRectList","scroll","scrollTo","scrollBy","DOMMatrix","DOMMatrixReadOnly","DOMPoint","DOMPointReadOnly","DOMQuad",
        "FontFace","FontFaceSet","FontFaceSetLoadEvent","IdleDeadline", "FragmentDirective",
        "requestIdleCallback","cancelIdleCallback","CanvasRenderingContext2D", "Gamepad", "GamepadEvent", "GamepadButton", "GamepadHapticActuator", "SpeechSynthesis", "SpeechSynthesisVoice", "SpeechSynthesisUtterance", "SpeechSynthesisEvent", "SpeechSynthesisErrorEvent", "CSSStyleValue", "CSSKeywordValue", "CSSNumericValue", "CSSUnitValue", "CSSMathValue", "CSSMathSum", "CSSMathProduct", "CSSMathNegate", "CSSMathInvert", "CSSMathMin", "CSSMathMax", "CSSMathClamp", "CSSNumericArray", "CSSUnparsedValue", "CSSVariableReferenceValue", "CSSImageValue", "CSSTransformValue", "CSSTransformComponent", "CSSMatrixComponent", "CSSTranslate", "CSSScale", "CSSRotate", "CSSSkew", "CSSSkewX", "CSSSkewY", "CSSPerspective", "StylePropertyMap", "StylePropertyMapReadOnly", "CSSPropertyRule", "TrustedHTML", "TrustedScript", "TrustedScriptURL", "TrustedTypePolicy", "TrustedTypePolicyFactory", "SecurityPolicyViolationEvent", "ReportingObserver", "Sanitizer", "TextMetrics", "TextTrack", "TextTrackList", "VTTCue", "TextTrackCueList", "ImageData", "CanvasGradient", "Path2D", "CanvasPattern",
        "ImageBitmap", "OffscreenCanvas", "OffscreenCanvasRenderingContext2D", "CSSGroupingRule", "CSSConditionRule",
        "CSSSupportsRule", "CSSLayerBlockRule", "CSSLayerStatementRule", "CSSContainerRule",
        "CSSPageRule", "CSSMarginRule", "CSSStartingStyleRule", "CSSScopeRule", "CSSNestedDeclarations", "CSSRule", "CSSRuleList",
        "StyleSheetList", "CSSStyleSheet", "CSSStyleRule", "CSSMediaRule", "CSSImportRule", "CSSNamespaceRule", "CSSCounterStyleRule", "CSSFontFeatureValuesRule",
        "CSSFontFaceRule", "CSSKeyframesRule", "CSSKeyframeRule", "MediaList", "IDBKeyRange", "IDBFactory",
        "IDBVersionChangeEvent", "IDBDatabase", "IDBTransaction", "IDBObjectStore", "IDBIndex",
        "IDBRequest", "IDBOpenDBRequest", "IDBCursor", "IDBCursorWithValue", "IDBRecord", "URLPattern",
        "ReadableStream", "ReadableStreamDefaultReader", "ReadableStreamDefaultController",
        "ReadableStreamBYOBReader", "ReadableStreamBYOBRequest", "ReadableByteStreamController",
        "WritableStream", "WritableStreamDefaultWriter", "WritableStreamDefaultController",
        "TransformStream", "TransformStreamDefaultController", "TextEncoderStream",
        "TextDecoderStream", "CountQueuingStrategy", "ByteLengthQueuingStrategy",
        "CompressionStream", "DecompressionStream", "ResizeObserver", "IntersectionObserver",
        "IntersectionObserverEntry", "ResizeObserverEntry", "ResizeObserverSize", "TreeWalker",
        "NodeIterator", "NodeFilter", "matchMedia", "MediaQueryList", "MediaQueryListEvent",
        "Screen", "ScreenOrientation", "NamedNodeMap", "Attr", "FileReader", "ProgressEvent", "XMLHttpRequest", "XMLHttpRequestEventTarget", "XMLHttpRequestUpload", "EventSource", "WebSocket", "MessageEvent", "Range", "Selection", "CaretPosition", "getSelection",
        "PermissionStatus", "ClipboardItem", "CryptoKey", "SubtleCrypto", "Cache", "CacheStorage", "TaskController", "TaskSignal", "scheduler", "Lock", "LockManager", "WebKitCSSMatrix", "AbstractRange", "Scheduler", "StyleSheet", "Permissions", "UserActivation", "Clipboard", "TextTrackCue",
        "StaticRange", "Highlight", "HighlightRegistry", "XPathExpression", "XPathEvaluator", "XPathResult",
        "SVGNumberList", "SVGLengthList", "SVGPointList", "SVGStringList", "SVGTransformList",
        "SVGAnimatedLength", "SVGAnimatedAngle", "SVGAnimatedRect", "SVGAnimatedPreserveAspectRatio",
        "SVGAnimatedLengthList", "SVGAnimatedNumberList", "SVGAnimatedTransformList",
        "SVGAnimatedNumber", "SVGAnimatedInteger", "SVGAnimatedEnumeration", "SVGAnimatedBoolean",
        "SVGAnimatedString", "SVGNumber", "SVGLength", "SVGAngle", "SVGPoint", "SVGRect",
        "SVGMatrix", "SVGTransform", "SVGPreserveAspectRatio", "SVGUnitTypes"];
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
    const out = [], g = Object.getOwnPropertyNames(globalThis).slice(START, START+BATCH);
    const offset = OFFSET, end = offset + CHUNK;
    let more = false;
    if (!offset) out.push("global:" + g.map(k => shape(globalThis, k)).join(","));
    for (const n of g) {
        const d = Object.getOwnPropertyDescriptor(globalThis, n);
        if (!("value" in d) || typeof d.value !== "function") continue;
        const p = Object.getOwnPropertyDescriptor(d.value, "prototype");
        if (p && p.value && typeof p.value === "object") {
            const keys = Object.getOwnPropertyNames(p.value);
            if (keys.length > end) more = true;
            if (!offset || keys.length > offset)
                out.push(n + ":" + keys.slice(offset,end).map(k => shape(p.value, k)).join(","));
        }
    }
    return (more ? "+" : ".") + out.join("\n");
})()"#;

/// Inspect the complete surface in bounded runs. Each run keeps the ordinary
/// page deadline, including on contended debug builds.
fn shapes(c: &mut Page) -> Vec<String> {
    let count = text(c, "String(Object.getOwnPropertyNames(globalThis).length)")
        .parse::<usize>()
        .unwrap();
    // CSSStyleDeclaration alone has hundreds of descriptors. Bound both the
    // global batch and each prototype slice without skipping any descriptor.
    const BATCH: usize = 16;
    const CHUNK: usize = 96;
    let probe = SHAPES
        .replace("BATCH", &BATCH.to_string())
        .replace("CHUNK", &CHUNK.to_string());
    let mut results = Vec::new();
    for start in (0..count).step_by(BATCH) {
        let group = probe.replace("START", &start.to_string());
        for offset in (0..).step_by(CHUNK) {
            let page = text(c, &group.replace("OFFSET", &offset.to_string()));
            let more = page.starts_with('+');
            results.push(page);
            if !more {
                break;
            }
        }
    }
    results
}

/// Exercise every binding under the normal page deadline. Use one script per
/// binding so compiling an unrelated binding cannot consume its budget.
fn touch(c: &mut Page) {
    for src in [
        "typeof DOMTokenList",
        "typeof BarProp",
        "typeof Image",
        "typeof Audio",
        "typeof document.createElement('table').rows",
        "typeof document.createElement('select').options",
        "typeof XMLSerializer",
        "typeof document.createElement('input').type",
        "typeof ValidityState",
        "typeof document.body.ariaLabel",
        "typeof CompositionEvent",
        "typeof ToggleEvent",
        "typeof PromiseRejectionEvent",
        "typeof Touch",
        "typeof document.pointerLockElement",
        "typeof DataTransfer",
        "typeof FileList",
        "typeof Notification",
        "typeof fetch",
        "typeof CustomElementRegistry",
        "typeof PerformanceObserver",
        "typeof VisualViewport",
        "typeof DOMRectList",
        "typeof DOMMatrix",
        "typeof FontFace",
        "typeof IdleDeadline",
        "typeof Gamepad",
        "typeof CSSTransformValue",
        "typeof TrustedHTML",
        "typeof ReportingObserver",
        "typeof Sanitizer",
        "typeof TextTrack",
        "typeof ImageData",
        "typeof CSSRule",
        "typeof CSSScopeRule",
        "typeof CSSNestedDeclarations",
        "typeof indexedDB",
        "typeof URLPattern",
        "typeof WritableStream",
        "typeof IntersectionObserver",
        "typeof XPathResult",
        "typeof Attr",
        "typeof Intl",
        "typeof WebAssembly",
        "typeof TreeWalker",
        "typeof matchMedia",
        "typeof Range",
        "typeof Animation",
        "typeof FileReader",
        "typeof XMLHttpRequest",
        "typeof caches",
        "typeof EventSource",
        "typeof WebSocket",
        "typeof scheduler",
        "typeof crypto.subtle",
        "typeof navigator.permissions",
        "typeof SVGLength",
        "typeof FragmentDirective",
    ] {
        text(c, src);
    }
}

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
        touch(&mut lazy);
        touch(&mut eager);
        assert_eq!(shapes(&mut lazy), shapes(&mut eager));

        // The first use puts the definitions of all of the binding's properties in place.
        let mut lazy = context(false, Limits::default());
        let src = "const kind = k => typeof Object.getOwnPropertyDescriptor(window, k).value; \
                   const r = typeof ImageData + kind('ImageData') + kind('CanvasGradient'); \
                   ImageData = 1; r + ImageData";
        assert_eq!(text(&mut lazy, src), "functionfunctionfunction1");
        assert_eq!(
            text(
                &mut lazy,
                "typeof Object.getOwnPropertyDescriptor(window, 'CanvasGradient').value + ImageData"
            ),
            "function1"
        );
        assert_eq!(
            text(
                &mut lazy,
                "typeof Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype, 'getContext').value"
            ),
            "function"
        );

        // A method on a prototype is a data property from the start: a stand-in that installs
        // the binding when called. The install puts the real function in its place; a stand-in
        // the page kept forwards to it.
        let mut eager = context(true, Limits::default());
        let mut lazy = context(false, Limits::default());
        let src = "const d = o => Object.getOwnPropertyDescriptor(o, 'getContext'); \
                   const p = HTMLCanvasElement.prototype, before = d(p).value, c = document.querySelector('canvas'); \
                   const r = [typeof before, d(p).writable, d(p).enumerable, d(p).configurable, \
                              typeof Object.getOwnPropertyDescriptor(window, 'ImageData').value]; \
                   r.push(typeof before.call(c, '2d').fillRect, d(p).value === before, \
                          typeof Object.getOwnPropertyDescriptor(window, 'ImageData').value, \
                          before.call(c, '2d') === c.getContext('2d')); r.join()";
        assert_eq!(
            text(&mut lazy, src),
            "function,true,true,true,undefined,function,false,function,true"
        );
        assert_eq!(
            text(&mut eager, src),
            "function,true,true,true,function,function,true,function,true"
        );

        // A page that wraps or deletes a method before its first use and calls the saved
        // original (polyfills, analytics) gets the binding, as with an eager install.
        let src = "const p = HTMLCanvasElement.prototype, o = p.getContext, b = Blob.prototype.stream; \
                   p.getContext = function (...a) { return o.apply(this, a) }; delete Blob.prototype.stream; \
                   const c = document.querySelector('canvas'); \
                   [typeof c.getContext('2d').fillRect, typeof b.call(new Blob(['x'])).getReader].join()";
        for eager in [true, false] {
            let mut c = context(eager, Limits::default());
            assert_eq!(text(&mut c, src), "function,function", "eager: {eager}");
        }
    });
}

/// The pages of `a_site_that_installed_a_binding_keeps_working_in_later_scripts`: a script
/// that installs a binding at a site, and a script that runs the site again.
const SITE_CASES: &[(&str, &str)] = &[
    (
        "globalThis.c = document.querySelector('canvas'); \
          globalThis.f = () => typeof c.getContext + typeof c.toBlob + c.width + typeof c.toDataURL; f()",
        "f()",
    ),
    (
        "globalThis.c = document.querySelector('canvas'); \
          globalThis.f = () => typeof c.getContext('2d') + c.height; f()",
        "f()",
    ),
    (
        "globalThis.c = document.querySelector('canvas'); \
          globalThis.f = () => typeof c.transferControlToOffscreen + typeof OffscreenCanvas; f()",
        "f()",
    ),
    (
        "globalThis.b = new Blob(['a']); globalThis.f = () => typeof b.stream; f()",
        "f()",
    ),
    (
        "globalThis.b = new Blob(['a']); \
          globalThis.f = () => typeof b.stream().getReader + typeof ReadableStream; f()",
        "f()",
    ),
    (
        "globalThis.f = () => typeof document.getSelection + typeof document.createRange + \
          typeof document.styleSheets; f()",
        "f()",
    ),
    (
        "globalThis.f = () => [document.createRange().collapsed, String(document.getSelection()), \
          typeof getSelection()].join(); f()",
        "f()",
    ),
    (
        "globalThis.f = () => typeof ImageData + typeof CanvasGradient + typeof URLPattern + \
          typeof indexedDB; f()",
        "f()",
    ),
    (
        "globalThis.s = document.querySelector('style'); globalThis.f = () => typeof s.sheet + \
          s.disabled + typeof document.adoptedStyleSheets; f()",
        "f()",
    ),
    (
        "Object.defineProperty(window, 'x', { configurable: true, get() { \
             return typeof document.querySelector('canvas').getContext('2d') } }); \
             globalThis.f = () => x + typeof ImageData; f()",
        "f()",
    ),
    (
        "Object.defineProperty(window, 'x', { configurable: true, get() { \
             return typeof new Response('x').body } }); \
             globalThis.f = () => x + typeof ReadableStream; f()",
        "f()",
    ),
    (
        "Object.defineProperty(window, 'x', { configurable: true, get() { \
             return typeof new Blob(['a']).stream() } }); \
             globalThis.f = () => x + typeof TextEncoderStream; f()",
        "f()",
    ),
];

/// Boa's inline caches keep the slot a site found a property in. A placeholder on a prototype
/// that later became a data property left them reading the wrong slot (a panic in Boa, or
/// another property's value) once the binding was installed.
fn a_site_case((setup, again): (&str, &str)) {
    let mut eager = context(true, Limits::default());
    let mut lazy = context(false, Limits::default());
    let want = eager.eval(setup);
    assert!(want.is_ok(), "{setup}: {want:?}");
    assert_eq!(lazy.eval(setup), want, "{setup}");
    for _ in 0..2 {
        let want = eager.eval(again);
        assert_eq!(lazy.eval(again), want, "{setup}");
    }
}

sharded_test!(
    a_site_that_installed_a_binding_keeps_working_in_later_scripts,
    SITE_CASES,
    a_site_case,
    [s0 = 0, s1 = 1],
);

/// The pages of `every_lazy_property_installs_and_forwards_on_get_and_set`, one per lazy
/// property or behaviour.
const LAZY_PROPERTY_CASES: &[&str] = &[
    "typeof PromiseRejectionEvent",
    "document.body.classList.add('token');document.body.classList.value",
    "document.body.dataset.value='data';document.body.dataset.value",
    "const a=document.createElement('a');a.href='https://a.test/';a.hash='end';a.toString()",
    "const x=document.createElement('output');x.htmlFor='test';x.htmlFor[0]",
    "delete window.DOMStringMap;typeof document.body.classList+typeof window.DOMStringMap",
    "const i=new Image(12,13);String(i.width)+i.height+i.complete",
    "const v=document.createElement('video');v.volume=.5;v.load();v.error.message+v.volume",
    "const t=document.createElement('track');t.kind='captions';t.kind+new Audio().paused",
    "delete window.Image;document.createElement('img').decoding+typeof window.Image",
    "const f=document.createElement('form');f.innerHTML='<input name=x>';String(f.x===f.elements[0])",
    "const s=document.createElement('select');s.innerHTML='<option>x</option>';s[0].text+String(s.options instanceof HTMLOptionsCollection)",
    "const s=document.createElement('select'),o=document.createElement('option');s[1]=o;String(s.item(1)===o)",
    "delete HTMLSelectElement.prototype.options;const s=document.createElement('select');s.length=1;String(s[0]===s.item(0))+typeof s.options",
    "delete window.Option;const e=document.createElement('progress');e.value=3;String(e.position)+typeof Option",
    "const t=document.createElement('table');t.insertRow().insertCell();String(t.rows.length)+t.rows[0].cells.length",
    "const x=document.createElement('td');x.colSpan=5;String(x.colSpan)+x.cellIndex",
    "delete HTMLTableElement.prototype.rows;const t=document.createElement('table');t.createTHead();typeof t.rows+typeof t.tHead",
    "document.implementation.createHTMLDocument('x').title",
    "Document.parseHTMLUnsafe('<p>a').contentType",
    "typeof XMLSerializer+typeof DOMImplementation+document.inputEncoding",
    "document.createElementNS('urn:a','p:x').prefix+document.body.namespaceURI",
    "delete window.XMLSerializer;typeof document.implementation+typeof window.XMLSerializer",
    "const x=document.createElement('input'); x.type='number';x.valueAsNumber=3;x.stepUp();String(x.valueAsNumber)",
    "const x=document.createElement('textarea');x.setRangeText('hi');x.value+String(x.selectionEnd)",
    "const o=document.createElement('output');o.value='two';o.value+o.defaultValue",
    "document.body.focus();document.body.blur();typeof document.body.spellcheck",
    "delete HTMLElement.prototype.focus;document.body.inputMode+typeof document.body.focus",
    "const f=document.createElement('form'); f.noValidate=true; String(f.checkValidity())+f.noValidate",
    "const i=document.createElement('input');i.setCustomValidity('x'); String(i.validity.customError)+i.validationMessage",
    "const t=document.createElement('textarea');t.maxLength=4; String(t.maxLength)+typeof ValidityState",
    "delete HTMLInputElement.prototype.validity;typeof ValidityState+typeof document.createElement('input').validity",
    "document.body.ariaLabel='one';document.body.ariaLabel+document.body.role",
    "document.body.ariaControlsElements=[document.body];String(document.body.ariaControlsElements[0]===document.body)",
    "delete Element.prototype.ariaLabel;typeof document.body.role + typeof document.body.ariaLabel",
    "const i=Object.getOwnPropertyDescriptor(ElementInternals.prototype,'ariaChecked').get;try{i.call(document.body)}catch(e){e.name}",
    "typeof CompositionEvent+document.designMode+document.body.contentEditable",
    "delete window.CompositionEvent;document.body.contentEditable='plaintext-only';typeof window.CompositionEvent",
    "document.designMode='on';String(document.body.isContentEditable)+typeof CompositionEvent",
    "typeof SubmitEvent+typeof CommandEvent+typeof ToggleEvent",
    "delete window.CommandEvent; typeof document.body.popover+typeof window.CommandEvent",
    "const d=document.createElement('dialog');d.returnValue='done';d.returnValue+typeof ToggleEvent",
    "const b=document.createElement('button');b.command='show-modal';b.command+typeof CommandEvent",
    "document.body.click(); typeof ToggleEvent",
    "delete window.PromiseRejectionEvent;__lodeRejections();typeof window.PromiseRejectionEvent",
    "typeof Touch+typeof TouchList+typeof TouchEvent",
    "delete window.TouchEvent;typeof Touch+typeof window.TouchEvent",
    "TouchList=42;typeof TouchEvent+TouchList",
    "String(document.pointerLockElement)+document.body.hasPointerCapture(2)",
    "document.body.setPointerCapture=7;String(document.pointerLockElement)+document.body.setPointerCapture",
    "typeof DragEvent+typeof ClipboardEvent+typeof DataTransferItem+typeof DataTransferItemList",
    "delete window.DataTransfer; String(document.body.draggable) + typeof window.DataTransfer",
    "window.DragEvent = 44; typeof ClipboardEvent + DragEvent",
    "document.body.draggable=true;String(document.body.draggable)",
    "typeof navigator.geolocation+typeof Notification+typeof navigator.share",
    "delete window.Notification; typeof navigator.geolocation+typeof window.Notification",
    "navigator.vibrate=3; typeof Notification+navigator.vibrate",
    "const i=document.createElement('input'); i.type='file'; String(i.files instanceof FileList)",
    "delete window.FileList; typeof document.createElement('input').files + typeof window.FileList",
    "typeof Headers+typeof Request+typeof Response+typeof fetch+typeof FormData+typeof FormDataEvent",
    "delete window.fetch; typeof XMLHttpRequest + typeof window.fetch",
    "Request=3; typeof FormData + typeof XMLHttpRequest + Request",
    "navigator.sendBeacon=7; typeof Response + navigator.sendBeacon",
    "typeof customElements + typeof CustomElementRegistry",
    "delete window.customElements; typeof CustomElementRegistry + typeof window.customElements",
    "CustomElementRegistry=7; typeof customElements.define + CustomElementRegistry",
    "typeof PerformanceObserver+typeof PerformanceObserverEntryList+typeof PerformancePaintTiming",
    "performance.getEntries()[0] instanceof PerformanceNavigationTiming ? typeof PerformanceEntry : 'bad'",
    "performance.getEntries=3; typeof PerformanceResourceTiming+performance.getEntries",
    "delete performance.measure; typeof performance.removeEventListener + typeof performance.measure",
    "performance.onresourcetimingbufferfull=()=>0; typeof performance.onresourcetimingbufferfull",
    "typeof visualViewport.width + typeof scrollX",
    "typeof document.body.clientWidth",
    "String(document.body.getClientRects().length)",
    "document.body.scrollTop=5; String(document.body.scrollTop)",
    "scrollTo(0,0); typeof scrollY",
    "typeof DOMPoint + typeof DOMMatrixReadOnly + typeof DOMQuad",
    "delete DOMPoint; typeof DOMMatrix + typeof DOMPoint",
    "window.DOMMatrix = 3; typeof DOMPointReadOnly + DOMMatrix",
    "typeof document.fonts.ready",
    "typeof requestIdleCallback + typeof cancelIdleCallback",
    "document.fonts instanceof FontFaceSet ? typeof FontFaceSetLoadEvent : 'bad'",
    "typeof document.elementFromPoint",
    "typeof document.elementsFromPoint",
    "String(CSS.px(2).value)",
    "CSS.px=3; typeof CSSStyleValue+CSS.px",
    "delete CSS.in; typeof CSSMathSum + typeof CSS.in",
    "typeof document.body.attributeStyleMap",
    "typeof document.body.computedStyleMap()",
    "typeof ImageData + typeof CanvasGradient",
    "String(new ImageData(2, 1).data.length)",
    "String(document.querySelector('canvas').width)",
    "document.querySelector('canvas').height = 7; String(document.querySelector('canvas').getAttribute('height'))",
    "typeof document.querySelector('canvas').getContext('2d').fillRect",
    "typeof HTMLCanvasElement.prototype.toDataURL",
    "const o = document.querySelector('canvas').transferControlToOffscreen(); \
         typeof o.getContext('2d').fillRect + o.width + (o instanceof OffscreenCanvas)",
    "String(new OffscreenCanvas(3, 2).height) + typeof OffscreenCanvasRenderingContext2D",
    "typeof CSSGroupingRule + typeof CSSLayerBlockRule + typeof CSSLayerStatementRule + \
         typeof CSSSupportsRule + typeof CSSContainerRule + typeof CSSPageRule",
    "const s = new CSSStyleSheet(); s.replaceSync('@layer a { p {} } @supports (color: red) { p {} } @page { margin: 1cm }'); \
         String(s.cssRules[0] instanceof CSSLayerBlockRule) + (s.cssRules[1] instanceof CSSSupportsRule) + \
         (s.cssRules[2] instanceof CSSPageRule)",
    "String(typeof CanvasRenderingContext2D === 'function' && document.querySelector('canvas').getContext('2d') instanceof CanvasRenderingContext2D)",
    "window.ImageData = 5; String(ImageData) + Object.getOwnPropertyDescriptor(HTMLCanvasElement.prototype, 'getContext').writable",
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
    "typeof indexedDB.open + typeof IDBKeyRange.only(1).includes",
    "String(indexedDB instanceof IDBFactory) + (IDBKeyRange.bound(1, 3).includes(2))",
    "String(Object.getPrototypeOf(IDBRequest.prototype) === EventTarget.prototype) + ('onsuccess' in IDBRequest.prototype)",
    "indexedDB = 1; typeof indexedDB",
    "(function () { 'use strict'; try { indexedDB = 1; return 'no' } catch (e) { return e.name } })() + typeof indexedDB",
    "const o = Object.create(window); (function () { 'use strict'; try { o.indexedDB = 1; return 'no' } catch (e) { return e.name } })() + Object.hasOwn(o, 'indexedDB')",
    "window.IDBKeyRange = 2; String(IDBKeyRange) + typeof IDBCursor",
    "delete window.indexedDB; typeof IDBFactory + ('indexedDB' in window)",
    "var IDBIndex; typeof IDBIndex + typeof indexedDB",
    "String(new URLPattern({ pathname: '/a/:id' }).exec('https://x.test/a/7').pathname.groups.id)",
    "URLPattern = 1; typeof URLPattern + typeof ReadableStream",
    "typeof new ReadableStream().getReader + typeof new CompressionStream('gzip').readable",
    "String(new TextEncoderStream().writable instanceof WritableStream)",
    "typeof new Blob(['a']).stream().getReader",
    "typeof new ReadableStream({ type: 'bytes' }).getReader({ mode: 'byob' }).read + \
         typeof ReadableByteStreamController + typeof ReadableStreamBYOBRequest",
    "Blob.prototype.stream = 3; String(Blob.prototype.stream) + typeof ReadableStream",
    "delete Blob.prototype.stream; typeof new Blob(['a']).stream + typeof ReadableStream",
    "window.ReadableStream = 4; String(new Response('x').body instanceof TransformStream) + typeof new Response('x').body.getReader",
    "delete window.ReadableStream; typeof new Request('https://a.test/', { method: 'POST', body: 'x' }).body.getReader",
    "delete window.WritableStream; const b = new Response('x').body; typeof b.getReader + TransformStream.name",
    "class ReadableStream {} String(new Response('x').bodyUsed)",
    "const o = new ResizeObserver(() => {}); o.observe(document.body); typeof o.disconnect + typeof IntersectionObserver",
    "String(new IntersectionObserver(() => {}, { threshold: [0.5, 0] }).thresholds)",
    "typeof __lodeLayoutObservers() + typeof ResizeObserver",
    "ResizeObserver = 1; typeof IntersectionObserver.prototype.observe",
    "const w = document.createTreeWalker(document,1); w.nextNode().tagName + typeof NodeIterator",
    "const i = document.createNodeIterator(document); String(i.referenceNode === i.nextNode()) + NodeFilter.FILTER_SKIP",
    "delete Document.prototype.createTreeWalker; typeof NodeIterator + typeof document.createTreeWalker",
    "const original = document.createTreeWalker; Document.prototype.createTreeWalker = 1; \
         String(original.call(document,document).root === document) + document.createTreeWalker",
    "TreeWalker = 1; typeof NodeFilter + TreeWalker",
    "typeof matchMedia('all').matches + typeof screen.orientation",
    "screen = 1; typeof screen + String(screen instanceof Screen)",
    "const f=matchMedia; matchMedia=1; String(f('all') instanceof MediaQueryList)+matchMedia",
    "delete window.Screen; typeof screen + typeof Screen",
    "typeof __lodeMediaChange() + typeof MediaQueryList",
    "String(document.getSelection() === getSelection()) + typeof StaticRange",
    "typeof document.caretRangeFromPoint(1,1) + typeof Range",
    "String(new Range().collapsed) + typeof Selection",
    "String(CSS.highlights instanceof HighlightRegistry) + typeof document.createRange",
    "CSS.highlights = 1; String(CSS.highlights instanceof HighlightRegistry)",
    "const f = document.createRange; delete Document.prototype.createRange; \
         String(f.call(document).collapsed) + typeof document.createRange",
    "Range = 1; String(document.createRange().collapsed) + Range",
    "delete window.Selection; typeof getSelection() + typeof Selection",
    "delete window.Attr; typeof document.documentElement.attributes.item + typeof Attr",
    "NamedNodeMap = 3; typeof document.body.attributes.item + NamedNodeMap",
    "String(document.body.attributes instanceof NamedNodeMap) + typeof Attr",
    "const e=document.body; e.id='live'; String(e.getAttributeNode('ID')===e.attributes[0])",
    "const e=document.body,f=e.getAttributeNodeNS; delete Element.prototype.getAttributeNodeNS; \
         e.title='v'; String(f.call(e,null,'title')===e.attributes.getNamedItemNS('','title'))+typeof e.getAttributeNodeNS",
    "const e=document.body;e.id='x';String(e.hasAttributeNS(null,'id'))+typeof e.getAttributeNS",
    "const e=document.body,f=e.removeAttributeNode;delete Element.prototype.removeAttributeNode; \
         e.id='live';String(f.call(e,e.attributes.id).value)+typeof e.removeAttributeNode",
    "const e=document.body;e.id='x';e.removeAttributeNS(null,'id');String(e.hasAttribute('id'))",
    "const e=document.body; e.id='x';const m=e.attributes;String(m.removeNamedItem('id').value)+m.length",
    "const p=Element.prototype; delete p.attributes; typeof p.attributes + typeof NamedNodeMap",
    "String(new FileReader().readyState) + (new ProgressEvent('start') instanceof Event)",
    "delete window.FileReader; typeof ProgressEvent + typeof window.FileReader",
    "ProgressEvent = 8; typeof FileReader + ProgressEvent",
    "String(new XMLHttpRequest().readyState) + typeof XMLHttpRequest.prototype.open",
    "String(EventSource.CONNECTING) + typeof MessageEvent",
    "String(new MessageEvent('data', {data:4}).data) + typeof EventSource.prototype.close",
    "delete window.EventSource; typeof MessageEvent + typeof window.EventSource",
    "MessageEvent = 3; typeof EventSource + MessageEvent",
    "String(WebSocket.CLOSED) + typeof WebSocket.prototype.send",
    "delete window.WebSocket; typeof MessageEvent + typeof window.WebSocket",
    "WebSocket = 3; typeof EventSource + WebSocket",
    "String(navigator.locks instanceof LockManager) + typeof scheduler.postTask",
    "String(new TaskController().signal instanceof TaskSignal) + typeof Lock",
    "delete navigator.locks; typeof TaskSignal + typeof navigator.locks",
    "TaskController = 5; typeof navigator.locks.request + TaskController",
    "delete window.scheduler; typeof Lock + typeof window.scheduler",
    "String(crypto.subtle instanceof SubtleCrypto) + typeof CryptoKey",
    "delete window.CryptoKey; typeof crypto.subtle + typeof window.CryptoKey",
    "SubtleCrypto = 3; typeof CryptoKey + SubtleCrypto",
    "String(caches instanceof CacheStorage) + typeof Cache",
    "delete window.Cache; typeof caches + typeof window.Cache",
    "CacheStorage = 3; typeof caches.open + CacheStorage",
    "String(document.fullscreenEnabled) + typeof PermissionStatus + typeof navigator.permissions.query",
    "String(document.execCommand('copy')) + typeof ClipboardItem",
    "String(navigator.userActivation.isActive) + typeof navigator.clipboard.writeText",
    "delete window.ClipboardItem; typeof navigator.clipboard + typeof window.ClipboardItem",
    "PermissionStatus = 7; typeof ClipboardItem + PermissionStatus",
    "delete Element.prototype.requestFullscreen; typeof document.fullscreenElement + typeof Element.prototype.requestFullscreen",
    "delete window.ProgressEvent; typeof __lodeProgressEvent('load') + typeof ProgressEvent",
    // Boa's inline caches: a site that installed a binding is used again.
    "let r = ''; for (let i = 0; i < 3; i++) r += typeof new ImageData(1, 1) + typeof new URLPattern({}); r",
    "let r = 0; for (let i = 0; i < 3; i++) r += new CSSStyleSheet().cssRules.length + IDBKeyRange.only(i).lower; String(r)",
    "const c = document.querySelector('canvas'); let r = ''; for (let i = 0; i < 3; i++) r += c.width + typeof c.getContext; r",
    "let r = ''; for (let i = 0; i < 3; i++) { window.ImageData = i; r += ImageData } r",
    "let r = ''; for (let i = 0; i < 3; i++) r += typeof new OffscreenCanvas(1, 1).getContext + \
         typeof HTMLCanvasElement.prototype.transferControlToOffscreen; r",
    "let r = ''; for (let i = 0; i < 3; i++) r += typeof new ReadableStream().locked + typeof new Blob([]).stream; r",
];

/// A lazy page gives what an eager page gives, and then has the same surface.
fn lazy_property_case(src: &'static str) {
    // Boa's heap is thread-local. Keep one pair of pages on it at a time,
    // so collecting earlier cases never consumes a later script's deadline.
    on_big_stack(move || {
        let mut eager = context(true, Limits::default());
        let mut lazy = context(false, Limits::default());
        let want = eager.eval(src);
        // Reading the placeholder's getter only works in the lazy context.
        if !src.starts_with("const g") {
            assert_eq!(lazy.eval(src), want, "{src}");
            touch(&mut lazy);
            touch(&mut eager);
            assert_eq!(shapes(&mut lazy), shapes(&mut eager), "{src}");
        } else {
            assert_eq!(lazy.eval(src), Ok(Value::String("functionfunction".into())));
        }
    });
}

// About 200 pages of two contexts each, a second or more per page in a debug build.
sharded_test!(
    every_lazy_property_installs_and_forwards_on_get_and_set,
    LAZY_PROPERTY_CASES,
    lazy_property_case,
    [
        s0 = 0,
        s1 = 1,
        s2 = 2,
        s3 = 3,
        s4 = 4,
        s5 = 5,
        s6 = 6,
        s7 = 7
    ],
);

/// The pages of `placeholders_the_page_froze_or_sealed_still_serve_the_binding`.
const FROZEN_CASES: &[&str] = &[
    "Object.freeze(Element.prototype); String(document.body.hasPointerCapture(77))",
    "Object.freeze(Element.prototype);document.body.classList='x';document.body.classList[0]",
    "Object.freeze(HTMLImageElement.prototype);String(new Image(12).width)",
    "Object.freeze(HTMLMediaElement.prototype);const media=new Audio();media.volume=.4;String(media.volume)",
    "Object.freeze(HTMLSelectElement.prototype);const s=document.createElement('select');s[0]=new Option('x');s.options[0].text",
    "Object.freeze(HTMLTableElement.prototype);const t=document.createElement('table');t.insertRow();String(t.rows.length)",
    "Object.freeze(Document.prototype);document.implementation.createHTMLDocument('x').title",
    "Object.freeze(HTMLInputElement.prototype);const field=document.createElement('input');field.type='text';field.placeholder='example';field.placeholder+field.type",
    "Object.freeze(HTMLInputElement.prototype);const input=document.createElement('input');input.minLength=2;String(input.validity.valid)+input.minLength",
    "Object.freeze(Element.prototype); document.body.ariaLabel='v'; document.body.ariaLabel",
    "Object.freeze(HTMLDialogElement.prototype);const d=document.createElement('dialog');d.returnValue='v';d.returnValue",
    "Object.freeze(TouchList.prototype); String(new TouchList().item(0))",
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
    "Object.freeze(HTMLCanvasElement.prototype); \
         typeof document.querySelector('canvas').transferControlToOffscreen().getContext('2d')",
    "Object.seal(HTMLCanvasElement.prototype); const c = document.querySelector('canvas'); \
         c.height = 9; c.getAttribute('height') + typeof CanvasGradient",
    "Object.freeze(globalThis); typeof ImageData + typeof new CSSStyleSheet().insertRule",
    "Object.freeze(globalThis); indexedDB = 1; IDBKeyRange = 2; typeof indexedDB.open + typeof IDBKeyRange",
    "Object.seal(globalThis); indexedDB = 1; IDBKeyRange = 2; typeof indexedDB.open + typeof IDBKeyRange",
    "Object.freeze(globalThis); ReadableStream = 1; typeof new ReadableStream().locked + typeof URLPattern",
    "Object.freeze(Blob.prototype); typeof new Blob(['a']).stream().getReader",
    "Object.freeze(globalThis); typeof new Response('x').body.getReader",
];

fn frozen_case(src: &'static str) {
    let mut eager = context(true, Limits::default());
    let mut lazy = context(false, Limits::default());
    assert_eq!(lazy.eval(src), eager.eval(src), "{src}");
}

sharded_test!(
    placeholders_the_page_froze_or_sealed_still_serve_the_binding,
    FROZEN_CASES,
    frozen_case,
    [s0 = 0, s1 = 1, s2 = 2],
);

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
    const arrayIterator = Object.getPrototypeOf([][Symbol.iterator]());
    arrayIterator.next = hit("ArrayIterator.next");
    Object.getPrototypeOf(arrayIterator)[Symbol.iterator] = hit("Iterator.prototype[Symbol.iterator]");
    A.keys = hit("keys"); A.values = hit("values"); A.entries = hit("entries"); A.map = hit("map");
    A.forEach = hit("forEach");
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
    const globals = ["Map", "Proxy", "Document", "HTMLStyleElement", "HTMLLinkElement", "Symbol",
        "URL", "Uint8Array", "ArrayBuffer", "DataView", "Blob"];
    for (let i = 0; i < globals.length; i++) {
        const fake = hit(globals[i]), statics = ["iterator", "asyncIterator", "from", "of", "isView"];
        for (let j = 0; j < statics.length; j++)
            define(fake, statics[j], { __proto__: null, get: hit(globals[i] + "." + statics[j]) });
        globalThis[globals[i]] = fake;
    }
    F.call = hit("call"); F.bind = hit("bind"); F.apply = hit("apply");
    EventTarget.prototype.dispatchEvent = hit("dispatchEvent");
    EventTarget.prototype.addEventListener = hit("addEventListener");
    String.prototype.split = hit("split");
    blob.constructor.prototype.bytes = hit("Blob.bytes"); Number.isFinite = hit("Number.isFinite");
    Math.max = hit("Math.max"); Math.round = hit("Math.round"); Array.isArray = hit("Array.isArray");
    Element.prototype.getBoundingClientRect = hit("getBoundingClientRect");
    Node.prototype.contains = hit("contains"); globalThis.DOMRectReadOnly = hit("DOMRectReadOnly");
    Node.prototype.compareDocumentPosition = hit("compareDocumentPosition");
    Node.prototype.getRootNode = hit("getRootNode"); globalThis.DOMRect = hit("DOMRect");
    Math.min = hit("Math.min");
    // Without an own `prototype`, so that `extends` of a replaced class would call the getter.
    const replaced = ["Event", "EventTarget", "structuredClone", "queueMicrotask", "Promise"];
    for (let i = 0; i < replaced.length; i++) {
        const k = replaced[i], fake = { m() { hits.n++; hits.last = k; throw new Error(k) } }.m;
        define(fake, "prototype", { __proto__: null, get: hit(k + ".prototype") });
        globalThis[k] = fake;
    }
"#;

/// The first uses of `installing_never_calls_page_code`, one per lazy binding.
const TRIGGERS: &[&str] = &[
    "typeof XMLSerializer",
    "typeof DOMTokenList",
    "typeof DOMStringMap",
    "typeof document.body.dataset",
    "typeof document.body.classList",
    "typeof document.createElement('a').hostname",
    "typeof Image",
    "typeof Audio",
    "typeof MediaError",
    "typeof TimeRanges",
    "typeof document.createElement('video').paused",
    "typeof document.createElement('img').naturalWidth",
    "typeof document.createElement('td').rowSpan",
    "typeof document.createElement('table').rows",
    "typeof document.createElement('select').options",
    "typeof document.implementation",
    "typeof document.body.namespaceURI",
    "typeof document.body.inputMode",
    "typeof document.createElement('input').labels",
    "typeof document.createElement('input').type",
    "typeof ValidityState",
    "typeof document.createElement('input').validity",
    "typeof document.body.ariaLabel",
    "typeof document.body.ariaControlsElements",
    "typeof CompositionEvent",
    "typeof document.body.contentEditable",
    "typeof document.designMode",
    "typeof SubmitEvent",
    "typeof ToggleEvent",
    "typeof CommandEvent",
    "typeof document.body.popover",
    "typeof PromiseRejectionEvent",
    "typeof Touch",
    "typeof TouchEvent",
    "typeof TouchList",
    "document.body.hasPointerCapture(77)",
    "typeof document.pointerLockElement",
    "typeof DataTransfer",
    "typeof DragEvent",
    "typeof ClipboardEvent",
    "typeof document.body.draggable",
    "typeof FileList",
    "typeof Notification",
    "typeof navigator.geolocation",
    "typeof fetch",
    "typeof Headers",
    "typeof Request",
    "typeof new Response('x').body",
    "typeof FormData",
    "typeof FormDataEvent",
    "typeof CustomElementRegistry",
    "typeof customElements",
    "typeof PerformanceObserver",
    "typeof PerformanceNavigationTiming",
    "performance.getEntries()",
    "typeof visualViewport.width",
    "typeof VisualViewport",
    "typeof DOMRectList",
    // This bare realm has no layout lease. A layout read installs
    // the binding before the native query reports InvalidStateError.
    "try { void scrollX; throw 1 } catch(e) { if(e.name!=='InvalidStateError') throw e }",
    "try { void canvas.clientWidth; throw 1 } catch(e) { if(e.name!=='InvalidStateError') throw e }",
    "typeof DOMMatrix",
    "typeof DOMPoint",
    "typeof DOMQuad",
    "typeof FontFace",
    "typeof FontFaceSet",
    "typeof document.fonts",
    "typeof requestIdleCallback",
    "typeof IdleDeadline",
    "cancelIdleCallback(1)",
    "__lodeFonts()",
    "__lodeIdle()",
    "typeof CSSGroupingRule",
    "typeof CSSSupportsRule",
    "typeof CSSLayerBlockRule",
    "typeof CSSLayerStatementRule",
    "typeof CSSContainerRule",
    "typeof CSSPageRule",
    "typeof OffscreenCanvas",
    "typeof OffscreenCanvasRenderingContext2D",
    "typeof canvas.transferControlToOffscreen",
    "typeof canvas.transferControlToOffscreen()",
    "typeof ImageData",
    "typeof CanvasGradient",
    "typeof canvas.getContext",
    "canvas.getContext('2d')",
    "canvas.toDataURL()",
    "typeof canvas.width",
    "canvas.height = 2",
    "window.CanvasRenderingContext2D = 1",
    "typeof CSSStyleSheet",
    "typeof CSSRule.STYLE_RULE",
    "HTMLStyleElement.prototype.sheet = 1",
    "HTMLLinkElement.prototype.sheet = 1",
    "Document.prototype.styleSheets = 1",
    "typeof indexedDB",
    "typeof IDBKeyRange",
    "window.IDBRequest = 1",
    "typeof URLPattern",
    "typeof URLPattern.prototype.exec",
    "window.TextDecoderStream = 1",
    "typeof ReadableStream",
    "typeof ReadableStreamBYOBReader",
    "typeof TextTrack",
    "typeof Sanitizer",
    "typeof ReportingObserver",
    "typeof TrustedHTML",
    "typeof CSSTransformValue",
    "typeof CSS.px",
    "typeof CSSMathSum",
    "typeof canvas.attributeStyleMap",
    "typeof canvas.computedStyleMap()",
    "typeof Gamepad",
    "typeof SpeechSynthesis",
    "typeof navigator.getGamepads",
    "typeof DecompressionStream",
    "typeof XPathResult",
    "typeof NamedNodeMap",
    "typeof Attr",
    "typeof canvas.attributes",
    "typeof Intl",
    "typeof blob.stream",
    "blob.stream()",
    "blob.constructor.prototype.stream = 1",
    "typeof ResizeObserver",
    "typeof TreeWalker",
    "typeof MediaQueryList",
    "typeof CSS.highlights",
    "typeof Range",
    "typeof document.createRange().collapsed",
    "typeof FileReader",
    "typeof ProgressEvent",
    "typeof __lodeProgressEvent('load')",
    "typeof XMLHttpRequest",
    "typeof MessageEvent",
    "typeof EventSource",
    "typeof WebSocket",
    "typeof navigator.locks",
    "typeof TaskSignal",
    "typeof scheduler",
    "typeof crypto.subtle",
    "typeof CryptoKey",
    "typeof navigator.clipboard",
    "typeof navigator.permissions",
    "typeof document.fullscreenElement",
    "typeof navigator.userActivation",
    "typeof ClipboardItem",
    "window.IntersectionObserver = 1",
    "__lodeLayoutObservers()",
    "typeof trustedTypes",
    // A sink reads the brand through the binding's private record.
    "document.createElement('div').innerHTML = trustedTypes.emptyHTML",
    "Function(trustedTypes.createPolicy('h', {createScript: s => s}).createScript('1'))()",
    "typeof Animation",
    "typeof document.timeline",
    "typeof CSSAnimation",
    "typeof CSSTransition",
];

/// The first use `trigger` installs its binding without calling the page's replacements.
fn trigger_case(trigger: &'static str) {
    // Each trigger is a fresh page. Like the surface comparison above,
    // give it its own Boa heap so collection of earlier pages cannot
    // consume this page's script deadline.
    on_big_stack(move || {
        let mut c = context(false, Limits::default());
        c.eval(
            "globalThis.canvas = document.querySelector('canvas'); \
             globalThis.blob = new Blob(['x']); 1",
        )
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
                    typeof CSSRule === 'function' && CSSRule.name === 'CSSRule' && \
                    typeof IDBKeyRange === 'function' && IDBKeyRange.name === 'IDBKeyRange' && \
                    typeof URLPattern === 'function' && URLPattern.name === 'URLPattern' && \
                    typeof ReadableStream === 'function' && ReadableStream.name === 'ReadableStream'"
            ),
            Ok(Value::Bool(true)),
            "{trigger}"
        );
        assert_eq!(c.eval("hits.n"), Ok(Value::Number(0.0)), "{trigger}");
    });
}

sharded_test!(
    installing_never_calls_page_code,
    TRIGGERS,
    trigger_case,
    [s0 = 0, s1 = 1, s2 = 2, s3 = 3],
);

#[test]
fn an_install_that_fails_runs_again_and_leaves_no_partial_surface() {
    on_big_stack(|| {
        let mut eager = context(true, Limits::default());
        touch(&mut eager);
        let limits = Limits {
            recursion_limit: 256,
            ..Limits::default()
        };
        let mut lazy = context(false, limits);
        // The deepest call that still fits the recursion limit without the binding...
        let declare = "function plain(n) { return n ? plain(n - 1) : 1 } \
                       function touch(n) { return n ? touch(n - 1) : typeof ImageData } 1";
        lazy.eval(declare).unwrap();
        eager.eval(declare).unwrap();
        let deepest = crate::deepest_call(|source| lazy.eval(source));
        // ... fails there when it has to install it (the install needs frames of its own), and
        // the install runs again, completely, from a shallower call.
        assert!(matches!(
            lazy.eval(&format!("touch({deepest})")),
            Err(JsError::Thrown(m)) if m.starts_with("RangeError")
        ));
        let mut ok = None;
        for k in (0..deepest).rev() {
            if let Ok(v) = lazy.eval(&format!("touch({k})")) {
                ok = Some(v);
                break;
            }
        }
        assert_eq!(ok, Some(Value::String("function".into())));
        touch(&mut lazy);
        assert_eq!(shapes(&mut lazy), shapes(&mut eager));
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

#[test]
fn gamepad_exposure_requires_a_secure_context_even_after_voice_delivery() {
    on_big_stack(|| {
        for eager in [false, true] {
            let mut c = page_with_security(eager, Limits::default(), false);
            let probe = r#"["Gamepad" in window,"GamepadEvent" in window,
                "GamepadButton" in window,"GamepadHapticActuator" in window,
                "getGamepads" in navigator,typeof speechSynthesis.speak].join()"#;
            assert_eq!(
                text(&mut c, probe),
                "false,false,false,false,false,function"
            );
            c.eval("__lodeDeviceChange(true);__lodeDeviceChange(false);true")
                .unwrap();
            assert_eq!(
                text(&mut c, probe),
                "false,false,false,false,false,function"
            );
            let mut c = page_with_security(eager, Limits::default(), true);
            assert_eq!(text(&mut c, probe), "true,true,true,true,true,function");
            assert_eq!(text(&mut c, "String(navigator.getGamepads().length)"), "0");
        }
    });
}

#[test]
fn web35_task_priority_reentry() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
const c=new TaskController(),other=new TaskController();
let caught="",prior="";
c.signal.onprioritychange=e=>{
    prior=e.previousPriority;
    c.signal.onprioritychange=null;
    try{c.setPriority("user-blocking")}catch(err){caught=err.name}
    other.setPriority("background");
};
c.setPriority("background");
ok(caught==="NotAllowedError"&&prior==="user-visible","dispatch guard");
ok(c.signal.priority==="background"&&other.signal.priority==="background","per signal");
c.setPriority("user-blocking");
ok(c.signal.priority==="user-blocking","cleared");
throws("TypeError",()=>new TaskController({priority:null}));
"###,
        )
        .unwrap();
    });
}

#[test]
fn typed_factories_keep_their_names_order_and_units() {
    on_big_stack(|| {
        let mut eager = context(true, Limits::default());
        let mut lazy = context(false, Limits::default());
        let names = "Object.keys(CSS).filter(k=>!/^(highlights|supports|escape|registerProperty)$/.test(k)).join(',')";
        let before = text(&mut eager, names);
        assert_eq!(text(&mut lazy, names), before);
        let use_units = r#"Object.keys(CSS).filter(k=>!/^(highlights|supports|escape|registerProperty)$/.test(k)).map(k=>CSS[k](1).unit).join(',')"#;
        assert_eq!(text(&mut eager, use_units), before.to_lowercase());
        assert_eq!(text(&mut lazy, use_units), before.to_lowercase());
        assert_eq!(text(&mut lazy, names), before);
    });
}

#[test]
fn text_stream_attributes_are_branded_and_keep_the_original_codec() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
            function ok(test){if(!test)throw Error("text stream")}
            const original=TextDecoder.prototype;
            Object.defineProperty(original,"encoding",{get(){throw Error("public getter")}});
            class Child extends TextDecoderStream {}
            const d=new Child("latin1",{fatal:true,ignoreBOM:true}),e=new TextEncoderStream();
            ok(TextDecoderStream.length===0&&d.encoding==="windows-1252"&&d.fatal&&d.ignoreBOM);
            ok(d instanceof Child&&e.encoding==="utf-8");
            for(const [ctor,instance,other] of [[TextDecoderStream,d,e],[TextEncoderStream,e,d]]){
                for(const name of ["encoding","readable","writable"]){
                    const desc=Object.getOwnPropertyDescriptor(ctor.prototype,name);
                    ok(desc.get.name==="get "+name&&desc.enumerable&&desc.configurable);
                    ok(!Object.hasOwn(instance,name)&&desc.get.call(instance)===instance[name]);
                    let denied=false;
                    try{desc.get.call(other)}catch(error){denied=error instanceof TypeError}
                    ok(denied);
                }
            }
            "###,
        )
        .unwrap();
    });
}

#[test]
fn web37_headers_iterator() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
let reads=0, closed=false;
const init={get [Symbol.iterator](){reads++;return function*(){
    ok(this===init,"receiver");
    try{yield ["x","a"];yield ["x"]}finally{closed=true}
}}};
throws("TypeError",()=>new Headers(init));
ok(reads===1&&closed,"single lookup and iterator close");
const record=Object.defineProperty({x:"b"},Symbol.iterator,{value:null});
ok(new Headers(record).get("x")==="b","record");
throws("TypeError",()=>new Headers({x:"b",[Symbol.iterator]:null}));
let touched=false;
throws("TypeError",()=>new Headers({get ["☃"](){touched=true}}));
throws("TypeError",()=>new Headers({get [Symbol.toStringTag](){touched=true}}));
ok(!touched,"convert keys before reading values");
const changing={get a(){delete this.b;return "A"},b:"B"};
ok(!new Headers(changing).has("b"),"read descriptors in order");
const h=new Headers({x:" \r\n\t\xa0v\x01\xa0\n "});
ok(h.get("x")==="\xa0v\x01\xa0","only strip HTTP whitespace");
for(const bad of ["a\rb","a\nb","a\0b","☃"])throws("TypeError",()=>h.set("x",bad));
throws("TypeError",()=>new Headers(Array(129).fill(["a","b"])));
throws("TypeError",()=>h.set("x","a".repeat(65536)));
"###,
        )
        .unwrap();
    });
}

#[test]
fn fetch_pair_iterators_have_independent_brands_and_read_the_live_list() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
const proto=Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()));
const headers=new Headers(),form=new FormData();
for(const [list,name,other] of [[headers,"Headers",form],[form,"FormData",headers]]){
    const it=list.entries(),p=Object.getPrototypeOf(it);
    ok(list.entries===list[Symbol.iterator]&&it[Symbol.iterator]()===it,"identity");
    ok(Object.getPrototypeOf(p)===proto&&Object.keys(p).join()==="next","prototype");
    ok(String(it)==="[object "+name+" Iterator]","tag");
    let failed=false;
    try { p.next.call(other.keys()) } catch(e) { failed=e instanceof TypeError }
    ok(failed&&it.next().done,"brand and empty list");
    list.append("a","first");
    const pair=it.next().value;
    pair[1]="changed";
    ok(list.get("a")==="first"&&it.next().done,"snapshot");
    list.append("b","second");
    ok(it.next().value.join()==="b,second","live list");
}
"###,
        )
        .unwrap();
    });
}

#[test]
fn regression_font_set_iteration() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
const set=document.fonts,one=new FontFace("One","url(a)"),
    two=new FontFace("Two","url(b)"),three=new FontFace("Three","url(c)");
set.add(one);set.add(two);
const receiver={},seen=[];
set.forEach(function(value,key,owner){
    ok(value===key&&this===receiver&&owner===set,"receiver");
    seen.push(value.family);
    if(value===one){set.delete(two);set.add(three)}
},receiver);
ok(seen.join()==="One,Three",seen.join());
ok(three.status==="unloaded","no load");
"###,
        )
        .unwrap();
    });
}

#[test]
fn unused_idle_and_font_delivery_does_not_install_the_bindings() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        let pending = r#"["IdleDeadline","FontFace"].map(k=>
            typeof Object.getOwnPropertyDescriptor(globalThis,k).get==="function").join()"#;
        assert!(!c.deliver_fonts().unwrap());
        assert!(!c.deliver_idle(std::time::Instant::now()).unwrap());
        assert_eq!(c.eval(pending), Ok(Value::String("true,true".into())));
        c.eval("globalThis.called=false; requestIdleCallback(d=>{called=d instanceof IdleDeadline}); __lodeIdle()").unwrap();
        assert_eq!(c.eval("called"), Ok(Value::Bool(false)));
        assert!(c.pending_idle());
        assert!(
            c.deliver_idle(std::time::Instant::now() + std::time::Duration::from_secs(2))
                .unwrap()
        );
        assert_eq!(c.eval("called"), Ok(Value::Bool(true)));
        assert!(!c.pending_idle());
        assert_eq!(c.eval(pending), Ok(Value::String("false,true".into())));
        assert_eq!(
            c.eval("document.fonts instanceof FontFaceSet"),
            Ok(Value::Bool(true))
        );
        assert_eq!(c.eval(pending), Ok(Value::String("false,false".into())));
    });
}

#[test]
fn web37_request_options() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        use lode_js::dom::navigation::{Navigation, Position};
        let url = url::Url::parse("https://example.org/").unwrap();
        let position = Position {
            index: 0,
            length: 1,
            state: None,
            manual: false,
        };
        let nav = Navigation::new(url, position, |_, u| u.clone(), |_, _| true, |_, _, _| {});
        page.0
            .js_mut()
            .attach_navigation(Rc::new(RefCell::new(nav)))
            .unwrap();
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
const r=new Request("https://example.org/",{keepalive:true});
let reads=0;
ok(new Request(r).keepalive,"inherited");
ok(!new Request(r,{get keepalive(){reads++;return null}}).keepalive&&reads===1,"explicit null");
ok(new Request(r,{duplex:{toString(){reads++;return "half"}}}).duplex==="half"&&reads===2,"enum");
throws("TypeError",()=>new Request(r,{duplex:"full"}));
"###,
        )
        .unwrap();
    });
}

#[test]
fn css_and_canvas_install_geometry_only_when_they_need_a_matrix() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        let pending =
            "typeof Object.getOwnPropertyDescriptor(globalThis,'DOMMatrix').get==='function'";
        assert_eq!(
            c.eval(r#"CSS.supports("display","block") && CSS.escape("a b")==="a\\ b""#),
            Ok(Value::Bool(true))
        );
        c.eval("globalThis.ctx=document.querySelector('canvas').getContext('2d'); CSS.px(1); 1")
            .unwrap();
        assert_eq!(c.eval(pending), Ok(Value::Bool(true)));
        c.eval(
            "delete window.DOMMatrix; globalThis.DOMMatrix=function(){throw Error('replaced')}; 1",
        )
        .unwrap();
        assert_eq!(
            c.eval("ctx.getTransform().isIdentity"),
            Ok(Value::Bool(true))
        );
        assert_eq!(
            c.eval("new CSSTranslate(CSS.px(2),CSS.px(1)).toMatrix().e"),
            Ok(Value::Number(2.0))
        );
        assert_eq!(
            c.eval("ctx.getTransform() instanceof DOMMatrix"),
            Ok(Value::Bool(false))
        );
    });
}

#[test]
fn web_crypto_is_secure_only_and_remains_on_the_original_crypto_object() {
    on_big_stack(|| {
        for eager in [true, false] {
            let mut plain = page_with_security(eager, Limits::default(), false);
            assert_eq!(
                text(
                    &mut plain,
                    r#"[typeof CryptoKey, typeof SubtleCrypto, "subtle" in crypto,
                typeof crypto.getRandomValues].join()"#
                ),
                "undefined,undefined,false,function"
            );
            let mut c = context(eager, Limits::default());
            assert_eq!(
                text(
                    &mut c,
                    r#"
                const secureCrypto=crypto;
                Object.defineProperty(globalThis,"crypto",{get(){throw Error("replaced global")}});
                const service=secureCrypto.subtle;
                [service===secureCrypto.subtle,service instanceof SubtleCrypto,typeof CryptoKey,
                    Reflect.deleteProperty(secureCrypto,"subtle"),typeof secureCrypto.subtle,
                    Reflect.set(secureCrypto,"subtle",3)].join()
            "#
                ),
                "true,true,function,true,object,false"
            );
        }
    })
}

#[test]
fn host_accessors_survive_freezing_and_reject_writes_before_first_use() {
    on_big_stack(|| {
        for eager in [false, true] {
            let mut c = context(eager, Limits::default());
            assert_eq!(
                text(
                    &mut c,
                    r#"
                const nav=navigator;
                const keys=["clipboard","permissions","userActivation"];
                let protectedCount=0;
                for (const k of keys) {
                    if(!Object.hasOwn(nav,k) && !Reflect.set(nav,k,null))protectedCount++;
                }
                Object.freeze(nav);
                Object.freeze(Navigator.prototype);
                Object.defineProperty(globalThis,"navigator",{get(){throw Error("replaced navigator")}});
                [protectedCount,typeof nav.clipboard.readText,typeof nav.permissions.query,
                    nav.userActivation.isActive,document.fullscreenElement===null,
                    Object.hasOwn(document,"fullscreenEnabled"),
                    Reflect.set(document,"fullscreenElement",42)].join()
            "#
                ),
                "3,function,function,false,true,false,false"
            );
        }
    })
}

#[test]
fn unused_timings_stay_native_and_a_late_observer_gets_only_requested_history() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.record_timing("a", "script");
        c.record_timing("first-paint", "paint");
        c.record_timing("loadEventEnd", "milestone");
        assert!(c.flush_timeline().is_none());
        let pending =
            r#"typeof Object.getOwnPropertyDescriptor(globalThis,"PerformanceObserver").get"#;
        assert_eq!(c.eval(pending), Ok(Value::String("function".into())));
        c.eval(
            r#"
            const saved=performance.getEntriesByName;
            delete Performance.prototype.getEntriesByName;
            Object.freeze(Performance.prototype);
            let got=[];
            const obs=new PerformanceObserver(list=>{
                list.list=[];
                got.push(list.getEntries().map(e=>e.name).join());
            });
            obs.callback=()=>got.push("replaced");
            obs.observe({type:"resource"});
            obs.observe({type:"paint",buffered:true});
        "#,
        )
        .unwrap();
        assert_eq!(
            c.eval("got.join()"),
            Ok(Value::String("first-paint".into()))
        );
        c.record_timing("b", "script");
        c.flush_timeline().unwrap().unwrap();
        assert_eq!(
            c.eval("got.join()"),
            Ok(Value::String("first-paint,b".into()))
        );
        assert_eq!(
            c.eval("saved('a').length===1 && !('getEntriesByName' in performance)"),
            Ok(Value::Bool(true))
        );
    });
}

#[test]
fn performance_observer_converts_options_once_and_bounds_registration() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let result = text(
            &mut page,
            r#"(()=>{
            const obs=new PerformanceObserver(()=>{});
            let n=0, closed=false;
            const err=fn=>{try{fn()}catch(e){return e.name}};
            const brand=err(()=>obs.observe.call({}, {type:"paint"}));
            const limit=err(()=>obs.observe({entryTypes:(function*(){
                try{for(let i=0;i<130;i++)yield "mark"}finally{closed=true}
            })()}));
            obs.observe({get type(){n++;return "mark"}, get buffered(){n++;return false}});
            performance.mark("a");
            const count=obs.takeRecords().length;
            const mode=err(()=>obs.observe({entryTypes:["mark"]}));
            obs.disconnect();
            obs.observe({entryTypes:["mark"]});
            return [brand,limit,closed,n,count,mode].join();
        })()"#,
        );
        assert_eq!(
            result,
            "TypeError,QuotaExceededError,true,2,1,InvalidModificationError"
        );
    });
}

#[test]
fn timeline_limits_and_reentrant_delivery_apply_to_current_registrations() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
            let log=[];
            const empty=new PerformanceObserver(()=>{});
            const first=new PerformanceObserver(()=>{
                first.disconnect();
                second.disconnect();
                second.observe({type:"mark"});
                performance.mark("next");
            });
            const second=new PerformanceObserver(list=>log.push(list.getEntries()[0].name));
            first.observe({type:"mark"});
            second.observe({type:"mark"});
            for(let i=0;i<62;i++)new PerformanceObserver(()=>{}).observe({type:"paint"});
            empty.observe({type:"unsupported"});
            try{empty.observe({type:"measure"})}catch(e){log.push(e.name)}
            Map.prototype.forEach=()=>{throw 0};
            WeakMap.prototype.get=()=>{throw 0};
            globalThis.queueMicrotask=()=>{throw 0};
            performance.mark("old");
        "#,
        )
        .unwrap();
        assert_eq!(
            c.eval("log.join()"),
            Ok(Value::String("QuotaExceededError,next".into()))
        );
        c.eval(
            r#"
            performance.setResourceTimingBufferSize(1);
            performance.addEventListener("resourcetimingbufferfull",()=>log.push("listener"));
            performance.onresourcetimingbufferfull=()=>log.push("handler");
            EventTarget.prototype.dispatchEvent=()=>{throw 0};
        "#,
        )
        .unwrap();
        c.record_timing("a", "script");
        c.record_timing("b", "script");
        c.flush_timeline().unwrap().unwrap();
        assert_eq!(
            c.eval("log.join()"),
            Ok(Value::String(
                "QuotaExceededError,next,listener,handler".into()
            ))
        );
    });
}

#[test]
fn normal_creation_clone_adoption_and_form_reset_do_not_install_the_registry() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        let pending = r#"typeof Object.getOwnPropertyDescriptor(globalThis,"customElements").get"#;
        c.eval(
            r#"
            const create=document.createElement.bind(document);
            const el=create("x-original"), clone=el.cloneNode.bind(el);
            const imported=document.importNode(el);
            document.body.appendChild(document.adoptNode(el));
            create("form").reset();
            class Original extends HTMLElement {}
            Object.freeze(HTMLElement.prototype);
            Object.freeze(Document.prototype);
            Object.freeze(Node.prototype);
            __lodeCustom();
        "#,
        )
        .unwrap();
        assert_eq!(c.eval(pending), Ok(Value::String("function".into())));
        c.eval(
            r#"
            customElements.define("x-original",Original);
            customElements.upgrade(imported);
        "#,
        )
        .unwrap();
        assert_eq!(c.eval("el instanceof Original && imported instanceof Original && clone() instanceof Original && create('x-original') instanceof Original"),Ok(Value::Bool(true)));
        assert_eq!(c.eval(pending), Ok(Value::String("undefined".into())));
    });
}

#[test]
fn web36_xhr_byte_arguments() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
const x=new XMLHttpRequest();
throws("TypeError",()=>x.getResponseHeader());
throws("TypeError",()=>x.getResponseHeader("☃"));
throws("TypeError",()=>x.setRequestHeader("A","☃"));
throws("InvalidStateError",()=>x.setRequestHeader("A","ok"));
let order="";
throws("NotSupportedError",()=>x.open({toString(){order+="m";return "GET"}},
    {toString(){order+="u";return "https://example.test/"}},false));
ok(order==="mu"&&x.readyState===0,"order and sync denial");
throws("TypeError",()=>x.open("G☃T","https://example.test/"));
"###,
        )
        .unwrap();
    });
}

#[test]
fn regression_response_init() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
const r=new Response(null,{status:65737.9,statusText:"café"});
ok(r.status===201&&r.clone().statusText==="café","ByteString");
ok(Response.json({}, {status:202.5,statusText:null}).statusText==="null","json");
throws("RangeError",()=>new Response(null,{status:null}));
for(const statusText of ["\n","\x7f","Ā",Symbol()])throws("TypeError",()=>new Response(null,{statusText}));
throws("TypeError",()=>new Response(null,1));
"###,
        )
        .unwrap();
    });
}

#[test]
fn the_fetch_surface_waits_for_a_consumer_and_shares_an_installer_with_xhr() {
    on_big_stack(|| {
        for trigger in [
            "typeof XMLHttpRequest",
            "typeof FormData",
            "typeof fetch",
            "new Response('x').status",
            "typeof Headers",
        ] {
            let mut page = context(false, Limits::default());
            let c = page.0.js_mut();
            let pending = r#"typeof Object.getOwnPropertyDescriptor(globalThis,"Request").get"#;
            c.eval("new AbortController().abort(); new Blob([]); new URLSearchParams(); 1")
                .unwrap();
            assert_eq!(c.eval(pending), Ok(Value::String("function".into())));
            c.eval(trigger).unwrap();
            assert_eq!(
                c.eval(pending),
                Ok(Value::String("undefined".into())),
                "{trigger}"
            );
        }
    });
}

#[test]
fn a_formdata_event_uses_the_real_event_and_reads_its_init_once() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let result = text(
            &mut page,
            r#"(()=>{
            const data=new FormData(), form=document.createElement("form");
            const other=new FormData();
            let n=0,calls=0,seen="";
            const one=new FormDataEvent("formdata",{get formData(){return ++n===1?data:other}});
            form.addEventListener("formdata",e=>{
                seen=String(e instanceof FormDataEvent && e.bubbles && e.formData instanceof FormData);
                e.formData.append("test","ok");
            });
            Object.setPrototypeOf(FormDataEvent,class extends Event {
                constructor(...args){super(...args);calls++}
            });
            const built=new FormData(form);
            return [n,one.formData===data,calls,seen,built.get("test")].join();
        })()"#,
        );
        assert_eq!(result, "1,true,0,true,ok");
    });
}

#[test]
fn the_picker_and_secure_device_apis_install_independently() {
    on_big_stack(|| {
        for secure in [false, true] {
            let mut page = page_with_security(false, Limits::default(), secure);
            let c = page.0.js_mut();
            let pending =
                r#"typeof Object.getOwnPropertyDescriptor(globalThis,"Notification")?.get"#;
            let file = r#"typeof Object.getOwnPropertyDescriptor(globalThis,"FileList").get"#;
            let initial = if secure { "function" } else { "undefined" };
            assert_eq!(c.eval(pending), Ok(Value::String(initial.into())));
            assert_eq!(c.eval(file), Ok(Value::String("function".into())));
            c.eval(
                r#"
                const input=document.createElement("input");
                input.type="file";
                Object.freeze(HTMLInputElement.prototype);
                Object.freeze(navigator);
                const picked=input.files;
            "#,
            )
            .unwrap();
            assert_eq!(
                c.eval("picked instanceof FileList && picked.item(0)===null && input.value===''"),
                Ok(Value::Bool(true))
            );
            assert_eq!(c.eval(file), Ok(Value::String("undefined".into())));
            assert_eq!(c.eval(pending), Ok(Value::String(initial.into())));
            assert_eq!(c.eval("typeof Notification==='function' && typeof navigator.geolocation.watchPosition==='function'"),Ok(Value::Bool(secure)));
            if !secure {
                assert_eq!(c.eval("!('geolocation' in navigator || 'vibrate' in navigator || 'share' in navigator || 'canShare' in navigator)"),Ok(Value::Bool(true)));
            }
        }
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval("void navigator.geolocation").unwrap();
        assert_eq!(
            c.eval("typeof Object.getOwnPropertyDescriptor(globalThis,'FileList').get"),
            Ok(Value::String("function".into()))
        );
    });
}

#[test]
fn named_control_access_activates_only_the_local_collection_binding() {
    on_big_stack(|| {
        let mut a = context(false, Limits::default());
        let mut b = context(false, Limits::default());
        let pending = "typeof Object.getOwnPropertyDescriptor(globalThis,'Option').get";
        assert_eq!(text(&mut a, pending), "function");
        assert_eq!(
            text(
                &mut a,
                "const s=document.createElement('select');s.length=1;String(s.selectedIndex)"
            ),
            "0"
        );
        assert_eq!(text(&mut a, pending), "function");
        assert_eq!(text(&mut a, "String(s[0]===s.firstChild)"), "true");
        assert_eq!(text(&mut a, pending), "undefined");
        assert_eq!(text(&mut b, pending), "function");
        assert_eq!(
            text(
                &mut b,
                "const f=document.createElement('form');f.innerHTML='<input name=x>';String(f.x===f.firstChild)"
            ),
            "true"
        );
        assert_eq!(text(&mut b, pending), "undefined");
    });
}

#[test]
fn saved_accessors_retain_the_original_binding_and_receiver() {
    on_big_stack(|| {
        for eager in [true, false] {
            let mut c = context(eager, Limits::default());
            assert_eq!(
                text(
                    &mut c,
                    r#"
                const E=Element.prototype,a=document.body,b=a.firstChild;
                const desc=k=>Object.getOwnPropertyDescriptor(E,k);
                const attrs=desc("attributes").get, label=desc("ariaLabel");
                const trap=()=>{throw Error("unexpected page hook")};
                Object.defineProperty(E,"ariaLabel",{get:trap,set:trap});
                delete E.attributes;
                label.set.call(a,"one");
                label.set.call(b,"two");
                const map=attrs.call(a);
                [label.get.call(a),label.get.call(b),map["aria-label"].value,
                    desc("ariaLabel").get===trap,!desc("attributes")].join()
            "#
                ),
                "one,two,one,true,true"
            );
            // Call both originals after the deferred descriptor installation.
            assert_eq!(
                text(
                    &mut c,
                    r#"
                let errors=0;
                for(const fn of [attrs,label.get,label.set]){
                    try{fn.call({},"bad")}catch(e){if(e.name==="TypeError")errors++}
                }
                label.set.call(a,"three");
                [attrs.call(a)===map, label.get.call(a), label.get.call(b),
                    desc("ariaLabel").set===trap,!desc("attributes"),errors].join()
            "#
                ),
                "true,three,two,true,true,3"
            );
        }
    });
}

#[test]
fn replacing_half_an_accessor_preserves_the_other_half() {
    on_big_stack(|| {
        for eager in [true, false] {
            let mut c = context(eager, Limits::default());
            assert_eq!(
                text(
                    &mut c,
                    r#"
                const p=Element.prototype, el=document.body;
                const label=Object.getOwnPropertyDescriptor(p,"ariaLabel");
                const role=Object.getOwnPropertyDescriptor(p,"role");
                let seen="";
                function write(v){seen=v}
                function read(){return "page"}
                Object.defineProperty(p,"ariaLabel",{set:write});
                Object.defineProperty(p,"role",{get:read});
                el.setAttribute("aria-label","first");
                [el.ariaLabel,el.role].join()
            "#
                ),
                "first,page"
            );
            assert_eq!(
                text(
                    &mut c,
                    r#"
                el.ariaLabel="page write";
                el.role="button";
                label.set.call(el,"original");
                [el.ariaLabel,seen,role.get.call(el),el.role].join()
            "#
                ),
                "original,page write,button,page"
            );
        }
    });
}

#[test]
fn a_wrapped_getter_can_delegate_after_the_first_script() {
    on_big_stack(|| {
        for eager in [true, false] {
            let mut c = context(eager, Limits::default());
            assert_eq!(
                text(
                    &mut c,
                    r#"
                const p=Element.prototype, el=document.body;
                const get=Object.getOwnPropertyDescriptor(p,"attributes").get;
                el.title="start";
                const initial=get.call(el);
                initial.title.value
            "#
                ),
                "start"
            );
            assert_eq!(
                text(
                    &mut c,
                    r#"
                let calls=0;
                Object.defineProperty(p,"attributes",{get(){
                    if(++calls>1)throw Error("reentered");
                    return get.call(this);
                }});
                el.title="after";
                const map=el.attributes;
                [initial===map,map.title.value,calls].join()
            "#
                ),
                "true,after,1"
            );
        }
    });
}

#[test]
fn resource_timing_refills_with_the_original_entries_after_a_listener_grows_the_buffer() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
          const seen=[], notices=[];
          performance.setResourceTimingBufferSize(1);
          const observer=new PerformanceObserver(l=>seen.push(...l.getEntries()));
          observer.observe({type:"resource"});
          performance.addEventListener("resourcetimingbufferfull",()=>{
              notices.push(performance.getEntriesByType("resource").length);
              performance.setResourceTimingBufferSize(3);
          });
        "#,
        )
        .unwrap();
        for name in ["a", "b", "c"] {
            c.record_timing(name, "script");
        }
        c.flush_timeline().unwrap().unwrap();
        assert_eq!(
            c.eval(
                r#"
          const saved=performance.getEntriesByType("resource");
          notices.join()==="1" && seen.length===3 && saved.length===3 &&
          saved.every((v,i)=>v===seen[i]) && saved.map(v=>v.name).join()==="a,b,c"
        "#
            ),
            Ok(Value::Bool(true))
        );
    });
}

#[test]
fn resource_timing_clear_in_the_handler_preserves_waiting_records_in_order() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
          const received=[];
          const names=()=>performance.getEntriesByType("resource").map(e=>e.name).join();
          performance.setResourceTimingBufferSize(1);
          performance.onresourcetimingbufferfull=()=>{
              received.push(names());
              performance.clearResourceTimings();
          };
        "#,
        )
        .unwrap();
        for name in ["one", "two", "three"] {
            c.record_timing(name, "img");
        }
        c.flush_timeline().unwrap().unwrap();
        assert_eq!(
            c.eval("received.join()+'|'+names()"),
            Ok(Value::String("one,two|three".into()))
        );
    });
}

#[test]
fn resource_timing_stops_without_progress_and_allows_the_next_overflow_to_notify() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
          let notices=0;
          performance.setResourceTimingBufferSize(0);
          performance.onresourcetimingbufferfull=()=>{++notices};
        "#,
        )
        .unwrap();
        for name in ["first", "next"] {
            c.record_timing(name, "script");
            c.flush_timeline().unwrap().unwrap();
        }
        assert_eq!(
            c.eval("notices===2 && !performance.getEntriesByType('resource').length"),
            Ok(Value::Bool(true))
        );
    });
}

#[test]
fn user_timing_queries_and_observer_options_convert_in_order_before_registration() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(r#"
            const order=[], rejects=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
            const asKey=(v)=>({toString(){order.push(v);return v}});
            let passed=false;
            const obs=new PerformanceObserver(list=>{
                passed=list.getEntriesByName("a","mark").length===1 &&
                    rejects(()=>list.getEntriesByName()) && rejects(()=>list.getEntriesByType(Symbol()));
            });
            obs.observe({
                get type(){order.push("type");return "mark"},
                get entryTypes(){order.push("types");return undefined},
                get buffered(){order.push("buffered");return false}
            });
            performance.mark("a");
            performance.getEntriesByName(asKey("a"),asKey("mark"));
            const errors=[()=>obs.observe({type:Symbol()}),
                ()=>performance.getEntriesByName(),()=>performance.getEntriesByType(),
                ()=>performance.setResourceTimingBufferSize(),()=>performance.setResourceTimingBufferSize(1n),
                ()=>performance.getEntriesByType(Symbol())].every(rejects);
        "#).unwrap();
        assert_eq!(
            c.eval("order.join()+'|'+passed+'|'+errors"),
            Ok(Value::String("buffered,types,type,a,mark|true|true".into()))
        );
    });
}

#[test]
fn user_timing_sequence_conversion_precedes_type_and_does_not_replace_a_registration_on_error() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        assert_eq!(
            c.eval(
                r#"
          const events=[], observer=new PerformanceObserver(()=>{});
          observer.observe({entryTypes:["measure"]});
          try{
              observer.observe({
                  get entryTypes(){return [{toString(){events.push("item");return "mark"}}]},
                  get type(){events.push("type");throw new Error("stop")}
              });
          }catch(e){events.push(e.message)}
          try{observer.observe({entryTypes:"mark"})}catch(e){events.push(e.name)}
          performance.mark("only a mark");
          performance.measure("still observed");
          events.push(observer.takeRecords().map(e=>e.name).join());
          events.join()
        "#
            ),
            Ok(Value::String(
                "item,type,stop,TypeError,still observed".into()
            ))
        );
    });
}

#[test]
fn web37_message_event_strings() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
let log="";
const e=new MessageEvent("message",{get data(){log+="d"},get lastEventId(){log+="i";return "\ud800"},get origin(){log+="o";return "\ud800"}});
ok(log==="dio"&&e.origin==="\ufffd"&&e.lastEventId==="\ud800","strings");
ok(new MessageEvent("message",{origin:null}).origin==="null","null");
throws("TypeError",()=>new MessageEvent("message",{lastEventId:Symbol()}));
"###,
        )
        .unwrap();
    });
}

#[test]
fn user_timing_entries_keep_their_brand_and_identity_through_buffers_and_observers() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
            const obs=new PerformanceObserver(()=>{});
            obs.observe({entryTypes:["mark","measure"]});
            const d={v:3};
            const mark=performance.mark("a",{startTime:2,detail:d});
            const measure=performance.measure("b",{start:"a",end:8,detail:d});
            d.v=99;
            const batch=obs.takeRecords();
            const buffered=new PerformanceObserver(()=>{});
            buffered.observe({type:"mark",buffered:true});
            const record=buffered.takeRecords()[0];
        "#,
        )
        .unwrap();
        assert_eq!(c.eval(r#"
            mark instanceof PerformanceMark && measure instanceof PerformanceMeasure &&
            mark instanceof PerformanceEntry && measure instanceof PerformanceEntry &&
            Object.prototype.toString.call(mark)==="[object PerformanceMark]" &&
            batch[0]===mark && batch[1]===measure && record===mark &&
            mark===performance.getEntriesByName("a")[0] && measure===performance.getEntriesByType("measure")[0] &&
            measure.duration===6 && mark.detail.v===3 && measure.detail!==mark.detail &&
            measure.toJSON().detail===measure.detail && mark.toJSON()!==mark.toJSON()
        "#),Ok(Value::Bool(true)));
    });
}

#[test]
fn web37_redirect_arguments() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        use lode_js::dom::navigation::{Navigation, Position};
        let url = url::Url::parse("https://example.org/").unwrap();
        let position = Position {
            index: 0,
            length: 1,
            state: None,
            manual: false,
        };
        let nav = Navigation::new(url, position, |_, u| u.clone(), |_, _| true, |_, _, _| {});
        page.0
            .js_mut()
            .attach_navigation(Rc::new(RefCell::new(nav)))
            .unwrap();
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
let log="";
const r=Response.redirect({toString(){log+="u";return "https://example.org/r"}},{valueOf(){log+="s";return 307}});
ok(log==="us"&&r.status===307&&r.headers.get("location")==="https://example.org/r","redirect order");
throws("TypeError",()=>r.headers.set("location","x"));
throws("TypeError",()=>Response.redirect());
throws("TypeError",()=>Response.redirect(Symbol(),400));
"###,
        )
        .unwrap();
    });
}

#[test]
fn user_timing_detached_marks_clone_detail_without_notifying_or_consuming_a_slot() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        assert_eq!(c.eval(r#"
            const obs=new PerformanceObserver(()=>{});
            obs.observe({type:"mark"});
            const d={data:[4,5]};
            class Special extends PerformanceMark {}
            const value=new Special("off",{startTime:12,detail:d});
            const untouched=!obs.takeRecords().length && !performance.getEntriesByName("off").length;
            d.data[0]=0;
            for(let i=0;i<4096;i++)performance.mark("in");
            const last=new PerformanceMark("detached");
            const error=fn=>{try{fn()}catch(e){return e.name}};
            untouched && value instanceof Special && value instanceof PerformanceEntry &&
            value.name==="off" && value.entryType==="mark" && value.duration===0 &&
            value.startTime===12 && value.detail.data[0]===4 && last.detail===null &&
            error(()=>performance.mark("full"))==="QuotaExceededError" &&
            error(()=>new PerformanceMark("big".repeat(500)))==="QuotaExceededError" &&
            error(()=>new PerformanceMark())==="TypeError" &&
            error(()=>new PerformanceMark("bad",{startTime:-1}))==="TypeError" &&
            error(()=>new PerformanceMark("no",{detail:()=>{}}))==="DataCloneError" &&
            obs.takeRecords().length===512
        "#),Ok(Value::Bool(true)));
    });
}

#[test]
fn user_timing_entry_prototypes_and_json_do_not_trust_page_objects() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        assert_eq!(
            c.eval(
                r#"
            const fails=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
            const poison=()=>{throw Error("page operation")};
            const illegal=[PerformanceEntry,PerformanceResourceTiming,PerformancePaintTiming,
                PerformanceNavigationTiming,PerformanceMeasure].every(K=>fails(()=>new K()));
            const fake=Object.create(PerformanceMark.prototype);
            Object.defineProperty(fake,"name",{get:poison});
            const branded=fails(()=>fake.toJSON());
            const Mark=PerformanceMark;
            Object.setPrototypeOf(Mark,class { constructor(){poison()} });
            Object.defineProperty(PerformanceEntry.prototype,"name",{set:poison});
            globalThis.PerformanceMark=poison;
            globalThis.structuredClone=poison;
            Object.keys=poison;
            const a=performance.mark("yes",{detail:42});
            const b=new Mark("detached",{detail:"ok"});
            const json=a.toJSON();
            json.name="changed";
            illegal && branded && a.name==="yes" && a instanceof Mark &&
              json.detail===42 && b.toJSON().detail==="ok" &&
              performance.getEntriesByType("navigation")[0].toJSON().entryType==="navigation"
        "#
            ),
            Ok(Value::Bool(true))
        );
    });
}

#[test]
fn resource_timing_events_target_the_original_performance_object_in_registration_order() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
          const p=performance, log=[];
          const check=label=>function(e){
              const valid=this===p && e.target===p && e.currentTarget===p &&
                  e.composedPath().length===1 && e.composedPath()[0]===p;
              log.push(label+":"+valid);
          };
          p.setResourceTimingBufferSize(0);
          p.onresourcetimingbufferfull=check("old");
          p.addEventListener("resourcetimingbufferfull",check("listener"));
          p.onresourcetimingbufferfull=check("new");
          globalThis.performance={};
          EventTarget.prototype.dispatchEvent=()=>{throw new Error("patched dispatch")};
        "#,
        )
        .unwrap();
        c.record_timing("one", "script");
        c.flush_timeline().unwrap().unwrap();
        assert_eq!(
            c.eval("log.join()"),
            Ok(Value::String("new:true,listener:true".into()))
        );
    });
}

#[test]
fn resource_timing_events_share_listener_limits_and_propagation_with_event_target() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        assert_eq!(
            c.eval(
                r#"
          const p=performance, type="resourcetimingbufferfull", log=[];
          const once=e=>{log.push("once");e.stopImmediatePropagation()};
          const emit=()=>p.dispatchEvent(new Event(type));
          EventTarget.prototype.addEventListener.call(p,type,once,{once:true});
          p.onresourcetimingbufferfull=()=>log.push("first");
          emit();emit();
          p.onresourcetimingbufferfull=null;
          emit();
          const event=new Event("other",{cancelable:true});
          p.addEventListener("other",e=>{log.push(e.target===p);e.preventDefault()});
          log.push(EventTarget.prototype.dispatchEvent.call(p,event));
          p instanceof EventTarget && log.join()==="once,first,true,false" &&
            event.target===p && event.currentTarget===null
        "#
            ),
            Ok(Value::Bool(true))
        );
    });
}

#[test]
fn resource_timing_handler_quota_is_atomic_and_removal_frees_the_slot() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        assert_eq!(
            c.eval(
                r#"
          const p=performance, first=()=>{};
          p.addEventListener("type",first);
          for(let i=1;i<4096;i++)p.addEventListener("type",()=>{});
          let failure;
          try{p.onresourcetimingbufferfull=first}catch(e){failure=e.name}
          const empty=p.onresourcetimingbufferfull===null;
          p.removeEventListener("type",first);
          p.onresourcetimingbufferfull=first;
          p.onresourcetimingbufferfull=null;
          p.addEventListener("type",first);
          failure==="QuotaExceededError" && empty && !p.onresourcetimingbufferfull
        "#
            ),
            Ok(Value::Bool(true))
        );
    });
}

#[test]
fn timeline_drop_counts_are_cumulative_per_type_and_only_reported_once_per_observe() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
          performance.setResourceTimingBufferSize(0);
          const counts=[], seen=new Set();
          const po=new PerformanceObserver((entries, observer, options)=>{
              if(!options || observer!==po || seen.has(options))return;
              seen.add(options);
              counts.push(Object.hasOwn(options,"droppedEntriesCount")
                  ? options.droppedEntriesCount : "-");
              if(counts.length===2){
                  observer.observe({type:"mark"});
                  performance.mark("reentered");
              }
          });
          po.observe({type:"resource"});
        "#,
        )
        .unwrap();
        for name in ["one", "two"] {
            c.record_timing(name, "script");
            c.flush_timeline().unwrap().unwrap();
        }
        assert_eq!(c.eval("counts.join()"), Ok(Value::String("1,-,2".into())));
        c.eval(
            r#"
          po.disconnect();
          performance.clearResourceTimings();
          const watch=label=>new PerformanceObserver((list,observer,options)=>{
              counts.push(label+options.droppedEntriesCount);
          });
          watch("m").observe({type:"mark"});
          watch("both").observe({entryTypes:["mark","resource"]});
          performance.mark("after");
        "#,
        )
        .unwrap();
        assert_eq!(
            c.eval("counts.slice(-2).join()"),
            Ok(Value::String("m0,both2".into()))
        );
    });
}

#[test]
fn timeline_drop_counts_survive_take_records_and_ignore_page_setters() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let c = page.0.js_mut();
        c.eval(
            r#"
          const result=[];
          Object.defineProperty(Object.prototype,"droppedEntriesCount",{
              set(){result.push("setter")}
          });
          const po=new PerformanceObserver((list,obs,opts)=>{
              result.push(list.getEntries()[0].name,opts?.droppedEntriesCount);
          });
          po.observe({type:"mark"});
          performance.mark("taken");
          result.push(po.takeRecords().length);
        "#,
        )
        .unwrap();
        c.eval("performance.mark('later')").unwrap();
        assert_eq!(
            c.eval("result.join()"),
            Ok(Value::String("1,later,0".into()))
        );
    });
}

#[test]
fn web37_signal_timeout() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        page.eval(
            r###"
function ok(value,message){if(!value)throw Error(message)}
function throws(name,f){try{f()}catch(e){if(e.name===name)return;throw e}throw Error("missing "+name)}
for(const ms of [-1,NaN,Infinity,2**53,undefined])throws("TypeError",()=>AbortSignal.timeout(ms));
throws("RangeError",()=>AbortSignal.timeout(2**31));
ok(!AbortSignal.timeout(-0.9).aborted,"zero runs asynchronously");
"###,
        )
        .unwrap();
    });
}

#[test]
fn progress_handlers_retain_position_and_are_separate_from_listener_registrations() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        assert_eq!(
            text(
                &mut page,
                r#"
              const run=target=>{
                  const log=[], send=()=>target.dispatchEvent(new Event("load"));
                  function fn(e){log.push(this===target && e.currentTarget===this?"f":"wrong")}
                  target.onload=()=>log.push("old");
                  target.addEventListener("load",()=>log.push("middle"));
                  target.addEventListener("load",fn);
                  target.onload=fn;
                  send();
                  target.removeEventListener("load",fn);
                  send();
                  target.onload=null;
                  target.onload=fn;
                  send();
                  return log.join();
              };
              run(new FileReader())+"|"+run(new XMLHttpRequest())
            "#
            ),
            "f,middle,f,f,middle,middle,f|f,middle,f,f,middle,middle,f"
        );
    });
}

#[test]
fn progress_handlers_use_the_current_callback_during_dispatch_and_check_the_receiver() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        assert_eq!(
            text(
                &mut page,
                r#"
              const r=new FileReader(), x=new XMLHttpRequest(), log=[];
              const next=()=>{log.push("new");return false};
              for(const t of [r,x]){
                  // XHR's handlers live on XMLHttpRequestEventTarget.prototype.
                  let proto=Object.getPrototypeOf(t);
                  while(!Object.getOwnPropertyDescriptor(proto,"onprogress"))proto=Object.getPrototypeOf(proto);
                  const desc=Object.getOwnPropertyDescriptor(proto,"onprogress");
                  for(const f of [desc.get,desc.set]){
                      try{f.call(t===x?r:x,next)}catch(e){log.push(e.name)}
                  }
                  t.addEventListener("progress",()=>{t.onprogress=next},{once:true});
                  t.onprogress=()=>log.push("old");
                  log.push(t.dispatchEvent(new Event("progress",{cancelable:true})));
                  t.onprogress=42;
                  log.push(t.onprogress===null);
              }
              log.join()
            "#
            ),
            "TypeError,TypeError,new,false,true,TypeError,TypeError,new,false,true"
        );
    });
}

#[test]
fn progress_handlers_do_not_keep_a_value_on_quota_failure() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        assert_eq!(
            text(
                &mut page,
                r#"
              const r=new FileReader(), log=[], fn=()=>{};
              r.addEventListener("a",fn);
              for(let i=1;i<4096;++i)r.addEventListener("a",()=>{});
              try{r.onloadend=fn}catch(e){log.push(e.name)}
              log.push(r.onloadend===null);
              r.removeEventListener("a",fn);
              r.onloadend=fn;
              r.onloadend=()=>log.push("ok");
              r.dispatchEvent(new Event("loadend"));
              r.onloadend=undefined;
              r.addEventListener("a",fn);
              log.join()
            "#
            ),
            "QuotaExceededError,true,ok"
        );
    });
}

#[test]
fn progress_handlers_reassigned_by_a_muted_script_do_not_report_its_error_details() {
    on_big_stack(|| {
        let mut page = context(false, Limits::default());
        let mut script = |muted, src| {
            let file = if muted {
                "https://b.test/code"
            } else {
                "https://a.test/page"
            };
            let result = page
                .0
                .with_script_location(file, muted, |l| l.run_script_now(src));
            assert!(
                result.as_ref().is_ok_and(|r| r.result.is_ok()),
                "{result:?}"
            );
        };
        script(
            false,
            r#"
          var errors=[], r=new FileReader(), x=new XMLHttpRequest();
          onerror=(msg,url,line,col,error)=>{errors.push([msg,url,line,col,error===null].join());return true};
          r.onload=x.onreadystatechange=()=>{};
        "#,
        );
        script(
            true,
            r#"r.onload=x.onreadystatechange=()=>{throw new Error("private")}"#,
        );
        script(
            false,
            r#"x.dispatchEvent(new Event("readystatechange")); r.readAsText(new Blob(["x"]));"#,
        );
        assert_eq!(
            text(&mut page, "errors.join('|')"),
            "Script error.,,0,0,true|Script error.,,0,0,true"
        );
    });
}

/// The members of every interface are enumerable, those of the language's objects are not: zone.js
/// wraps `IntersectionObserver` by the names a `for`-`in` loop over an instance gives.
#[test]
fn the_members_of_interfaces_are_enumerable() {
    on_big_stack(|| {
        for eager in [false, true] {
            let mut c = context(eager, Limits::default());
            let hidden = text(
                &mut c,
                r#"(() => {
                    const language = new Set(["AggregateError","Array","ArrayBuffer","AsyncDisposableStack",
                        "BigInt","Boolean","DataView","Date","DisposableStack","Error","EvalError",
                        "FinalizationRegistry","Function","Iterator","Map","Number","Object",
                        "Promise","Proxy","RangeError","ReferenceError","RegExp","Set",
                        "String","SuppressedError","Symbol","SyntaxError","TypeError","URIError","WeakMap",
                        "WeakRef","WeakSet"]);
                    const typed = Object.getPrototypeOf(Uint8Array), out = [];
                    for (const name of Object.getOwnPropertyNames(globalThis)) {
                        const c = /^([A-Z]|webkit)/.test(name) && globalThis[name];
                        if (typeof c !== "function" || !c.prototype) continue;
                        const own = language.has(name) || Object.getPrototypeOf(c) === typed;
                        for (const o of [c, c.prototype]) for (const k of Object.getOwnPropertyNames(o)) {
                            if (/^(constructor|length|name|prototype|arguments|caller|stackTraceLimit|BYTES_PER_ELEMENT)$/.test(k)) continue;
                            if (Object.getOwnPropertyDescriptor(o, k).enumerable === own) out.push(name + "." + k);
                        }
                    }
                    for (const k of Object.getOwnPropertyNames(CSS))
                        if (!Object.prototype.propertyIsEnumerable.call(CSS, k)) out.push("CSS." + k);
                    return out.join(" ");
                })()"#,
            );
            assert_eq!(hidden, "", "eager {eager}");
            // As zone.js does it.
            let wrapped = text(
                &mut c,
                r#"(() => {
                    const names = (o) => { const n = []; for (const k in o) n.push(k); return n.sort().join() };
                    return names(new IntersectionObserver(() => {})) + " " + names(new MutationObserver(() => {}));
                })()"#,
            );
            assert_eq!(
                wrapped,
                "delay,disconnect,observe,root,rootMargin,scrollMargin,takeRecords,thresholds,trackVisibility,unobserve \
                 disconnect,observe,takeRecords"
            );
        }
    });
}
