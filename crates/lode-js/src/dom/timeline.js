// Separate buffers keep a page that fills Resource Timing from evicting
// User Timing marks. Native records have already passed the origin filter.
(function(P,expose,C,takeNative,initialURL,handler){
    "use strict";
    const p=C.p, proto=C.proto, def=P.defineProperty, freeze=P.freeze, apply=P.reflectApply;
    const mark=C.mark, measure=C.measure, user=C.user;
    const queue=P.queueMicrotask, observers=new P.Map(), E=P.Event;
    const slots=new P.WeakMap(), Type=P.TypeError, Exception=P.DOMException;
    const set=P.weakMapSet, get=P.weakMapGet;
    function str(value){
        if(typeof value==="symbol")throw new Type("Cannot convert symbol to string");
        return P.String(value);
    }
    function required(value,count){
        if(!count)throw new Type("Missing entry name or type");
        return str(value);
    }
    const supported=freeze(["mark","measure","navigation","paint","resource"]);
    // The entry buffers, the observers' pending lists and the batches built from them are
    // internal: prototype-less, read and written by index, and handed to no method the page can
    // replace (the entries in them are public).
    const bare=P.setPrototypeOf, max=C.max, min=C.min, sort=P.sort;
    const buffer=()=>bare([],null), add=(a,v)=>{a[a.length]=v};
    const kinds=bare(["mark","measure","navigation","paint","resource"],null);
    const known=t=>{for(let i=0;i<kinds.length;i++)if(kinds[i]===t)return true;return false};
    // A new public array of the entries of `a` for which `keep` holds, in start time order.
    const select=(a,keep)=>{
        const out=[];
        for(let i=0;i<a.length;i++)if(keep(a[i]))def(out,out.length,{__proto__:null,value:a[i],writable:true,enumerable:true,configurable:true});
        return sort(out,order);
    };
    let capacity=250,resourceDrops=0,resources=buffer(),navigation=null,paint=buffer(),pending=false;
    let loaded=false;
    const milestones={__proto__:null,domInteractive:0,domContentLoadedEventStart:0,domContentLoadedEventEnd:0,
        domComplete:0,loadEventStart:0,loadEventEnd:0};
    const order=(a,b)=>data(a).startTime-data(b).startTime;
    const milestoneNames=bare(["domInteractive","domContentLoadedEventStart","domContentLoadedEventEnd",
        "domComplete","loadEventStart","loadEventEnd"],null);
    // What an entry says, by the entry: a record without a prototype. The interfaces have accessors
    // for it; the code here reads the record, never what a page can replace.
    const said=new P.WeakMap(), wrappers=new P.WeakMap();
    function data(entry){
        const d=get(said,entry);
        if(!d)throw new Type("Illegal invocation");
        return d;
    }
    function value(d,k){
        if(d.entryType==="navigation"){
            const k2=k==="duration"?"loadEventEnd":k;
            if(k2 in milestones){drain();return milestones[k2]}
        }
        return d[k];
    }
    class PerformanceEntry{
        constructor(){throw new Type("Illegal constructor")}
        toJSON(){
            const d=data(this),k=keysOf(d),out={};
            for(let i=0;i<k.length;i++)
                def(out,k[i],{__proto__:null,value:value(d,k[i]),writable:true,enumerable:true,configurable:true});
            return out;
        }
    }
    class PerformanceMark extends PerformanceEntry{
        constructor(name,options=undefined){
            if(!arguments.length)throw new Type("Missing mark name");
            const proto=new.target.prototype;
            const valid=proto!==null&&(typeof proto==="object"||typeof proto==="function");
            return publish(create(valid?proto:PerformanceMark.prototype),record(C.detached(name,options)));
        }
    }
    class PerformanceMeasure extends PerformanceEntry{}
    class PerformanceResourceTiming extends PerformanceEntry{}
    class PerformanceNavigationTiming extends PerformanceResourceTiming{}
    class PerformancePaintTiming extends PerformanceEntry{}
    const lists=new P.WeakMap();
    function listOf(o){
        const list=get(lists,o);
        if(!list)throw new Type("Illegal invocation");
        return list;
    }
    class PerformanceObserverEntryList{
        constructor(){throw new Type("Illegal constructor")}
        getEntries(){return select(listOf(this),()=>true)}
        getEntriesByType(type){
            const list=listOf(this), key=required(type,arguments.length);
            return select(list,e=>data(e).entryType===key);
        }
        getEntriesByName(name,type=undefined){
            const list=listOf(this), key=required(name,arguments.length), kind=type===undefined?undefined:str(type);
            return select(list,e=>data(e).name===key&&(kind===undefined||data(e).entryType===kind));
        }
    }
    function enqueue(s,e){
        if(!s.types[data(e).entryType]||s.list.length>=512)return;
        add(s.list,e);
        if(!pending){
            pending=true;
            queue(()=>{
                pending=false;
                const records=buffer();
                C.each(observers,(s,o)=>{
                    if(s.list.length){add(records,o);add(records,s);add(records,take(s))}
                });
                for(let i=0;i<records.length;i+=3){
                    const o=records[i],s=records[i+1];
                    // An earlier callback can disconnect and re-register a later observer.
                    if(P.mapGet(observers,o)!==s)continue;
                    const list=P.create(PerformanceObserverEntryList.prototype);
                    set(lists,list,records[i+2]);
                    // Only a callback consumes the report. Clear it before
                    // invoking script so observe() can request another one.
                    const options=s.report?{droppedEntriesCount:s.types.resource?resourceDrops:0}:{};
                    s.report=false;
                    try{apply(s.callback,o,[list,o,options])}catch(e){queue(()=>{throw e})}
                }
            });
        }
    }
    // The pending entries of an observer, as a new public array; empties its list.
    function take(s){const a=s.list;s.list=buffer();return select(a,()=>true)}
    function emit(e){
        C.each(observers,s=>enqueue(s,e));
        return e;
    }
    function observer(o){
        const slot=get(slots,o);
        if(!slot)throw new Type("Illegal invocation");
        return slot;
    }
    function quota(){throw new Exception("Observer limit","QuotaExceededError")}
    class PerformanceObserver{
        constructor(callback){
            if(typeof callback!=="function")throw new Type("Expected callback");
            set(slots,this,{__proto__:null,callback,one:undefined});
        }
        static get supportedEntryTypes(){return supported}
        observe(options=undefined){
            const slot=observer(this);
            // Finish each dictionary conversion before reading the next
            // member. Iteration and stringification can re-enter observe().
            const buffered=options?.buffered, items=options?.entryTypes;
            const types={__proto__:null};
            let any=false,key;
            if(items!==undefined){
                if(items===null||(typeof items!=="object"&&typeof items!=="function"))
                    throw new Type("Expected entry types");
                let count=0;
                for(const item of items){
                    if(++count>128)quota();
                    const t=str(item);
                    if(known(t)){types[t]=true;any=true}
                }
            }
            const type=options?.type, one=type!==undefined;
            if(one){
                key=str(type);
                any=known(key);
            }
            if(one===(items!==undefined)||!one&&buffered!==undefined)
                throw new Type("Specify type or entryTypes");
            if(slot.one!==undefined&&slot.one!==one)
                throw new Exception("Cannot switch observation mode","InvalidModificationError");
            let s=P.mapGet(observers,this);
            if(!any){
                if(s)s.report=true;
                return;
            }
            if(!s&&C.size(observers)>=64)quota();
            drain();
            slot.one=one;
            if(!s){
                s={__proto__:null,types,list:buffer(),callback:slot.callback};
                P.mapSet(observers,this,s);
            }
            s.report=true;
            if(one)s.types[key]=true;
            else s.types=types;
            if(buffered){
                const all=entries();
                for(let i=0;i<all.length;i++){
                    const e=all[i];
                    if(e.entryType===key&&(e!==navigation||loaded))enqueue(s,e);
                }
            }
        }
        disconnect(){observer(this).one=undefined;P.mapDelete(observers,this)}
        takeRecords(){
            observer(this);
            const s=P.mapGet(observers,this);
            if(!s)return [];
            drain();
            return take(s);
        }
    }
    const keysOf=P.keys;
    const classes=[PerformanceObserver,PerformanceObserverEntryList,PerformanceEntry,PerformanceMark,PerformanceMeasure,PerformanceResourceTiming,
        PerformanceNavigationTiming,PerformancePaintTiming];
    for(let i=0;i<classes.length;i++){
        const c=classes[i];
        def(c.prototype,P.toStringTag,{__proto__:null,value:c.name,configurable:true});
        expose(P.global,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    }
    function accessors(c,names){
        for(let i=0;i<names.length;i++){
            const k=names[i];
            def(c.prototype,k,{__proto__:null,enumerable:true,configurable:true,get(){return value(data(this),k)}});
        }
    }
    accessors(PerformanceEntry,bare(["name","entryType","startTime","duration"],null));
    accessors(PerformanceMark,bare(["detail"],null));
    accessors(PerformanceMeasure,bare(["detail"],null));
    accessors(PerformanceResourceTiming,bare(["initiatorType","nextHopProtocol","workerStart","redirectStart","redirectEnd",
        "fetchStart","domainLookupStart","domainLookupEnd","connectStart","connectEnd","secureConnectionStart",
        "requestStart","firstInterimResponseStart","finalResponseHeadersStart","responseStart","responseEnd",
        "transferSize","encodedBodySize","decodedBodySize","responseStatus","serverTiming","contentType",
        "contentEncoding","deliveryType","renderBlockingStatus"],null));
    accessors(PerformanceNavigationTiming,bare(["type","redirectCount","unloadEventStart","unloadEventEnd"],null));
    accessors(PerformanceNavigationTiming,milestoneNames);
    // A mark or measure of the event loop as such a record.
    const record=raw=>({__proto__:null,name:raw.name,entryType:raw.entryType,startTime:raw.startTime,
        duration:raw.duration,detail:raw.detail});
    const create=P.create;
    function publish(entry,d){set(said,entry,d);return entry}
    const make=(ctor,d)=>publish(create(ctor.prototype),d);
    // The event loop also works without DOM bindings. Keep its frozen raw
    // entries as weak keys so repeated queries return the same public object.
    function publicEntry(raw){
        let entry=get(wrappers,raw);
        if(!entry){
            entry=make(raw.entryType==="mark"?PerformanceMark:PerformanceMeasure,record(raw));
            set(wrappers,raw,entry);
        }
        return entry;
    }
    // `d` holds the phases of a record that passed the host's timing allow check on every hop,
    // in the order of `phaseNames`; without it they stay 0 and fetchStart is startTime.
    const phaseNames=bare(["redirectStart","redirectEnd","fetchStart","domainLookupStart","domainLookupEnd",
        "connectStart","connectEnd","secureConnectionStart","requestStart","responseStart"],null);
    function fetched(name,initiatorType,startTime,end,status,transferSize,encodedBodySize,decodedBodySize,d){
        const nav=initiatorType==="navigation", responseEnd=max(startTime,end);
        const obj={__proto__:null,name,entryType:nav?"navigation":"resource",startTime,duration:responseEnd-startTime,initiatorType,responseEnd,
            fetchStart:startTime,workerStart:0,domainLookupStart:0,domainLookupEnd:0,connectStart:0,connectEnd:0,
            secureConnectionStart:0,requestStart:0,responseStart:0,firstInterimResponseStart:0,finalResponseHeadersStart:0,
            redirectStart:0,redirectEnd:0,
            nextHopProtocol:"",transferSize,encodedBodySize,decodedBodySize,responseStatus:status,serverTiming:freeze([]),
            contentType:"",contentEncoding:"",deliveryType:"",renderBlockingStatus:"non-blocking"};
        if(d){
            for(let i=0;i<phaseNames.length;i++)obj[phaseNames[i]]=d[i];
            obj.finalResponseHeadersStart=obj.responseStart;
        }
        if(nav){
            obj.type="navigate";
            obj.redirectCount=obj.unloadEventStart=obj.unloadEventEnd=0;
            for(let i=0;i<milestoneNames.length;i++)obj[milestoneNames[i]]=0;
            return make(PerformanceNavigationTiming,obj);
        }
        return make(PerformanceResourceTiming,obj);
    }
    const events={
        addEventListener(type,fn,opts){drain();return P.addEventListener(p,type,fn,opts)},
        removeEventListener(type,fn,opts){return P.removeEventListener(p,type,fn,opts)},
        dispatchEvent(ev){return P.dispatchEvent(p,ev)}
    };
    const names=keysOf(events);
    for(let i=0;i<names.length;i++){
        const k=names[i];
        expose(proto,k,{__proto__:null,value:events[k],configurable:true});
    }
    expose(proto,"onresourcetimingbufferfull",{__proto__:null,configurable:true,
        get(){return handler(p,"resourcetimingbufferfull")},
        set(fn){drain();handler(p,"resourcetimingbufferfull",fn)}
    });
    // Resource Timing maintains a secondary buffer while its notification
    // is pending. Observers already received these entries. Never emit again.
    let overflow=null;
    function refill(){
        const waiting=overflow;
        let i=0;
        try{
            while(i<waiting.length){
                if(resources.length>=capacity){
                    const ev=new E("resourcetimingbufferfull");
                    P.dispatchEvent(p,ev);
                }
                // A listener may have cleared or enlarged the primary buffer.
                // Without progress discard the rest of this batch.
                if(resources.length>=capacity)break;
                while(i<waiting.length&&resources.length<capacity)add(resources,waiting[i++]);
            }
        }finally{overflow=null}
    }
    function keepResource(e){
        if(!overflow&&resources.length<capacity){
            add(resources,e);
            return;
        }
        // Count misses at the primary buffer, even if a later notification
        // recovers space. Delivery to interested observers is independent.
        if(resources.length>=capacity)resourceDrops++;
        if(!overflow){
            overflow=buffer();
            queue(refill);
        }
        // Also bound work if notifications synchronously append more entries.
        if(overflow.length<512)add(overflow,e);
    }
    function drain(){
        const batch=takeNative();
        if(!navigation){
            // The host tells of the fetch of the document before any script runs.
            let own=[initialURL(),"",0,0,0,0,0,0,null];
            for(let i=0;i<batch.length;i++)if(batch[i][1]==="navigation")own=batch[i];
            navigation=fetched(own[0],"navigation",0,own[5],own[3],own[2],own[6],own[7],own[8]);
        }
        for(let i=0;i<batch.length;i++){
            const item=batch[i],name=item[0],kind=item[1],status=item[3],start=item[4],end=item[5];
            if(kind==="paint"){
                let seen=false;
                for(let j=0;j<paint.length;j++)if(data(paint[j]).name===name)seen=true;
                if(!seen)add(paint,emit(make(PerformancePaintTiming,
                    {__proto__:null,name,entryType:"paint",startTime:end,duration:0})));
            }else if(kind==="navigation"){
                // Taken above.
            }else if(kind==="milestone"){
                milestones[name]=end;
                if(name==="loadEventEnd"&&!loaded){
                    loaded=true;
                    emit(navigation);
                }
            }else{
                const e=fetched(name,kind,min(end,start),end,status,item[2],item[6],item[7],item[8]);
                emit(e);
                keepResource(e);
            }
        }
    }
    function entries(){
        drain();
        const all=buffer(),marks=user();
        for(let i=0;i<marks.length;i++)add(all,publicEntry(marks[i]));
        add(all,navigation);
        for(let i=0;i<paint.length;i++)add(all,paint[i]);
        for(let i=0;i<resources.length;i++)add(all,resources[i]);
        return select(all,()=>true);
    }
    const byType=(type,name)=>{
        const all=entries();
        return select(all,e=>(name===undefined||data(e).name===name)&&(type===undefined||data(e).entryType===type));
    };
    const methods={
        mark(...args){return emit(publicEntry(apply(mark,undefined,args)))},
        measure(...args){return emit(publicEntry(apply(measure,undefined,args)))},
        getEntries:entries,
        getEntriesByType(type){return byType(required(type,arguments.length))},
        getEntriesByName(name,type=undefined){
            const key=required(name,arguments.length);
            return byType(type===undefined?undefined:str(type),key);
        },
        setResourceTimingBufferSize(n){
            if(!arguments.length)throw new Type("Missing buffer size");
            const size=(+n)>>>0;
            drain();
            capacity=min(1024,size);
        },
        clearResourceTimings(){drain();resources=buffer()}
    };
    const keys=keysOf(methods);
    for(let i=0;i<keys.length;i++){
        const k=keys[i];
        expose(proto,k,{__proto__:null,value:methods[k],writable:true,configurable:true});
    }
    return drain;
})
