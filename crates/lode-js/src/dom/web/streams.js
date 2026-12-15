// Default (non-BYOB) streams. Queue storage limits are independent of
// the strategy's advisory desiredSize, including for a zero size() result.
// Installed lazily (lazy.rs), with compression.js: until the function returns, read built-ins
// only from `C` (captured by web.rs before any page script), define on shared objects only
// through `share`, use descriptors without prototype and index own elements instead of iterating.
// Returns, for trusted code (fetch), the stream classes and `locked`.
(function(record,share,C){
    "use strict";
    const P=C.Promise, Type=C.TypeError, Err=C.DOMException, Bytes=C.Uint8Array, bind=C.uncurry;
    const get=C.weakMapGet,set=C.weakMapSet,slots=new C.WeakMap();
    const define=C.defineProperty, resolve=C.resolve, reject=C.reject;
    const view=C.isView,AB=C.ArrayBuffer, finite=C.isFinite, max=C.max;
    const backing=C.typedBuffer, dataBacking=C.dataViewBuffer;
    const byteLength=C.byteLength;
    const token={}, noop=()=>{}, err=()=>new Type("Invalid stream state");
    const limit=()=>new Err("Stream queue limit","QuotaExceededError");
    function state(o){const s=get(slots,o);if(!s)throw err();return s}
    function deferred(){
        const d={};
        d.promise=new P((yes,no)=>{d.yes=yes;d.no=no});
        d.promise.catch(noop);
        return d;
    }
    function create(o,strategy){
        const high=+(strategy?.highWaterMark??1),size=strategy?.size;
        if(high<0||high!==high)throw new RangeError("Invalid highWaterMark");
        if(size!==undefined&&typeof size!=="function")throw err();
        const s={high,size,bytes:0,weight:0,count:0,queue:[],reads:[],finished:deferred(),status:"open",lock:null};
        set(slots,o,s);return s;
    }
    function reserve(s,value){
        const size=s.size;
        // A strategy callback must never receive the private queue as its receiver.
        const weight=size?+size(value):1;
        if(!finite(weight)||weight<0)throw new RangeError("Invalid chunk size");
        let bytes=8;
        if(typeof value==="string")bytes=value.length*2;
        if(value instanceof AB)bytes=byteLength(value);
        if(view(value)){
            let buffer;
            try{buffer=backing(value)}catch{buffer=dataBacking(value)}
            bytes=byteLength(buffer);
        }
        if(s.status!=="open")throw err();
        if(s.count>=1024||s.bytes+bytes>2097152)throw limit();
        s.bytes+=bytes;s.weight+=weight;s.count++;
        return {value,bytes,weight};
    }
    function release(s,item){s.bytes-=item.bytes;s.weight=max(0,s.weight-item.weight);s.count--}
    function done(s){
        s.status="closed";s.finished.yes();
        while(s.reads.length)s.reads.shift().yes({done:true,value:undefined});
    }
    function fail(s,reason){
        if(s.status==="closed"||s.status==="error")return;
        s.status="error";s.reason=reason;
        s.finished.no(reason);s.ready?.no(reason);
        s.queue=[];s.bytes=s.weight=s.count=0;
        while(s.reads.length)s.reads.shift().no(reason);
    }
    function demand(s){
        if(!s.started||s.status!=="open"||(!s.reads.length&&s.high<=s.weight)||!s.source.pull)return;
        if(s.pulling){s.again=true;return}
        s.pulling=true;
        let result;
        try{result=s.source.pull(s.controller)}catch(e){fail(s,e);return}
        resolve(result).then(()=>{
            s.pulling=false;
            if(s.again){s.again=false;demand(s)}
        },e=>fail(s,e));
    }
    class ReadableStreamDefaultController{
        constructor(t,s){if(t!==token)throw err();set(slots,this,s)}
        get desiredSize(){const s=state(this);return s.status==="error"?null:s.status==="closed"?0:s.high-s.weight}
        enqueue(value){
            const s=state(this);
            if(s.status!=="open")throw err();
            if(s.reads.length)s.reads.shift().yes({value,done:false});
            else{
                try{s.queue.push(reserve(s,value))}catch(e){fail(s,e);throw e}
            }
            demand(s);
        }
        close(){
            const s=state(this);
            if(s.status!=="open")throw err();
            if(s.queue.length)s.status="closing";else done(s);
        }
        error(e){fail(state(this),e)}
    }
    async function cancel(s,reason){
        s.disturbed=true;
        if(s.status==="error")throw s.reason;
        if(s.status==="closed")return;
        s.queue=[];s.count=s.bytes=s.weight=0;done(s);
        await s.source.cancel?.(reason);
    }
    class ReadableStreamDefaultReader{
        constructor(stream){
            const s=state(stream);
            if(!s.source||s.lock)throw err();
            s.lock=this;set(slots,this,s);
        }
        get closed(){return state(this).finished.promise}
        read(){
            const s=get(slots,this);
            if(!s)return reject(err());
            s.disturbed=true;
            if(s.status==="error")return reject(s.reason);
            if(s.status==="closed")return resolve({value:undefined,done:true});
            if(s.queue.length){
                const item=s.queue.shift();release(s,item);
                if(!s.queue.length&&s.status==="closing")done(s);else demand(s);
                return resolve({value:item.value,done:false});
            }
            if(s.reads.length>=1024)return reject(limit());
            const request=deferred();s.reads.push(request);demand(s);
            return request.promise;
        }
        releaseLock(){
            const s=get(slots,this);if(!s)return;
            while(s.reads.length)s.reads.shift().no(err());
            s.lock=null;set(slots,this,null);
        }
        cancel(reason){const s=get(slots,this);return s?cancel(s,reason):reject(err())}
    }
    class ReadableStream{
        constructor(source={},strategy={}){
            if(source.type!==undefined)throw new RangeError("Only default streams are supported");
            const s=create(this,strategy);s.source=source;
            s.controller=new ReadableStreamDefaultController(token,s);
            resolve(source.start?.(s.controller)).then(()=>{s.started=true;demand(s)},e=>fail(s,e));
        }
        get locked(){return !!state(this).lock}
        getReader(options={}){if(options.mode!==undefined)throw err();return new ReadableStreamDefaultReader(this)}
        cancel(reason){return this.locked?reject(err()):cancel(state(this),reason)}
        async pipeTo(dest,options={}){
            const {signal,preventClose,preventAbort,preventCancel}=options;
            if(!state(this).source||!state(dest).sink||this.locked||dest.locked)throw err();
            if(signal!==undefined && !(signal instanceof AbortSignal))throw err();
            const r=new ReadableStreamDefaultReader(this),w=new WritableStreamDefaultWriter(dest);
            let reading=true,aborted=false,reason,interrupt;
            const stop=()=>{aborted=true;reason=signal.reason;interrupt?.(reason)};
            // Only the current operation retains a cancellation callback.
            function step(p){
                if(!signal)return p;
                return new P((yes,no)=>{
                    interrupt=no;p.then(yes,no);
                    if(aborted)no(reason);
                });
            }
            try{
                signal?.addEventListener("abort",stop);
                if(signal?.aborted)stop();
                for(;;){
                    if(aborted)throw reason;
                    reading=true;
                    const {value,done}=await step(r.read());
                    if(aborted)throw reason;
                    reading=false;
                    if(done){if(!preventClose)await step(w.close());return}
                    await step(w.write(value));
                }
            }catch(e){
                const actions=[];
                if((reading||aborted)&&!preventAbort)actions.push(w.abort(e));
                if((!reading||aborted)&&!preventCancel)actions.push(r.cancel(e));
                await P.all(actions);
                throw e;
            }finally{
                r.releaseLock();w.releaseLock();
                signal?.removeEventListener("abort",stop);
            }
        }
        pipeThrough(pair,options={}){
            if(this.locked||pair.writable.locked)throw err();
            this.pipeTo(pair.writable,options).catch(noop);
            return pair.readable;
        }
        tee(){
            const r=this.getReader(),controllers=[],cancelled=[false,false],reasons=[];
            let pending,ended=false;
            const source=i=>({
                start(c){controllers[i]=c},
                pull(){
                    if(ended)return;
                    if(!pending)pending=r.read().then(({value,done})=>{
                        pending=null;ended=done;
                        for(let j=0;j<2;j++)if(!cancelled[j]){
                            if(done)controllers[j].close();
                            else controllers[j].enqueue(value);
                        }
                    }).catch(e=>{ended=true;for(const c of controllers)c.error(e);return r.cancel(e)});
                    return pending;
                },
                cancel(e){cancelled[i]=true;reasons[i]=e;if(cancelled[1-i])return r.cancel(reasons)}
            });
            return [new ReadableStream(source(0)),new ReadableStream(source(1))];
        }
        values(options={}){
            const r=this.getReader();let ended=false;
            return {
                [Symbol.asyncIterator](){return this},
                async next(){
                    if(ended)return {done:true};
                    try{const item=await r.read();if(item.done){ended=true;r.releaseLock()}return item}
                    catch(e){ended=true;r.releaseLock();throw e}
                },
                async return(value){
                    if(!ended){ended=true;try{if(!options.preventCancel)await r.cancel(value)}finally{r.releaseLock()}}
                    return {done:true,value};
                }
            };
        }
        [C.asyncIterator](){return this.values()}
    }

    class WritableStreamDefaultController{
        constructor(t,s){if(t!==token)throw err();set(slots,this,s)}
        error(e){fail(state(this),e)}
    }
    function chain(s,fn){
        s.tail=s.tail.then(async()=>{
            if(s.status==="error")throw s.reason;
            await fn();
        });
        s.tail.catch(e=>fail(s,e));
        return s.tail;
    }
    async function abort(s,reason){
        if(s.status==="error"||s.status==="closed")return;
        fail(s,reason);await s.sink.abort?.(reason);
    }
    function close(s){
        if(s.status!=="open")return reject(s.status==="error"?s.reason:err());
        s.status="closing";
        return chain(s,async()=>{await s.sink.close?.();if(s.status!=="error")done(s)});
    }
    class WritableStreamDefaultWriter{
        constructor(stream){
            const s=state(stream);
            if(!s.sink||s.lock)throw err();
            s.lock=this;set(slots,this,s);
        }
        get desiredSize(){const s=state(this);return s.status==="error"?null:s.status==="closed"?0:s.high-s.weight}
        get ready(){return state(this).ready?.promise??resolve()}
        get closed(){return state(this).finished.promise}
        write(value){
            const s=get(slots,this);
            if(!s||s.status!=="open")return reject(s?.status==="error"?s.reason:err());
            let item;
            try{item=reserve(s,value)}catch(e){fail(s,e);return reject(e)}
            if(s.weight>=s.high&&!s.ready)s.ready=deferred();
            return chain(s,async()=>{
                await s.sink.write?.(value,s.controller);
                if(s.status==="error")throw s.reason;
                release(s,item);
                if(s.ready&&(s.weight<s.high||!s.count)){s.ready.yes();s.ready=null}
            });
        }
        close(){return close(state(this))}
        abort(reason){return abort(state(this),reason)}
        releaseLock(){const s=get(slots,this);if(s){s.lock=null;set(slots,this,null)}}
    }
    class WritableStream{
        constructor(sink={},strategy={}){
            const s=create(this,strategy);s.sink=sink;
            s.controller=new WritableStreamDefaultController(token,s);
            s.tail=resolve(sink.start?.(s.controller));
            s.tail.catch(e=>fail(s,e));
        }
        get locked(){return !!state(this).lock}
        getWriter(){return new WritableStreamDefaultWriter(this)}
        close(){return this.locked?reject(err()):close(state(this))}
        abort(reason){return this.locked?reject(err()):abort(state(this),reason)}
    }
    class TransformStreamDefaultController{
        constructor(t,s){if(t!==token)throw err();set(slots,this,s)}
        enqueue(value){state(this).out.enqueue(value)}
        get desiredSize(){return state(this).out.desiredSize}
        error(e){const s=state(this);s.out.error(e);s.input.error(e);s.gate?.yes()}
        terminate(){const s=state(this);s.out.close();s.input.error(err());s.gate?.yes()}
    }
    class TransformStream{
        constructor(transformer={},writeStrategy={},readStrategy={}){
            const s={},control=new TransformStreamDefaultController(token,s);
            function resume(){s.gate?.yes();s.gate=null}
            function pause(){if(s.out.desiredSize<=0&&!state(s.out).reads.length&&!s.gate)s.gate=deferred()}
            const readable=new ReadableStream({
                start(c){s.out=c;pause()},
                pull(){resume()},
                cancel(reason){s.input.error(reason);resume();return transformer.cancel?.(reason)}
            },{highWaterMark:readStrategy.highWaterMark??0,size:readStrategy.size});
            const writable=new WritableStream({
                async start(c){
                    s.input=c;
                    try{await transformer.start?.(control)}
                    catch(e){s.out.error(e);throw e}
                },
                async write(value){
                    if(s.gate)await s.gate.promise;
                    if(state(s.input).status==="error")throw state(s.input).reason;
                    try{
                        if(transformer.transform)await transformer.transform(value,control);
                        else control.enqueue(value);
                        pause();
                    }catch(e){s.out.error(e);throw e}
                },
                async close(){
                    try{await transformer.flush?.(control);s.out.close()}catch(e){s.out.error(e);throw e}
                },
                abort(reason){s.out.error(reason);resume();return transformer.cancel?.(reason)}
            },writeStrategy);
            define(this,"readable",{__proto__:null,value:readable});define(this,"writable",{__proto__:null,value:writable});
        }
    }
    class TextEncoderStream extends TransformStream{
        constructor(){
            const encoder=new TextEncoder();let lead="";
            super({transform(value,c){
                let s=lead+String(value);lead="";
                const last=s.charCodeAt(s.length-1);
                if(last>=0xd800&&last<=0xdbff){lead=s.slice(-1);s=s.slice(0,-1)}
                if(s)c.enqueue(encoder.encode(s));
            },flush(c){if(lead)c.enqueue(encoder.encode(lead))}});
        }
        get encoding(){return "utf-8"}
    }
    class TextDecoderStream extends TransformStream{
        constructor(label,options){
            const d=new TextDecoder(label,options);
            super({transform(value,c){const s=d.decode(value,{stream:true});if(s)c.enqueue(s)},
                flush(c){const s=d.decode();if(s)c.enqueue(s)}});
            for(const k of ["encoding","fatal","ignoreBOM"])define(this,k,{__proto__:null,value:d[k]});
        }
    }
    class CountQueuingStrategy{
        constructor({highWaterMark}){this.highWaterMark=+highWaterMark}
        size(){return 1}
    }
    class ByteLengthQueuingStrategy extends CountQueuingStrategy{
        size(value){return value.byteLength}
    }
    const bytes=C.blobBytes;
    share(C.BlobPrototype,"stream",{__proto__:null,writable:true,configurable:true,value:function stream(){
        const file=this;
        return new ReadableStream({async pull(c){const b=await bytes(file);if(b.length)c.enqueue(b);c.close()}},{highWaterMark:0});
    }});
    const classes=[ReadableStream,ReadableStreamDefaultReader,ReadableStreamDefaultController,
        WritableStream,WritableStreamDefaultWriter,WritableStreamDefaultController,
        TransformStream,TransformStreamDefaultController,TextEncoderStream,TextDecoderStream,
        CountQueuingStrategy,ByteLengthQueuingStrategy];
    const names=["ReadableStream","ReadableStreamDefaultReader","ReadableStreamDefaultController",
        "WritableStream","WritableStreamDefaultWriter","WritableStreamDefaultController",
        "TransformStream","TransformStreamDefaultController","TextEncoderStream","TextDecoderStream",
        "CountQueuingStrategy","ByteLengthQueuingStrategy"];
    for(let i=0;i<classes.length;i++)
        share(C.global,names[i],{__proto__:null,value:classes[i],writable:true,configurable:true});
    const lockedGet=C.getOwnPropertyDescriptor(ReadableStream.prototype,"locked").get;
    return {__proto__:null,ReadableStream,TransformStream,locked:s=>C.reflectApply(lockedGet,s,[])};
})
