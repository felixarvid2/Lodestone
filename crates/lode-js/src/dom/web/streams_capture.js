(function () {
    "use strict";
    const O = Object, F = Function.prototype, uncurry = F.bind.call(F.bind, F.call);
    const desc = O.getOwnPropertyDescriptor, typed = O.getPrototypeOf(Uint8Array.prototype);
    return O.freeze({
        __proto__: null, global: globalThis, uncurry, Promise, TypeError, DOMException, String,
        Uint8Array, ArrayBuffer, WeakMap, weakMapGet: uncurry(WeakMap.prototype.get),
        weakMapSet: uncurry(WeakMap.prototype.set), defineProperty: O.defineProperty,
        getOwnPropertyDescriptor: desc, reflectApply: Reflect.apply,
        resolve: Promise.resolve.bind(Promise), reject: Promise.reject.bind(Promise),
        isView: ArrayBuffer.isView, isFinite: Number.isFinite, max: Math.max,
        blobSize: uncurry(desc(Blob.prototype, "size").get), BlobPrototype: Blob.prototype,
        asyncIterator: Symbol.asyncIterator, iterator: Symbol.iterator,
        setPrototypeOf: O.setPrototypeOf, create: O.create, RangeError,
        arrayShift: uncurry(Array.prototype.shift), call: uncurry(F.call),
        min: Math.min,
        isSafeInteger: Number.isSafeInteger, DataView,
        typedTag: uncurry(desc(typed, Symbol.toStringTag).get),
        typedKinds: O.freeze({
            __proto__: null, Uint8Array, Int8Array, Uint8ClampedArray, Uint16Array, Int16Array,
            Uint32Array, Int32Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array,
        }),
        construct: Reflect.construct, TextEncoder, TextDecoder,
        encode: uncurry(TextEncoder.prototype.encode), decode: uncurry(TextDecoder.prototype.decode),
        charCodeAt: uncurry(String.prototype.charCodeAt), stringSlice: uncurry(String.prototype.slice),
        decoderEncoding: uncurry(desc(TextDecoder.prototype, "encoding").get),
        decoderFatal: uncurry(desc(TextDecoder.prototype, "fatal").get),
        decoderIgnoreBOM: uncurry(desc(TextDecoder.prototype, "ignoreBOM").get),
    });
})()
