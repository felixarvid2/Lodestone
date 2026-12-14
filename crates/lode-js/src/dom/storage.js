// Named properties expose the same live, origin-checked storage as the
// methods. Hide collisions with inherited properties (including __proto__).
(function (proto) {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get), set = bind(WeakMap.prototype.set);
    const objects = new WeakMap(), ProxyCtor = Proxy;
    const {apply, has, get: read, ownKeys, set: write, deleteProperty, defineProperty,
        getOwnPropertyDescriptor: descriptor} = Reflect;
    const length = descriptor(proto, "length").get;
    const {getItem, setItem, removeItem, key} = proto;
    const define = Object.defineProperty;
    const original = obj => get(objects,obj) || obj;
    for (const name of ["key", "getItem", "setItem", "removeItem", "clear"]) {
        const method = proto[name];
        const wrapper = function (...args) {return apply(method,original(this),args)};
        define(wrapper, "length", {value:method.length});
        define(wrapper, "name", {value:name});
        define(proto, name, {value:wrapper});
    }
    define(proto, "length", { get() {return apply(length,original(this),[])} });
    const hidden = (target,k) => typeof k !== "string" || has(target,k);
    const handler = {
        get(t,k,receiver) {
            if (hidden(t,k)) return read(t,k,receiver);
            const value=apply(getItem,t,[k]);
            return value===null ? undefined : value;
        },
        set(t,k,v) {
            if (typeof k !== "string") return write(t,k,v);
            apply(setItem,t,[k,v]);
            return true;
        },
        deleteProperty(t,k) {
            if (hidden(t,k)) return deleteProperty(t,k);
            apply(removeItem,t,[k]);
            return true;
        },
        has(t,k) {
            return has(t,k) || (typeof k==="string" && apply(getItem,t,[k])!==null);
        },
        ownKeys(t) {
            const result=ownKeys(t);
            const n=apply(length,t,[]);
            for(let i=0;i<n;++i) {
                const k=apply(key,t,[i]);
                if (!hidden(t,k))
                    define(result, result.length, {value:k, configurable:true, writable:true, enumerable:true});
            }
            return result;
        },
        getOwnPropertyDescriptor(t,k) {
            if (hidden(t,k)) return descriptor(t,k);
            const value=apply(getItem,t,[k]);
            if (value!==null) return {value, enumerable:true, writable:true, configurable:true};
        },
        defineProperty(t,k,d) {
            if (typeof k !== "string") return defineProperty(t,k,d);
            if (!("value" in d) || d.configurable===false) return false;
            apply(setItem,t,[k,d.value]);
            return true;
        },
        preventExtensions() {return false}
    };
    return target => {
        const proxy=new ProxyCtor(target,handler);
        set(objects,proxy,target);
        return proxy;
    };
})
