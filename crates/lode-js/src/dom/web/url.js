// Keep iterators live across append/delete and run forEach callbacks in
// the VM. Native code owns the URL record and all bounds on its storage.
(function (pair) {
    "use strict";
    const proto = URLSearchParams.prototype;
    const keys = Object.keys, iterator = Symbol.iterator, apply = Reflect.apply;
    const Type = TypeError, Range = RangeError, str = String;
    const define = Object.defineProperty;
    const put = (name, value) => define(proto, name, {__proto__:null,
        value, enumerable: true, writable: true, configurable: true
    });
    function* entries() {
        for (let i = 0; ; ++i) {
            const p = pair(this, i);
            if (!p) return;
            yield p;
        }
    }
    put("entries", entries);
    put(iterator, entries);
    put("keys", function* keys() {
        for (const p of apply(entries, this, [])) yield p[0];
    });
    put("values", function* values() {
        for (const p of apply(entries, this, [])) yield p[1];
    });
    put("forEach", function forEach(callback, receiver = undefined) {
        if (typeof callback !== "function") throw new Type("Expected a callback");
        for (const p of apply(entries, this, [])) apply(callback, receiver, [p[1], p[0], this]);
    });
    // Normalize records and sequences without retaining any user objects.
    return function (init, maxPairs, maxUnits) {
        const out = [];
        function push(v) {
            if (typeof v === "symbol") throw new Type("Expected a string");
            const s = str(v);
            maxUnits -= s.length;
            if (maxUnits < 0 || out.length >= 2 * maxPairs) throw new Range("Too many URL parameters");
            define(out, out.length, {__proto__:null,value:s});
        }
        const method = init[iterator];
        if (method == null) {
            const names = keys(init);
            if (names.length > maxPairs) throw new Range("Too many URL parameters");
            for (const name of names) {
                push(name);
                push(init[name]);
            }
        } else {
            for (const p of { [iterator]() { return apply(method, init, []); } }) {
                if (p === null || (typeof p !== "object" && typeof p !== "function"))
                    throw new Type("Expected a parameter pair");
                let count = 0;
                for (const v of p) {
                    if (++count > 2) throw new Type("Expected a parameter pair");
                    push(v);
                }
                if (count !== 2) throw new Type("Expected a parameter pair");
            }
        }
        return out;
    };
})
