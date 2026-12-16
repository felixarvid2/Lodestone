// Once per active document. The original methods include the lazy scroll
// stand-ins. Saving them here does not install the viewport binding.
(function(initial){
    "use strict";
    const bind=fn=>Function.call.bind(fn);
    const field=(proto,key)=>bind(Object.getOwnPropertyDescriptor(proto,key).get);
    return Object.freeze({__proto__:null,initial,Promise,then:bind(Promise.prototype.then),
        Controller:AbortController,signal:field(AbortController.prototype,"signal"),
        abort:bind(AbortController.prototype.abort),forms:__lodeFormHistory,
        go:history.go.bind(history),push:history.pushState.bind(history),replaceState:history.replaceState.bind(history),
        assign:location.assign.bind(location),replace:location.replace.bind(location),reload:location.reload.bind(location),
        byID:document.getElementById.bind(document),blur:bind(HTMLElement.prototype.blur),
        active:field(Document.prototype,"activeElement"),body:field(Document.prototype,"body"),
        reveal:bind(Element.prototype.scrollIntoView),scrollTo:globalThis.scrollTo.bind(globalThis)
    });
})
