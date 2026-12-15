// Lazy installation of trusted bindings (see lazy.rs). `primordials` is the record of original
// built-ins; `run(id, primordials, expose)` parses and evaluates binding `id`, which hands every
// property it puts on a shared object (a global, an interface prototype) to `expose` instead of
// defining it. Nothing here reads a global, a prototype or a property that page code could have
// changed: only the record, null-prototype objects, own elements of arrays made by the host and
// own properties of the descriptors the binding makes.
(function (P, run) {
    "use strict";
    const def = P.defineProperty, own = P.getOwnPropertyDescriptor, proto = P.setPrototypeOf;
    const has = P.hasOwn, rget = P.reflectGet, rset = P.reflectSet, T = P.TypeError;
    // A complete descriptor without prototype, so that defining it gives the attributes an eager
    // install gives, whatever the placeholder had, and reads nothing inherited.
    function full(d) {
        const o = { __proto__: null };
        if (has(d, "get") || has(d, "set")) {
            o.get = has(d, "get") ? d.get : undefined;
            o.set = has(d, "set") ? d.set : undefined;
        } else {
            o.value = has(d, "value") ? d.value : undefined;
            o.writable = has(d, "writable") ? !!d.writable : false;
        }
        o.enumerable = has(d, "enumerable") ? !!d.enumerable : false;
        o.configurable = has(d, "configurable") ? !!d.configurable : false;
        return o;
    }
    function current(target, key) {
        const d = own(target, key);
        if (d !== undefined) proto(d, null);
        return d;
    }
    // `targets[i]` and `keys[i]` name the properties of binding `id`, in the order the binding
    // defines them. Eager (`now`): install at once. Otherwise put a placeholder accessor on each,
    // which installs the binding on first get or set and then forwards to the real property.
    return function defer(id, targets, keys, now) {
        const n = targets.length, getters = { __proto__: null };
        let done = false;
        function ours(i) {
            const d = current(targets[i], keys[i]);
            return d !== undefined && d.get === getters[i];
        }
        function install() {
            if (done) return;
            const t = { __proto__: null }, k = { __proto__: null }, d = { __proto__: null };
            let c = 0;
            run(id, P, function expose(target, key, desc) {
                t[c] = target; k[c] = key; d[c] = full(desc); c++;
            });
            // Nothing shared changed before this point, so a failed install can run again.
            done = true;
            for (let i = 0; i < c; i++) {
                let keep = now;
                if (!now) {
                    for (let j = 0; j < n; j++) {
                        if (targets[j] === t[i] && keys[j] === k[i]) { keep = ours(j); break; }
                    }
                }
                // A placeholder the page deleted or replaced keeps the page's choice, as after an
                // eager install.
                if (keep) def(t[i], k[i], d[i]);
            }
        }
        if (now) { install(); return; }
        for (let i = 0; i < n; i++) {
            const target = targets[i], key = keys[i];
            const get = function () {
                install();
                if (ours(i)) throw new T("binding did not define " + key);
                return rget(target, key, this);
            };
            const set = function (value) {
                install();
                if (ours(i)) throw new T("binding did not define " + key);
                rset(target, key, value, this);
            };
            getters[i] = get;
            def(target, key, { __proto__: null, get, set, enumerable: false, configurable: true });
        }
    };
})
