// The original built-ins that lazily installed bindings use while they install (see lazy.rs).
// Evaluated when the context is made, before any page script, so every value here is the one the
// engine created. The record is frozen, has no prototype and is only ever passed to trusted code
// as an argument. The DOM's values are added when the document is attached (primordials_dom.js).
(function (regexpExec) {
    "use strict";
    const O = Object, F = Function.prototype, R = Reflect;
    const uncurry = F.bind.call(F.bind, F.call);
    const desc = O.getOwnPropertyDescriptor, typed = O.getPrototypeOf(Uint8Array.prototype);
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
        isFrozen: O.isFrozen, isExtensible: O.isExtensible, preventExtensions: O.preventExtensions,
        hasOwn: O.hasOwn,
        reflectGet: R.get,
        reflectSet: R.set,
        reflectApply: R.apply,
        construct: R.construct,
        create: O.create,
        reflectDefineProperty: R.defineProperty,
        reflectDeleteProperty: R.deleteProperty,
        reflectOwnKeys: R.ownKeys,
        bind: uncurry(F.bind),
        ObjectPrototype: O.prototype,
        // Leaves the page's `RegExp.$1` alone.
        regexpExec: uncurry(regexpExec),
        stringify: JSON.stringify,
        parse: JSON.parse,
        isFinite: Number.isFinite,
        PI: Math.PI,
        dateProto:Date.prototype,numberProto:Number.prototype,bigintProto:BigInt.prototype,bigintValue:uncurry(BigInt.prototype.valueOf),bigintAsIntN:BigInt.asIntN,stringProto:String.prototype,numberValue:uncurry(Number.prototype.valueOf),
        Date, dateTime:uncurry(Date.prototype.getTime),dateOffset:uncurry(Date.prototype.getTimezoneOffset),
        year:uncurry(Date.prototype.getUTCFullYear),month:uncurry(Date.prototype.getUTCMonth),day:uncurry(Date.prototype.getUTCDate),
        hours:uncurry(Date.prototype.getUTCHours),minutes:uncurry(Date.prototype.getUTCMinutes),seconds:uncurry(Date.prototype.getUTCSeconds),
        fixed:uncurry(Number.prototype.toFixed),abs:Math.abs, floor:Math.floor,
        min:Math.min, max:Math.max, sin:Math.sin, cos:Math.cos, tan:Math.tan, atan2:Math.atan2,
        sqrt:Math.sqrt, fround:Math.fround, toPrecision:uncurry(Number.prototype.toPrecision),
        stringSlice:uncurry(String.prototype.slice),toLower:uncurry(String.prototype.toLowerCase),trim:uncurry(String.prototype.trim),
        toUpper:uncurry(String.prototype.toUpperCase),weekday:uncurry(Date.prototype.getUTCDay),
        indexString:uncurry(String.prototype.indexOf), lastIndexString:uncurry(String.prototype.lastIndexOf),
        replace:uncurry(String.prototype.replace),
        String,
        Error,
        TypeError,
        RangeError,
        DOMException,
        structuredClone,
        Promise,
        promiseThen: uncurry(Promise.prototype.then),
        WeakMap,
        weakMapGet: uncurry(WeakMap.prototype.get),
        weakMapSet: uncurry(WeakMap.prototype.set),
        Uint8Array, Uint8ClampedArray,
        typedBuffer: uncurry(desc(typed, "buffer").get),
        dataViewBuffer: uncurry(desc(DataView.prototype, "buffer").get),
        byteLength: uncurry(desc(ArrayBuffer.prototype, "byteLength").get),
        typedOffset: uncurry(desc(typed, "byteOffset").get),
        typedLength: uncurry(desc(typed, "byteLength").get),
        dataViewOffset: uncurry(desc(DataView.prototype, "byteOffset").get),
        dataViewLength: uncurry(desc(DataView.prototype, "byteLength").get),
        typedSet: uncurry(typed.set),
        Map,
        mapGet: uncurry(Map.prototype.get),
        mapSet: uncurry(Map.prototype.set),
        Proxy,
        arrayFrom: Array.from,
        arrayPush: uncurry(Array.prototype.push),
        arrayValues: uncurry(Array.prototype.values),
        arraySplice: uncurry(Array.prototype.splice),
        wellFormed: uncurry(String.prototype.toWellFormed),
        toStringTag: Symbol.toStringTag,
        iterator: Symbol.iterator,
        asyncIterator: Symbol.asyncIterator,
    };
    // What structured clones need of the lazy bindings: how to install them, and their classes
    // once they are.
    record.clones = {__proto__: null};
    return O.freeze(record);
})
