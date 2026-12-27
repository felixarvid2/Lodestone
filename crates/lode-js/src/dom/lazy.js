// Lazy installation of trusted bindings (see lazy.rs). `primordials` is the record of original
// built-ins; `run(id, record, expose, hasExtra, extra)` parses and evaluates binding `id`, which
// hands every property it puts on a shared object (a global, an interface prototype) to `expose`
// instead of defining it. Nothing here reads a global, a prototype or a property that page code could have
// changed: only the record, null-prototype objects, own elements of arrays made by the host and
// own properties of the descriptors the binding makes.
(function (P, run) {
    "use strict";
    const def = P.defineProperty, own = P.getOwnPropertyDescriptor, proto = P.setPrototypeOf;
    const has = P.hasOwn, rget = P.reflectGet, rset = P.reflectSet, T = P.TypeError;
    const apply = P.reflectApply, frozen = P.isFrozen, G = P.global;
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
    // Web IDL names the functions of a member after it. Those that a binding made without a name
    // have what the syntax gave them. Functions of the language keep theirs.
    function title(f, prefix, key) {
        if (typeof f !== "function" || typeof key !== "string") return;
        const d = own(f, "name");
        if (d === undefined || !has(d, "value") || !d.configurable) return;
        const v = d.value;
        if (v !== "" && v !== "get" && v !== "set" && v !== "value") return;
        def(f, "name", { __proto__: null, value: prefix + key, configurable: true });
    }
    function titles(d, key) {
        if (has(d, "value")) return title(d.value, "", key);
        title(d.get, "get ", key);
        title(d.set, "set ", key);
    }
    // The members of an interface are enumerable (Web IDL section 3.7), a class makes them not.
    function show(o) {
        const keys = P.reflectOwnKeys(o);
        for (let i = 0; i < keys.length; i++) {
            const k = keys[i];
            if (typeof k !== "string" || k === "constructor") continue;
            const d = own(o, k);
            titles(d, k);
            if (!has(d, "enumerable") || d.enumerable || !d.configurable) continue;
            if (typeof o === "function" && (k === "name" || k === "length")) continue;
            def(o, k, { __proto__: null, enumerable: true });
        }
    }
    // An interface a binding puts on the global shows its members and names its prototype, as
    // `name_prototypes` in legacy.rs does for the eager ones.
    function name(target, key, d) {
        if (target !== G || !has(d, "value") || typeof d.value !== "function") return;
        const c = key[0];
        if (c < "A" || c > "Z") return;
        const p = own(d.value, "prototype");
        if (p === undefined || !has(p, "value")) return;
        const o = p.value;
        if (typeof o !== "object" || o === null || !P.isExtensible(o)) return;
        show(o);
        show(d.value);
        if (has(o, P.toStringTag)) return;
        def(o, P.toStringTag, { __proto__: null, value: key, configurable: true });
    }
    function current(target, key) {
        const d = own(target, key);
        if (d !== undefined) proto(d, null);
        return d;
    }
    // `targets[i]` and `keys[i]` name the properties of binding `id`, in the order the binding
    // defines them, `flags[i]` how (1: enumerable, 2: a read-only data property, 4: a method on
    // an object other than the global, 16: Web IDL's [Replaceable], 32: on a prototype of the
    // language). Eager (`now`): install at once. Otherwise put a
    // placeholder accessor on each, which installs the binding on first get or set and then
    // forwards to the real property. A read-only property's placeholder has no setter: an
    // assignment fails as on the eager property, without installing. A method's placeholder is a
    // writable, configurable data property holding a stand-in function, which installs the
    // binding when called and forwards the call; the install then stores the real function in
    // the same property. An assignment to a replaceable property makes it an ordinary one with that
    // value, without installing; the binding need not know.
    // `record` is the primordials record the binding gets (this one or one extending it), `extra`
    // (when `hasExtra`) a value captured for it by trusted code. Returns `ensure`, which installs
    // the binding and returns what it returned: for trusted code only (the host keeps it).
    return function defer(id, targets, keys, flags, now, record, hasExtra, extra) {
        const n = targets.length, stubs = { __proto__: null };
        // The members of an interface are enumerable. Not all on the global are (classes), and
        // none of the language's prototypes (32).
        const shown = (i) => targets[i] === G ? !!(flags[i] & 1) : !(flags[i] & 32);
        const member = (target) => {
            for (let i = 0; i < n; i++) if (targets[i] === target) return target !== G && shown(i);
            return false;
        };
        const getters = { __proto__: null }, setters = { __proto__: null };
        let exports;
        // Definitions for placeholders the page made non-configurable (`Object.freeze` or `seal`
        // of the prototype before the first use): the placeholder stays and serves them.
        const kept = { __proto__: null };
        let done = false;
        // A saved getter or setter for a real accessor always forwards to
        // its original descriptor. The page can replace either half.
        function accessor(i) {
            return kept[i] !== undefined && has(kept[i], "get");
        }
        function ours(i) {
            const d = current(targets[i], keys[i]);
            if (d === undefined) return false;
            if (flags[i] & 4) return d.value === stubs[i];
            return d.get === getters[i] && (!accessor(i) || d.set === setters[i]);
        }
        // The setter of a replaceable property.
        function replace(i) {
            return function (value) {
                def(targets[i], keys[i], {
                    __proto__: null, value, writable: true, enumerable: true, configurable: true,
                });
            };
        }
        function replaceable(j, d) {
            const value = d.value;
            return {
                __proto__: null, get: has(d, "get") ? d.get : function () { return value; },
                set: setters[j], enumerable: true, configurable: true,
            };
        }
        for (let i = 0; i < n; i++) if (flags[i] & 16) setters[i] = replace(i);
        function install() {
            if (done) return;
            const t = { __proto__: null }, k = { __proto__: null }, d = { __proto__: null };
            let c = 0;
            const result = run(id, record, function expose(target, key, desc) {
                t[c] = target; k[c] = key; d[c] = full(desc);
                titles(d[c], key);
                if (member(target)) d[c].enumerable = true;
                c++;
            }, hasExtra, extra);
            // Nothing shared changed before this point, so a failed install can run again. Nothing
            // below throws: only configurable own properties are redefined.
            done = true;
            exports = result;
            for (let i = 0; i < c; i++) {
                name(t[i], k[i], d[i]);
                for (let j = 0; j < n; j++) {
                    if ((flags[j] & 16) && targets[j] === t[i] && keys[j] === k[i]) {
                        d[i] = replaceable(j, d[i]);
                    }
                }
                if (now) { def(t[i], k[i], d[i]); continue; }
                for (let j = 0; j < n; j++) {
                    if (targets[j] !== t[i] || keys[j] !== k[i]) continue;
                    // The stand-in forwards to `kept`, also when the page saved it and then
                    // replaced or deleted the method (a wrapper calling the saved original).
                    if ((flags[j] & 4) || has(d[i], "get")) kept[j] = d[i];
                    // A placeholder the page deleted or replaced keeps the page's choice, as after
                    // an eager install.
                    if (!ours(j)) break;
                    const cur = current(t[i], k[i]);
                    if (flags[j] & 4) {
                        // The property gets the real function when the page left it writable and
                        // configurable (same attributes: only the value changes).
                        if (cur.configurable && cur.writable && has(d[i], "value")) {
                            def(t[i], k[i], d[i]);
                        }
                    } else if (!cur.configurable) kept[j] = d[i];
                    else def(t[i], k[i], d[i]);
                    break;
                }
            }
        }
        function read(i, receiver) {
            const d = kept[i];
            if (d === undefined) throw new T("binding did not define " + keys[i]);
            if (has(d, "value")) return d.value;
            return d.get === undefined ? undefined : apply(d.get, receiver, []);
        }
        function write(i, receiver, value) {
            const d = kept[i];
            if (d === undefined) throw new T("binding did not define " + keys[i]);
            if (!has(d, "value")) { if (d.set !== undefined) apply(d.set, receiver, [value]); }
            else if (!d.writable || frozen(targets[i])) return;
            else if (receiver === targets[i]) d.value = value;
            else def(receiver, keys[i], {
                __proto__: null, value, writable: true, enumerable: true, configurable: true,
            });
        }
        function ensure() { install(); return exports; }
        if (now) { install(); return ensure; }
        for (let i = 0; i < n; i++) {
            const target = targets[i], key = keys[i];
            if (flags[i] & 4) {
                const stub = { __proto__: null, [key](...args) {
                    install();
                    const d = kept[i];
                    if (d === undefined || !has(d, "value")) {
                        throw new T("binding did not define " + key);
                    }
                    return apply(d.value, this, args);
                } }[key];
                stubs[i] = stub;
                def(target, key, {
                    __proto__: null, value: stub, writable: true,
                    enumerable: shown(i), configurable: true,
                });
                continue;
            }
            const get = function () {
                install();
                if (accessor(i) || ours(i)) return read(i, this);
                return rget(target, key, this);
            };
            const set = function (value) {
                install();
                if (accessor(i) || ours(i)) return write(i, this, value);
                rset(target, key, value, this);
            };
            getters[i] = get;
            if (!(flags[i] & 18)) setters[i] = set;
            def(target, key, {
                __proto__: null, get, set: setters[i],
                enumerable: shown(i), configurable: !(flags[i] & 8),
            });
        }
        return ensure;
    };
})
