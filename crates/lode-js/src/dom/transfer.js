// Each host dispatch gets a new facade over the current drag store.
// Item, list and transfer state are private and use separate receivers.
(function(P,expose,C,blob,later){
    "use strict";
    const def=P.defineProperty, bind=P.uncurry, str=P.String, E=P.DOMException, Type=P.TypeError;
    const iterator=P.iterator, values=P.arrayValues, connected=C.connected;
    const dispatch=P.dispatchEvent, attr=P.attr;
    const transfers=new P.WeakMap(),lists=new P.WeakMap(),items=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet;
    const put=(o,k,v)=>def(o,k,{__proto__:null,value:v,enumerable:true,configurable:true});
    function slot(map,o){
        const s=get(map,o);
        if(!s)throw new Type("Illegal invocation");
        return s;
    }
    const mode=t=>slot(transfers,t);
    const listState=list=>mode(slot(lists,list));
    const mime=k=>{k=lower(str(k));return k==="text"?"text/plain":k==="url"?"text/uri-list":k};
    const bare=P.setPrototypeOf,freeze=P.freeze,construct=C.construct;
    const lower=P.lower, contains=C.contains;
    const table=(...v)=>{const t=bare([],null);for(let i=0;i<v.length;i++)t[i]=v[i];return t};
    const effects=table("none","copy","link","move");
    const allowed=table("none","copy","link","move","copyLink","copyMove","linkMove","all","uninitialized");
    const among=(t,v)=>{for(let i=0;i<t.length;i++)if(t[i]===v)return true;return false};
    const permits=(s,k)=>s==="all"||s==="uninitialized"||contains(lower(s),k);
    const empty=()=>({__proto__:null,entries:bare([],null),allowed:"uninitialized"});
    const position=(a,k)=>{for(let i=0;i<a.length;i++)if(!("file" in a[i])&&a[i].type===k)return i;return -1};
    // An item that was removed, or whose event is over, has neither kind nor type.
    const present=(h,item)=>h.state.items[h.index]===item;
    class DataTransferItem{
        constructor(){throw new Type("Illegal constructor")}
        get kind(){const h=slot(items,this);return present(h,this)?h.file?"file":"string":""}
        get type(){const h=slot(items,this);return present(h,this)?h.type:""}
        getAsFile(){
            const h=slot(items,this),s=h.state;
            if(!h.file||(s.access!=="read"&&s.access!=="write")||!present(h,this))return null;
            return s.store.entries[h.index].file;
        }
        getAsString(cb){
            const h=slot(items,this),s=h.state;
            if(h.file||cb==null||!present(h,this)||s.access==="protected"||s.access==="closed")return;
            if(typeof cb!=="function")throw new Type("Expected callback");
            // Copy at the time of the permitted read. A callback queued by
            // this event may run after the facade has been closed.
            const v=s.store.entries[h.index].value;
            later(()=>cb(v));
        }
    }
    // A cached item follows its own record through a deletion before it.
    // A removal and later insertion with the same MIME type is a new item.
    function facade(s,record,index){
        const file="file" in record;
        let item=get(s.byRecord,record);
        if(item)slot(items,item).index=index;
        else{
            item=P.create(DataTransferItem.prototype);
            set(s.byRecord,record,item);
            set(items,item,{__proto__:null,state:s,index,file,type:record.type});
        }
        return item;
    }
    function sync(t){
        const s=mode(t),store=s.store,list=s.list,previous=s.items.length;
        const fresh=bare([],null);
        for(let i=0;i<store.entries.length;i++)fresh[i]=facade(s,store.entries[i],i);
        s.items=fresh;
        s.files=null;
        // Never consult public length, indices or type. A frozen index
        // still reads the live private list and goes empty after dispatch.
        for(let i=previous;i<fresh.length;i++){
            P.reflectDefineProperty(list,i,{__proto__:null,get(){return listState(this).items[i]},
                enumerable:true,configurable:true});
        }
        for(let i=fresh.length;i<previous;i++)P.reflectDeleteProperty(list,i);
    }
    function close(t,s){
        s.access="closed";
        const allowed=s.store.allowed;
        s.store=empty();s.store.allowed=allowed;
        s.byRecord=new P.WeakMap();
        sync(t);
    }
    function addFile(t,s,file){
        // Call the original getters to brand-check and account for the
        // supplied File without reading page-defined metadata or any bytes.
        const name=C.fileName(file),type=C.fileType(file),a=s.store.entries;
        let count=1,bytes=C.size(file);
        for(let i=0;i<a.length;i++)if("file" in a[i]){
            count++;
            bytes+=C.size(a[i].file);
        }
        if(a.length>=64||count>32||bytes>16777216||name.length>255||type.length>255)
            throw new E("Transfer limit","QuotaExceededError");
        a[a.length]={__proto__:null,type,file};
        sync(t);
        return s.items[a.length-1];
    }
    class DataTransferItemList{
        constructor(){throw new Type("Illegal constructor")}
        get length(){return listState(this).items.length}
        add(data,type){
            const t=slot(lists,this),s=mode(t);
            if(s.access!=="write")return null;
            if(!arguments.length)throw new Type("Expected file or text and type");
            if(arguments.length===1)return addFile(t,s,data);
            data=str(data);type=mime(type);
            if(position(s.store.entries,type)>=0)throw new E("Duplicate type","NotSupportedError");
            setData(t,type,data);return s.items[s.items.length-1];
        }
        remove(i){
            const t=slot(lists,this),s=mode(t);
            if(s.access!=="write")throw new E("Read only","InvalidStateError");
            if(!arguments.length)throw new Type("Expected index");
            const index=i>>>0, a=s.store.entries;
            if(index>=a.length)return;
            for(let j=index+1;j<a.length;j++)a[j-1]=a[j];
            a.length--;sync(t);
        }
        clear(){
            const t=slot(lists,this),s=mode(t);
            if(s.access!=="write")return;
            s.store.entries=bare([],null);sync(t);
        }
        [iterator](){listState(this);return values(this)}
    }
    class DataTransfer{
        constructor(){
            const list=P.create(DataTransferItemList.prototype);
            set(lists,list,this);
            set(transfers,this,{__proto__:null,list,store:empty(),access:"write",effect:"none",
                items:bare([],null),byRecord:new P.WeakMap()});
        }
        get items(){return mode(this).list}
        get files(){
            const s=mode(this);
            if(s.files)return s.files;
            const files=bare([],null),a=s.store.entries;
            if(s.access==="read"||s.access==="write")
                for(let i=0;i<a.length;i++)if("file" in a[i])files[files.length]=a[i].file;
            return s.files=C.fileList(files);
        }
        get types(){
            const s=mode(this),a=s.store.entries,types=[];
            let files=false;
            if(s.access!=="closed")for(let i=0;i<a.length;i++){
                if("file" in a[i])files=true;
                else put(types,types.length,a[i].type);
            }
            if(files)put(types,types.length,"Files");
            return freeze(types);
        }
        getData(k){
            const s=mode(this);
            if(!arguments.length || typeof k==="symbol")throw new Type("Expected format");
            const format=lower(str(k));
            k=mime(format);
            if(s.access!=="write"&&s.access!=="read")return "";
            const i=position(s.store.entries,k);
            if(i<0)return "";
            const data=s.store.entries[i].value;
            if(format!=="url")return data;
            for(let start=0;start<data.length;){
                let end=start;
                while(end<data.length&&data[end]!=="\r"&&data[end]!=="\n")end++;
                if(end>start&&data[start]!=="#")return P.cut(data,start,end);
                start=end+1;
            }
            return "";
        }
        setData(k,v){
            const s=mode(this);
            if(arguments.length<2 || typeof k==="symbol")throw new Type("Expected format and data");
            k=mime(k);
            if(typeof v==="symbol")throw new Type("Expected data");
            v=str(v);
            if(s.access!=="write")return;
            const a=s.store.entries,i=position(a,k);
            let n=v.length;
            for(let j=0;j<a.length;j++)if(j!==i&&!("file" in a[j]))n+=a[j].value.length;
            if((i<0&&a.length>=64)||k.length>256||n>524288)
                throw new E("Transfer limit","QuotaExceededError");
            a[i<0?a.length:i]={__proto__:null,type:k,value:v};sync(this);
        }
        clearData(k){
            const s=mode(this);
            if(typeof k==="symbol")throw new Type("Expected format");
            k=k===undefined?undefined:mime(k);
            if(s.access!=="write")return;
            const a=s.store.entries,kept=bare([],null);
            for(let i=0;i<a.length;i++)if("file" in a[i]||(k!==undefined&&a[i].type!==k))kept[kept.length]=a[i];
            s.store.entries=kept;sync(this);
        }
        get effectAllowed(){return mode(this).store.allowed}
        set effectAllowed(v){const s=mode(this);if(s.access==="write"&&among(allowed,v))s.store.allowed=v}
        get dropEffect(){return mode(this).effect}
        set dropEffect(v){if(among(effects,v))mode(this).effect=v}
        setDragImage(){}
    }
    const getData=bind(DataTransfer.prototype.getData),setData=bind(DataTransfer.prototype.setData);
    const MouseCtor=C.MouseEvent, EventCtor=P.Event;
    // The events the bindings fire are made by the original parent constructor, with a
    // prototype-less init, so that a parent the page swaps never runs.
    function make(Parent,Derived,save,key,type,init){
        const event=construct(Parent,[type,init],Derived);
        bare(event,Derived.prototype);
        return save(event,{__proto__:null,[key]:init[key]});
    }
    class DragEvent extends MouseCtor{
        constructor(type,init={}){
            super(type,init);bare(this,new.target.prototype);
            drags(this,{__proto__:null,dataTransfer:init.dataTransfer??null});
        }
    }
    const drags=P.fields(DragEvent.prototype,["dataTransfer"]);
    class ClipboardEvent extends EventCtor{
        constructor(type,init={}){
            super(type,init);bare(this,new.target.prototype);
            clips(this,{__proto__:null,clipboardData:init.clipboardData??null});
        }
    }
    const clips=P.fields(ClipboardEvent.prototype,["clipboardData"]);
    const classes=[DataTransfer,DataTransferItem,DataTransferItemList,DragEvent,ClipboardEvent];
    for(let i=0;i<classes.length;i++){
        const c=classes[i];
        expose(P.global,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    }
    expose(C.html,"draggable",{__proto__:null,configurable:true,get(){
        const k=lower(attr(this,"draggable")??"");
        if(k==="true"||k==="false")return k==="true";
        const local=C.local(this);
        return local==="img"||local==="a"&&attr(this,"href")!==null;
    },set(v){P.attribute(this,"draggable",v?"true":"false")}});
    let drag=null,over=null,effect="none";
    function event(el,name,x,y,other){
        const t=new DataTransfer(),s=mode(t);
        s.store=drag;s.access=name==="dragstart"?"write":name==="drop"?"read":"protected";
        let chosen="none";
        for(let i=1;i<effects.length;i++)if(permits(drag.allowed,effects[i])){chosen=effects[i];break}
        s.effect=name==="dragover"||name==="dragenter"?chosen:effect;
        sync(t);
        try{
            const ok=dispatch(el,make(MouseCtor,DragEvent,drags,"dataTransfer",name,{__proto__:null,bubbles:true,cancelable:name!=="dragend"&&name!=="dragleave",
                clientX:x,clientY:y,relatedTarget:other??null,dataTransfer:t}));
            if(name==="dragover")effect=!ok&&permits(drag.allowed,s.effect)?s.effect:"none";
            return ok;
        }finally{close(t,s)}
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
                const offset=drag.entries.length;
                if(files)for(let i=0;i<files.length;i+=4)
                    drag.entries[offset+i/4]={__proto__:null,type:files[i+1],file:null};
                leave(el,x,y);event(el,"dragover",x,y);
                if(effect==="none"||!connected(el)){leave(null,x,y);return false}
                // During protected events only the MIME type is available.
                // Construct files only once dragover has accepted the drop.
                if(files)for(let i=0;i<files.length;i+=4){
                    drag.entries[offset+i/4].file=blob(files[i+3],"fromBytes",files[i+1],files[i],files[i+2]);
                }
                event(el,"drop",x,y);return true;
            }finally{drag=null;over=null;effect="none"}
        }
        if(cmd==="copy"||cmd==="cut"||cmd==="clipboardPaste"){
            const paste=cmd==="clipboardPaste",t=new DataTransfer(),s=mode(t);
            if(paste){setData(t,"text",data);s.access="read"}
            try{
                const ok=dispatch(el??C.body(P.page)??P.page,make(EventCtor,ClipboardEvent,clips,"clipboardData",
                    paste?"paste":cmd,{__proto__:null,bubbles:true,cancelable:true,clipboardData:t}));
                if(!ok)return getData(t,"text");
            }finally{close(t,s)}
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
