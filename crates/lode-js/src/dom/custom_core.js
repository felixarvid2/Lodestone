// These DOM operations must work before the registry is used. Even references
// saved before the first definition take part in subsequent upgrades.
(function(local,controls){
    "use strict";
    const bind=f=>Function.call.bind(f), def=Object.defineProperty, desc=Object.getOwnPropertyDescriptor;
    const setProto=Object.setPrototypeOf;
    const N=Node.prototype,E=Element.prototype,D=Document.prototype,H=globalThis.HTMLElement;
    const getter=(p,k)=>bind(desc(p,k).get);
    const owner=getter(N,"ownerDocument"),nodeName=getter(N,"nodeName");
    const create=bind(D.createElement), clone=bind(N.cloneNode), copy=bind(D.importNode), adopt=bind(D.adoptNode);
    const page=document, Type=TypeError;
    let active;
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true,enumerable:true})}
    def(E,"localName",{__proto__:null,get(){return local(this,true)},configurable:true});
    def(E,"tagName",{__proto__:null,get(){return nodeName(this)},configurable:true});

    function HTMLElement(){
        if(!active)throw new Type("Illegal constructor");
        return active.build(new.target);
    }
    HTMLElement.prototype=H.prototype;
    setProto(HTMLElement,Element);
    for(const ctor of [HTMLInputElement,HTMLTextAreaElement,HTMLSelectElement,HTMLOptionElement,
        HTMLButtonElement,HTMLFormElement,HTMLTemplateElement,HTMLScriptElement,HTMLStyleElement,
        HTMLLinkElement,HTMLIFrameElement,HTMLDialogElement,HTMLCanvasElement])setProto(ctor,HTMLElement);
    def(H.prototype,"constructor",{__proto__:null,value:HTMLElement,configurable:true,writable:true});
    def(globalThis,"HTMLElement",{__proto__:null,value:HTMLElement,writable:true,configurable:true});

    def(globalThis,"__lodeFormHistory",{__proto__:null,value:(from,to,kind)=>{
        if(active)controls.transition(from,to,kind,active.invoke);
    }});
    def(globalThis,"__lodeCustom",{__proto__:null,value:()=>{if(active)active.deliver()}});
    method(D,"createElement",function(name){
        const el=arguments.length?create(this,name):create(this);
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
