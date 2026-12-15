// Autonomous custom elements. Only native HTML wrappers can be upgraded.
// Pin successful instances so the wrapper cache cannot lose their prototypes.
(function(watch,local,take,controls){
    "use strict";
    const bind=f=>Function.call.bind(f), apply=Reflect.apply, construct=Reflect.construct;
    const def=Object.defineProperty, desc=Object.getOwnPropertyDescriptor, setProto=Object.setPrototypeOf;
    const N=Node.prototype,E=Element.prototype,D=Document.prototype, H=globalThis.HTMLElement;
    const getter=(p,k)=>bind(desc(p,k).get);
    const type=getter(N,"nodeType"), owner=getter(N,"ownerDocument"), connected=getter(N,"isConnected");
    const first=getter(N,"firstChild"), next=getter(N,"nextSibling"), nodeName=getter(N,"nodeName");
    const attr=bind(E.getAttribute), names=bind(E.getAttributeNames);
    const create=bind(D.createElement), clone=bind(N.cloneNode), copy=bind(D.importNode), adopt=bind(D.adoptNode);
    const str=String, Exception=DOMException, Type=TypeError, P=Promise, page=document;
    const get=bind(Map.prototype.get), set=bind(Map.prototype.set), remove=bind(Map.prototype.delete);
    const size=getter(Map.prototype,"size"), includes=bind(Array.prototype.includes), push=bind(Array.prototype.push);
    const defs=new Map(), ctors=new Map(), instances=new Map(), waiting=new Map();
    const reserved=["annotation-xml","color-profile","font-face","font-face-src","font-face-uri",
        "font-face-format","font-face-name","missing-glyph"];
    const validChars=/^[a-z][-.0-9_a-z\u00b7\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u037d\u037f-\u1fff\u200c-\u200d\u203f-\u2040\u2070-\u218f\u2c00-\u2fef\u3001-\ud7ff\uf900-\ufdcf\ufdf0-\ufffd\u{10000}-\u{effff}]*$/u;
    // validChars is internal: matched with the original exec, never the page's test.
    const exec=bind(RegExp.prototype.exec), contains=bind(String.prototype.includes);
    function valid(name){return contains(name,"-") && exec(validChars,name)!==null && !includes(reserved,name)}
    const limit=()=>new Exception("Custom element limit","QuotaExceededError");
    const duplicate=()=>new Exception("Unsupported or duplicate definition","NotSupportedError");
    let depth=0, building=null, defining=false;
    const report=e=>{try{console.error(e)}catch{}};
    function invoke(el,key,args){
        const d=get(instances,el);
        if(!d||!d[key]||depth>=12)return;
        if(key==="attributeChangedCallback"&&!includes(d.observed,args[0]))return;
        depth++;
        try{apply(d[key],el,args)}catch(e){report(e)}finally{depth--}
    }
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true,enumerable:true})}
    def(E,"localName",{__proto__:null,get(){return local(this,true)},configurable:true});
    def(E,"tagName",{__proto__:null,get(){return nodeName(this)},configurable:true});

    // super() consumes the pending wrapper once. Direct new C() instead
    // allocates an HTML node of the name registered for new.target.
    function HTMLElement(){
        const d=get(ctors,new.target);
        if(!d)throw new Type("Illegal constructor");
        if(building && building.d===d){
            if(building.used)throw new Type("Already constructed");
            building.used=true;
            controls.init(building.el,d.associated);
            return building.el;
        }
        if(size(instances)>=4096)throw limit();
        const el=create(page,d.name);
        setProto(el,d.proto);
        set(instances,el,d);
        watch(el);
        controls.init(el,d.associated);
        return el;
    }
    HTMLElement.prototype=H.prototype;
    setProto(HTMLElement,Element);
    for(const ctor of [HTMLInputElement,HTMLTextAreaElement,HTMLSelectElement,HTMLOptionElement,
        HTMLButtonElement,HTMLFormElement,HTMLTemplateElement,HTMLScriptElement,HTMLStyleElement,
        HTMLLinkElement,HTMLIFrameElement,HTMLDialogElement,HTMLCanvasElement])setProto(ctor,HTMLElement);
    def(H.prototype,"constructor",{__proto__:null,value:HTMLElement,configurable:true,writable:true});
    def(globalThis,"HTMLElement",{__proto__:null,value:HTMLElement,writable:true,configurable:true});

    function upgrade(el){
        if(!size(defs)||type(el)!==1||get(instances,el)!==undefined)return;
        const d=get(defs,local(el));
        if(!d)return;
        if(depth>=12||size(instances)>=4096)throw limit();
        set(instances,el,null); // A failed constructor must never be retried.
        const initial=setProto([],null), wasConnected=connected(el);
        if(d.observed.length){
            const keys=names(el);
            for(let i=0;i<keys.length;i++)if(includes(d.observed,keys[i]))
                push(initial,[keys[i],null,attr(el,keys[i]),null]);
        }
        const outer=building;
        depth++;
        building={__proto__:null,d,el,used:false};
        try{
            setProto(el,d.proto);
            if(construct(d.ctor,[])!==el||!building.used)throw new Type("Wrong custom element instance");
            set(instances,el,d);
            watch(el);
        }catch(e){report(e);return}finally{building=outer;depth--}
        for(let i=0;i<initial.length;i++)invoke(el,"attributeChangedCallback",initial[i]);
        controls.sync(invoke);
        if(wasConnected)invoke(el,"connectedCallback",[]);
    }
    function tree(root,filter){
        type(root);
        // Internal: prototype-less, so that no index setter on Array.prototype sees them.
        const stack=setProto([],null), list=setProto([],null);
        stack[0]=root;
        while(stack.length){
            const n=stack[stack.length-1];stack.length--;
            if(type(n)===1&&filter(n))push(list,n);
            if(n!==root&&next(n))push(stack,next(n));
            if(first(n))push(stack,first(n));
        }
        return list;
    }
    function upgradeTree(root,only){
        if(!size(defs)){type(root);return}
        const list=tree(root,n=>only?local(n)===only:!!get(defs,local(n)));
        for(let i=0;i<list.length;i++)upgrade(list[i]);
    }
    // Drain in mutation order, before control returns to the caller of a DOM
    // operation. A nested operation gets a separate, bounded reaction stack.
    function deliver(){
        const changes=take();
        if(depth>=12)return;
        for(let i=0;i<changes.length;i++){
            const el=changes[i][0],key=changes[i][1],args=changes[i][2];
            if(key==="connectedCallback"&&get(instances,el)===undefined)upgrade(el);
            else invoke(el,key,args);
        }
        controls.sync(invoke);
    }
    def(globalThis,"__lodeFormHistory",{__proto__:null,value:(from,to,kind)=>controls.transition(from,to,kind,invoke)});
    def(globalThis,"__lodeCustom",{__proto__:null,value:deliver});
    method(D,"createElement",function(name){
        const el=arguments.length?create(this,name):create(this);
        if(this===page)upgrade(el);
        return el;
    });
    method(D,"importNode",function(n,deep=false){
        const el=copy(this,n,deep);
        if(this===page)upgradeTree(el);
        return el;
    });
    method(N,"cloneNode",function(deep=false){
        const el=clone(this,deep);
        if(owner(el)===page)upgradeTree(el);
        return el;
    });
    method(D,"adoptNode",function(n){
        const old=owner(n), moved=old!==this && size(instances)?tree(n,e=>!!get(instances,e)):[];
        const attached=connected(n), el=adopt(this,n);
        for(let i=0;i<moved.length;i++)watch(moved[i]);
        deliver();
        for(let i=0;i<moved.length;i++){
            if(attached)invoke(moved[i],"disconnectedCallback",[]);
            invoke(moved[i],"adoptedCallback",[old,this]);
        }
        return el;
    });

    const token={};
    const callbacks=setProto(["connectedCallback","disconnectedCallback","adoptedCallback","attributeChangedCallback",
        "formAssociatedCallback","formResetCallback","formDisabledCallback","formStateRestoreCallback"],null);
    class CustomElementRegistry{
        constructor(t){if(t!==token)throw new Type("Illegal constructor")}
        define(name,ctor,options={}){
            name=str(name);
            if(!valid(name))throw new Exception("Invalid custom element name","SyntaxError");
            if(typeof ctor!=="function")throw new Type("Expected constructor");
            if(options?.extends!==undefined||defining||get(defs,name)||get(ctors,ctor))throw duplicate();
            if(size(defs)>=256||name.length>1024)throw limit();
            defining=true;
            let d;
            try{
                const proto=ctor.prototype;
                if(!proto||typeof proto!=="object")throw new Type("Expected prototype");
                d={__proto__:null,name,ctor,proto,observed:setProto([],null),associated:!!ctor.formAssociated};
                for(let i=0;i<callbacks.length;i++){
                    const key=callbacks[i];
                    const callback=proto[key];
                    if(callback!==undefined&&typeof callback!=="function")throw new Type("Invalid callback");
                    d[key]=callback;
                }
                if(d.attributeChangedCallback){
                    for(const k of ctor.observedAttributes??[]){
                        if(d.observed.length>=256)throw limit();
                        push(d.observed,str(k));
                    }
                }
            }finally{defining=false}
            set(defs,name,d);set(ctors,ctor,d);watch(page,name);
            upgradeTree(page,name);
            const pending=get(waiting,name);
            if(pending){remove(waiting,name);pending.resolve(ctor)}
        }
        get(name){return get(defs,str(name))?.ctor}
        getName(ctor){return get(ctors,ctor)?.name??null}
        whenDefined(name){
            name=str(name);
            if(!valid(name))return P.reject(new Exception("Invalid custom element name","SyntaxError"));
            const d=get(defs,name);
            if(d)return P.resolve(d.ctor);
            let record=get(waiting,name);
            if(!record){
                if(size(waiting)>=256||name.length>1024)return P.reject(limit());
                record={__proto__:null};record.promise=new P(resolve=>{record.resolve=resolve});
                set(waiting,name,record);
            }
            return record.promise;
        }
        upgrade(root){upgradeTree(root)}
    }
    def(globalThis,"CustomElementRegistry",{__proto__:null,value:CustomElementRegistry,writable:true,configurable:true});
    def(globalThis,"customElements",{__proto__:null,value:new CustomElementRegistry(token),configurable:true});
})
