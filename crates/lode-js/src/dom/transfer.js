// Each dispatch gets a fresh facade. A saved item closes over that facade's
// access mode, so a later drop cannot grant access to an earlier listener.
(function(){
    "use strict";
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), str=String, E=DOMException;
    const dispatch=bind(EventTarget.prototype.dispatchEvent), attr=bind(Element.prototype.getAttribute);
    const slots=new WeakMap(), get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const put=(o,k,v)=>def(o,k,{__proto__:null,value:v,enumerable:true,configurable:true});
    const mode=t=>get(slots,t);
    const mime=k=>{k=str(k).toLowerCase();return k==="text"?"text/plain":k==="url"?"text/uri-list":k};
    const effects=["none","copy","link","move"];
    const allowed=["none","copy","link","move","copyLink","copyMove","linkMove","all","uninitialized"];
    const permits=(s,k)=>s==="all"||s==="uninitialized"||s.toLowerCase().includes(k);
    const empty=()=>({entries:[],allowed:"uninitialized"});
    class DataTransferItem{
        constructor(t,k){put(this,"kind","string");put(this,"type",k);set(slots,this,{t,k})}
        getAsFile(){return null}
        getAsString(cb){
            const {t,k}=mode(this),s=mode(t);
            if(!cb||!s||s.access==="protected"||s.access==="closed")return;
            const v=t.getData(k);
            queueMicrotask(()=>cb(v));
        }
    }
    function sync(t){
        const {store,list,access}=mode(t);
        for(let i=0;i<list.length;i++)delete list[i];
        let count=0;
        if(access!=="closed")for(let i=0;i<store.entries.length;i++)put(list,count++,new DataTransferItem(t,store.entries[i].type));
        put(list,"length",count);
    }
    class DataTransferItemList{
        constructor(t){set(slots,this,t);put(this,"length",0)}
        add(data,type){
            const t=mode(this);if(mode(t).access!=="write")return null;
            if(type===undefined)throw new TypeError("Only strings supported");
            type=mime(type);
            if(t.types.includes(type))throw new E("Duplicate type","NotSupportedError");
            t.setData(type,data);return this[this.length-1];
        }
        remove(i){
            const t=mode(this);
            if(mode(t).access!=="write")throw new E("Read only","InvalidStateError");
            if(this[i])t.clearData(this[i].type);
        }
        clear(){mode(this).clearData()}
        [Symbol.iterator](){return Array.prototype.values.call(this)}
    }
    class DataTransfer{
        constructor(){
            const list=new DataTransferItemList(this);
            set(slots,this,{list,store:empty(),access:"write",effect:"none"});
        }
        get items(){return mode(this).list}
        get files(){return []}
        get types(){
            const s=mode(this);const types=[];
            if(s.access!=="closed")for(let i=0;i<s.store.entries.length;i++)put(types,i,s.store.entries[i].type);
            return Object.freeze(types);
        }
        getData(k){
            k=mime(k);
            const s=mode(this);
            if(s.access!=="write"&&s.access!=="read")return "";
            return s.store.entries.find(e=>e.type===k)?.value??"";
        }
        setData(k,v){
            k=mime(k);v=str(v);
            const s=mode(this);if(s.access!=="write")return;
            const a=s.store.entries,i=a.findIndex(e=>e.type===k);
            if((i<0&&a.length>=64)||k.length>256||a.reduce((n,e,j)=>n+(i===j?0:e.value.length),v.length)>524288)
                throw new E("Transfer limit","QuotaExceededError");
            a[i<0?a.length:i]={type:k,value:v};sync(this);
        }
        clearData(k){
            const s=mode(this);if(s.access!=="write")return;
            k=k===undefined?undefined:mime(k);
            s.store.entries=k===undefined?[]:s.store.entries.filter(e=>e.type!==k);sync(this);
        }
        get effectAllowed(){return mode(this).store.allowed}
        set effectAllowed(v){const s=mode(this);if(s.access==="write"&&allowed.includes(v))s.store.allowed=v}
        get dropEffect(){return mode(this).effect}
        set dropEffect(v){if(effects.includes(v))mode(this).effect=v}
        setDragImage(){}
    }
    class DragEvent extends MouseEvent{
        constructor(type,init={}){
            super(type,init);Object.setPrototypeOf(this,new.target.prototype);
            put(this,"dataTransfer",init.dataTransfer??null);
        }
    }
    class ClipboardEvent extends Event{
        constructor(type,init={}){
            super(type,init);Object.setPrototypeOf(this,new.target.prototype);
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
        s.effect=name==="dragover"||name==="dragenter"?
            effects.slice(1).find(k=>permits(drag.allowed,k))??"none":effect;
        sync(t);
        try{
            const ok=dispatch(el,new DragEvent(name,{bubbles:true,cancelable:name!=="dragend"&&name!=="dragleave",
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
    return function(cmd,el,n,data,x,y){
        if(cmd==="copy"||cmd==="cut"||cmd==="clipboardPaste"){
            const paste=cmd==="clipboardPaste",t=new DataTransfer(),s=mode(t);
            if(paste){t.setData("text",data);s.access="read"}
            try{
                const ok=dispatch(el??document.body??document,new ClipboardEvent(paste?"paste":cmd,
                    {bubbles:true,cancelable:true,clipboardData:t}));
                if(!ok)return t.getData("text");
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
