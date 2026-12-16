// Lazily installed attribute wrappers. The original methods and cache
// are captured when the node interfaces are created.
(function(P,share,K,lookup){
    "use strict";
    const {Node,E,create,has,names,read,owner,attrs}=K;
    const get=P.weakMapGet,set=P.weakMapSet,maps=new P.WeakMap();
    const fallback=P.reflectGet,bare=P.setPrototypeOf,cut=P.stringSlice,indexOf=P.indexString;
    const stringify=P.String,ErrorCtor=P.TypeError,ProxyCtor=P.Proxy;
    function attrName(attr){return state(attrs,attr).name}
    function prefix(attr){return state(attrs,attr).prefix}
    function local(attr){
        const {name,prefix}=state(attrs,attr);
        return prefix===null?name:cut(name,prefix.length+1);
    }
    function namespace(attr){
        const {el,name}=state(attrs,attr);
        return lookup(el,"uri",name);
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
        if (name==null) return null;
        const value=read(s.el,name);
        if (value===null) return null;
        if (s.entries[name]) return s.entries[name];
        if (s.count>=1024) {
            for(const k in s.entries) if(read(s.el,k)===null){delete s.entries[k];--s.count;}
        }
        const attr=create(Attr.prototype);
        const prefix=indexOf(name,":")<0 ? null : lookup(s.el,"prefix",name);
        set(attrs,attr,{__proto__:null,el:s.el,name,prefix,last:value});
        if(s.count<1024){s.entries[name]=attr;++s.count;}
        return attr;
    }
    function string(key){
        if(typeof key==="symbol")throw new ErrorCtor("Expected string");
        return stringify(key);
    }
    function named(s,key){
        return item(s,lookup(s.el,"name",string(key)));
    }
    function byNS(s,ns,local){
        return item(s,lookup(s.el,"ns",string(ns??""),string(local)));
    }
    function required(n,count){
        if(n<count)throw new ErrorCtor("Missing argument");
    }
    class NamedNodeMap {
        constructor(){throw new ErrorCtor("Illegal constructor");}
        get length(){return lookup(state(maps,this).el)}
        item(i){
            const s=state(maps,this);
            required(arguments.length,1);
            return item(s,lookup(s.el,i>>>0));
        }
        getNamedItem(key){
            const s=state(maps,this);
            required(arguments.length,1);
            return named(s,key);
        }
        getNamedItemNS(ns,local){
            const s=state(maps,this);
            required(arguments.length,2);
            return byNS(s,ns,local);
        }
        [P.iterator](){state(maps,this);return P.arrayValues(this)}
    }
    const index = k => typeof k==="string" && k!=="4294967295" && stringify(k>>>0)===k;
    const byElement=new P.WeakMap();
    function attributes(el){
        let map=get(byElement,el);
        if(map)return map;
        lookup(el);
        const s={__proto__:null,el,entries:create(null),count:0};
        const find=k=>index(k)?item(s,lookup(s.el,k>>>0)):named(s,k);
        map=new ProxyCtor(create(NamedNodeMap.prototype),{__proto__:null,
            get(t,k,r){return typeof k!=="string"||has(t,k)?fallback(t,k,r):find(k)??undefined;},
            has(t,k){return has(t,k)||(typeof k==="string" && find(k)!==null);},
            ownKeys(){
                const a=names(s.el), keys=bare([],null);
                for(let i=0;i<a.length;++i)keys[i]=stringify(i);
                return keys;
            },
            getOwnPropertyDescriptor(t,k){
                if(index(k)){const value=find(k);if(value)return {__proto__:null,value,enumerable:true,configurable:true,writable:false};}
            },
            set(){return false;},defineProperty(){return false;},deleteProperty(){return false;},preventExtensions(){return false;}
        });
        set(maps,map,s);set(byElement,el,map);
        return map;
    }
    share(E,"attributes",{__proto__:null,enumerable:true,configurable:true,get(){return attributes(this)}});
    function getAttributeNode(key){
        const s=state(maps,attributes(this));
        required(arguments.length,1);
        return named(s,key);
    }
    function getAttributeNodeNS(ns,local){
        const s=state(maps,attributes(this));
        required(arguments.length,2);
        return byNS(s,ns,local);
    }
    share(E,"getAttributeNode",{__proto__:null,enumerable:true,configurable:true,writable:true,value:getAttributeNode});
    share(E,"getAttributeNodeNS",{__proto__:null,enumerable:true,configurable:true,writable:true,value:getAttributeNodeNS});
    share(P.global,"NamedNodeMap",{__proto__:null,value:NamedNodeMap,writable:true,configurable:true});
    share(P.global,"Attr",{__proto__:null,value:Attr,writable:true,configurable:true});
    // XPath reads the wrappers by name without consulting the public proxy.
    return P.freeze({__proto__:null,prefix,local,namespace,attrValue,
        at:(el,name)=>item(state(maps,attributes(el)),name)});
})
