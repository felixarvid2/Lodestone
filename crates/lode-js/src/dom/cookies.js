// Read and write through the same document, URL and cookie jar as document.cookie.
(function(snapshot,execute){
    "use strict";
    const def=Object.defineProperty,str=String, queue=globalThis.queueMicrotask??(f=>Promise.resolve().then(f)),doc=document;
    const exec=Function.call.bind(execute), starts=Function.call.bind(String.prototype.startsWith);
    const write=Function.call.bind(Object.getOwnPropertyDescriptor(Document.prototype,"cookie").set);
    // The snapshot, the last list kept for change events and the lists built from them are
    // internal: read and written by index, never handed to a method the page can replace.
    const bare=Object.setPrototypeOf, freeze=Object.freeze, construct=Reflect.construct, EventCtor=Event;
    const dispatch=Function.call.bind(EventTarget.prototype.dispatchEvent);
    const arrayFrom=Array.from, apply=Reflect.apply, listen=EventTarget.prototype.addEventListener;
    // Cookie records as the page gets them: ordinary objects, one per call.
    const record=(c,value)=>({name:c.name,value,domain:c.domain,path:c.path,secure:c.secure,
        expires:c.expires,sameSite:c.sameSite,partitioned:false});
    function list(url,watch=false){
        const raw=snapshot(url,watch),out=bare([],null);
        for(let i=0;i<raw.length;i++){
            const c=raw[i];
            out[i]={__proto__:null,name:c[0],value:c[1],domain:c[2],path:c[3],secure:c[4],expires:c[5],sameSite:c[6]};
        }
        return out;
    }
    const pub=(items,deleted)=>{
        const out=[];
        for(let i=0;i<items.length;i++)def(out,i,{__proto__:null,value:record(items[i],deleted?undefined:items[i].value),
            writable:true,enumerable:true,configurable:true});
        return out;
    };
    // The two lists of a change event, by the event: the interface has them as accessors.
    const lists=new WeakMap(),listsOf=Function.call.bind(WeakMap.prototype.get),keepLists=Function.call.bind(WeakMap.prototype.set);
    const Type=TypeError;
    class CookieChangeEvent extends EventCtor{
        constructor(type,init={}){
            super(type,init);
            keepLists(lists,this,{__proto__:null,changed:freeze(arrayFrom(init.changed??[])),deleted:freeze(arrayFrom(init.deleted??[]))});
        }
    }
    for(const k of ["changed","deleted"])def(CookieChangeEvent.prototype,k,{__proto__:null,enumerable:true,configurable:true,
        get(){const l=listsOf(lists,this);if(!l)throw new Type("Illegal invocation");return l[k]}});
    // Made by the original Event constructor, so that a parent the page swaps never runs.
    function changeEvent(changed,deleted){
        const event=construct(EventCtor,["change"],CookieChangeEvent);
        keepLists(lists,event,{__proto__:null,changed:freeze(changed),deleted:freeze(deleted)});
        return event;
    }
    const same=(a,b)=>a.name===b.name&&a.domain===b.domain&&a.path===b.path;
    const equal=(a,b)=>same(a,b)&&a.value===b.value&&a.secure===b.secure&&a.expires===b.expires&&a.sameSite===b.sameSite;
    const any=(items,f)=>{for(let i=0;i<items.length;i++)if(f(items[i]))return true;return false};
    let last=null,onchange=null;
    function observe(){if(!last)last=list(undefined,true)}
    function notify(){
        if(!last)return;
        const now=list(undefined,true),before=last;
        last=now;
        const changed=bare([],null),deleted=bare([],null);
        for(let i=0;i<now.length;i++)if(!any(before,b=>equal(now[i],b)))changed[changed.length]=now[i];
        for(let i=0;i<before.length;i++)if(!any(now,b=>same(before[i],b)))deleted[deleted.length]=before[i];
        if(changed.length||deleted.length){
            const event=changeEvent(pub(changed,false),pub(deleted,true));
            queue(()=>dispatch(store,event));
        }
    }
    function options(o){return typeof o==="string"?{name:o}:o??{}}
    function change(o,remove){
        list();
        const name=str(o.name),value=remove?"":str(o.value),path=str(o.path??"/");
        if(o.name===undefined||(!remove&&o.value===undefined)||!name||exec(/[\0-\x20\x7f;=]/,name)||
           exec(/[\0-\x1f\x7f;]/,value)||!starts(path,"/")||exec(/[\0-\x1f\x7f;]/,path)||o.partitioned)
            throw new TypeError("Invalid cookie");
        let text=name+"="+value+"; Path="+path;
        if(o.domain!=null){
            const domain=str(o.domain);
            if(!exec(/^[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*$/,domain))throw new TypeError("Invalid domain");
            text+="; Domain="+domain;
        }
        const sameSite=str(o.sameSite??"strict").toLowerCase();
        if(sameSite!=="none"&&sameSite!=="lax"&&sameSite!=="strict")throw new TypeError("Invalid SameSite");
        text+="; SameSite="+sameSite;
        if(o.secure??(location.protocol==="https:"))text+="; Secure";
        if(remove)text+="; Max-Age=0";
        else if(o.expires!=null)text+="; Expires="+new Date(o.expires).toUTCString();
        if(text.length>4096)throw new TypeError("Cookie too long");
        write(doc,text);
        notify();
    }
    class CookieStore extends EventTarget{
        addEventListener(type){if(type==="change")observe();return apply(listen,this,arguments)}
        get onchange(){return onchange}
        set onchange(v){
            if(onchange)this.removeEventListener("change",onchange);
            onchange=typeof v==="function"?v:null;
            if(onchange)this.addEventListener("change",onchange);
        }
        async getAll(input){
            const o=options(input),url=o.url===undefined?undefined:str(o.url);
            const items=list(url),out=[],name=o.name===undefined?undefined:str(o.name);
            for(let i=0;i<items.length;i++)if(name===undefined||items[i].name===name)
                def(out,out.length,{__proto__:null,value:record(items[i],items[i].value),writable:true,enumerable:true,configurable:true});
            return out;
        }
        async get(input){return (await this.getAll(input))[0]??null}
        async set(input,value){change(typeof input==="string"?{name:input,value}:input,false)}
        async delete(input){change(options(input),true)}
    }
    const store=new CookieStore();
    def(globalThis,"cookieStore",{__proto__:null,value:store,configurable:true});
    def(globalThis,"__lodeCookieChange",{__proto__:null,value:notify});
    for(const c of [CookieStore,CookieChangeEvent])def(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
})
