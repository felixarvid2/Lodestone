// Lazily installed attribute wrappers. The original methods and cache
// are captured when the node interfaces are created.
(function(P,share,K){
    "use strict";
    const {Node,E,create,has,names,read,owner,attrs}=K;
    const get=P.weakMapGet,set=P.weakMapSet,maps=new P.WeakMap();
    const fallback=P.reflectGet,bare=P.setPrototypeOf,lower=P.toLower,cut=P.stringSlice,indexOf=P.indexString;
    const stringify=P.String,ErrorCtor=P.TypeError,ProxyCtor=P.Proxy;
    function attrName(attr){return state(attrs,attr).name}
    function prefix(attr){
        const name=attrName(attr),i=indexOf(name,":");
        return i<0 ? null : cut(name,0,i);
    }
    function local(attr){
        const name=attrName(attr);
        return cut(name,P.lastIndexString(name,":")+1);
    }
    function namespace(attr){
        const p=prefix(attr);
        if(p==="xlink")return "http://www.w3.org/1999/xlink";
        if(p==="xml")return "http://www.w3.org/XML/1998/namespace";
        if(p==="xmlns"||attrName(attr)==="xmlns")return "http://www.w3.org/2000/xmlns/";
        return null;
    }
    function attrValue(attr){
        const s=state(attrs,attr);
        return s.last=read(s.el,s.name)??s.last;
    }
    function state(map,obj) {
        const s=get(map,obj);
        if (!s) throw new ErrorCtor("Illegal invocation");
        return s;
    }
    class Attr extends Node {
        constructor(){ throw new ErrorCtor("Illegal constructor"); }
        get ownerElement(){const s=state(attrs,this);return read(s.el,s.name)===null ? null : s.el;}
        get ownerDocument(){return owner(state(attrs,this).el)}
        get name(){return attrName(this)}
        get nodeName(){return attrName(this)}
        get localName(){return local(this)}
        get prefix(){return prefix(this)}
        get namespaceURI(){return namespace(this)}
        get specified(){return true}
        get nodeType(){return 2}
        get parentNode(){return null}
        get parentElement(){return null}
        get value(){return attrValue(this)}
        get nodeValue(){return attrValue(this)}
        get textContent(){return attrValue(this)}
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
        *[P.iterator](){
            const s=state(maps,this),all=names(s.el);
            for(let i=0;i<all.length;++i){const entry=item(s,all[i]);if(entry)yield entry;}
        }
    }
    const index = k => typeof k==="string" && k!=="4294967295" && stringify(k>>>0)===k;
    // An element of a fresh array of names, without reading past its end.
    const at = (a,i) => i<a.length ? a[i] : undefined;
    const byElement=new P.WeakMap();
    function attributes(el){
        let map=get(byElement,el);
        if(map)return map;
        names(el);
        const s={__proto__:null,el,entries:create(null),count:0};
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
        set(maps,map,s);set(byElement,el,map);
        return map;
    }
    share(E,"attributes",{__proto__:null,enumerable:true,configurable:true,get(){return attributes(this)}});
    share(P.global,"NamedNodeMap",{__proto__:null,value:NamedNodeMap,writable:true,configurable:true});
    share(P.global,"Attr",{__proto__:null,value:Attr,writable:true,configurable:true});
    // XPath reads the wrappers by name without consulting the public proxy.
    return P.freeze({__proto__:null,prefix,local,namespace,attrValue,
        at:(el,name)=>item(state(maps,attributes(el)),name)});
})
