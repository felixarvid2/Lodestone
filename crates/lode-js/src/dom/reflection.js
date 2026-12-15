// Wrapper identity is weakly keyed by the node wrapper. Retaining a list
// or a map keeps its owner pinned through the usual NodeWrapper path.
(function (tokens, dataNames) {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const get = bind(Element.prototype.getAttribute), set = bind(Element.prototype.setAttribute);
    const remove = bind(Element.prototype.removeAttribute);
    const find = bind(WeakMap.prototype.get), save = bind(WeakMap.prototype.set);
    const apply = Reflect.apply, define = Object.defineProperty, ProxyCtor = Proxy;
    const fallback = Reflect.get, has = Reflect.has, descriptor = Reflect.getOwnPropertyDescriptor;
    const ownKeys = Reflect.ownKeys, removeKey = Reflect.deleteProperty, reflectSet = Reflect.set;
    const defineKey = Reflect.defineProperty, setProto = Reflect.setPrototypeOf;
    // A trap result the engine reads as a descriptor: without prototype, so only own fields count.
    const own = (t,k) => { const d = descriptor(t,k); if (d !== undefined) setProto(d,null); return d; };
    const OwnerError = TypeError, Exception = DOMException;
    const arrayKeys = bind(Array.prototype.keys), bare = Object.setPrototypeOf;
    const arrayValues = bind(Array.prototype.values), arrayEntries = bind(Array.prototype.entries);
    const stringify = String, lower = bind(String.prototype.toLowerCase), upper = bind(String.prototype.toUpperCase);
    const isIndex = key => typeof key === "string" && key !== "4294967295" && stringify(key >>> 0) === key;
    const owners = new WeakMap(), lists = new WeakMap(), maps = new WeakMap();
    function owner(list) {
        const node = find(owners, list);
        if (!node) throw new OwnerError("Expected a DOMTokenList");
        return node;
    }
    const forLists=new WeakMap(),relLists=new WeakMap(),isFor=new WeakMap();
    const tokenAttribute = list=>find(isFor,list)===2?"rel":find(isFor,list)?"for":"class";
    const items = list => apply(tokens, owner(list), [find(isFor,list),"list"]);
    // `[for, op, ...args]` without the array iterator or index setters a page can replace: the
    // list has no prototype and is filled by index.
    const call = (list, op, args) => {
        const a = bare([find(isFor,list), op], null);
        for (let i = 0; i < args.length; i++) a[i + 2] = args[i];
        return apply(tokens, owner(list), a);
    };
    // An ownKeys result: `names` (converted by `convert`), then the own keys of `t`.
    const keyList = (names, convert, t) => {
        const keys = bare([], null), rest = ownKeys(t);
        for (let i = 0; i < names.length; i++) keys[i] = convert(names[i], i);
        for (let i = 0; i < rest.length; i++) keys[names.length + i] = rest[i];
        return keys;
    };
    class DOMTokenList {
        constructor() { throw new OwnerError("Illegal constructor"); }
        get length() { return apply(tokens, owner(this), [find(isFor,this),"length"]); }
        get value() { return get(owner(this), tokenAttribute(this)) ?? ""; }
        set value(v) { set(owner(this), tokenAttribute(this), v); }
        toString() { return get(owner(this), tokenAttribute(this)) ?? ""; }
        item(...args) { return call(this, "item", args); }
        contains(...args) { return call(this, "contains", args); }
        toggle(...args) { return call(this, "toggle", args); }
        replace(...args) { return call(this, "replace", args); }
        add(...args) { call(this, "add", args); }
        remove(...args) { call(this, "remove", args); }
        supports() { throw new OwnerError("No supported tokens for class"); }
        keys() { return arrayKeys(items(this)); }
        values() { return arrayValues(items(this)); }
        entries() { return arrayEntries(items(this)); }
        forEach(callback, receiver = undefined) {
            if (typeof callback !== "function") throw new OwnerError("Expected a callback");
            const values = items(this);
            for (let i = 0; i < values.length; ++i) apply(callback, receiver, [values[i], i, this]);
        }
    }
    define(DOMTokenList.prototype, Symbol.iterator, {__proto__:null,value:DOMTokenList.prototype.values, configurable:true, writable:true});
    const create = Object.create;
    function classList() {return makeList(this,false)}
    function makeList(node,output) {
        const cache=output===2?relLists:output?forLists:lists;
        get(node, "class"); // Check the receiver, even on a cache hit.
        let list = find(cache, node);
        if (list) return list;
        const at = k => apply(tokens, node, [output,"item", k]);
        list = new ProxyCtor(create(DOMTokenList.prototype), {__proto__:null,
            get(t,k,r) { return isIndex(k) ? at(k) ?? undefined : fallback(t,k,r); },
            has(t,k) { return isIndex(k) ? at(k) !== null : has(t,k); },
            set(t,k,v,r) { return !isIndex(k) && reflectSet(t,k,v,r); },
            defineProperty(t,k,d) { setProto(d,null); return !isIndex(k) && defineKey(t,k,d); },
            deleteProperty(t,k) { return isIndex(k) ? at(k) === null : removeKey(t,k); },
            preventExtensions() { return false; },
            ownKeys(t) { return keyList(items(list), (_,i)=>stringify(i), t); },
            getOwnPropertyDescriptor(t,k) {
                if (!isIndex(k)) return own(t,k);
                const value = at(k);
                if (value !== null) return {__proto__:null, value, enumerable:true, configurable:true, writable:false};
            }
        });
        save(owners, list, node);
        save(cache, node, list); save(isFor,list,output);
        return list;
    }
    class DOMStringMap {
        constructor() { throw new OwnerError("Illegal constructor"); }
    }

    // Only ASCII letters participate in DOMStringMap name conversion.
    function property(s) {
        let out = "";
        for (let i=0;i<s.length;++i) {
            const c=s[i+1];
            if (s[i]==="-" && c>="a" && c<="z") { out+=upper(c); ++i; }
            else out+=s[i];
        }
        return out;
    }
    function attribute(s) {
        if (typeof s !== "string" || s.length > 1024) return null;
        let out = "data-";
        for (let i=0;i<s.length;++i) {
            const c=s[i];
            if (c==="-" && s[i+1]>="a" && s[i+1]<="z") return null;
            out += c>="A" && c<="Z" ? "-"+lower(c) : c;
        }
        return out;
    }
    function dataset() {
        get(this, "id");
        let data = find(maps, this);
        if (data) return data;
        const node = this;
        const read = key => {
            const name = attribute(key);
            return name === null ? null : get(node, name);
        };
        function write(k,v) {
            const name = attribute(k);
            if (name === null) throw new Exception("Invalid dataset key", "SyntaxError");
            set(node, name, v);
            return true;
        }
        data = new ProxyCtor(create(DOMStringMap.prototype), {__proto__:null,
            get(t,k,r) { return read(k) ?? fallback(t,k,r); },
            has(t,k) { return read(k) !== null || has(t,k); },
            set(t,k,v,r) { return typeof k === "symbol" ? reflectSet(t,k,v,r) : write(k,v); },
            defineProperty(t,k,d) {
                setProto(d,null); // A fresh copy made by the engine: read only what the caller gave.
                if (typeof k === "symbol") return defineKey(t,k,d);
                if ("get" in d || "set" in d || d.configurable === false) return false;
                return write(k,d.value);
            },
            deleteProperty(t,k) {
                if (typeof k === "symbol") return removeKey(t,k);
                const name = attribute(k);
                if (name !== null) remove(node, name);
                return true;
            },
            preventExtensions() { return false; },
            ownKeys(t) { return keyList(apply(dataNames,node,[]), property, t); },
            getOwnPropertyDescriptor(t,k) {
                const value = read(k);
                return value === null ? own(t,k) : {__proto__:null, value, enumerable:true, configurable:true, writable:true};
            }
        });
        save(maps,node,data);
        return data;
    }
    const URLCtor=URL;
    const linkParts=["origin","protocol","username","password","host","hostname","port","pathname","search","hash"];
    for(const p of [HTMLAnchorElement.prototype,HTMLAreaElement.prototype,HTMLLinkElement.prototype]){
        define(p,"relList",{__proto__:null,get(){return makeList(this,2)},set(v){set(this,"rel",v)},enumerable:true,configurable:true});
        if(p===HTMLLinkElement.prototype)continue;
        const href=bind(descriptor(p,"href").get);
        const parse=el=>{const s=href(el);try{return new URLCtor(s)}catch{return null}};
        for(let i=0;i<linkParts.length;i++){
            const k=linkParts[i];
            define(p,k,{__proto__:null,configurable:true,enumerable:true,get(){
                const u=parse(this);return u?u[k]:k==="protocol"?":":"";
            },set(value){
                value=stringify(value);const u=parse(this);if(!u)return;
                if(k==="origin"){
                    let other;try{other=new URLCtor(value)}catch{return}
                    if(other.origin==="null")return;
                    u.protocol=other.protocol;u.hostname=other.hostname;u.port=other.port;
                }else u[k]=value;
                set(this,"href",u.href);
            }});
        }
        define(p,"text",{__proto__:null,get(){return this.textContent},set(v){this.textContent=stringify(v)},enumerable:true,configurable:true});
        define(p,"toString",{__proto__:null,value:function(){return href(this)},configurable:true,writable:true});
    }
    define(HTMLOutputElement.prototype,"htmlFor",{__proto__:null,get(){return makeList(this,true)},set(v){set(this,"for",v)},configurable:true,enumerable:true});
    define(Element.prototype, "classList", {__proto__:null,get:classList, set(v){set(this,"class",v)}, configurable:true, enumerable:true});
    define(HTMLElement.prototype, "dataset", {__proto__:null,get:dataset, configurable:true, enumerable:true});
    define(globalThis, "DOMTokenList", {__proto__:null,value:DOMTokenList, writable:true, configurable:true});
    define(globalThis, "DOMStringMap", {__proto__:null,value:DOMStringMap, writable:true, configurable:true});
})
