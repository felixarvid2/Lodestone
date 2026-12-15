// Read and write through the same document, URL and cookie jar as document.cookie.
(function(snapshot){
    "use strict";
    const def=Object.defineProperty,str=String, queue=globalThis.queueMicrotask??(f=>Promise.resolve().then(f)),doc=document;
    const write=Function.call.bind(Object.getOwnPropertyDescriptor(Document.prototype,"cookie").set);
    function list(url,watch=false){
        return snapshot(url,watch).map(([name,value,domain,path,secure,expires,sameSite])=>
            ({name,value,domain,path,secure,expires,sameSite,partitioned:false}));
    }
    class CookieChangeEvent extends Event{
        constructor(type,init={}){
            super(type,init);
            for(const k of ["changed","deleted"])def(this,k,{__proto__:null,value:Object.freeze(Array.from(init[k]??[]))});
        }
    }
    const same=(a,b)=>a.name===b.name&&a.domain===b.domain&&a.path===b.path;
    let last=null,onchange=null;
    function observe(){if(!last)last=list(undefined,true)}
    function notify(){
        if(!last)return;
        const now=list(undefined,true),before=last;
        last=now;
        const changed=now.filter(a=>!before.some(b=>same(a,b)&&a.value===b.value&&a.secure===b.secure&&a.expires===b.expires&&a.sameSite===b.sameSite));
        const deleted=before.filter(a=>!now.some(b=>same(a,b))).map(v=>({...v,value:undefined}));
        if(changed.length||deleted.length){
            const event=new CookieChangeEvent("change",{changed:changed.map(c=>({...c})),deleted});
            queue(()=>store.dispatchEvent(event));
        }
    }
    function options(o){return typeof o==="string"?{name:o}:o??{}}
    function change(o,remove){
        list();
        const name=str(o.name),value=remove?"":str(o.value),path=str(o.path??"/");
        if(o.name===undefined||(!remove&&o.value===undefined)||!name||/[\0-\x20\x7f;=]/.test(name)||
           /[\0-\x1f\x7f;]/.test(value)||!path.startsWith("/")||/[\0-\x1f\x7f;]/.test(path)||o.partitioned)
            throw new TypeError("Invalid cookie");
        let text=name+"="+value+"; Path="+path;
        if(o.domain!=null){
            const domain=str(o.domain);
            if(!/^[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*$/.test(domain))throw new TypeError("Invalid domain");
            text+="; Domain="+domain;
        }
        const sameSite=str(o.sameSite??"strict").toLowerCase();
        if(!["none","lax","strict"].includes(sameSite))throw new TypeError("Invalid SameSite");
        text+="; SameSite="+sameSite;
        if(o.secure??(location.protocol==="https:"))text+="; Secure";
        if(remove)text+="; Max-Age=0";
        else if(o.expires!=null)text+="; Expires="+new Date(o.expires).toUTCString();
        if(text.length>4096)throw new TypeError("Cookie too long");
        write(doc,text);
        notify();
    }
    class CookieStore extends EventTarget{
        addEventListener(type,...args){if(type==="change")observe();super.addEventListener(type,...args)}
        get onchange(){return onchange}
        set onchange(v){
            if(onchange)this.removeEventListener("change",onchange);
            onchange=typeof v==="function"?v:null;
            if(onchange)this.addEventListener("change",onchange);
        }
        async getAll(input){
            const o=options(input),url=o.url===undefined?undefined:str(o.url);
            const items=list(url);
            return o.name===undefined?items:items.filter(c=>c.name===str(o.name));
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
