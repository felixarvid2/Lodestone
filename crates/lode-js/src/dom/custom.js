// The per-document registry and reactions. The eager DOM entry points
// only use this record once a definition has been accepted.
(function(P,expose,C,watch,local,take,inside,staleOwners,isValue,known,interfaceHas){
    "use strict";
    const apply=P.reflectApply, construct=C.construct, setProto=P.setPrototypeOf;
    const type=C.type, owner=C.owner, connected=C.connected, first=C.first, next=C.next;
    const attr=P.attr, names=C.names, create=C.create, controls=C.controls;
    const str=P.String, Exception=P.DOMException, Type=P.TypeError, page=P.page;
    const get=P.mapGet, set=P.mapSet, remove=P.mapDelete;
    const size=C.size, includes=C.includes, push=P.arrayPush;
    const defs=new P.Map(), ctors=new P.Map(), waiting=new P.Map();
    // By element, which it keeps as long as script or its tree does.
    const instances=new P.WeakMap(), state=P.weakMapGet, mark=P.weakMapSet;
    const reserved=["annotation-xml","color-profile","font-face","font-face-src","font-face-uri",
        "font-face-format","font-face-name","missing-glyph"];
    const validChars=/^[a-z][-.0-9_a-z\u00b7\u00c0-\u00d6\u00d8-\u00f6\u00f8-\u037d\u037f-\u1fff\u200c-\u200d\u203f-\u2040\u2070-\u218f\u2c00-\u2fef\u3001-\ud7ff\uf900-\ufdcf\ufdf0-\ufffd\u{10000}-\u{effff}]*$/u;
    // validChars is internal: matched with the original exec, never the page's test.
    const exec=P.regexpExec, contains=C.contains;
    function valid(name){return contains(name,"-") && exec(validChars,name)!==null && !includes(reserved,name)}
    const limit=()=>new Exception("Custom element limit","QuotaExceededError");
    const duplicate=()=>new Exception("Unsupported or duplicate definition","NotSupportedError");
    // Reactions within reactions: each level is a component that makes the next one. The engine's
    // own limit of native calls holds as well.
    const MAX_DEPTH=100, MAX_NAMES=4096;
    let depth=0, building=null, defining=false;
    const report=e=>{try{C.report?.(e)}catch{}};
    function invoke(el,key,args){
        const d=state(instances,el);
        if(!d||!d[key]||depth>=MAX_DEPTH)return;
        if(key==="attributeChangedCallback"&&!includes(d.observed,args[0]))return;
        depth++;
        try{apply(d[key],el,args)}catch(e){report(e)}finally{depth--}
    }
    // Look up a definition by local name and is value (HTML section 4.13.3).
    function lookup(name,is){
        const d=get(defs,name);
        if(d&&d.localName===name)return d;
        if(is!==null&&is!==undefined){
            const c=get(defs,is);
            if(c&&c.localName===name)return c;
        }
        return null;
    }
    function definitionOf(el){
        const name=local(el);
        if(name===null)return null;
        return lookup(name,isValue(el));
    }
    function checkConstructor(active,iface,d){
        if(d.localName===d.name){
            if(iface!=="HTMLElement")throw new Type("Illegal constructor");
        }else if(!interfaceHas(iface,d.localName)){
            throw new Type("Illegal constructor");
        }
    }
    // super() consumes the pending wrapper once. Direct new C() instead
    // allocates an HTML node of the definition's local name and is value.
    function build(newTarget,active,iface,ifaceProto){
        if(newTarget===active)throw new Type("Illegal constructor");
        const d=get(ctors,newTarget);
        if(!d)throw new Type("Illegal constructor");
        checkConstructor(active,iface,d);
        let proto=newTarget.prototype;
        if(proto===null||(typeof proto!=="object"&&typeof proto!=="function"))proto=ifaceProto;
        if(building&&building.d===d){
            if(building.used)throw new Type("Already constructed");
            building.used=true;
            setProto(building.el,proto);
            controls.init(building.el,d.associated,d.internals);
            return building.el;
        }
        const is=d.localName===d.name?null:d.name;
        const el=create(page,d.localName,is===null?undefined:{__proto__:null,is});
        setProto(el,proto);
        mark(instances,el,d);
        watch(el);
        controls.init(el,d.associated,d.internals);
        return el;
    }

    function upgrade(el){
        if(!size(defs)||type(el)!==1||state(instances,el)!==undefined)return;
        const d=definitionOf(el);
        if(!d)return;
        if(depth>=MAX_DEPTH)throw limit();
        mark(instances,el,null); // A failed constructor must never be retried.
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
            if(construct(d.ctor,[])!==el||!building.used)throw new Type("Wrong custom element instance");
            mark(instances,el,d);
            watch(el);
        }catch(e){report(e);return}finally{building=outer;depth--}
        for(let i=0;i<initial.length;i++)invoke(el,"attributeChangedCallback",initial[i]);
        if(staleOwners())controls.sync(invoke);
        if(wasConnected)invoke(el,"connectedCallback",[]);
    }
    function tree(root,filter){
        type(root);
        const stack=setProto([root],null), list=setProto([],null);
        while(stack.length){
            const n=stack[stack.length-1];stack.length--;
            if(type(n)===1&&filter(n))push(list,n);
            if(n!==root&&next(n))push(stack,next(n));
            if(first(n))push(stack,first(n));
            // The shadow tree of a host comes before its children.
            const shadow=type(n)===1?inside(n):null;
            if(shadow)push(stack,shadow);
        }
        return list;
    }
    function upgradeTree(root,only){
        if(!size(defs)){type(root);return}
        const list=tree(root,n=>{const d=definitionOf(n);return only?d===only:!!d});
        for(let i=0;i<list.length;i++)upgrade(list[i]);
    }
    // Drain in mutation order, before control returns to the caller of a DOM
    // operation. A nested operation gets a separate, bounded reaction stack.
    function deliver(){
        const changes=take();
        if(depth>=MAX_DEPTH)return;
        for(let i=0;i<changes.length;i++){
            const el=changes[i][0],key=changes[i][1],args=changes[i][2];
            if(key==="connectedCallback"&&state(instances,el)===undefined)upgrade(el);
            else invoke(el,key,args);
        }
        if(staleOwners())controls.sync(invoke);
    }
    function adopt(doc,n){
        const old=owner(n), moved=old!==doc && size(defs)?tree(n,e=>!!state(instances,e)):[];
        const attached=connected(n), el=C.adopt(doc,n);
        for(let i=0;i<moved.length;i++)watch(moved[i]);
        deliver();
        for(let i=0;i<moved.length;i++){
            if(attached)invoke(moved[i],"disconnectedCallback",[]);
            invoke(moved[i],"adoptedCallback",[old,doc]);
        }
        return el;
    }
    const operations={__proto__:null,invoke,deliver,build,upgrade,upgradeTree,adopt};
    function check(o){if(o!==registry)throw new Type("Illegal invocation")}
    const reject=error=>new C.Promise((_,fail)=>fail(error));
    const token={};
    const callbacks=setProto(["connectedCallback","disconnectedCallback","adoptedCallback","attributeChangedCallback",
        "formAssociatedCallback","formResetCallback","formDisabledCallback","formStateRestoreCallback"],null);
    class CustomElementRegistry{
        constructor(t){if(t!==token)throw new Type("Illegal constructor")}
        define(name,ctor,options={}){
            check(this);
            if(arguments.length<2)throw new Type("Expected name and constructor");
            name=str(name);
            if(!valid(name))throw new Exception("Invalid custom element name","SyntaxError");
            if(typeof ctor!=="function")throw new Type("Expected constructor");
            if(defining||get(defs,name)||get(ctors,ctor))throw duplicate();
            let localName=name;
            if(options!==null&&(typeof options==="object"||typeof options==="function")){
                const ext=options.extends;
                if(ext!==undefined){
                    const value=str(ext);
                    if(valid(value))throw duplicate();
                    if(!known(value))throw duplicate();
                    localName=value;
                }
            }
            if(size(defs)>=MAX_NAMES||name.length>1024)throw limit();
            defining=true;
            let d;
            try{
                const proto=ctor.prototype;
                if(!proto||typeof proto!=="object")throw new Type("Expected prototype");
                d={__proto__:null,name,localName,ctor,proto,observed:setProto([],null),
                   associated:!!ctor.formAssociated,internals:localName===name};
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
                const features=ctor.disabledFeatures;
                if(features!==undefined){
                    let count=0;
                    for(const feature of features){
                        if(++count>256)throw limit();
                        if(str(feature)==="internals")d.internals=false;
                    }
                }
            }finally{defining=false}
            set(defs,name,d);set(ctors,ctor,d);watch(page,name);
            C.connect(operations);
            upgradeTree(page,d);
            const pending=get(waiting,name);
            if(pending){remove(waiting,name);pending.resolve(ctor)}
        }
        get(name){check(this);if(!arguments.length)throw new Type("Expected name");return get(defs,str(name))?.ctor}
        getName(ctor){check(this);if(typeof ctor!=="function")throw new Type("Expected constructor");return get(ctors,ctor)?.name??null}
        whenDefined(name){
            try{check(this);if(!arguments.length)throw new Type("Expected name");name=str(name)}catch(e){return reject(e)}
            if(!valid(name))return reject(new Exception("Invalid custom element name","SyntaxError"));
            const d=get(defs,name);
            if(d)return new C.Promise(resolve=>resolve(d.ctor));
            let record=get(waiting,name);
            if(!record){
                if(size(waiting)>=MAX_NAMES||name.length>1024)return reject(limit());
                record={__proto__:null};record.promise=new C.Promise(resolve=>{record.resolve=resolve});
                set(waiting,name,record);
            }
            return record.promise;
        }
        upgrade(root){check(this);upgradeTree(root)}
    }
    const registry=new CustomElementRegistry(token);
    expose(P.global,"CustomElementRegistry",{__proto__:null,value:CustomElementRegistry,writable:true,configurable:true});
    expose(P.global,"customElements",{__proto__:null,value:registry,configurable:true});
})
