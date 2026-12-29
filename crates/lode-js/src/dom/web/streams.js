// Default and byte streams. Queue storage limits are independent of
// the strategy's advisory desiredSize, including for a zero size() result.
// Installed lazily (lazy.rs), with compression.js: until the function returns, read built-ins
// only from `record` and `C` (captured before any page script), define on shared objects only
// through `share`, use descriptors without prototype and index own elements instead of iterating.
// Returns, for trusted code (fetch, compression.js), the stream classes, `locked` and the
// transform controller's `enqueue`.
(function(record,share,C,move,watch,blob){
    "use strict";
    const P=C.Promise, Type=C.TypeError, Err=C.DOMException, Bytes=C.Uint8Array, bind=C.uncurry;
    const get=C.weakMapGet,set=C.weakMapSet,slots=new C.WeakMap();
    const define=C.defineProperty, resolve=C.resolve, reject=C.reject;
    const view=C.isView,AB=C.ArrayBuffer, finite=C.isFinite, max=C.max;
    const backing=record.typedBuffer, dataBacking=record.dataViewBuffer;
    const byteLength=record.byteLength;
    const bare=C.setPrototypeOf,makeObject=C.create,Range=C.RangeError;
    const shift=C.arrayShift,call=C.call;
    // Await uses PromiseResolve, which reads the promise's "constructor".
    // Pin it only on fresh promises created here for internal consumption.
    // A promise from a page source/sink/transformer is never modified.
    function owned(p){
        define(p,"constructor",{__proto__:null,value:P,configurable:true});
        return p;
    }
    // Web IDL captures callback values once, before start can replace them.
    function algorithms(owner,keys){
        if(owner!=null&&typeof owner!=="object"&&typeof owner!=="function")throw err();
        const record={__proto__:null};
        for(let i=0;i<keys.length;i++){
            const k=keys[i],fn=owner?.[k];
            if(fn===undefined)continue;
            if(typeof fn!=="function")throw err();
            record[k]=(...args)=>C.reflectApply(fn,owner,args);
        }
        return record;
    }
    const internal=fn=>(...args)=>owned(C.reflectApply(fn,undefined,args));
    // Reactions on intrinsic promises must not run a page's replacement
    // of Promise.prototype.then or consult its @@species to build a chain.
    // Await a returned promise here too, rather than forwarding it to the
    // resolving function (which would read the promise's "then" property).
    async function then(p,success,failure){
        let value;
        try{value=await p}
        catch(e){
            if(!failure)throw e;
            const result=failure(e);
            if(result!==undefined)return await owned(result);
            return;
        }
        if(!success)return value;
        const result=success(value);
        if(result!==undefined)return await owned(result);
    }
    const token={__proto__:null}, noop=()=>{}, err=()=>new Type("Invalid stream state");
    const limit=()=>new Err("Stream queue limit","QuotaExceededError");
    // The stream, its controller and its reader/writer share data, never a
    // brand. A borrowed method must not unlock or enqueue into another role.
    function remember(o,kind,data){set(slots,o,{__proto__:null,kind,data})}
    function slot(o,kind){const v=get(slots,o);if(!v||kind!==v.kind)throw err();return v}
    function lookup(o,kind){const v=get(slots,o);return v?.kind===kind?v.data:null}
    function state(o,kind){const s=slot(o,kind).data;if(!s)throw err();return s}
    const push=record.arrayPush;
    function deferred(){
        const d={__proto__:null};
        d.promise=new P((yes,no)=>{d.yes=yes;d.no=no});
        // Install the rejection observer before publishing the promise.
        then(owned(d.promise),undefined,noop);
        delete d.promise.constructor;
        return d;
    }
    function create(o,kind,strategy,byte=false){
        const mark=strategy?.highWaterMark;
        const high=mark===undefined?(byte?0:1):+mark,size=strategy?.size;
        if(high<0||high!==high)throw new Range("Invalid highWaterMark");
        if(size!==undefined&&typeof size!=="function")throw err();
        if(byte&&size!==undefined)throw new Range("Byte streams use byte lengths");
        const s={__proto__:null,byte,readBytes:0,high,size,bytes:0,weight:0,count:0,queue:bare([],null),reads:bare([],null),status:"open",lock:null};
        remember(o,kind,s);return s;
    }
    // closed and ready belong to a lock, not to the underlying stream. A
    // detached reader or writer retains only its own rejected promises.
    function acquire(o,kind,s){
        const lock={__proto__:null,kind,data:s,closed:deferred()};
        set(slots,o,lock);s.lock=lock;
        if(s.status==="closed")lock.closed.yes();
        if(s.status==="error")lock.closed.no(s.reason);
        if(kind===WritableStreamDefaultWriter){
            lock.ready=deferred();lock.waiting=true;
            updateReady(s);
        }
    }
    function lockPromise(o,kind,key){
        const lock=get(slots,o);
        return lock?.kind===kind?lock[key].promise:reject(err());
    }
    function rejected(current,pending,reason){
        // Previously settled promises keep their result for existing callers.
        const d=pending?current:deferred();
        d.no(reason);
        return d;
    }
    function detach(lock){
        const s=lock.data;
        if(!s)return;
        const reason=err();
        lock.closed=rejected(lock.closed,s.status==="open"||s.status==="closing",reason);
        if(lock.ready)lock.ready=rejected(lock.ready,lock.waiting,reason);
        lock.data=null;s.lock=null;
    }
    function backpressured(s){return s.status==="open"&&s.weight>=s.high}
    function updateReady(s){
        const lock=s.lock;
        if(!lock?.ready)return;
        const waiting=backpressured(s);
        if(s.status==="error")lock.ready=rejected(lock.ready,lock.waiting,s.reason);
        else if(waiting!==lock.waiting){
            if(waiting)lock.ready=deferred();
            else lock.ready.yes();
        }
        lock.waiting=waiting;
    }
    function reserve(s,value,writer=undefined){
        const size=s.size;
        // A strategy callback must never receive the private queue as its receiver.
        const weight=s.byte?len(value):size?+size(value):1;
        // A size callback (including number conversion) can release the writer,
        // hand the stream to a new one, close the sink or error the controller.
        if(writer&&(s.lock!==writer||s.status!=="open"))return null;
        if(!finite(weight)||weight<0)throw new Range("Invalid chunk size");
        let bytes=8;
        if(typeof value==="string")bytes=value.length*2;
        if(view(value)){
            let buffer;
            try{buffer=backing(value)}catch{buffer=dataBacking(value)}
            bytes=byteLength(buffer);
        }else if(value!==null&&typeof value==="object"){
            // A buffer keeps its byte cost even if its prototype changes.
            try{bytes=byteLength(value)}catch{}
        }
        if(s.status!=="open")throw err();
        if(s.count>=1024||s.bytes+bytes>33554432)throw limit();
        s.bytes+=bytes;s.weight+=weight;s.count++;
        return {__proto__:null,value,bytes,weight};
    }
    function release(s,item){s.bytes-=item.bytes;s.weight=max(0,s.weight-item.weight);s.count--}
    function done(s){
        s.status="closed";s.lock?.closed.yes();
        while(s.reads.length)finishRead(s,true);
    }
    function fail(s,reason){
        if(s.status==="closed"||s.status==="error")return;
        s.status="error";s.reason=reason;
        s.lock?.closed.no(reason);updateReady(s);
        s.queue=bare([],null);s.bytes=s.weight=s.count=0;
        discardReleased(s);
        while(s.reads.length){const d=shift(s.reads);invalidate(d);d.no(reason)}
        s.readBytes=0;
    }
    function demand(s){
        if(!s.started||s.status!=="open"||(!s.reads.length&&s.high<=s.weight)||!s.source.pull)return;
        if(s.pulling){s.again=true;return}
        s.pulling=true;
        let result;
        try{result=s.source.pull(s.controller)}catch(e){fail(s,e);return}
        then(result,()=>{
            s.pulling=false;
            if(s.again){s.again=false;demand(s)}
        },e=>fail(s,e));
    }
    // Public read() yields ordinary records. Fetch and pipes keep private
    // results off Object.prototype.then until the internal read completes.
    function readResult(s,value,done){
        return s.privateResults?{__proto__:null,value,done}:{value,done};
    }
    class ReadableStreamDefaultController{
        constructor(t,s){if(t!==token)throw err();remember(this,ReadableStreamDefaultController,s)}
        get desiredSize(){const s=state(this,ReadableStreamDefaultController);return s.status==="error"?null:s.status==="closed"?0:s.high-s.weight}
        enqueue(value){
            const s=state(this,ReadableStreamDefaultController);
            if(s.status!=="open")throw err();
            if(s.reads.length)shift(s.reads).yes(readResult(s,value,false));
            else{
                try{const item=reserve(s,value);push(s.queue,item)}catch(e){fail(s,e);throw e}
            }
            demand(s);
        }
        close(){
            const s=state(this,ReadableStreamDefaultController);
            if(s.status!=="open")throw err();
            if(s.queue.length)s.status="closing";else done(s);
        }
        error(e){fail(state(this,ReadableStreamDefaultController),e)}
    }
    async function cancel(s,reason){
        s.disturbed=true;
        if(s.status==="error")throw s.reason;
        if(s.status==="closed")return;
        s.queue=bare([],null);s.count=s.bytes=s.weight=0;
        // A cancelled read gets no view, including when part of an
        // element was already filled. No source acknowledgement follows.
        discardReleased(s);
        s.status="closed";s.lock?.closed.yes();
        while(s.reads.length){
            const d=shift(s.reads);invalidate(d);
            d.yes(readResult(s,undefined,true));
        }
        s.readBytes=0;
        await s.source.cancel?.(reason);
    }
    class ReadableStreamDefaultReader{
        constructor(stream){
            const s=state(stream,ReadableStream);
            if(!s.source||s.lock||s.stream!==stream)throw err();
            acquire(this,ReadableStreamDefaultReader,s);
        }
        get closed(){return lockPromise(this,ReadableStreamDefaultReader,"closed")}
        read(){
            const s=lookup(this,ReadableStreamDefaultReader);
            if(!s)return reject(err());
            s.disturbed=true;
            if(s.status==="error")return reject(s.reason);
            if(s.status==="closed")return resolve(readResult(s,undefined,true));
            if(s.queue.length){
                const item=shift(s.queue);release(s,item);
                if(!s.queue.length&&s.status==="closing")done(s);else demand(s);
                return resolve(readResult(s,item.value,false));
            }
            if(s.reads.length+(s.released?1:0)>=1024)return reject(limit());
            if(s.auto){
                if(s.readBytes+s.auto>cap)return reject(limit());
                return pullInto(s,describe(new Bytes(s.auto)),1,true);
            }
            const request=deferred();push(s.reads,request);demand(s);
            return request.promise;
        }
        releaseLock(){unlock(this,ReadableStreamDefaultReader)}
        cancel(reason){const s=lookup(this,ReadableStreamDefaultReader);return s?cancel(s,reason):reject(err())}
    }
    // Byte streams own transferred buffers until the corresponding read resolves.
    // Charge complete backing stores, including views into a much larger buffer.
    const cap=33554432, min=C.min, integer=C.isSafeInteger;
    const typeOf=C.typedTag;
    const offsetOf=record.typedOffset,len=record.typedLength;
    const viewOffset=record.dataViewOffset,viewLen=record.dataViewLength;
    const writeBytes=record.typedSet,DV=C.DataView;
    const kinds=C.typedKinds;
    function describe(v,empty=false){
        if(!view(v))throw err();
        const ctor=kinds[typeOf(v)]??DV;
        const buffer=ctor===DV?dataBacking(v):backing(v);
        const offset=ctor===DV?viewOffset(v):offsetOf(v);
        const capacity=ctor===DV?viewLen(v):len(v),total=byteLength(buffer);
        if(!capacity&&!empty)throw err();
        if(!total)new Bytes(buffer,0,0); // Distinguish an empty buffer from a detached one.
        if(total>cap)throw limit();
        return {__proto__:null,ctor,buffer,offset,capacity,total,unit:ctor===DV?1:ctor.BYTES_PER_ELEMENT};
    }
    function invalidate(d){
        const h=d.handle;
        if(h){
            h.pending=h.view=h.stream=null;
            d.handle=null;
        }
    }
    // A released reader loses its promises. A source may still own the
    // first buffer and the bytes it has already supplied. Keep just that
    // descriptor, charged to the pending-read budget until it is returned.
    function retainFirst(s,d){
        if(!s.released&&d.buffer){
            s.released=d;
            d.promise=d.yes=d.no=null;
        }else invalidate(d);
    }
    function discardReleased(s){
        const d=s.released;
        if(!d)return;
        s.released=null;s.readBytes-=d.total;
        invalidate(d);
    }
    function requeue(s){
        const d=s.released;
        discardReleased(s);
        if(d.filled){
            const prefix=new Bytes(d.filled);
            writeBytes(prefix,new Bytes(d.buffer,d.offset,d.filled));
            push(s.queue,reserve(s,prefix));
        }
    }
    function finishRead(s,closed,ready=undefined){
        const d=shift(s.reads);
        if(!d.buffer){d.yes(readResult(s,undefined,closed));return}
        s.readBytes-=d.total;
        invalidate(d);
        if(d.filled%d.unit){const e=err();d.no(e);fail(s,e);return}
        try{
            const b=move(d.buffer);
            const value=closed&&d.auto&&!d.filled?undefined:new d.ctor(b,d.offset,d.filled/d.unit);
            const result=readResult(s,value,closed);
            if(ready)push(ready,{__proto__:null,d,result});
            else d.yes(result);
        }catch(e){d.no(e);fail(s,e)}
    }
    function fill(s,reply=false){
        // Resolving a public read result can run a page-defined "then"
        // getter. Commit all filled views before publishing the first.
        const ready=bare([],null);
        while(s.queue.length&&s.reads.length){
            const item=s.queue[0],d=s.reads[0],v=item.value;
            if(d.handle){
                d.buffer=move(d.buffer);
                invalidate(d);
            }
            // autoAllocateChunkSize is only for a source using the request.
            // enqueue() gives a default reader the complete supplied view.
            if(!d.buffer||(d.auto&&!reply)){
                if(d.auto)s.readBytes-=d.total;
                shift(s.queue);release(s,item);
                push(ready,{__proto__:null,d:shift(s.reads),result:readResult(s,v,false)});
                continue;
            }
            const n=len(v);
            // Determine the aligned target over the entire queue. A
            // multi-byte element can span several enqueued chunks.
            const available=min(d.capacity,s.weight+d.filled);
            const target=available>=d.minimum?available-available%d.unit:available;
            const take=min(n,target-d.filled);
            const source=new Bytes(backing(v),offsetOf(v),take);
            writeBytes(new Bytes(d.buffer,d.offset+d.filled,take),source);
            d.filled+=take;
            if(take===n){shift(s.queue);release(s,item)}
            else{
                item.value=new Bytes(backing(v),offsetOf(v)+take,n-take);
                item.weight-=take;s.weight-=take;
            }
            if(d.filled>=d.minimum&&d.filled===target){finishRead(s,false,ready);reply=false}
        }
        for(let i=0;i<ready.length;i++)ready[i].d.yes(ready[i].result);
        if(!s.queue.length&&s.status==="closing"){
            if(s.reads[0]?.filled)fail(s,err());
            else done(s);
        }else demand(s);
    }
    function pullInto(s,description,minimum,auto=false){
        if(s.reads.length+(s.released?1:0)>=1024||s.readBytes+description.total>cap)return reject(limit());
        if(s.status==="error")return reject(s.reason);
        const d=deferred(),promise=d.promise;
        d.buffer=move(description.buffer);d.auto=auto;
        d.offset=description.offset;d.total=description.total;d.unit=description.unit;
        d.capacity=description.capacity;d.ctor=description.ctor;d.minimum=minimum;d.filled=0;
        s.disturbed=true;s.readBytes+=d.total;push(s.reads,d);
        if(s.status==="closed"){
            if(!s.released&&s.reads.length===1)finishRead(s,true);
        }else fill(s);
        return promise;
    }
    function respond(h,n,replacement){
        const d=h.pending,s=h.stream;
        if(!d||!finite(n)||n<0)throw err();
        n-=n%1;
        if((s.status==="closed")!==(n===0))throw err();
        if(n>d.capacity-d.filled)throw new Range("Invalid byte count");
        if(replacement&&(replacement.offset!==d.offset+d.filled||replacement.total!==d.total))throw new Range("Wrong view");
        d.buffer=move(replacement?replacement.buffer:d.buffer);
        d.filled+=n;invalidate(d);
        if(s.status==="closed"){discardReleased(s);done(s);return}
        if(d===s.released){
            try{requeue(s);fill(s,true)}catch(e){fail(s,e);throw e}
            return;
        }
        if(d.filled>=d.minimum){
            const rest=d.filled%d.unit;
            if(rest){
                const tail=new Bytes(rest);
                writeBytes(tail,new Bytes(d.buffer,d.offset+d.filled-rest,rest));
                d.filled-=rest;
                push(s.queue,reserve(s,tail));
            }
            finishRead(s,false);
        }
        fill(s);
    }
    class ReadableStreamBYOBRequest {
        constructor(){throw err()}
        get view(){const h=state(this,ReadableStreamBYOBRequest);return h.pending?h.view:null}
        respond(n){respond(state(this,ReadableStreamBYOBRequest),+n)}
        respondWithNewView(v){const next=describe(v,true);respond(state(this,ReadableStreamBYOBRequest),next.capacity,next)}
    }
    class ReadableByteStreamController {
        constructor(t,s){if(t!==token)throw err();remember(this,ReadableByteStreamController,s)}
        get byobRequest(){
            const s=state(this,ReadableByteStreamController),d=s.released??s.reads[0];
            if(!d?.buffer)return null;
            if(!d.handle){
                const object=makeObject(ReadableStreamBYOBRequest.prototype);
                const bytes=new Bytes(d.buffer,d.offset+d.filled,d.capacity-d.filled);
                d.handle={__proto__:null,object,pending:d,stream:s,view:bytes};
                remember(object,ReadableStreamBYOBRequest,d.handle);
            }
            return d.handle.object;
        }
        get desiredSize(){const s=state(this,ReadableByteStreamController);return s.status==="error"?null:s.status==="closed"?0:s.high-s.weight}
        enqueue(value){
            const s=state(this,ReadableByteStreamController);if(s.status!=="open")throw err();
            const v=describe(value);
            const b=new Bytes(move(v.buffer),v.offset,v.capacity);
            const pending=s.released??s.reads[0];
            // Reject a detached destination without consuming the request
            // or replacing a later explicit controller.error(reason).
            if(pending?.buffer&&!byteLength(pending.buffer))throw err();
            try{
                if(s.released){
                    s.released.buffer=move(s.released.buffer);
                    requeue(s);
                }
                push(s.queue,reserve(s,b));
                fill(s);
            }catch(e){fail(s,e);throw e}
        }
        close(){
            const s=state(this,ReadableByteStreamController);if(s.status!=="open")throw err();
            if(s.queue.length){s.status="closing";return}
            const d=s.released??s.reads[0];
            if(d?.buffer&&d.filled%d.unit){const e=err();fail(s,e);throw e}
            // A BYOB source still owns its buffer until respond(0).
            // Default reads, including auto-allocated ones, close now.
            s.status="closed";s.lock?.closed.yes();
            while(s.reads.length&&(!s.reads[0].buffer||s.reads[0].auto)){
                const read=shift(s.reads);
                read.yes(readResult(s,undefined,true));
                retainFirst(s,read);
            }
            s.readBytes=s.released?.total??0;
            for(let i=0;i<s.reads.length;i++)s.readBytes+=s.reads[i].total;
        }
        error(e){fail(state(this,ReadableByteStreamController),e)}
    }
    class ReadableStreamBYOBReader {
        constructor(stream){
            const s=state(stream,ReadableStream);if(!s.byte||s.lock||s.stream!==stream)throw err();
            acquire(this,ReadableStreamBYOBReader,s);
        }
        get closed(){return lockPromise(this,ReadableStreamBYOBReader,"closed")}
        async read(v,options={}){
            const s=state(this,ReadableStreamBYOBReader);
            if(options!=null&&typeof options!=="object"&&typeof options!=="function")throw err();
            const minimum=options?.min,raw=minimum===undefined?1:+minimum,n=raw-raw%1;
            if(lookup(this,ReadableStreamBYOBReader)!==s||!integer(n)||n<=0)throw err();
            const d=describe(v);
            if(n*d.unit>d.capacity)throw new Range("Invalid minimum");
            return await owned(pullInto(s,d,n*d.unit));
        }
        releaseLock(){unlock(this,ReadableStreamBYOBReader)}
        cancel(reason){const s=lookup(this,ReadableStreamBYOBReader);return s?cancel(s,reason):reject(err())}
    }
    function unlock(reader,kind){
        const v=slot(reader,kind),s=v.data;if(!s)return;
        while(s.reads.length){
            const d=shift(s.reads);d.no(err());
            retainFirst(s,d);
        }
        s.readBytes=s.released?.total??0;s.privateResults=false;detach(v);
    }
    // Trusted producers (tee, Blob, text, compression and the transform
    // algorithm) must not call a page replacement with a private controller.
    const defaultProto=ReadableStreamDefaultController.prototype, byteProto=ReadableByteStreamController.prototype;
    const enqueueDefault=bind(defaultProto.enqueue), enqueueByte=bind(byteProto.enqueue);
    const finishDefault=bind(defaultProto.close), closeByte=bind(byteProto.close);
    function finishByte(controller){
        // Internal producers own no live user request and supply EOF here.
        closeByte(controller);
        const s=state(controller,ReadableByteStreamController);
        if(s.status==="closed"){discardReleased(s);done(s)}
    }
    const failDefault=bind(defaultProto.error), failByte=bind(byteProto.error);
    const desired=bind(C.getOwnPropertyDescriptor(defaultProto,"desiredSize").get);
    const inputRead=bind(ReadableStreamDefaultReader.prototype.read);
    const inputCancel=bind(ReadableStreamDefaultReader.prototype.cancel);
    const inputRelease=bind(ReadableStreamDefaultReader.prototype.releaseLock);
    class ReadableStream{
        static from(iterable){
            const asyncFn=iterable?.[C.asyncIterator],fn=asyncFn??iterable?.[C.iterator];
            if(typeof fn!=="function")throw err();
            const it=call(fn,iterable),next=it?.next;
            if(typeof next!=="function")throw err();
            let stopped=false;
            return new ReadableStream({__proto__:null,
                pull:internal(async c=>{
                    const item=await call(next,it);
                    if(stopped)return;
                    if(!item||typeof item!=="object")throw err();
                    if(item.done){stopped=true;finishDefault(c)}
                    else{
                        const chunk=asyncFn?item.value:await item.value;
                        if(!stopped)enqueueDefault(c,chunk);
                    }
                }),
                cancel:internal(async reason=>{
                    if(stopped)return;stopped=true;
                    const close=it.return;
                    if(close!=null){
                        const result=await call(close,it,reason);
                        if(!result||typeof result!=="object")throw err();
                    }
                })
            },{__proto__:null,highWaterMark:0});
        }
        constructor(source={__proto__:null},strategy={__proto__:null}){
            const auto=source?.autoAllocateChunkSize;
            const callbacks=algorithms(source,["cancel","pull","start"]);
            const kind=source?.type;
            source=callbacks;
            const byte=kind!==undefined;
            if(byte&&(typeof kind==="symbol"||record.String(kind)!=="bytes"))throw err();
            const s=create(this,ReadableStream,strategy,byte);s.source=source;s.stream=this;
            if(byte){
                if(auto!==undefined){
                    const raw=+auto,n=raw-raw%1;
                    if(!integer(n)||n<=0)throw err();
                    if(n>cap)throw limit();
                    s.auto=n;
                }
            }
            s.controller=byte?new ReadableByteStreamController(token,s):new ReadableStreamDefaultController(token,s);
            then(source.start?.(s.controller),()=>{s.started=true;demand(s)},e=>fail(s,e));
        }
        get locked(){return !!state(this,ReadableStream).lock}
        getReader(options={__proto__:null}){
            state(this,ReadableStream);
            if(options!=null&&typeof options!=="object"&&typeof options!=="function")throw err();
            const mode=options?.mode;
            if(mode!==undefined){
                if(typeof mode==="symbol"||record.String(mode)!=="byob")throw err();
                return new ReadableStreamBYOBReader(this);
            }
            return new ReadableStreamDefaultReader(this);
        }
        cancel(reason){const s=state(this,ReadableStream);return s.lock?reject(err()):cancel(s,reason)}
        async pipeTo(dest,options=undefined){
            await owned(pipe(this,dest,options));
        }
        pipeThrough(pair,options=undefined){
            state(this,ReadableStream);
            const readable=pair.readable;
            state(readable,ReadableStream);
            // Conversion and lock failures are synchronous for pipeThrough.
            then(owned(pipe(this,pair.writable,options)),undefined,noop);
            return readable;
        }
        tee(){
            const original=state(this,ReadableStream),byte=original.byte;
            // Only Fetch tees clone default-stream byte chunks. Ordinary
            // stream.tee() retains its reference-sharing behaviour.
            const cloneChunk=arguments[0]===token?arguments[1]:null;
            const finish=byte?finishByte:finishDefault,enqueue=byte?enqueueByte:enqueueDefault,error=byte?failByte:failDefault;
            const r=new ReadableStreamDefaultReader(this),controllers=bare([],null),cancelled=bare([false,false],null),reasons=[undefined,undefined];
            // Neither branch receives the internal reader's result record.
            original.privateResults=true;
            const cancelledTogether=deferred();
            owned(cancelledTogether.promise);
            // A tee with a BYOB consumer needs to pass read demand to
            // pull-only byte sources. Use fresh storage so neither branch
            // can hold the other branch's buffer across cancellation.
            let pending,ended=false;
            function startPull(i){
                if(ended||pending)return pending;
                const d=byte&&state(controllers[i],ReadableByteStreamController).reads[0];
                const into=!!d?.buffer&&!original.queue.length;
                // Set the gate before calling the source, which can read
                // the other branch from inside pull().
                const gate=deferred();
                pending=owned(gate.promise);
                let read;
                try{
                    if(into){
                        const copy=new Bytes(d.capacity-d.filled);
                        writeBytes(copy,new Bytes(d.buffer,d.offset+d.filled,len(copy)));
                        read=pullInto(original,describe(copy),1);
                    }else read=inputRead(r);
                }catch(e){read=reject(e)}
                const sent=owned(then(owned(read),item=>forward(item,into)));
                then(owned(then(sent,undefined,abortBranches)),gate.yes,gate.no);
                return pending;
            }
            function forward(item,into){
                pending=null;
                if(ended)return;
                ended=item.done;
                if(ended)cancelledTogether.yes();
                let first=item.value,second;
                if(into&&!ended&&len(first)!==byteLength(backing(first))){
                    // Never forward the unused portion of a BYOB buffer.
                    const part=new Bytes(len(first));writeBytes(part,first);first=part;
                }
                if(!ended&&!cancelled[0]&&!cancelled[1]){
                    if(byte){second=new Bytes(len(first));writeBytes(second,first)}
                    else if(cloneChunk)second=cloneChunk(first);
                }
                for(let j=0;j<2;j++)if(!cancelled[j]){
                    if(ended){
                        // One branch can end partway through a typed element.
                        // Its alignment error must not strand the other reader.
                        try{finish(controllers[j])}catch(e){error(controllers[j],e)}
                    }else enqueue(controllers[j],j&&second?second:first);
                }
                // A branch can still be waiting for its minimum fill.
                // Resume before the sibling's read promise is observed.
                if(byte&&!ended)for(let j=0;j<2;j++)if(!cancelled[j]){
                    const branch=state(controllers[j],ReadableByteStreamController);
                    if(branch.reads.length){startPull(j);break}
                }
            }
            function failBranches(e){
                if(ended)return;
                ended=true;
                for(let j=0;j<2;j++)if(!cancelled[j])error(controllers[j],e);
                cancelledTogether.yes();
            }
            function abortBranches(e){
                if(ended)return;
                failBranches(e);
                if(original.status!=="error")return inputCancel(r,e);
            }
            // An idle byte stream can error before either branch pulls.
            then(owned(original.lock.closed.promise),undefined,failBranches);
            const source=i=>({__proto__:null,type:byte?"bytes":undefined,
                start(c){controllers[i]=c},
                pull(){return startPull(i)},
                cancel(e){
                    cancelled[i]=true;reasons[i]=e;
                    // The first branch waits for its sibling or for EOF.
                    // Both cancellations share the single source outcome.
                    if(cancelled[1-i]&&!ended){
                        ended=true;
                        then(owned(inputCancel(r,reasons)),cancelledTogether.yes,cancelledTogether.no);
                    }
                    return cancelledTogether.promise;
                }
            });
            return [new ReadableStream(source(0)),new ReadableStream(source(1))];
        }
        values(options={__proto__:null}){
            const prevent=!!options?.preventCancel,r=new ReadableStreamDefaultReader(this);
            // Serialize iterator calls, including a return queued behind a
            // pending read. Keep completion gates private, never chain from
            // the public promise or its page-controlled species.
            let ended=false,tail=null,count=0;
            async function step(close,value){
                if(count>=1024)throw limit();
                const before=tail,gate=deferred();
                tail=gate;count++;
                try{
                    if(before)await owned(before.promise);
                    if(ended)return {done:true,value};
                    if(close){
                        ended=true;
                        const pending=prevent?null:owned(inputCancel(r,value));
                        inputRelease(r);
                        if(pending)await pending;
                        return {done:true,value};
                    }
                    try{
                        const item=await owned(inputRead(r));
                        if(item.done){ended=true;inputRelease(r)}
                        return item;
                    }catch(e){ended=true;inputRelease(r);throw e}
                }finally{
                    count--;if(tail===gate)tail=null;
                    gate.yes();
                }
            }
            return {
                [C.asyncIterator](){return this},
                next(){return step(false,undefined)},
                return(value){return step(true,value)}
            };
        }
        [C.asyncIterator](){return values(this)}
    }

    class WritableStreamDefaultController{
        constructor(t,s){if(t!==token)throw err();remember(this,WritableStreamDefaultController,s)}
        error(e){fail(state(this,WritableStreamDefaultController),e)}
    }
    function chain(s,fn){
        // Keep the sequencing promise distinct from the writer's public
        // promise so changing the latter cannot reorder later writes.
        const job=owned(then(s.tail,async()=>{
            if(s.status==="error")throw s.reason;
            await owned(fn());
        }));
        s.tail=owned(then(job,undefined,e=>fail(s,e)));
        delete job.constructor;
        return job;
    }
    async function abort(s,reason){
        if(s.status==="error"||s.status==="closed")return;
        fail(s,reason);await s.sink.abort?.(reason);
    }
    function close(s){
        if(s.status!=="open")return reject(s.status==="error"?s.reason:err());
        s.status="closing";updateReady(s);
        return chain(s,async()=>{await s.sink.close?.();if(s.status!=="error")done(s)});
    }
    class WritableStreamDefaultWriter{
        constructor(stream){
            const s=state(stream,WritableStream);
            if(!s.sink||s.lock)throw err();
            acquire(this,WritableStreamDefaultWriter,s);
        }
        get desiredSize(){const s=state(this,WritableStreamDefaultWriter);return s.status==="error"?null:s.status==="closed"?0:s.high-s.weight}
        get ready(){return lockPromise(this,WritableStreamDefaultWriter,"ready")}
        get closed(){return lockPromise(this,WritableStreamDefaultWriter,"closed")}
        write(value){
            const s=lookup(this,WritableStreamDefaultWriter);
            if(!s||s.status!=="open")return reject(s?.status==="error"?s.reason:err());
            let item;
            try{item=reserve(s,value,s.lock)}catch(e){
                if(s.status==="open")fail(s,e);
                return reject(e);
            }
            if(!item)return reject(s.status==="error"?s.reason:err());
            updateReady(s);
            return chain(s,async()=>{
                await s.sink.write?.(value,s.controller);
                if(s.status==="error")throw s.reason;
                release(s,item);
                updateReady(s);
            });
        }
        close(){const s=lookup(this,WritableStreamDefaultWriter);return s?close(s):reject(err())}
        abort(reason){const s=lookup(this,WritableStreamDefaultWriter);return s?abort(s,reason):reject(err())}
        releaseLock(){detach(slot(this,WritableStreamDefaultWriter))}
    }
    class WritableStream{
        constructor(sink={__proto__:null},strategy={__proto__:null}){
            sink=algorithms(sink,["abort","close","start","write"]);
            const s=create(this,WritableStream,strategy);s.sink=sink;
            s.controller=new WritableStreamDefaultController(token,s);
            s.tail=owned(then(sink.start?.(s.controller),noop,e=>fail(s,e)));
        }
        get locked(){return !!state(this,WritableStream).lock}
        getWriter(){return new WritableStreamDefaultWriter(this)}
        close(){const s=state(this,WritableStream);return s.lock?reject(err()):close(s)}
        abort(reason){const s=state(this,WritableStream);return s.lock?reject(err()):abort(s,reason)}
    }
    const writerProto=WritableStreamDefaultWriter.prototype;
    const writerWrite=bind(writerProto.write),writerRelease=bind(writerProto.releaseLock);
    const writerClose=bind(writerProto.close),writerAbort=bind(writerProto.abort);
    const inputError=bind(WritableStreamDefaultController.prototype.error);
    const values=bind(ReadableStream.prototype.values);

    function pipe(source,dest,options){
        const input=state(source,ReadableStream),output=state(dest,WritableStream);
        if(options!=null&&typeof options!=="object"&&typeof options!=="function")throw err();
        const preventAbort=!!options?.preventAbort,preventCancel=!!options?.preventCancel;
        const preventClose=!!options?.preventClose,signal=options?.signal;
        if(input.lock||output.lock)throw err();

        const result=deferred();
        let stopped=false,reading=false,lastWrite;
        // Reserve the signal subscription before taking either lock. An
        // already aborted signal can synchronously initiate shutdown.
        const unsubscribe=signal===undefined?null:watch(signal,e=>stop("signal",e));
        const reader=new ReadableStreamDefaultReader(source),writer=new WritableStreamDefaultWriter(dest);
        input.disturbed=true;input.privateResults=true;

        function stop(kind,reason){
            if(stopped)return;
            stopped=true;
            then(owned(shutdown(kind,reason)),result.yes,result.no);
        }
        async function shutdown(kind,reason){
            // A signal can fire while acquiring the locks or inside size().
            // Let that step finish publishing the last accepted write.
            await 0;
            try{
                if(lastWrite&&output.status==="open"){
                    // A failed write is reflected in the destination state.
                    try{await lastWrite}catch{}
                }
                if(kind==="complete"){
                    if(output.status==="error")throw output.reason;
                    if(!preventClose&&output.status==="open")await owned(writerClose(writer));
                    return;
                }
                let aborting,cancelling;
                if(kind!=="destination"&&!preventAbort&&output.status==="open")
                    aborting=owned(writerAbort(writer,reason));
                if(kind!=="source"&&!preventCancel&&(input.status==="open"||input.status==="closing"))
                    cancelling=owned(inputCancel(reader,reason));
                if(aborting&&cancelling){
                    // Observe both actions immediately. The first rejection
                    // wins, even if the other action never settles. Avoid
                    // Promise.all over an array with a page-owned iterator.
                    await owned(new P((yes,no)=>{
                        let remaining=2;
                        const complete=()=>{if(!--remaining)yes()};
                        then(aborting,complete,no);
                        then(cancelling,complete,no);
                    }));
                }else if(aborting||cancelling)await (aborting??cancelling);
                throw reason;
            }finally{
                inputRelease(reader);writerRelease(writer);
                unsubscribe?.();
            }
        }
        const sourceError=e=>stop("source",e),destError=e=>stop("destination",e);
        function send(item){
            reading=false;
            if(stopped)return;
            if(item.done){stop("complete");return}
            lastWrite=owned(writerWrite(writer,item.value));
            then(lastWrite,noop,destError);
            pump();
        }
        function pump(){
            if(stopped)return;
            if(input.status==="error"){sourceError(input.reason);return}
            if(output.status==="error"){destError(output.reason);return}
            if(input.status==="closed"){stop("complete");return}
            if(output.status!=="open"){destError(err());return}
            if(backpressured(output)){
                then(owned(output.lock.ready.promise),pump,destError);
                return;
            }
            reading=true;
            then(owned(inputRead(reader)),send,sourceError);
        }

        // Both locks are private. Observe each closed promise just once, so
        // an idle read notices a sink failure and a stalled writer notices EOF.
        // On the last queued chunk closed can settle before the read does.
        then(owned(input.lock.closed.promise),()=>{if(!reading)stop("complete")},sourceError);
        then(owned(output.lock.closed.promise),()=>destError(err()),destError);
        pump();
        return result.promise;
    }
    class TransformStreamDefaultController{
        constructor(t,s){if(t!==token)throw err();remember(this,TransformStreamDefaultController,s)}
        enqueue(value){enqueueDefault(state(this,TransformStreamDefaultController).out,value)}
        get desiredSize(){return desired(state(this,TransformStreamDefaultController).out)}
        error(e){const s=state(this,TransformStreamDefaultController);failDefault(s.out,e);inputError(s.input,e);s.gate?.yes()}
        terminate(){const s=state(this,TransformStreamDefaultController);finishDefault(s.out);inputError(s.input,err());s.gate?.yes()}
    }
    class TransformStream{
        constructor(transformer={__proto__:null},writeStrategy={__proto__:null},readStrategy={__proto__:null}){
            transformer=algorithms(transformer,["cancel","flush","start","transform"]);
            const s={__proto__:null,readable:null,writable:null},control=new TransformStreamDefaultController(token,s);
            function resume(){s.gate?.yes();s.gate=null}
            function pause(){if(desired(s.out)<=0&&!state(s.out,ReadableStreamDefaultController).reads.length&&!s.gate)s.gate=deferred()}
            const readable=new ReadableStream({__proto__:null,
                start(c){s.out=c;pause()},
                pull(){resume()},
                cancel(reason){inputError(s.input,reason);resume();return transformer.cancel?.(reason)}
            },{__proto__:null,highWaterMark:readStrategy.highWaterMark??0,size:readStrategy.size});
            const writable=new WritableStream({__proto__:null,
                start:internal(async c=>{
                    s.input=c;
                    try{await transformer.start?.(control)}
                    catch(e){failDefault(s.out,e);throw e}
                }),
                write:internal(async value=>{
                    if(s.gate)await owned(s.gate.promise);
                    if(state(s.input,WritableStreamDefaultController).status==="error")throw state(s.input,WritableStreamDefaultController).reason;
                    try{
                        if(transformer.transform)await transformer.transform(value,control);
                        else enqueueOutput(control,value);
                        pause();
                    }catch(e){failDefault(s.out,e);throw e}
                }),
                close:internal(async()=>{
                    try{await transformer.flush?.(control);finishDefault(s.out)}catch(e){failDefault(s.out,e);throw e}
                }),
                abort(reason){failDefault(s.out,reason);resume();return transformer.cancel?.(reason)}
            },writeStrategy);
            s.readable=readable;s.writable=writable;
            remember(this,TransformStream,s);
        }
        get readable(){return state(this,TransformStream).readable}
        get writable(){return state(this,TransformStream).writable}
    }
    // Never pass a private transformer to a page-replaced superclass.
    const Encoder=C.TextEncoder,Decoder=C.TextDecoder,string=C.String;
    const encode=C.encode,decode=C.decode;
    const code=C.charCodeAt,cut=C.stringSlice;
    const encoding=C.decoderEncoding;
    const fatal=C.decoderFatal,bom=C.decoderIgnoreBOM;
    const enqueueOutput=bind(TransformStreamDefaultController.prototype.enqueue);
    class TextEncoderStream {
        constructor(){
            const encoder=new Encoder();let lead="";
            const stream=new TransformStream({__proto__:null,transform(value,c){
                if(typeof value==="symbol")throw err();
                let s=lead+string(value);lead="";
                const last=code(s,s.length-1);
                if(last>=0xd800&&last<=0xdbff){lead=cut(s,-1);s=cut(s,0,-1)}
                if(s)enqueueOutput(c,encode(encoder,s));
            },flush(c){if(lead)enqueueOutput(c,encode(encoder,lead))}});
            remember(this,TextEncoderStream,stream);
        }
        get encoding(){state(this,TextEncoderStream);return "utf-8"}
        get readable(){return state(state(this,TextEncoderStream),TransformStream).readable}
        get writable(){return state(state(this,TextEncoderStream),TransformStream).writable}
    }
    class TextDecoderStream {
        constructor(label=undefined,options=undefined){
            const d=new Decoder(label,options);
            const stream=new TransformStream({__proto__:null,
                transform(value,c){
                    // decode() permits an omitted input for flushing. Every
                    // transform chunk must instead be a BufferSource.
                    if(value===undefined)throw err();
                    const s=decode(d,value,{__proto__:null,stream:true});
                    if(s)enqueueOutput(c,s);
                },
                flush(c){const s=decode(d);if(s)enqueueOutput(c,s)}
            });
            remember(this,TextDecoderStream,{__proto__:null,stream,decoder:d});
        }
        get encoding(){return encoding(state(this,TextDecoderStream).decoder)}
        get fatal(){return fatal(state(this,TextDecoderStream).decoder)}
        get ignoreBOM(){return bom(state(this,TextDecoderStream).decoder)}
        get readable(){return state(state(this,TextDecoderStream).stream,TransformStream).readable}
        get writable(){return state(state(this,TextDecoderStream).stream,TransformStream).writable}
    }
    function exposeAttributes(proto,names){
        for(let i=0;i<names.length;++i){
            define(proto,names[i],{__proto__:null,enumerable:true});
        }
    }
    exposeAttributes(TextEncoderStream.prototype,["encoding","readable","writable"]);
    exposeAttributes(TextDecoderStream.prototype,["encoding","fatal","ignoreBOM","readable","writable"]);
    function strategy(target,kind,init){
        const value=init?.highWaterMark;
        if(value===undefined)throw new Type("Missing highWaterMark");
        remember(target,kind,+value);
    }
    // The size functions can be passed independently of their receivers.
    const countSize={size(){return 1}}.size;
    const byteSize={size(value){return value.byteLength}}.size;
    class CountQueuingStrategy{
        constructor(init){strategy(this,CountQueuingStrategy,init)}
        get highWaterMark(){return slot(this,CountQueuingStrategy).data}
        get size(){slot(this,CountQueuingStrategy);return countSize}
    }
    class ByteLengthQueuingStrategy{
        constructor(init){strategy(this,ByteLengthQueuingStrategy,init)}
        get highWaterMark(){return slot(this,ByteLengthQueuingStrategy).data}
        get size(){slot(this,ByteLengthQueuingStrategy);return byteSize}
    }
    function blobStream(file,text){
        const size=C.blobSize(file),decoder=text?new Decoder():null;
        let at=0;
        // Copy only the requested range. A decoder belongs to one stream so a
        // split UTF-8 sequence can finish in the next pull, including at EOF.
        return new ReadableStream({__proto__:null,type:text?undefined:"bytes",pull:internal(async c=>{
            if(at<size){
                const end=min(size,at+(text?65536:1048576));
                const bytes=blob(file,"range",at,end);
                at=end;
                if(text){
                    const chunk=decode(decoder,bytes,{__proto__:null,stream:at<size});
                    if(chunk)enqueueDefault(c,chunk);
                }else enqueueByte(c,bytes);
            }
            if(at===size){
                file=null;
                if(text)finishDefault(c);else finishByte(c);
            }
        }),cancel(){file=null}},{__proto__:null,highWaterMark:0});
    }
    share(C.BlobPrototype,"stream",{__proto__:null,writable:true,configurable:true,
        value:{stream(){return blobStream(this,false)}}.stream});
    share(C.BlobPrototype,"textStream",{__proto__:null,writable:true,configurable:true,
        value:{textStream(){return blobStream(this,true)}}.textStream});
    const classes=[ReadableStream,ReadableStreamDefaultReader,ReadableStreamDefaultController,
        ReadableStreamBYOBReader,ReadableStreamBYOBRequest,ReadableByteStreamController,
        WritableStream,WritableStreamDefaultWriter,WritableStreamDefaultController,
        TransformStream,TransformStreamDefaultController,TextEncoderStream,TextDecoderStream,
        CountQueuingStrategy,ByteLengthQueuingStrategy];
    const names=["ReadableStream","ReadableStreamDefaultReader","ReadableStreamDefaultController",
        "ReadableStreamBYOBReader","ReadableStreamBYOBRequest","ReadableByteStreamController",
        "WritableStream","WritableStreamDefaultWriter","WritableStreamDefaultController",
        "TransformStream","TransformStreamDefaultController","TextEncoderStream","TextDecoderStream",
        "CountQueuingStrategy","ByteLengthQueuingStrategy"];
    for(let i=0;i<classes.length;i++)
        share(C.global,names[i],{__proto__:null,value:classes[i],writable:true,configurable:true});
    const lockedGet=C.getOwnPropertyDescriptor(ReadableStream.prototype,"locked").get;
    const tee=ReadableStream.prototype.tee,reader=ReadableStream.prototype.getReader,read=ReadableStreamDefaultReader.prototype.read,
          stopUpload=ReadableStreamDefaultReader.prototype.cancel,releaseUpload=ReadableStreamDefaultReader.prototype.releaseLock;
    return {__proto__:null,ReadableStream,TransformStream,sides:s=>state(s,TransformStream),locked:s=>C.reflectApply(lockedGet,s,[]),
        readable:s=>!!lookup(s,ReadableStream),disturbed:s=>!!state(s,ReadableStream).disturbed,
        tee:(s,copy)=>C.reflectApply(tee,s,[token,copy]),reader(s){
            const r=C.reflectApply(reader,s,[]);
            state(s,ReadableStream).privateResults=true;
            return r;
        },
        read:r=>C.reflectApply(read,r,[]),cancel:(r,e)=>C.reflectApply(stopUpload,r,[e]),release:r=>C.reflectApply(releaseUpload,r,[]),
        // Fetch read a buffered body directly. A later reference to
        // its stream must not be usable as a fresh upload.
        finishConsumed(c){
            state(c,ReadableByteStreamController).disturbed=true;
            finishByte(c);
        },
        enqueue:enqueueOutput,enqueueByte,finishByte,watch};
})
