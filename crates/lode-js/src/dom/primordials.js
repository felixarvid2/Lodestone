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
        reflectDefineProperty: R.defineProperty,
        reflectDeleteProperty: R.deleteProperty,
        bind: uncurry(F.bind),
        ObjectPrototype: O.prototype,
        regexpExec: uncurry(RegExp.prototype.exec),
        stringify: JSON.stringify,
        parse: JSON.parse,
        Blob,
        blobArrayBuffer: uncurry(Blob.prototype.arrayBuffer),
        queueMicrotask: globalThis.queueMicrotask,
        isFinite: Number.isFinite,
        PI: Math.PI,
        String,
        TypeError,
        RangeError,
        DOMException,
        WeakMap,
        weakMapGet: uncurry(WeakMap.prototype.get),
        weakMapSet: uncurry(WeakMap.prototype.set),
        Uint8ClampedArray,
        Map,
        mapSet: uncurry(Map.prototype.set),
        mapGet: uncurry(Map.prototype.get),
        Proxy,
        arrayFrom: Array.from,
        arrayValues: uncurry(Array.prototype.values),
        iterator: Symbol.iterator,
        HTMLCanvasElementPrototype: HTMLCanvasElement.prototype,
        HTMLStyleElementPrototype: HTMLStyleElement.prototype,
        HTMLLinkElementPrototype: HTMLLinkElement.prototype,
        DocumentPrototype: Document.prototype,
        createElement: uncurry(Document.prototype.createElement),
        styleOf: uncurry(O.getOwnPropertyDescriptor(Element.prototype, "style").get),
    };
    return O.freeze(record);
})()
