// Keep iterators live across append/delete and run forEach callbacks in
// the VM. Native code owns the URL record and all bounds on its storage.
(function (pair) {
    "use strict";
    const proto = URLSearchParams.prototype;
    const keys = Reflect.ownKeys, iterator = Symbol.iterator, apply = Reflect.apply;
    const enumerable = Object.prototype.propertyIsEnumerable, create = Object.create;
    const parent = Object.getPrototypeOf, tag = Symbol.toStringTag;
    const cursors = new WeakMap(), get = WeakMap.prototype.get, set = WeakMap.prototype.set;
    const Type = TypeError, Range = RangeError, str = String;
    const define = Object.defineProperty;
    const put = (name, value) => define(proto, name, {__proto__:null,
        value, enumerable: name !== iterator, writable: true, configurable: true
    });
    const label = (o,name) => define(o,tag,{__proto__:null,value:name,configurable:true});
    label(URL.prototype,"URL");
    label(proto,"URLSearchParams");
    const cursor = create(parent(parent([][iterator]())));
    label(cursor,"URLSearchParams Iterator");
    define(cursor,"next",{__proto__:null,configurable:true,writable:true,enumerable:true,
        value:function next(){
            const c=apply(get,cursors,[this]);
            if(!c)throw new Type("Expected a URLSearchParams iterator");
            const p=c.source && pair(c.source,c.index);
            if(!p){
                c.source=null;
                return {value:undefined,done:true};
            }
            c.index++;
            return {value:c.slot===2?p:p[c.slot],done:false};
        }
    });
    function iterate(source,slot){
        pair(source); // Check the receiver now, even if next is never called.
        const object=create(cursor);
        apply(set,cursors,[object,{__proto__:null,source,slot,index:0}]);
        return object;
    }
    function entries(){return iterate(this,2)}
    put("entries", entries);
    put(iterator, entries);
    put("keys", function keys(){return iterate(this,0)});
    put("values", function values(){return iterate(this,1)});
    put("forEach", function forEach(callback, receiver = undefined) {
        pair(this);
        if (typeof callback !== "function") throw new Type("Expected a callback");
        // A callback can mutate the list. Read the live pair by index but
        // do not dispatch through a page-replaceable iterator prototype.
        for (let i=0;;i++) {
            const p=pair(this,i);
            if (!p) return;
            apply(callback,receiver,[p[1],p[0],this]);
        }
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
        define(out,"record",{__proto__:null,value:method==null});
        if (method == null) {
            const names = keys(init);
            for (let i=0;i<names.length;i++) {
                const name=names[i];
                if (!apply(enumerable,init,[name])) continue;
                push(name);
                push(init[name]);
            }
        } else {
            for (const p of { __proto__:null, [iterator]() { return apply(method, init, []); } }) {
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
