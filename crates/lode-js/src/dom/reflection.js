// Wrapper identity is weakly keyed by the node wrapper. Retaining a list
// or a map keeps its owner pinned through the usual NodeWrapper path.
(function(P,share,C,tokens,dataNames,check){
    "use strict";
    const get=P.attr,set=P.attribute,remove=C.remove;
    const find=P.weakMapGet,save=P.weakMapSet,WeakMap=P.WeakMap;
    const apply=P.reflectApply,define=P.defineProperty,ProxyCtor=P.Proxy;
    const fallback=P.reflectGet,has=C.has,descriptor=C.descriptor;
    const ownKeys=C.ownKeys,removeKey=P.reflectDeleteProperty,reflectSet=P.reflectSet;
    const defineKey=P.reflectDefineProperty,setProto=C.setProto;
    const OwnerError=P.TypeError,Exception=P.DOMException;
    const arrayKeys=P.arrayKeys,bare=P.setPrototypeOf;
    const arrayValues=P.arrayValues,arrayEntries=P.arrayEntries;
    const stringify=P.String,lower=P.lower,upper=P.toUpper;
    const own=(t,k)=>{const d=descriptor(t,k);if(d!==undefined)setProto(d,null);return d};
    const isIndex = key => typeof key === "string" && key !== "4294967295" && stringify(key >>> 0) === key;
    const owners = new WeakMap(), maps = new WeakMap();
    function owner(list) {
        const node = find(owners, list);
        if (!node) throw new OwnerError("Expected a DOMTokenList");
        return node;
    }
    // Per attribute the lists of the elements, and the attribute of each list.
    const caches={__proto__:null,"class":new WeakMap(),"for":new WeakMap(),rel:new WeakMap(),
        sandbox:new WeakMap(),sizes:new WeakMap()};
    const names=new WeakMap(),resourceLinks=new WeakMap();
    const tokenAttribute = list=>find(names,list);
    const flags={__proto__:null,"allow-downloads":1,"allow-forms":1,"allow-modals":1,
        "allow-orientation-lock":1,"allow-pointer-lock":1,"allow-popups":1,
        "allow-popups-to-escape-sandbox":1,"allow-presentation":1,"allow-same-origin":1,
        "allow-scripts":1,"allow-top-navigation":1,"allow-top-navigation-by-user-activation":1,
        "allow-top-navigation-to-custom-protocols":1};
    const items = list => apply(tokens, owner(list), [find(names,list),"list"]);
    // `[for, op, ...args]` without the array iterator or index setters a page can replace: the
    // list has no prototype and is filled by index.
    const call = (list, op, args) => {
        const a = bare([find(names,list), op], null);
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
        get length() { return apply(tokens, owner(this), [find(names,this),"length"]); }
        get value() { return get(owner(this), tokenAttribute(this)) ?? ""; }
        set value(v) { set(owner(this), tokenAttribute(this), v); }
        toString() { return get(owner(this), tokenAttribute(this)) ?? ""; }
        item(...args) { return call(this, "item", args); }
        contains(...args) { return call(this, "contains", args); }
        toggle(...args) { return call(this, "toggle", args); }
        replace(...args) { return call(this, "replace", args); }
        add(...args) { call(this, "add", args); }
        remove(...args) { call(this, "remove", args); }
        supports(value) {
            owner(this);
            if(!arguments.length||typeof value==="symbol")throw new OwnerError("Expected token");
            const name=lower(stringify(value));
            const kind=find(names,this);
            if(kind==="sandbox")return flags[name]===1;
            if(kind!=="rel")throw new OwnerError("No supported tokens for this list");
            if(find(resourceLinks,this))return name==="stylesheet"||name==="modulepreload"||
                name==="icon"||name==="apple-touch-icon";
            return name==="noopener"||name==="noreferrer"||name==="opener";
        }
        keys() { owner(this); return arrayKeys(this); }
        values() { owner(this); return arrayValues(this); }
        entries() { owner(this); return arrayEntries(this); }
        forEach(callback, receiver = undefined) {
            const node=owner(this),kind=find(names,this);
            if (typeof callback !== "function") throw new OwnerError("Expected a callback");
            const length=apply(tokens,node,[kind,"length"]);
            for(let i=0;i<length;++i){
                const value=apply(tokens,node,[kind,"item",i]);
                if(value!==null)apply(callback,receiver,[value,i,this]);
            }
        }
    }
    define(DOMTokenList.prototype, P.iterator, {__proto__:null,value:DOMTokenList.prototype.values, configurable:true, writable:true});
    const create = P.create;
    function classList() {return makeList(this,"class")}
    function makeList(node,name) {
        const cache=caches[name];
        get(node, "class"); // Check the receiver, even on a cache hit.
        let list = find(cache, node);
        if (list) return list;
        const at = k => apply(tokens, node, [name,"item", k]);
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
        save(cache, node, list); save(names,list,name);
        return list;
    }
    class DOMStringMap {
        constructor() { throw new OwnerError("Illegal constructor"); }
    }

    // Only ASCII letters participate in DOMStringMap name conversion.
    function property(s) {
        let out = "";
        for (let i=0;i<s.length;++i) {
            const c=i+1<s.length?s[i+1]:undefined;
            if (i+1<s.length && s[i]==="-" && c>="a" && c<="z") { out+=upper(c); ++i; }
            else out+=s[i];
        }
        return out;
    }
    function attribute(s) {
        if (typeof s !== "string" || s.length > 1024) return null;
        let out = "data-";
        for (let i=0;i<s.length;++i) {
            const c=s[i];
            if (c==="-" && i+1<s.length && s[i+1]>="a" && s[i+1]<="z") return null;
            out += c>="A" && c<="Z" ? "-"+lower(c) : c;
        }
        return out;
    }
    function dataset() {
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
    function reflect(p,key,tag,read,write) {
        share(p,key,{__proto__:null,configurable:true,enumerable:true,
            get:function(){return read(check(this,tag))},
            set:write?function(v){write(check(this,tag),v)}:undefined
        });
    }
    function rel(p,tag){
        reflect(p,"relList",tag,o=>{
            const list=makeList(o,"rel");
            if(tag==="link")save(resourceLinks,list,true);
            return list;
        },(o,v)=>set(o,"rel",v));
    }
    function links(p,tag,href){
        rel(p,tag);
        const parse=el=>{const s=href(el);try{return new C.URL(s)}catch{return null}};
        for(let i=0;i<C.keys.length;i++){
            const k=C.keys[i];
            reflect(p,k,tag,el=>{
                const u=parse(el);return u?C.read[k](u):k==="protocol"?":":"";
            },(el,value)=>{
                if(typeof value==="symbol")throw new OwnerError("Expected link component");
                value=stringify(value);
                const u=parse(el);
                if(!u)return;
                if(k==="origin"){
                    let other;try{other=new C.URL(value)}catch{return}
                    if(C.read.origin(other)==="null")return;
                    C.write.protocol(u,C.read.protocol(other));
                    C.write.hostname(u,C.read.hostname(other));
                    C.write.port(u,C.read.port(other));
                }else C.write[k](u,value);
                set(el,"href",C.href(u));
            });
        }
        reflect(p,"text",tag,C.getText,(el,v)=>C.putText(el,stringify(v)));
        share(p,"toString",{__proto__:null,value:function(){return href(this)},configurable:true,writable:true});
    }
    links(C.a,"a",C.anchorUrl);
    links(C.area,"area",C.areaUrl);
    rel(P.HTMLLinkElementPrototype,"link");
    rel(C.form,"form");
    reflect(P.HTMLLinkElementPrototype,"sizes","link",o=>makeList(o,"sizes"),(o,v)=>set(o,"sizes",v));
    reflect(C.iframe,"sandbox","iframe",o=>makeList(o,"sandbox"),(o,v)=>set(o,"sandbox",v));
    reflect(C.output,"htmlFor","output",o=>makeList(o,"for"),(o,v)=>set(o,"for",v));
    share(P.ElementPrototype,"classList",{__proto__:null,get:classList,set(v){set(this,"class",v)},configurable:true,enumerable:true});
    reflect(C.html,"dataset","html-element",el=>apply(dataset,el,[]));
    reflect(C.svg,"dataset","svg-element",el=>apply(dataset,el,[]));
    share(P.global,"DOMTokenList",{__proto__:null,value:DOMTokenList,writable:true,configurable:true});
    share(P.global,"DOMStringMap",{__proto__:null,value:DOMStringMap,writable:true,configurable:true});
})
