// Named properties expose the same live, origin-checked storage as the
// methods. Hide collisions with inherited properties (including __proto__).
(function (proto) {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get), set = bind(WeakMap.prototype.set);
    const objects = new WeakMap(), ProxyCtor = Proxy;
    const {apply, has, get: read, ownKeys, set: write, deleteProperty, defineProperty,
        getOwnPropertyDescriptor: descriptor, setPrototypeOf} = Reflect;
    const length = descriptor(proto, "length").get;
    // A trap result the engine reads as a descriptor: without prototype, so only own fields count.
    const own = (t,k) => { const d = descriptor(t,k); if (d !== undefined) setPrototypeOf(d,null); return d; };
    const {getItem, setItem, removeItem, key} = proto;
    const define = Object.defineProperty;
    const original = obj => get(objects,obj) || obj;
    for (const name of ["key", "getItem", "setItem", "removeItem", "clear"]) {
        const method = proto[name];
        const wrapper = function (...args) {return apply(method,original(this),args)};
        define(wrapper, "length", {__proto__:null,value:method.length});
        define(wrapper, "name", {__proto__:null,value:name});
        define(proto, name, {__proto__:null,value:wrapper});
    }
    define(proto, "length", {__proto__:null, get() {return apply(length,original(this),[])} });
    const hidden = (target,k) => typeof k !== "string" || has(target,k);
    const handler = {__proto__:null,
        get(t,k,receiver) {
            if (hidden(t,k)) return read(t,k,receiver);
            const value=apply(getItem,t,[k]);
            return value===null ? undefined : value;
        },
        set(t,k,v,receiver) {
            if (typeof k !== "string") return write(t,k,v,receiver);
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
                    define(result, result.length, {__proto__:null,value:k, configurable:true, writable:true, enumerable:true});
            }
            return result;
        },
        getOwnPropertyDescriptor(t,k) {
            if (hidden(t,k)) return own(t,k);
            const value=apply(getItem,t,[k]);
            if (value!==null) return {__proto__:null, value, enumerable:true, writable:true, configurable:true};
        },
        defineProperty(t,k,d) {
            setPrototypeOf(d,null); // A fresh copy made by the engine: read only what the caller gave.
            if (typeof k !== "string") return defineProperty(t,k,d);
            if (!("value" in d) || d.configurable===false) return false;
            apply(setItem,t,[k,d.value]);
            return true;
        },
        preventExtensions() {return false}
    };
    function wrap(target) {
        const proxy=new ProxyCtor(target,handler);
        set(objects,proxy,target);
        return proxy;
    }
    return [wrap, original];
})
