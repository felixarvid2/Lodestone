// The original built-ins that lazily installed bindings use while they install (see lazy.rs).
// Evaluated before any page script, so every value here is the one the engine created. The
// record is frozen, has no prototype and is only ever passed to trusted code as an argument.
(function () {
    "use strict";
    const O = Object, F = Function.prototype, R = Reflect;
    const uncurry = F.bind.call(F.bind, F.call);
    const record = {
        __proto__: null,
        uncurry,
        global: globalThis,
        defineProperty: O.defineProperty,
        getOwnPropertyDescriptor: O.getOwnPropertyDescriptor,
        getPrototypeOf: O.getPrototypeOf,
        setPrototypeOf: O.setPrototypeOf,
        keys: O.keys,
        freeze: O.freeze,
        isFrozen: O.isFrozen,
        hasOwn: O.hasOwn,
        reflectGet: R.get,
        reflectSet: R.set,
        reflectApply: R.apply,
        stringify: JSON.stringify,
        parse: JSON.parse,
        Blob, DOMMatrix,
        canvasElement: Document.prototype.createElement.bind(document,"canvas"),
        attribute: uncurry(Element.prototype.setAttribute),
        blobArrayBuffer: uncurry(Blob.prototype.arrayBuffer),
        queueMicrotask: globalThis.queueMicrotask,
        isFinite: Number.isFinite,
        PI: Math.PI,
        String,
        TypeError,
        DOMException,
        WeakMap,
        weakMapGet: uncurry(WeakMap.prototype.get),
        weakMapSet: uncurry(WeakMap.prototype.set),
        Uint8ClampedArray,
        Map,
        mapGet: uncurry(Map.prototype.get),
        mapSet: uncurry(Map.prototype.set),
        Proxy,
        arrayFrom: Array.from,
        iterator: Symbol.iterator,
        HTMLCanvasElementPrototype: HTMLCanvasElement.prototype,
        HTMLStyleElementPrototype: HTMLStyleElement.prototype,
        HTMLLinkElementPrototype: HTMLLinkElement.prototype,
        DocumentPrototype: Document.prototype,
    };
    return O.freeze(record);
})()
