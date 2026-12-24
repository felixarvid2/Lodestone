// The members and the rare traps of token lists and data maps; `reflection.rs` makes the objects,
// one of each per element, and answers the reads and writes on them.
(function(P,share,C,tokens,tokenList,prepareTokens,dataNames,dataOwner,prepareData,check){
    "use strict";
    const get=P.attr,set=P.attribute,remove=C.remove;
    const find=P.weakMapGet,save=P.weakMapSet,WeakMap=P.WeakMap;
    const apply=P.reflectApply,define=P.defineProperty,indexOf=P.indexString;
    const fallback=P.reflectGet,has=C.has,descriptor=C.descriptor;
    const ownKeys=C.ownKeys,removeKey=P.reflectDeleteProperty,reflectSet=P.reflectSet;
    const defineKey=P.reflectDefineProperty,setProto=C.setProto;
    const OwnerError=P.TypeError,Exception=P.DOMException;
    const arrayKeys=P.arrayKeys,bare=P.setPrototypeOf;
    const arrayValues=P.arrayValues,arrayEntries=P.arrayEntries;
    const stringify=P.String,lower=P.lower,upper=P.toUpper;
    const own=(t,k)=>{const d=descriptor(t,k);if(d!==undefined)setProto(d,null);return d};
    const isIndex = key => typeof key === "string" && key !== "4294967295" && stringify(key >>> 0) === key;
    const resourceLinks=new WeakMap();
    // The tokens that `supports` knows, per list that has its own set.
    const supported=new WeakMap();
    // `list` is a token list or the target behind it. Throws for anything else.
    const run = (list, ...args) => apply(tokens, list, args);
    const owner = list => run(list, "owner");
    // An ownKeys result: `names` (converted by `convert`), then the own keys of `t`.
    const keyList = (names, convert, t) => {
        const keys = bare([], null), rest = ownKeys(t);
        for (let i = 0; i < names.length; i++) keys[i] = convert(names[i], i);
        for (let i = 0; i < rest.length; i++) keys[names.length + i] = rest[i];
        return keys;
    };
    class DOMTokenList {
        constructor() { throw new OwnerError("Illegal constructor"); }
        get value() { return run(this, "value"); }
        set value(v) { set(owner(this), run(this, "attribute"), v); }
        toString() { return run(this, "value"); }
        supports(value) {
            owner(this);
            if(!arguments.length||typeof value==="symbol")throw new OwnerError("Expected token");
            const name=lower(stringify(value));
            const known=find(supported,this);
            if(known!==undefined)return name!==""&&indexOf(" "+known+" "," "+name+" ")>=0&&indexOf(name," ")<0;
            if(run(this,"attribute")!=="rel")throw new OwnerError("No supported tokens for this list");
            if(find(resourceLinks,this))return name==="stylesheet"||name==="modulepreload"||
                name==="icon"||name==="apple-touch-icon"||
                name==="preload"&&run(this,"preloads");
            return name==="noopener"||name==="noreferrer"||name==="opener";
        }
        keys() { owner(this); return arrayKeys(this); }
        values() { owner(this); return arrayValues(this); }
        entries() { owner(this); return arrayEntries(this); }
        forEach(callback, receiver = undefined) {
            owner(this);
            if (typeof callback !== "function") throw new OwnerError("Expected a callback");
            const length=run(this,"length");
            for(let i=0;i<length;++i){
                const value=run(this,"item",i);
                if(value!==null)apply(callback,receiver,[value,i,this]);
            }
        }
    }
    define(DOMTokenList.prototype, P.iterator, {__proto__:null,value:DOMTokenList.prototype.values, configurable:true, writable:true});
    const at = (t,k) => run(t, "item", k);
    const classList = prepareTokens(DOMTokenList.prototype, {__proto__:null,
        get(t,k,r) { return isIndex(k) ? at(t,k) ?? undefined : fallback(t,k,r); },
        has(t,k) { return isIndex(k) ? at(t,k) !== null : has(t,k); },
        set(t,k,v,r) { return !isIndex(k) && reflectSet(t,k,v,r); },
        defineProperty(t,k,d) { setProto(d,null); return !isIndex(k) && defineKey(t,k,d); },
        deleteProperty(t,k) { return isIndex(k) ? at(t,k) === null : removeKey(t,k); },
        preventExtensions() { return false; },
        ownKeys(t) { return keyList(run(t,"list"), (_,i)=>stringify(i), t); },
        getOwnPropertyDescriptor(t,k) {
            if (!isIndex(k)) return own(t,k);
            const value = at(t,k);
            if (value !== null) return {__proto__:null, value, enumerable:true, configurable:true, writable:false};
        }
    });
    const makeList = (node, kind) => apply(tokenList, node, [kind]);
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
    const read = (t,key) => {
        const name = attribute(key);
        return name === null ? null : get(dataOwner(t), name);
    };
    function write(t,k,v) {
        const name = attribute(k);
        if (name === null) throw new Exception("Invalid dataset key", "SyntaxError");
        set(dataOwner(t), name, v);
        return true;
    }
    const dataGetters = prepareData(DOMStringMap.prototype, {__proto__:null,
        get(t,k,r) { return read(t,k) ?? fallback(t,k,r); },
        has(t,k) { return read(t,k) !== null || has(t,k); },
        set(t,k,v,r) { return typeof k === "symbol" ? reflectSet(t,k,v,r) : write(t,k,v); },
        defineProperty(t,k,d) {
            setProto(d,null); // A fresh copy made by the engine: read only what the caller gave.
            if (typeof k === "symbol") return defineKey(t,k,d);
            if ("get" in d || "set" in d || d.configurable === false) return false;
            return write(t,k,d.value);
        },
        deleteProperty(t,k) {
            if (typeof k === "symbol") return removeKey(t,k);
            const name = attribute(k);
            if (name !== null) remove(dataOwner(t), name);
            return true;
        },
        preventExtensions() { return false; },
        ownKeys(t) { return keyList(apply(dataNames,dataOwner(t),[]), property, t); },
        getOwnPropertyDescriptor(t,k) {
            const value = read(t,k);
            return value === null ? own(t,k) : {__proto__:null, value, enumerable:true, configurable:true, writable:true};
        }
    });
    function reflect(p,key,tag,read,write) {
        share(p,key,{__proto__:null,configurable:true,enumerable:true,
            get:function(){return read(check(this,tag))},
            set:write?function(v){write(check(this,tag),v)}:undefined
        });
    }
    function rel(p,tag){
        reflect(p,"relList",tag,o=>{
            const list=makeList(o,2);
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
    rel(C.svgLink,"svg-a");
    // A list over another attribute; `known` are the tokens `supports` knows.
    function tokensOf(p,key,tag,kind,attribute,known){
        reflect(p,key,tag,o=>{
            const list=makeList(o,kind);
            if(known!==undefined)save(supported,list,known);
            return list;
        },(o,v)=>set(o,attribute,v));
    }
    tokensOf(C.iframe,"sandbox","iframe",3,"sandbox","allow-downloads allow-forms allow-modals "+
        "allow-orientation-lock allow-pointer-lock allow-popups allow-popups-to-escape-sandbox "+
        "allow-presentation allow-same-origin allow-scripts allow-top-navigation "+
        "allow-top-navigation-by-user-activation allow-top-navigation-to-custom-protocols");
    tokensOf(P.HTMLLinkElementPrototype,"sizes","link",4,"sizes");
    tokensOf(P.HTMLLinkElementPrototype,"blocking","link",5,"blocking","render");
    tokensOf(C.script,"blocking","script",5,"blocking","render");
    tokensOf(P.HTMLStyleElementPrototype,"blocking","style",5,"blocking","render");
    tokensOf(P.ElementPrototype,"part","element",6,"part");
    reflect(C.output,"htmlFor","output",o=>makeList(o,1),(o,v)=>set(o,"for",v));
    share(P.ElementPrototype,"classList",{__proto__:null,get:classList,set(v){set(this,"class",v)},configurable:true,enumerable:true});
    share(C.html,"dataset",{__proto__:null,configurable:true,enumerable:true,get:dataGetters[0],set:undefined});
    share(C.svg,"dataset",{__proto__:null,configurable:true,enumerable:true,get:dataGetters[1],set:undefined});
    share(C.math,"dataset",{__proto__:null,configurable:true,enumerable:true,get:dataGetters[2],set:undefined});
    share(P.global,"DOMTokenList",{__proto__:null,value:DOMTokenList,writable:true,configurable:true});
    share(P.global,"DOMStringMap",{__proto__:null,value:DOMStringMap,writable:true,configurable:true});
})
