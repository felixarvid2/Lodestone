// Each dispatch gets a fresh facade. A saved item closes over that facade's
// access mode, so a later drop cannot grant access to an earlier listener.
(function(){
    "use strict";
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), str=String, E=DOMException;
    const iterator=Symbol.iterator,values=bind(Array.prototype.values);
    const connected=bind(Object.getOwnPropertyDescriptor(Node.prototype,"isConnected").get);
    const dispatch=bind(EventTarget.prototype.dispatchEvent), attr=bind(Element.prototype.getAttribute);
    const slots=new WeakMap(), get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const put=(o,k,v)=>def(o,k,{__proto__:null,value:v,enumerable:true,configurable:true});
    const mode=t=>get(slots,t);
    const mime=k=>{k=lower(str(k));return k==="text"?"text/plain":k==="url"?"text/uri-list":k};
    // The drag data store, its entries and files and these tables are internal: prototype-less and
    // read by index, never handed to a method the page can replace.
    const bare=Object.setPrototypeOf, freeze=Object.freeze, construct=Reflect.construct, FileCtor=File;
    const lower=bind(String.prototype.toLowerCase), contains=bind(String.prototype.includes);
    const table=(...v)=>{const t=bare([],null);for(let i=0;i<v.length;i++)t[i]=v[i];return t};
    const effects=table("none","copy","link","move");
    const allowed=table("none","copy","link","move","copyLink","copyMove","linkMove","all","uninitialized");
    const among=(t,v)=>{for(let i=0;i<t.length;i++)if(t[i]===v)return true;return false};
    const permits=(s,k)=>s==="all"||s==="uninitialized"||contains(lower(s),k);
    const empty=()=>({__proto__:null,entries:bare([],null),files:bare([],null),allowed:"uninitialized"});
    const position=(a,k)=>{for(let i=0;i<a.length;i++)if(a[i].type===k)return i;return -1};
    class DataTransferItem{
        constructor(t,k,index=-1){put(this,"kind",index<0?"string":"file");put(this,"type",k);set(slots,this,{__proto__:null,t,k,index})}
        getAsFile(){
            const h=mode(this),s=mode(h.t);
            return h.index>=0&&s.access==="read"?s.store.files[h.index]?.file??null:null;
        }
        getAsString(cb){
            const own=mode(this),t=own.t,k=own.k,s=mode(t);
            if(own.index>=0||!cb||!s||s.access==="protected"||s.access==="closed")return;
            const v=getData(t,k);
            queueMicrotask(()=>cb(v));
        }
    }
    function sync(t){
        const s=mode(t),store=s.store,list=s.list,access=s.access;
        for(let i=0;i<list.length;i++)delete list[i];
        let count=0;
        if(access!=="closed")for(let i=0;i<store.entries.length;i++)put(list,count++,new DataTransferItem(t,store.entries[i].type));
        if(access!=="closed")for(let i=0;i<store.files.length;i++)put(list,count++,new DataTransferItem(t,store.files[i].type,i));
        put(list,"length",count);
    }
    class DataTransferItemList{
        constructor(t){set(slots,this,t);put(this,"length",0)}
        add(data,type){
            const t=mode(this);if(mode(t).access!=="write")return null;
            if(type===undefined)throw new TypeError("Only strings supported");
            type=mime(type);
            if(position(mode(t).store.entries,type)>=0)throw new E("Duplicate type","NotSupportedError");
            setData(t,type,data);return this[this.length-1];
        }
        remove(i){
            const t=mode(this);
            if(mode(t).access!=="write")throw new E("Read only","InvalidStateError");
            if(this[i])t.clearData(this[i].type);
        }
        clear(){mode(this).clearData()}
        [iterator](){return values(this)}
    }
    class DataTransfer{
        constructor(){
            const list=new DataTransferItemList(this);
            set(slots,this,{__proto__:null,list,store:empty(),access:"write",effect:"none"});
        }
        get items(){return mode(this).list}
        get files(){
            const s=mode(this),out=[];
            if(s.access==="read")for(let i=0;i<s.store.files.length;i++)put(out,i,s.store.files[i].file);
            return freeze(out);
        }
        get types(){
            const s=mode(this);const types=[];
            if(s.access!=="closed")for(let i=0;i<s.store.entries.length;i++)put(types,i,s.store.entries[i].type);
            if(s.access!=="closed"&&s.store.files.length)put(types,types.length,"Files");
            return freeze(types);
        }
        getData(k){
            k=mime(k);
            const s=mode(this);
            if(s.access!=="write"&&s.access!=="read")return "";
            const i=position(s.store.entries,k);
            return i<0?"":s.store.entries[i].value;
        }
        setData(k,v){
            k=mime(k);v=str(v);
            const s=mode(this);if(s.access!=="write")return;
            const a=s.store.entries,i=position(a,k);
            let n=v.length;
            for(let j=0;j<a.length;j++)if(j!==i)n+=a[j].value.length;
            if((i<0&&a.length>=64)||k.length>256||n>524288)
                throw new E("Transfer limit","QuotaExceededError");
            a[i<0?a.length:i]={__proto__:null,type:k,value:v};sync(this);
        }
        clearData(k){
            const s=mode(this);if(s.access!=="write")return;
            k=k===undefined?undefined:mime(k);
            const a=s.store.entries,kept=bare([],null);
            if(k!==undefined)for(let i=0;i<a.length;i++)if(a[i].type!==k)kept[kept.length]=a[i];
            s.store.entries=kept;sync(this);
        }
        get effectAllowed(){return mode(this).store.allowed}
        set effectAllowed(v){const s=mode(this);if(s.access==="write"&&among(allowed,v))s.store.allowed=v}
        get dropEffect(){return mode(this).effect}
        set dropEffect(v){if(among(effects,v))mode(this).effect=v}
        setDragImage(){}
    }
    const getData=bind(DataTransfer.prototype.getData),setData=bind(DataTransfer.prototype.setData);
    const MouseCtor=MouseEvent, EventCtor=Event;
    // The events the bindings fire are made by the original parent constructor, with a
    // prototype-less init, so that a parent the page swaps never runs.
    function make(Parent,Derived,key,type,init){
        const event=construct(Parent,[type,init],Derived);
        bare(event,Derived.prototype);
        put(event,key,init[key]);
        return event;
    }
    class DragEvent extends MouseEvent{
        constructor(type,init={}){
            super(type,init);bare(this,new.target.prototype);
            put(this,"dataTransfer",init.dataTransfer??null);
        }
    }
    class ClipboardEvent extends Event{
        constructor(type,init={}){
            super(type,init);bare(this,new.target.prototype);
            put(this,"clipboardData",init.clipboardData??null);
        }
    }
    for(const c of [DataTransfer,DataTransferItem,DataTransferItemList,DragEvent,ClipboardEvent])
        def(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    def(HTMLElement.prototype,"draggable",{__proto__:null,configurable:true,get(){
        const k=attr(this,"draggable")?.toLowerCase();
        if(k==="true"||k==="false")return k==="true";
        return this.localName==="img"||this.localName==="a"&&attr(this,"href")!==null;
    },set(v){this.setAttribute("draggable",v?"true":"false")}});
    let drag=null,over=null,effect="none";
    function event(el,name,x,y,other){
        const t=new DataTransfer(),s=mode(t);
        s.store=drag;s.access=name==="dragstart"?"write":name==="drop"?"read":"protected";
        let chosen="none";
        for(let i=1;i<effects.length;i++)if(permits(drag.allowed,effects[i])){chosen=effects[i];break}
        s.effect=name==="dragover"||name==="dragenter"?chosen:effect;
        sync(t);
        try{
            const ok=dispatch(el,make(MouseCtor,DragEvent,"dataTransfer",name,{__proto__:null,bubbles:true,cancelable:name!=="dragend"&&name!=="dragleave",
                clientX:x,clientY:y,relatedTarget:other??null,dataTransfer:t}));
            if(name==="dragover")effect=!ok&&permits(drag.allowed,s.effect)?s.effect:"none";
            return ok;
        }finally{s.access="closed";sync(t)}
    }
    function leave(el,x,y){
        if(el===over)return;
        if(el)event(el,"dragenter",x,y,over);
        if(over)event(over,"dragleave",x,y,el);
        over=el;effect="none";
    }
    return function(cmd,el,n,data,x,y,files){
        if(cmd==="externalDrop"){
            if(drag||!el)return false;
            drag=empty();drag.allowed="copy";effect="none";over=null;
            try{
                if(data)drag.entries[0]={__proto__:null,type:"text/plain",value:data};
                if(files)for(let i=0;i<files.length;i+=4)
                    drag.files[i/4]={__proto__:null,type:files[i+1],file:null};
                leave(el,x,y);event(el,"dragover",x,y);
                if(effect==="none"||!connected(el)){leave(null,x,y);return false}
                // During protected events only the MIME type is available.
                // Construct files only once dragover has accepted the drop.
                if(files)for(let i=0;i<files.length;i+=4){
                    const parts={__proto__:null,[iterator](){
                        let done=false;
                        return {__proto__:null,next(){
                            if(done)return {__proto__:null,done:true};
                            done=true;return {__proto__:null,value:files[i+3],done:false};
                        }};
                    }};
                    drag.files[i/4].file=new FileCtor(parts,files[i],{__proto__:null,type:files[i+1],lastModified:files[i+2]});
                }
                event(el,"drop",x,y);return true;
            }finally{drag=null;over=null;effect="none"}
        }
        if(cmd==="copy"||cmd==="cut"||cmd==="clipboardPaste"){
            const paste=cmd==="clipboardPaste",t=new DataTransfer(),s=mode(t);
            if(paste){setData(t,"text",data);s.access="read"}
            try{
                const ok=dispatch(el??document.body??document,make(EventCtor,ClipboardEvent,"clipboardData",
                    paste?"paste":cmd,{__proto__:null,bubbles:true,cancelable:true,clipboardData:t}));
                if(!ok)return getData(t,"text");
            }finally{s.access="closed";sync(t)}
            return;
        }
        if(cmd==="dragstart"){
            drag=empty();over=null;effect="none";
            if(!event(el,cmd,x,y)){drag=null;return false}
            return true;
        }
        if(!drag)return;
        if(cmd==="drag"&&event(el,"drag",x,y)){
            leave(n,x,y);if(n)event(n,"dragover",x,y);
            return true;
        }
        if(cmd==="drop"&&n&&over===n&&effect!=="none")event(n,"drop",x,y);
        else leave(null,x,y);
        event(el,"dragend",x,y);drag=null;over=null;
        return false;
    }
})
