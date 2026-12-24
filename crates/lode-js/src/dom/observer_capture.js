(function () {
    "use strict";
    const F = Function.prototype, bind = F.bind.call(F.bind, F.call), M = Map.prototype, O = Object;
    return O.freeze({
        __proto__: null, global: globalThis, Map, WeakMap,
        weakMapGet: bind(WeakMap.prototype.get), weakMapSet: bind(WeakMap.prototype.set),
        mapForEach: bind(M.forEach), mapSet: bind(M.set), mapDelete: bind(M.delete),
        mapClear: bind(M.clear), mapHas: bind(M.has),
        mapSize: bind(O.getOwnPropertyDescriptor(M, "size").get), call: bind(F.call),
        defineProperty: O.defineProperty, rect: bind(Element.prototype.getBoundingClientRect),
        parent: bind(O.getOwnPropertyDescriptor(Node.prototype, "parentElement").get),
        contains: bind(Node.prototype.contains), DOMRectReadOnly, DOMException, TypeError,
        RangeError, freeze: O.freeze, isArray: Array.isArray, Number, isFinite: Number.isFinite,
        sort: bind(Array.prototype.sort), join: bind(Array.prototype.join), min: Math.min,
        max: Math.max, round: Math.round, trim: bind(String.prototype.trim),
        rectData: bind(DOMRectReadOnly.prototype.toJSON), String,
        now: globalThis.performance?.now?.bind(globalThis.performance) ?? (() => 0),
        ratio: O.getOwnPropertyDescriptor(globalThis, "devicePixelRatio").get,
    });
})()
