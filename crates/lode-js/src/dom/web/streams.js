// Default and byte streams. Queue storage limits are independent of
// the strategy's advisory desiredSize, including for a zero size() result.
// Installed lazily (lazy.rs), with compression.js: until the function returns, read built-ins
// only from `record` and `C` (captured before any page script), define on shared objects only
// through `share`, use descriptors without prototype and index own elements instead of iterating.
// Returns, for trusted code (fetch, compression.js), the stream classes, `locked` and the
// transform controller's `enqueue`.
(function(record,share,C,move){
    "use strict";
    const P=C.Promise, Type=C.TypeError, Err=C.DOMException, Bytes=C.Uint8Array, bind=C.uncurry;
    const get=C.weakMapGet,set=C.weakMapSet,slots=new C.WeakMap();
    const define=C.defineProperty, resolve=C.resolve, reject=C.reject;
    const view=C.isView,AB=C.ArrayBuffer, finite=C.isFinite, max=C.max;
    const backing=record.typedBuffer, dataBacking=record.dataViewBuffer;
    const byteLength=record.byteLength;
    const bare=C.setPrototypeOf,makeObject=C.create,Range=C.RangeError;
    const shift=C.arrayShift,call=C.call,then=C.promiseThen;
    const token={__proto__:null}, noop=()=>{}, err=()=>new Type("Invalid stream state");
    const limit=()=>new Err("Stream queue limit","QuotaExceededError");
    function state(o){const s=get(slots,o);if(!s)throw err();return s}
    function deferred(){
        const d={__proto__:null};
        d.promise=new P((yes,no)=>{d.yes=yes;d.no=no});
        then(d.promise,undefined,noop);
        return d;
    }
    function create(o,strategy,byte=false){
        const high=+(strategy?.highWaterMark??(byte?0:1)),size=strategy?.size;
        if(high<0||high!==high)throw new RangeError("Invalid highWaterMark");
        if(size!==undefined&&(byte||typeof size!=="function"))throw err();
        const s={__proto__:null,byte,readBytes:0,high,size,bytes:0,weight:0,count:0,queue:bare([],null),reads:bare([],null),finished:deferred(),status:"open",lock:null};
        set(slots,o,s);return s;
    }
    function reserve(s,value){
        const size=s.size;
        // A strategy callback must never receive the private queue as its receiver.
        const weight=s.byte?len(value):size?+size(value):1;
        if(!finite(weight)||weight<0)throw new RangeError("Invalid chunk size");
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
        if(s.count>=1024||s.bytes+bytes>2097152)throw limit();
        s.bytes+=bytes;s.weight+=weight;s.count++;
        return {__proto__:null,value,bytes,weight};
    }
    function release(s,item){s.bytes-=item.bytes;s.weight=max(0,s.weight-item.weight);s.count--}
    function done(s){
        s.status="closed";s.finished.yes();
        while(s.reads.length)finishRead(s,true);
    }
    function fail(s,reason){
        if(s.status==="closed"||s.status==="error")return;
        s.status="error";s.reason=reason;
        s.finished.no(reason);s.ready?.no(reason);
        s.queue=bare([],null);s.bytes=s.weight=s.count=0;
        while(s.reads.length){const d=shift(s.reads);if(d.handle)d.handle.pending=null;d.no(reason)}s.readBytes=0;
    }
    function demand(s){
        if(!s.started||s.status!=="open"||(!s.reads.length&&s.high<=s.weight)||!s.source.pull)return;
        if(s.pulling){s.again=true;return}
        s.pulling=true;
        let result;
        try{result=s.source.pull(s.controller)}catch(e){fail(s,e);return}
        then(resolve(result),()=>{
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
            if(s.reads.length)shift(s.reads).yes({value,done:false});
            else{
                try{const item=reserve(s,value);s.queue[s.queue.length]=item}catch(e){fail(s,e);throw e}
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
        s.queue=bare([],null);s.count=s.bytes=s.weight=0;done(s);
        await s.source.cancel?.(reason);
    }
    class ReadableStreamDefaultReader{
        constructor(stream){
            const s=state(stream);
            if(!s.source||s.lock||s.stream!==stream)throw err();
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
                const item=shift(s.queue);release(s,item);
                if(!s.queue.length&&s.status==="closing")done(s);else demand(s);
                return resolve({value:item.value,done:false});
            }
            if(s.reads.length>=1024)return reject(limit());
            if(s.auto){
                if(s.readBytes+s.auto>cap)return reject(limit());
                return pullInto(s,describe(new Bytes(s.auto)),1,true);
            }
            const request=deferred();s.reads[s.reads.length]=request;demand(s);
            return request.promise;
        }
        releaseLock(){unlock(this)}
        cancel(reason){const s=get(slots,this);return s?cancel(s,reason):reject(err())}
    }
    // Byte streams own transferred buffers until the corresponding read resolves.
    // Charge complete backing stores, including views into a much larger buffer.
    const cap=2097152, min=C.min, integer=C.isSafeInteger;
    const typeOf=C.typedTag;
    const offsetOf=record.typedOffset,len=record.typedLength;
    const viewOffset=record.dataViewOffset,viewLen=record.dataViewLength;
    const writeBytes=record.typedSet,DV=C.DataView;
    const kinds=C.typedKinds;
    function describe(v){
        if(!view(v))throw err();
        const ctor=kinds[typeOf(v)]??DV;
        const buffer=ctor===DV?dataBacking(v):backing(v);
        const offset=ctor===DV?viewOffset(v):offsetOf(v);
        const capacity=ctor===DV?viewLen(v):len(v),total=byteLength(buffer);
        if(!capacity||!total)throw err();
        if(total>cap)throw limit();
        return {__proto__:null,ctor,buffer,offset,capacity,total,unit:ctor===DV?1:ctor.BYTES_PER_ELEMENT};
    }
    function finishRead(s,closed){
        const d=shift(s.reads);
        if(!d.buffer){d.yes({done:closed,value:undefined});return}
        s.readBytes-=d.total;
        if(d.handle){d.handle.closed=closed;d.handle.pending=null}
        if(d.filled%d.unit){const e=err();d.no(e);fail(s,e);return}
        try{
            const b=move(d.buffer);
            const value=closed&&d.auto&&!d.filled?undefined:new d.ctor(b,d.offset,d.filled/d.unit);
            d.yes({done:closed&&d.filled===0,value});
        }catch(e){d.no(e);fail(s,e)}
    }
    function fill(s){
        while(s.queue.length&&s.reads.length){
            const item=s.queue[0],d=s.reads[0],v=item.value;
            if(!d.buffer){
                shift(s.queue);release(s,item);shift(s.reads).yes({value:v,done:false});continue;
            }
            if(d.handle){
                d.handle.pending=null;d.handle=null;
                d.buffer=move(d.buffer);
            }
            const n=len(v);
            let take=min(n,d.capacity-d.filled);
            if(take+d.filled>=d.minimum)take-=(take+d.filled)%d.unit;
            const source=new Bytes(backing(v),offsetOf(v),take);
            writeBytes(new Bytes(d.buffer,d.offset+d.filled,take),source);
            d.filled+=take;
            if(take===n){shift(s.queue);release(s,item)}
            else{
                item.value=new Bytes(backing(v),offsetOf(v)+take,n-take);
                item.weight-=take;s.weight-=take;
            }
            if(d.filled>=d.minimum)finishRead(s,false);
        }
        if(!s.queue.length&&s.status==="closing")done(s);
        else demand(s);
    }
    function pullInto(s,description,minimum,auto=false){
        if(s.reads.length>=1024||s.readBytes+description.total>cap)return reject(limit());
        if(s.status==="error")return reject(s.reason);
        const d=deferred();
        d.buffer=move(description.buffer);d.auto=auto;
        d.offset=description.offset;d.total=description.total;d.unit=description.unit;
        d.capacity=description.capacity;d.ctor=description.ctor;d.minimum=minimum;d.filled=0;
        s.disturbed=true;s.readBytes+=d.total;s.reads[s.reads.length]=d;
        if(s.status==="closed")finishRead(s,true);else fill(s);
        return d.promise;
    }
    function respond(h,n,replacement){
        if(!h.pending){if(h.closed&&n===0){h.closed=false;return}throw err()}
        const d=h.pending,s=h.stream;
        if(s.reads[0]!==d||!integer(n)||n<=0||n>d.capacity-d.filled)throw new Range("Invalid byte count");
        if(replacement&&(replacement.offset!==d.offset+d.filled||replacement.total!==d.total))throw new Range("Wrong view");
        d.buffer=move(replacement?replacement.buffer:d.buffer);
        d.filled+=n;h.pending=null;d.handle=null;
        if(d.filled>=d.minimum){
            const rest=d.filled%d.unit;
            if(rest){
                const tail=new Bytes(rest);
                writeBytes(tail,new Bytes(d.buffer,d.offset+d.filled-rest,rest));
                d.filled-=rest;
                s.queue[s.queue.length]=reserve(s,tail);
            }
            finishRead(s,false);
        }
        fill(s);
    }
    class ReadableStreamBYOBRequest {
        constructor(){throw err()}
        get view(){const h=state(this);return h.pending?h.view:null}
        respond(n){respond(state(this),+n)}
        respondWithNewView(v){const next=describe(v);respond(state(this),next.capacity,next)}
    }
    class ReadableByteStreamController {
        constructor(t,s){if(t!==token)throw err();set(slots,this,s)}
        get byobRequest(){
            const s=state(this),d=s.reads[0];
            if(!d?.buffer)return null;
            if(!d.handle){
                const object=makeObject(ReadableStreamBYOBRequest.prototype);
                const bytes=new Bytes(d.buffer,d.offset+d.filled,d.capacity-d.filled);
                d.handle={__proto__:null,object,pending:d,stream:s,view:bytes};
                set(slots,object,d.handle);
            }
            return d.handle.object;
        }
        get desiredSize(){const s=state(this);return s.status==="error"?null:s.status==="closed"?0:s.high-s.weight}
        enqueue(value){
            const s=state(this);if(s.status!=="open")throw err();
            const v=describe(value);
            try{
                const b=new Bytes(move(v.buffer),v.offset,v.capacity);
                s.queue[s.queue.length]=reserve(s,b);
                fill(s);
            }catch(e){fail(s,e);throw e}
        }
        close(){
            const s=state(this);if(s.status!=="open")throw err();
            if(s.queue.length){s.status="closing";return}
            const d=s.reads[0];
            if(d?.buffer&&d.filled%d.unit){const e=err();fail(s,e);throw e}
            done(s);
        }
        error(e){fail(state(this),e)}
    }
    class ReadableStreamBYOBReader {
        constructor(stream){
            const s=state(stream);if(!s.byte||s.lock||s.stream!==stream)throw err();
            s.lock=this;set(slots,this,s);
        }
        get closed(){return state(this).finished.promise}
        async read(v,options={}){
            const s=state(this),n=+(options?.min??1);
            const d=describe(v);
            if(!integer(n)||n<=0||n*d.unit>d.capacity)throw new Range("Invalid minimum");
            return pullInto(s,d,n*d.unit);
        }
        releaseLock(){unlock(this)}
        cancel(reason){const s=get(slots,this);return s?cancel(s,reason):reject(err())}
    }
    function unlock(reader){
        const s=get(slots,reader);if(!s)return;
        while(s.reads.length){
            const d=shift(s.reads);if(d.handle)d.handle.pending=null;
            d.no(err());
        }
        s.readBytes=0;s.lock=null;set(slots,reader,null);
    }
    class ReadableStream{
        static from(iterable){
            const asyncFn=iterable?.[C.asyncIterator],fn=asyncFn??iterable?.[C.iterator];
            if(typeof fn!=="function")throw err();
            const it=call(fn,iterable),next=it?.next;
            if(typeof next!=="function")throw err();
            let stopped=false;
            return new ReadableStream({__proto__:null,
                async pull(c){
                    const item=await call(next,it);
                    if(stopped)return;
                    if(!item||typeof item!=="object")throw err();
                    if(item.done){stopped=true;c.close()}
                    else{
                        const chunk=asyncFn?item.value:await item.value;
                        if(!stopped)c.enqueue(chunk);
                    }
                },
                async cancel(reason){
                    if(stopped)return;stopped=true;
                    const close=it.return;
                    if(close!=null){
                        const result=await call(close,it,reason);
                        if(!result||typeof result!=="object")throw err();
                    }
                }
            },{__proto__:null,highWaterMark:0});
        }
        constructor(source={__proto__:null},strategy={__proto__:null}){
            const kind=source.type;
            if(kind!==undefined&&kind!=="bytes")throw new Range("Invalid stream type");
            const byte=kind==="bytes";
            const s=create(this,strategy,byte);s.source=source;s.stream=this;
            if(byte){
                const auto=source.autoAllocateChunkSize;
                if(auto!==undefined){
                    const n=+auto;
                    if(!integer(n)||n<=0)throw new Range("Invalid automatic allocation");
                    if(n>cap)throw limit();
                    s.auto=n;
                }
            }
            s.controller=byte?new ReadableByteStreamController(token,s):new ReadableStreamDefaultController(token,s);
            then(resolve(source.start?.(s.controller)),()=>{s.started=true;demand(s)},e=>fail(s,e));
        }
        get locked(){return !!state(this).lock}
        getReader(options={__proto__:null}){
            const mode=options?.mode;
            if(mode==="byob")return new ReadableStreamBYOBReader(this);
            if(mode!==undefined)throw err();
            return new ReadableStreamDefaultReader(this);
        }
        cancel(reason){return this.locked?reject(err()):cancel(state(this),reason)}
        async pipeTo(dest,options={__proto__:null}){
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
                    interrupt=no;then(p,yes,no);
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
                let aborting,cancelling;
                if((reading||aborted)&&!preventAbort)aborting=w.abort(e);
                if((!reading||aborted)&&!preventCancel)cancelling=r.cancel(e);
                try{await aborting}finally{await cancelling}
                throw e;
            }finally{
                r.releaseLock();w.releaseLock();
                signal?.removeEventListener("abort",stop);
            }
        }
        pipeThrough(pair,options={__proto__:null}){
            if(this.locked||pair.writable.locked)throw err();
            then(this.pipeTo(pair.writable,options),undefined,noop);
            return pair.readable;
        }
        tee(){
            const original=state(this),byte=original.byte;
            const r=new ReadableStreamDefaultReader(this),controllers=bare([],null),cancelled=bare([false,false],null),reasons=[undefined,undefined];
            // A tee with a BYOB consumer needs to pass read demand to
            // pull-only byte sources. Use fresh storage so neither branch
            // can hold the other branch's buffer across cancellation.
            function read(i){
                const d=state(controllers[i]).reads[0];
                if(byte&&d?.buffer&&!original.queue.length)
                    return pullInto(original,describe(new Bytes(d.capacity-d.filled)),1);
                return r.read();
            }
            let pending,ended=false;
            const source=i=>({__proto__:null,type:byte?"bytes":undefined,
                start(c){controllers[i]=c},
                pull(){
                    if(ended)return;
                    if(!pending)pending=then(then(read(i),item=>{
                        pending=null;ended=item.done;
                        let second;
                        if(byte&&!ended&&!cancelled[0]&&!cancelled[1]){
                            second=new Bytes(len(item.value));writeBytes(second,item.value);
                        }
                        for(let j=0;j<2;j++)if(!cancelled[j]){
                            if(ended)controllers[j].close();
                            else controllers[j].enqueue(j&&second?second:item.value);
                        }
                    }),undefined,e=>{
                        ended=true;
                        for(let j=0;j<2;j++)if(!cancelled[j])controllers[j].error(e);
                        return r.cancel(e);
                    });
                    return pending;
                },
                cancel(e){cancelled[i]=true;reasons[i]=e;if(cancelled[1-i]){ended=true;return r.cancel(reasons)}}
            });
            return [new ReadableStream(source(0)),new ReadableStream(source(1))];
        }
        values(options={__proto__:null}){
            const prevent=!!options?.preventCancel,r=this.getReader();let ended=false;
            return {
                [Symbol.asyncIterator](){return this},
                async next(){
                    if(ended)return {done:true};
                    try{const item=await r.read();if(item.done){ended=true;r.releaseLock()}return item}
                    catch(e){ended=true;r.releaseLock();throw e}
                },
                async return(value){
                    if(!ended){ended=true;try{if(!prevent)await r.cancel(value)}finally{r.releaseLock()}}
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
        s.tail=then(s.tail,async()=>{
            if(s.status==="error")throw s.reason;
            await fn();
        });
        then(s.tail,undefined,e=>fail(s,e));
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
        constructor(sink={__proto__:null},strategy={__proto__:null}){
            const s=create(this,strategy);s.sink=sink;
            s.controller=new WritableStreamDefaultController(token,s);
            s.tail=resolve(sink.start?.(s.controller));
            then(s.tail,undefined,e=>fail(s,e));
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
        constructor(transformer={__proto__:null},writeStrategy={__proto__:null},readStrategy={__proto__:null}){
            const s={__proto__:null},control=new TransformStreamDefaultController(token,s);
            function resume(){s.gate?.yes();s.gate=null}
            function pause(){if(s.out.desiredSize<=0&&!state(s.out).reads.length&&!s.gate)s.gate=deferred()}
            const readable=new ReadableStream({__proto__:null,
                start(c){s.out=c;pause()},
                pull(){resume()},
                cancel(reason){s.input.error(reason);resume();return transformer.cancel?.(reason)}
            },{__proto__:null,highWaterMark:readStrategy.highWaterMark??0,size:readStrategy.size});
            const writable=new WritableStream({__proto__:null,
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
    // Never pass a private transformer to a page-replaced superclass.
    const build=C.construct,Encoder=C.TextEncoder,Decoder=C.TextDecoder,string=C.String;
    const encode=C.encode,decode=C.decode;
    const code=C.charCodeAt,cut=C.stringSlice;
    const encoding=C.decoderEncoding;
    const fatal=C.decoderFatal,bom=C.decoderIgnoreBOM;
    const enqueueOutput=bind(TransformStreamDefaultController.prototype.enqueue);
    class TextEncoderStream {
        constructor(){
            const encoder=new Encoder();let lead="";
            return build(TransformStream,[{__proto__:null,transform(value,c){
                let s=lead+string(value);lead="";
                const last=code(s,s.length-1);
                if(last>=0xd800&&last<=0xdbff){lead=cut(s,-1);s=cut(s,0,-1)}
                if(s)enqueueOutput(c,encode(encoder,s));
            },flush(c){if(lead)enqueueOutput(c,encode(encoder,lead))}}],new.target);
        }
        get encoding(){return "utf-8"}
    }
    class TextDecoderStream {
        constructor(label,options){
            const d=new Decoder(label,options);
            const stream=build(TransformStream,[{__proto__:null,
                transform(value,c){
                    const s=decode(d,value,{__proto__:null,stream:true});
                    if(s)enqueueOutput(c,s);
                },
                flush(c){const s=decode(d);if(s)enqueueOutput(c,s)}
            }],new.target);
            define(stream,"encoding",{__proto__:null,value:encoding(d)});
            define(stream,"fatal",{__proto__:null,value:fatal(d)});
            define(stream,"ignoreBOM",{__proto__:null,value:bom(d)});
            return stream;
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
        return new ReadableStream({__proto__:null,type:"bytes",async pull(c){const b=await bytes(file);if(b.length)c.enqueue(b);c.close()}},{__proto__:null,highWaterMark:0});
    }});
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
    return {__proto__:null,ReadableStream,TransformStream,locked:s=>C.reflectApply(lockedGet,s,[]),
        readable:s=>s!=null&&get(slots,s)?.stream===s,disturbed:s=>!!state(s).disturbed,
        tee:s=>C.reflectApply(tee,s,[]),reader:s=>C.reflectApply(reader,s,[]),
        read:r=>C.reflectApply(read,r,[]),cancel:(r,e)=>C.reflectApply(stopUpload,r,[e]),release:r=>C.reflectApply(releaseUpload,r,[]),
        enqueue:enqueueOutput};
})
