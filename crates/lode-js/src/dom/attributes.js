// Lazily installed attribute wrappers. The original methods and cache
// are captured when the node interfaces are created.
(function(P,share,K,lookup,watch,status,remove,write,detached,attach){
    "use strict";
    const {Node,E,D,create,has,names,read,attrs}=K;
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
        return status(attr,3);
    }
    function attrValue(attr){
        const s=state(attrs,attr);
        const value=status(attr,1);
        if(value===null)return read(s.el,s.name);
        s.el=null;
        return value;
    }
    function ownerElement(attr){
        const s=state(attrs,attr);
        if(status(attr))s.el=null;
        return s.el;
    }
    function state(map,obj) {
        const s=get(map,obj);
        if (!s) throw new ErrorCtor("Illegal invocation");
        return s;
    }
    function ownerDocument(attr){return status(attr,2)}
    class Attr extends Node {
        constructor(){ throw new ErrorCtor("Illegal constructor"); }
        get ownerElement(){return ownerElement(this)}
        get ownerDocument(){return ownerDocument(this)}
        get name(){return attrName(this)}
        get nodeName(){return attrName(this)}
        get localName(){return local(this)}
        get prefix(){return prefix(this)}
        get namespaceURI(){return namespace(this)}
        get specified(){state(attrs,this);return true}
        get nodeType(){state(attrs,this);return 2}
        get parentNode(){state(attrs,this);return null}
        get parentElement(){state(attrs,this);return null}
        get value(){return attrValue(this)}
        set value(v){write(this,v)}
    }
    function item(s,name) {
        if (name==null) return null;
        const attr=watch(s.el,name,Attr.prototype);
        if(!get(attrs,attr)){
            const prefix=indexOf(name,":")<0 ? null : status(attr,4);
            set(attrs,attr,{__proto__:null,el:s.el,name,prefix});
        }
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
    function take(el,attr){
        remove(el,attr);
        get(attrs,attr).el=null;
        return attr;
    }
    function removeAttributeNode(attr){return take(this,attr)}
    function removeItem(s,attr){
        if(attr===null)throw new P.DOMException("No matching attribute","NotFoundError");
        return take(s.el,attr);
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
        setNamedItem(attr){
            const s=state(maps,this);
            required(arguments.length,1);
            return setAttributeNode.call(s.el,attr);
        }
        setNamedItemNS(attr){
            const s=state(maps,this);
            required(arguments.length,1);
            return setAttributeNode.call(s.el,attr);
        }
        removeNamedItem(key){
            const s=state(maps,this);
            required(arguments.length,1);
            return removeItem(s,named(s,key));
        }
        removeNamedItemNS(ns,local){
            const s=state(maps,this);
            required(arguments.length,2);
            return removeItem(s,byNS(s,ns,local));
        }
        [P.iterator](){state(maps,this);return P.arrayValues(this)}
    }
    const index = k => typeof k==="string" && k!=="4294967295" && stringify(k>>>0)===k;
    const byElement=new P.WeakMap();
    function attributes(el){
        let map=get(byElement,el);
        if(map)return map;
        lookup(el);
        const s={__proto__:null,el};
        // Supported names use their qualified spelling. The HTML
        // getNamedItem method independently folds ASCII case.
        const supported=k=>typeof k==="string"&&lookup(el,"name",k)===k;
        function key(t,k){
            if(index(k))return lookup(el,k>>>0);
            // A prototype proxy can mutate the element in its has trap.
            return typeof k==="string"&&!has(t,k)&&supported(k)?k:null;
        }
        map=new ProxyCtor(create(NamedNodeMap.prototype),{__proto__:null,
            get(t,k,r){
                const name=key(t,k);
                return name===null?fallback(t,k,r):item(s,name);
            },
            has(t,k){
                if(index(k))return lookup(el,k>>>0)!==null||has(t,k);
                return has(t,k)||supported(k);
            },
            ownKeys(t){
                const a=names(el), keys=bare([],null), seen=create(null);
                for(let i=0;i<a.length;++i)keys[i]=stringify(i);
                for(let i=0;i<a.length;++i){
                    const name=a[i];
                    if(!index(name)&&!seen[name]&&!has(t,name)){
                        seen[name]=true;
                        keys[keys.length]=name;
                    }
                }
                return keys;
            },
            getOwnPropertyDescriptor(t,k){
                const name=key(t,k);
                if(name!==null)return {__proto__:null,value:item(s,name),
                    enumerable:index(k),configurable:true,writable:false};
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
    function makeDetached(doc,source){
        const attr=detached(doc,source,Attr.prototype);
        set(attrs,attr,{__proto__:null,el:null,name:status(attr,5),prefix:status(attr,4)});
        return attr;
    }
    function createAttribute(name){
        required(arguments.length,1);
        return makeDetached(this,string(name));
    }
    function createAttributeNS(ns,name){
        required(arguments.length,2);
        const uri=ns===null||ns===undefined?"":string(ns);
        const attr=detached(this,string(name),Attr.prototype,uri),full=status(attr,5);
        set(attrs,attr,{__proto__:null,el:null,name:full,prefix:indexOf(full,":")<0?null:status(attr,4)});
        return attr;
    }
    function setAttributeNode(attr){
        required(arguments.length,1);
        const s=get(attrs,attr);
        if(!s)throw new ErrorCtor("Expected an Attr");
        const map=state(maps,attributes(this));
        const current=lookup(this,"name",s.name);
        const old=current===null?null:item(map,current);
        if(old===attr)return attr;
        attach(this,attr,old);
        s.el=this;
        if(old!==null)get(attrs,old).el=null;
        return old;
    }
    share(E,"getAttributeNode",{__proto__:null,enumerable:true,configurable:true,writable:true,value:getAttributeNode});
    share(E,"removeAttributeNode",{__proto__:null,enumerable:true,configurable:true,writable:true,value:removeAttributeNode});
    share(E,"getAttributeNodeNS",{__proto__:null,enumerable:true,configurable:true,writable:true,value:getAttributeNodeNS});
    share(E,"setAttributeNode",{__proto__:null,enumerable:true,configurable:true,writable:true,value:setAttributeNode});
    share(E,"setAttributeNodeNS",{__proto__:null,enumerable:true,configurable:true,writable:true,value:function setAttributeNodeNS(attr){
        required(arguments.length,1);
        return setAttributeNode.call(this,attr);
    }});
    share(D,"createAttribute",{__proto__:null,enumerable:true,configurable:true,writable:true,value:createAttribute});
    share(D,"createAttributeNS",{__proto__:null,enumerable:true,configurable:true,writable:true,value:createAttributeNS});
    share(P.global,"NamedNodeMap",{__proto__:null,value:NamedNodeMap,writable:true,configurable:true});
    share(P.global,"Attr",{__proto__:null,value:Attr,writable:true,configurable:true});
    // XPath reads the wrappers by name without consulting the public proxy.
    return P.freeze({__proto__:null,prefix,local,namespace,attrValue,ownerElement,ownerDocument,makeDetached,
        at:(el,name)=>item(state(maps,attributes(el)),name)});
})
