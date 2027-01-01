// These DOM operations must work before the registry is used. Even references
// saved before the first definition take part in subsequent upgrades.
(function(controls){
    "use strict";
    const bind=f=>Function.call.bind(f), def=Object.defineProperty, desc=Object.getOwnPropertyDescriptor;
    const setProto=Object.setPrototypeOf;
    const N=Node.prototype,E=Element.prototype,D=Document.prototype,H=globalThis.HTMLElement;
    const ElementCtor=globalThis.Element;
    const getter=(p,k)=>bind(desc(p,k).get);
    const owner=getter(N,"ownerDocument");
    const create=bind(D.createElement), clone=bind(N.cloneNode), copy=bind(D.importNode), adopt=bind(D.adoptNode);
    const page=document, Type=TypeError;
    let active;
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true,enumerable:true})}

    function HTMLElement(){
        if(!active)throw new Type("Illegal constructor");
        return active.build(new.target, HTMLElement, "HTMLElement", H.prototype);
    }
    HTMLElement.prototype=H.prototype;
    setProto(HTMLElement,ElementCtor);
    const names=Object.getOwnPropertyNames(globalThis);
    for(const name of names){
        if(!name.startsWith("HTML"))continue;
        if(name==="HTMLElement"||name==="HTMLUnknownElement"||name==="HTMLDocument"
            ||name==="HTMLCollection"||name==="HTMLAllCollection")continue;
        const ctor=desc(globalThis,name)?.value;
        if(!ctor||!ctor.prototype||!H.prototype.isPrototypeOf(ctor.prototype))continue;
        const proto=ctor.prototype;
        const C=function(){
            if(!active)throw new Type("Illegal constructor");
            return active.build(new.target,C,name,proto);
        };
        def(C,"name",{__proto__:null,value:name,configurable:true});
        C.prototype=proto;
        for(const key of Object.getOwnPropertyNames(ctor)){
            if(key!=="prototype"&&key!=="name"&&key!=="length"){
                const d=desc(ctor,key);
                if(d)def(C,key,d);
            }
        }
        setProto(C,HTMLElement);
        def(globalThis,name,{__proto__:null,value:C,writable:true,configurable:true});
        def(proto,"constructor",{__proto__:null,value:C,configurable:true,writable:true});
    }
    def(H.prototype,"constructor",{__proto__:null,value:HTMLElement,configurable:true,writable:true});
    def(globalThis,"HTMLElement",{__proto__:null,value:HTMLElement,writable:true,configurable:true});

    def(globalThis,"__lodeFormHistory",{__proto__:null,value:(from,to,kind)=>{
        if(active)controls.transition(from,to,kind,active.invoke);
    }});
    def(globalThis,"__lodeCustom",{__proto__:null,value:()=>{if(active)active.deliver()}});
    method(D,"createElement",function(name){
        const el=!arguments.length?create(this):arguments.length>1?create(this,name,arguments[1]):create(this,name);
        if(active&&this===page)active.upgrade(el);
        return el;
    });
    method(D,"importNode",function(n,deep=false){
        const el=copy(this,n,deep);
        if(active&&this===page)active.upgradeTree(el);
        return el;
    });
    method(N,"cloneNode",function(deep=false){
        const el=clone(this,deep);
        if(active&&owner(el)===page)active.upgradeTree(el);
        return el;
    });
    method(D,"adoptNode",function(n){
        return active?active.adopt(this,n):adopt(this,n);
    });
    return Object.freeze({__proto__:null,
        connect(ops){active=ops},
        controls,create,adopt,owner,
        type:getter(N,"nodeType"),connected:getter(N,"isConnected"),
        first:getter(N,"firstChild"),next:getter(N,"nextSibling"),names:bind(E.getAttributeNames),
        construct:Reflect.construct,Promise,includes:bind(Array.prototype.includes),
        contains:bind(String.prototype.includes),size:getter(Map.prototype,"size"),
        report:globalThis.console?.error.bind(console)
    });
})
