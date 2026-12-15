(function () {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get), set = bind(WeakMap.prototype.set);
    const define = Object.defineProperty, descriptor = Object.getOwnPropertyDescriptor;
    const create = Object.create, fallback = Reflect.get, has = Reflect.has, bare = Object.setPrototypeOf;
    const names = bind(Element.prototype.getAttributeNames);
    const read = bind(Element.prototype.getAttribute);
    const lower = bind(String.prototype.toLowerCase), split = bind(String.prototype.split);
    const stringify = String, ErrorCtor = TypeError, ProxyCtor = Proxy;
    const maps = new WeakMap(), attrs = new WeakMap();
    const cache = (p, key) => {
        const original = bind(descriptor(p,key).get), memo = new WeakMap();
        define(p,key,{__proto__:null,configurable:true, enumerable:true, get(){
            let v=get(memo,this);
            if (!v) {v=original(this);set(memo,this,v);}
            return v;
        }});
    };
    cache(Node.prototype,"childNodes");
    for (const key of ["forms","images","links","scripts"]) cache(Document.prototype,key);
    for (const p of [Element.prototype,Document.prototype,DocumentFragment.prototype]) cache(p,"children");

    function state(map,obj) {
        const s=get(map,obj);
        if (!s) throw new ErrorCtor("Illegal invocation");
        return s;
    }
    class Attr extends Node {
        constructor(){ throw new ErrorCtor("Illegal constructor"); }
        get ownerElement(){const s=state(attrs,this);return read(s.el,s.name)===null ? null : s.el;}
        get ownerDocument(){return state(attrs,this).el.ownerDocument;}
        get name(){return state(attrs,this).name;}
        get nodeName(){return this.name;}
        get localName(){const a=split(this.name,":");return a[a.length-1];}
        get prefix(){const a=split(this.name,":");return a.length>1 ? a[0] : null;}
        get namespaceURI(){
            if(this.prefix==="xlink")return "http://www.w3.org/1999/xlink";
            if(this.prefix==="xml")return "http://www.w3.org/XML/1998/namespace";
            if(this.prefix==="xmlns"||this.name==="xmlns")return "http://www.w3.org/2000/xmlns/";
            return null;
        }
        get specified(){return true;}
        get nodeType(){return 2;}
        get parentNode(){return null;}
        get parentElement(){return null;}
        get value(){
            const s=state(attrs,this);
            return s.last=read(s.el,s.name)??s.last;
        }
        get nodeValue(){return this.value;}
        get textContent(){return this.value;}
    }
    function item(s,name) {
        if (name===undefined) return null;
        const value=read(s.el,name);
        if (value===null) return null;
        if (s.entries[name]) return s.entries[name];
        if (s.count>=1024) {
            for(const k in s.entries) if(read(s.el,k)===null){delete s.entries[k];--s.count;}
        }
        const attr=create(Attr.prototype);
        set(attrs,attr,{__proto__:null,el:s.el,name,last:value});
        if(s.count<1024){s.entries[name]=attr;++s.count;}
        return attr;
    }
    function named(s,key){
        if(read(s.el,key)===null)return null;
        const all=names(s.el), norm=lower(key);
        for(let i=0;i<all.length;++i)if(lower(all[i])===norm)return item(s,all[i]);
        return null;
    }
    class NamedNodeMap {
        constructor(){throw new ErrorCtor("Illegal constructor");}
        get length(){return names(state(maps,this).el).length;}
        item(i){const s=state(maps,this);return item(s,at(names(s.el),i>>>0));}
        getNamedItem(key){return named(state(maps,this),stringify(key));}
        *[Symbol.iterator](){
            const s=state(maps,this),all=names(s.el);
            for(let i=0;i<all.length;++i){const entry=item(s,all[i]);if(entry)yield entry;}
        }
    }
    const index = k => typeof k==="string" && k!=="4294967295" && stringify(k>>>0)===k;
    // An element of a fresh array of names, without reading past its end.
    const at = (a,i) => i<a.length ? a[i] : undefined;
    const byElement=new WeakMap();
    define(Element.prototype,"attributes",{__proto__:null,enumerable:true,configurable:true,get(){
        let map=get(byElement,this);
        if(map)return map;
        names(this);
        const s={__proto__:null,el:this,entries:create(null),count:0};
        const lookup=k=>index(k)?item(s,at(names(s.el),k>>>0)):named(s,k);
        map=new ProxyCtor(create(NamedNodeMap.prototype),{__proto__:null,
            get(t,k,r){return typeof k!=="string"||has(t,k)?fallback(t,k,r):lookup(k)??undefined;},
            has(t,k){return has(t,k)||(typeof k==="string" && lookup(k)!==null);},
            ownKeys(){
                const a=names(s.el), keys=bare([],null);
                for(let i=0;i<a.length;++i)keys[i]=stringify(i);
                return keys;
            },
            getOwnPropertyDescriptor(t,k){
                if(index(k)){const value=lookup(k);if(value)return {__proto__:null,value,enumerable:true,configurable:true,writable:false};}
            },
            set(){return false;},defineProperty(){return false;},deleteProperty(){return false;},preventExtensions(){return false;}
        });
        set(maps,map,s);set(byElement,this,map);
        return map;
    }});
    define(globalThis,"NamedNodeMap",{__proto__:null,value:NamedNodeMap,writable:true,configurable:true});
    define(globalThis,"Attr",{__proto__:null,value:Attr,writable:true,configurable:true});
})()
