// Separate buffers keep a page that fills Resource Timing from evicting
// User Timing marks. Native records have already passed the origin filter.
(function(takeNative){
    "use strict";
    // Private collections are used only through methods taken before any page script.
    const mapGet=Function.call.bind(Map.prototype.get),mapSet=Function.call.bind(Map.prototype.set),mapHas=Function.call.bind(Map.prototype.has),mapDelete=Function.call.bind(Map.prototype.delete);
    const mapSize=Function.call.bind(Object.getOwnPropertyDescriptor(Map.prototype,"size").get);
    const mapEntries=Function.call.bind(Map.prototype.entries),mapNext=Function.call.bind(Object.getPrototypeOf(new Map().entries()).next);
    const setHas=Function.call.bind(Set.prototype.has),setAdd=Function.call.bind(Set.prototype.add),setClear=Function.call.bind(Set.prototype.clear);
    // Calls fn(observer, state) for each observer, in order.
    const eachObserver=fn=>{const it=mapEntries(observers);for(let r=mapNext(it);!r.done;r=mapNext(it))fn(r.value[0],r.value[1]);};
    if(typeof performance==="undefined")return;
    const p=performance, def=Object.defineProperty, freeze=Object.freeze, str=String;
    const mark=p.mark, measure=p.measure, user=p.getEntries;
    const queue=queueMicrotask, observers=new Map(), E=Event, SetCtor=Set, arrayFrom=Array.from;
    const supported=freeze(["mark","measure","navigation","paint","resource"]);
    // The entry buffers, the observers' pending lists and the batches built from them are
    // internal: prototype-less, read and written by index, and handed to no method the page can
    // replace (the entries in them are public).
    const bare=Object.setPrototypeOf, max=Math.max, min=Math.min, toNumber=Number;
    const sort=Function.call.bind(Array.prototype.sort), apply=Reflect.apply;
    const buffer=()=>bare([],null), add=(a,v)=>{a[a.length]=v};
    const kinds=bare(["mark","measure","navigation","paint","resource"],null);
    const known=t=>{for(let i=0;i<kinds.length;i++)if(kinds[i]===t)return true;return false};
    // A new public array of the entries of `a` for which `keep` holds, in start time order.
    const select=(a,keep)=>{
        const out=[];
        for(let i=0;i<a.length;i++)if(keep(a[i]))def(out,out.length,{__proto__:null,value:a[i],writable:true,enumerable:true,configurable:true});
        return sort(out,order);
    };
    let capacity=250,resources=buffer(),full=false,navigation=null,paint=buffer(),pending=false;
    let loaded=false;
    const milestones={__proto__:null,domInteractive:0,domContentLoadedEventStart:0,domContentLoadedEventEnd:0,
        domComplete:0,loadEventStart:0,loadEventEnd:0};
    const order=(a,b)=>a.startTime-b.startTime;
    const milestoneNames=bare(["domInteractive","domContentLoadedEventStart","domContentLoadedEventEnd",
        "domComplete","loadEventStart","loadEventEnd"],null);
    class PerformanceEntry{
        toJSON(){return {...this}}
    }
    class PerformanceResourceTiming extends PerformanceEntry{}
    class PerformanceNavigationTiming extends PerformanceResourceTiming{}
    class PerformancePaintTiming extends PerformanceEntry{}
    class PerformanceObserverEntryList{
        constructor(list){this.list=list}
        getEntries(){return this.list.slice().sort(order)}
        getEntriesByType(type){return this.getEntries().filter(e=>e.entryType===str(type))}
        getEntriesByName(name,type){return this.getEntries().filter(e=>e.name===str(name)&&(type===undefined||e.entryType===str(type)))}
    }
    function enqueue(s,e){
        if(!setHas(s.types,e.entryType)||s.list.length>=512)return;
        def(s.list,s.list.length,{__proto__:null,value:e,writable:true,enumerable:true,configurable:true});
        if(!pending){
            pending=true;
            queue(()=>{
                pending=false;
                const records=buffer();
                eachObserver((o,s)=>{if(s.list.length){add(records,o);add(records,s.callback);add(records,take(s))}});
                for(let i=0;i<records.length;i+=3){
                    const o=records[i],callback=records[i+1],list=records[i+2];
                    if(!mapHas(observers,o))continue;
                    try{apply(callback,o,[new PerformanceObserverEntryList(list),o])}catch(e){queue(()=>{throw e})}
                }
            });
        }
    }
    // The pending entries of an observer, as a new public array; empties its list.
    function take(s){const a=s.list;s.list=buffer();return select(a,()=>true)}
    function emit(e){
        eachObserver((_,s)=>enqueue(s,e));
        return e;
    }
    class PerformanceObserver{
        constructor(callback){
            if(typeof callback!=="function")throw new TypeError("Expected callback");
            this.callback=callback;
        }
        static get supportedEntryTypes(){return supported}
        observe(options={}){
            const one=options.type!==undefined;
            if(one===(options.entryTypes!==undefined)||!one&&options.buffered!==undefined)
                throw new TypeError("Specify type or entryTypes");
            if(!mapHas(observers,this)&&mapSize(observers)>=64)throw new DOMException("Observer limit","QuotaExceededError");
            drain();
            const s=mapGet(observers,this)??{__proto__:null,types:new SetCtor(),list:buffer(),callback:this.callback,one};
            if(s.one!==one)throw new DOMException("Cannot switch observation mode","InvalidModificationError");
            const types=one?bare([str(options.type)],null):bare(arrayFrom(options.entryTypes,str),null);
            if(!one)setClear(s.types);
            for(let i=0;i<types.length;i++)if(known(types[i]))setAdd(s.types,types[i]);
            mapSet(observers,this,s);
            if(options.buffered){
                const all=entries();
                for(let i=0;i<all.length;i++){
                    const e=all[i];
                    if(e.entryType===types[0]&&(e!==navigation||loaded))enqueue(s,e);
                }
            }
        }
        disconnect(){mapDelete(observers,this)}
        takeRecords(){
            const s=mapGet(observers,this);
            return s?take(s):[];
        }
    }
    for(const c of [PerformanceObserver,PerformanceObserverEntryList,PerformanceEntry,PerformanceResourceTiming,
        PerformanceNavigationTiming,PerformancePaintTiming])
        def(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    // Copies own fields with defineProperty: Object.assign would run setters the page put on
    // Object.prototype with the new entry.
    const keysOf=Object.keys;
    const fill=(o,props)=>{
        const k=keysOf(props);
        for(let i=0;i<k.length;i++)def(o,k[i],{__proto__:null,value:props[k[i]],writable:true,enumerable:true,configurable:true});
        return o;
    };
    const create=Object.create;
    const make=(ctor,props)=>freeze(fill(create(ctor.prototype),props));
    function record(name,initiatorType,startTime,end,size,status){
        const nav=initiatorType==="navigation", responseEnd=max(startTime,end);
        const detail=status?responseEnd:0;
        const obj={__proto__:null,name,entryType:nav?"navigation":"resource",initiatorType,startTime,responseEnd,duration:responseEnd-startTime,
            fetchStart:startTime,workerStart:0,domainLookupStart:0,domainLookupEnd:0,connectStart:0,connectEnd:0,
            secureConnectionStart:0,requestStart:status?startTime:0,responseStart:detail,redirectStart:0,redirectEnd:0,
            nextHopProtocol:"",transferSize:size,encodedBodySize:size,decodedBodySize:size,responseStatus:status,serverTiming:freeze([])};
        if(nav){
            const entry=fill(fill(create(PerformanceNavigationTiming.prototype),obj),
                {__proto__:null,type:"navigate",redirectCount:0,unloadEventStart:0,unloadEventEnd:0});
            for(let i=0;i<milestoneNames.length;i++){const k=milestoneNames[i];def(entry,k,{__proto__:null,enumerable:true,get(){drain();return milestones[k]}})}
            def(entry,"duration",{__proto__:null,enumerable:true,get(){return this.loadEventEnd}});
            return freeze(entry);
        }
        return make(PerformanceResourceTiming,obj);
    }
    const target=new EventTarget();
    for(const k of ["addEventListener","removeEventListener","dispatchEvent"])
        def(p,k,{__proto__:null,value:target[k].bind(target),configurable:true});
    function drain(){
        if(!navigation){
            const url=typeof location==="undefined"?"about:blank":location.href;
            navigation=record(url,"navigation",0,0,0,0);
        }
        const batch=takeNative();
        for(let i=0;i<batch.length;i++){
            const item=batch[i],name=item[0],kind=item[1],size=item[2],status=item[3],start=item[4],end=item[5];
            if(kind==="paint"){
                let seen=false;
                for(let j=0;j<paint.length;j++)if(paint[j].name===name)seen=true;
                if(!seen)add(paint,emit(make(PerformancePaintTiming,
                    {__proto__:null,name,entryType:"paint",startTime:end,duration:0})));
            }else if(kind==="milestone"){
                milestones[name]=end;
                if(name==="loadEventEnd"&&!loaded){
                    loaded=true;
                    emit(navigation);
                }
            }else{
                const e=record(name,kind,min(end,start),end,size,status);
                emit(e);
                if(resources.length<capacity)add(resources,e);
                else if(!full){
                    full=true;
                    queue(()=>{
                        const ev=new E("resourcetimingbufferfull");
                        target.dispatchEvent(ev);
                        if(typeof p.onresourcetimingbufferfull==="function")p.onresourcetimingbufferfull(ev);
                    });
                }
            }
        }
    }
    function entries(){
        drain();
        const all=buffer(),marks=user();
        for(let i=0;i<marks.length;i++)add(all,marks[i]);
        add(all,navigation);
        for(let i=0;i<paint.length;i++)add(all,paint[i]);
        for(let i=0;i<resources.length;i++)add(all,resources[i]);
        return select(all,()=>true);
    }
    const byType=(type,name)=>{
        const all=entries();
        return select(all,e=>(name===undefined||e.name===name)&&(type===undefined||e.entryType===type));
    };
    const methods={
        mark(...args){return emit(apply(mark,undefined,args))},
        measure(...args){return emit(apply(measure,undefined,args))},
        getEntries:entries,
        getEntriesByType(type){return byType(str(type))},
        getEntriesByName(name,type){return byType(type===undefined?undefined:str(type),str(name))},
        setResourceTimingBufferSize(n){capacity=min(1024,toNumber(n)>>>0);full=false},
        clearResourceTimings(){drain();resources=buffer();full=false}
    };
    for(const k of Object.keys(methods))def(p,k,{__proto__:null,value:methods[k],writable:true,configurable:true});
    def(globalThis,"__lodeTiming",{__proto__:null,value:drain});
})
