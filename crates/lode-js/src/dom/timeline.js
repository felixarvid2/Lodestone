// Separate buffers keep a page that fills Resource Timing from evicting
// User Timing marks. Native records have already passed the origin filter.
(function(take){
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
    const queue=queueMicrotask, observers=new Map(), E=Event;
    const supported=freeze(["mark","measure","navigation","paint","resource"]);
    let capacity=250,resources=[],full=false,navigation=null,paint=[],pending=false;
    let loaded=false;
    const milestones={domInteractive:0,domContentLoadedEventStart:0,domContentLoadedEventEnd:0,
        domComplete:0,loadEventStart:0,loadEventEnd:0};
    const order=(a,b)=>a.startTime-b.startTime;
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
                const records=[];
                eachObserver((o,s)=>{if(s.list.length)records.push([o,s.callback,o.takeRecords()]);});
                for(const [o,callback,list] of records)if(mapHas(observers,o)){
                    try{callback.call(o,new PerformanceObserverEntryList(list),o)}catch(e){queue(()=>{throw e})}
                }
            });
        }
    }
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
            const s=mapGet(observers,this)??{types:new Set(),list:[],callback:this.callback,one};
            if(s.one!==one)throw new DOMException("Cannot switch observation mode","InvalidModificationError");
            const types=one?[str(options.type)]:Array.from(options.entryTypes,str);
            if(!one)setClear(s.types);
            for(const type of types)if(supported.includes(type))setAdd(s.types,type);
            mapSet(observers,this,s);
            if(options.buffered)for(const e of entries())if(e.entryType===types[0]&&(e!==navigation||loaded))enqueue(s,e);
        }
        disconnect(){mapDelete(observers,this)}
        takeRecords(){
            const s=mapGet(observers,this);if(!s)return [];
            const a=s.list;s.list=[];return a.sort(order);
        }
    }
    for(const c of [PerformanceObserver,PerformanceObserverEntryList,PerformanceEntry,PerformanceResourceTiming,
        PerformanceNavigationTiming,PerformancePaintTiming])
        def(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    const make=(ctor,props)=>freeze(Object.assign(new ctor(),props));
    function record(name,initiatorType,startTime,end,size,status){
        const nav=initiatorType==="navigation", responseEnd=Math.max(startTime,end);
        const detail=status?responseEnd:0;
        const obj={name,entryType:nav?"navigation":"resource",initiatorType,startTime,responseEnd,duration:responseEnd-startTime,
            fetchStart:startTime,workerStart:0,domainLookupStart:0,domainLookupEnd:0,connectStart:0,connectEnd:0,
            secureConnectionStart:0,requestStart:status?startTime:0,responseStart:detail,redirectStart:0,redirectEnd:0,
            nextHopProtocol:"",transferSize:size,encodedBodySize:size,decodedBodySize:size,responseStatus:status,serverTiming:freeze([])};
        if(nav){
            const entry=Object.assign(new PerformanceNavigationTiming(),obj,
                {type:"navigate",redirectCount:0,unloadEventStart:0,unloadEventEnd:0});
            for(const k of Object.keys(milestones))def(entry,k,{__proto__:null,enumerable:true,get(){drain();return milestones[k]}});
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
        for(const [name,kind,size,status,start,end] of take()){
            if(kind==="paint"){
                if(!paint.some(e=>e.name===name))paint.push(emit(make(PerformancePaintTiming,
                    {name,entryType:"paint",startTime:end,duration:0})));
            }else if(kind==="milestone"){
                milestones[name]=end;
                if(name==="loadEventEnd"&&!loaded){
                    loaded=true;
                    emit(navigation);
                }
            }else{
                const e=record(name,kind,Math.min(end,start),end,size,status);
                emit(e);
                if(resources.length<capacity)resources.push(e);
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
    function entries(){drain();return [...user(),navigation,...paint,...resources].sort(order)}
    const methods={
        mark(...args){return emit(mark(...args))},
        measure(...args){return emit(measure(...args))},
        getEntries:entries,
        getEntriesByType(type){return entries().filter(e=>e.entryType===str(type))},
        getEntriesByName(name,type){return entries().filter(e=>e.name===str(name)&&(type===undefined||e.entryType===str(type)))},
        setResourceTimingBufferSize(n){capacity=Math.min(1024,Number(n)>>>0);full=false},
        clearResourceTimings(){drain();resources=[];full=false}
    };
    for(const k of Object.keys(methods))def(p,k,{__proto__:null,value:methods[k],writable:true,configurable:true});
    def(globalThis,"__lodeTiming",{__proto__:null,value:drain});
})
