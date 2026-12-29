// Trusted bootstrap. Keep the network constructors private and route every
// request and every request-header edit through the host's normalizer.
(function (P, expose, C, beacon, blobBytes, encodeParts, uploadBytes, formControls, decodeForm, mediaType) {
    "use strict";
    const RawRequest=C.RawRequest, start=C.start, streams=C.streams;
    const get=P.weakMapGet, set=P.weakMapSet, WeakMap=P.WeakMap;
    const str=P.String, lower=P.lower, sort=P.sort;
    // Internal lists (header and form entries) have no prototype and are only read and written
    // by index here, so that no page method, species constructor or index accessor sees them.
    const bare = P.setPrototypeOf, tuple = (a, b) => {
        const out = bare([], null);
        out[0] = a;
        out[1] = b;
        return out;
    };
    const copy = a => {
        const out = bare([], null);
        for (let i = 0; i < a.length; ++i) out[i] = a[i];
        return out;
    };
    const add = (a, v) => { a[a.length] = v; };
    const removeAt = (a, i) => { for (let j = i; j < a.length - 1; ++j) a[j] = a[j + 1]; a.length--; };
    const keys=P.keys, create=P.create, define=P.defineProperty;
    const apply=P.reflectApply, iterator=P.iterator, tag=P.toStringTag;
    const Type=P.TypeError, Range=P.RangeError;
    const stringify=P.stringify, parse=P.parse, exec=P.regexpExec;
    const token = (re, value) => exec(re, value) !== null;
    const encode=C.encode, Decoder=C.Decoder, decode=C.decode, Bytes=P.Uint8Array;
    const Params=C.Params, params=C.params;
    // The streams are installed lazily: `streams` (web.rs) installs them on first use and returns
    // the binding's own classes, whatever the page did to the globals.
    let streamParts=null;
    const streamApi=()=>streamParts??=streams();
    const locked=s=>streamApi().locked(s);
    // Await uses the promise's constructor. Only fresh, private promises
    // created here or returned by the original native methods pass through owned.
    const PromiseCtor=C.Promise;
    function owned(p){
        define(p,"constructor",{__proto__:null,value:PromiseCtor,configurable:true});
        return p;
    }
    const blobType=C.blobType, checkAbort=C.checkAbort;
    const headerData = new WeakMap(), formData = new WeakMap(), requests = new WeakMap(), responses = new WeakMap();
    const required = (store, obj) => {
        const s = get(store, obj);
        if (!s) throw new Type("Illegal invocation");
        return s;
    };
    // Most bytes of a request body and of a form data set (`MAX_BODY_BYTES` in fetch.rs).
    const MAX_BODY=16777216;
    function bounded(text, n) {
        if (text.length > n || byteCount(encode(text)) > n) throw new Type("Fetch size limit");
        return text;
    }
    function domString(value){
        if(typeof value==="symbol")throw new Type("Cannot convert symbol to string");
        return str(value);
    }
    const scalar=value=>P.wellFormed(domString(value));
    function byteString(value) {
        const text=domString(value);
        if(text.length>65536 || token(/[^\x00-\xff]/,text))throw new Type("Expected a byte string");
        return text;
    }
    function invalidHeader(xhr) {
        if(xhr)throw new P.DOMException("Invalid header","SyntaxError");
        throw new Type("Invalid header");
    }
    function headerName(k,xhr) {
        if (!token(/^[!#$%&'*+.^_\x60|~0-9A-Za-z-]+$/, k)) invalidHeader(xhr);
        return lower(k);
    }
    const whitespace=c=>c===" " || c==="\t" || c==="\r" || c==="\n";
    function headerValue(value,xhr) {
        // HTTP whitespace is narrower than ECMAScript whitespace. The
        // transport separately enforces its own stricter request policy.
        let start=0,end=value.length;
        while(start<end && whitespace(value[start]))++start;
        while(end>start && whitespace(value[end-1]))--end;
        const v=P.stringSlice(value,start,end);
        if(token(/[\x00\r\n]/,v))invalidHeader(xhr);
        return v;
    }

    // One entry per name except Set-Cookie. The transport never exposes cookies.
    function edit(h, name, value, mode, xhr=false) {
        const data = required(headerData, h);
        name=byteString(name);
        value=mode==="delete"?"":byteString(value);
        const k = headerName(name,xhr), v = headerValue(value,xhr);
        if (data.guard === "immutable") throw new Type("Immutable headers");
        if (data.guard === "response" && (k === "set-cookie" || k === "set-cookie2")) return;
        let list = copy(data.list);
        let appended = false;
        for (let i = list.length - 1; i >= 0; --i) {
            if (list[i][0] !== k) continue;
            if (mode === "append") {
                if (k !== "set-cookie") {
                    list[i] = tuple(k, list[i][1] + ", " + v);
                    appended = true;
                }
                break;
            }
            removeAt(list,i);
        }
        if (mode !== "delete" && !appended) add(list,tuple(k,v));
        let total = 0;
        for (let i = 0; i < list.length; ++i) total += list[i][0].length + list[i][1].length;
        if (list.length > 128 || total > 65536) throw new Type("Header limit");
        if (data.guard === "request") {
            const raw=new RawRequest(data.raw,{__proto__:null,headers:list},xhr?"xhr":"local");
            list=copy(C.headerEntries(raw.headers));
        }
        data.list = sort(list, byName);
    }
    const byName = (a,b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0;
    function fill(h, init) {
        if (init === undefined) return;
        if (init === null || (typeof init !== "object" && typeof init !== "function"))
            throw new Type("Invalid headers");
        const pairs=bare([],null);
        const method = init[iterator];
        if (method != null) {
            if (typeof method !== "function") throw new Type("Invalid headers iterator");
            const source = {__proto__:null, [iterator]() { return apply(method,init,[]) }};
            for (const pair of source) {
                if (pairs.length===128) throw new Type("Too many headers");
                if (!pair || (typeof pair !== "object" && typeof pair !== "function")) throw new Type("Expected a header pair");
                const fields = bare([], null);
                for (const field of pair) {
                    if (fields.length === 2) throw new Type("Expected two fields");
                    add(fields,byteString(field));
                }
                if (fields.length !== 2) throw new Type("Expected two fields");
                add(pairs,fields);
            }
        } else {
            // Web IDL reads each descriptor immediately before that value.
            // An earlier getter can change whether a later key is enumerable.
            const names=P.reflectOwnKeys(init);
            for(let i=0;i<names.length;++i){
                const key=names[i];
                if(!P.getOwnPropertyDescriptor(init,key)?.enumerable)continue;
                if(pairs.length===128)throw new Type("Too many headers");
                add(pairs,tuple(byteString(key),byteString(init[key])));
            }
        }
        for(let i=0;i<pairs.length;++i)edit(h,pairs[i][0],pairs[i][1],"append");
    }
    function find(h, name) {
        const data = required(headerData,h);
        return joined(data.list, headerName(byteString(name)));
    }
    function joined(list, k) {
        let value = null;
        for (let i = 0; i < list.length; ++i) {
            const pair = list[i];
            if (pair[0] === k) value = value === null ? pair[1] : value + ", " + pair[1];
        }
        return value;
    }
    function iterable(proto, store, name) {
        // Web IDL pair iterators read the current list on every next(),
        // including after an earlier call reached the end of the list.
        const positions=new WeakMap(), cursor=create(C.iteratorPrototype);
        const next={
            next() {
                const state=required(positions,this), list=state.data.list;
                if(state.index>=list.length)return {value:undefined,done:true};
                const pair=list[state.index++];
                return {value:state.which===2?[pair[0],pair[1]]:pair[state.which],done:false};
            }
        }.next;
        define(cursor,"next",{__proto__:null,value:next,configurable:true,writable:true,enumerable:true});
        define(cursor,tag,{__proto__:null,value:name+" Iterator",configurable:true});
        function iterate(data,which) {
            const result=create(cursor);
            set(positions,result,{__proto__:null,data,which,index:0});
            return result;
        }
        const methods = {
            entries() { return iterate(required(store,this),2); },
            keys() { return iterate(required(store,this),0); },
            values() { return iterate(required(store,this),1); },
            forEach(callback, receiver) {
                if (typeof callback !== "function") throw new Type("Expected a callback");
                const data = required(store,this);
                for (let i = 0; i < data.list.length; ++i) {
                    const pair = data.list[i];
                    apply(callback,receiver,[pair[1],pair[0],this]);
                }
            }
        };
        const names=keys(methods);
        for(let i=0;i<names.length;i++){
            const key=names[i];
            define(proto,key,{__proto__:null,value:methods[key],configurable:true,writable:true,enumerable:true});
        }
        define(proto,iterator,{__proto__:null,value:methods.entries,configurable:true,writable:true});
        define(proto,tag,{__proto__:null,value:name,configurable:true});
    }
    class Headers {
        constructor(init = undefined) {
            set(headerData,this,{__proto__:null,guard:"none",list:bare([],null)});
            fill(this,init);
        }
        append(name,value) {
            if (arguments.length < 2) throw new Type("Expected header name and value");
            edit(this,name,value,"append");
        }
        set(name,value) {
            if (arguments.length < 2) throw new Type("Expected header name and value");
            edit(this,name,value,"set");
        }
        delete(name) {
            if (!arguments.length) throw new Type("Missing header name");
            edit(this,name,null,"delete");
        }
        has(name) {
            if (!arguments.length) throw new Type("Missing header name");
            return find(this,name)!==null;
        }
        get(name) {
            if (!arguments.length) throw new Type("Missing header name");
            return find(this,name);
        }
        getSetCookie() {
            const out = bare([],null), list = required(headerData,this).list;
            for (let i = 0; i < list.length; ++i)
                if (list[i][0] === "set-cookie") add(out,list[i][1]);
            return bare(out,P.arrayPrototype);
        }
    }
    iterable(Headers.prototype,headerData,"Headers");

    const customEntries=C.customEntries, fileName=C.fileName, blobSize=C.blobSize;
    function field(v,filename,mustBeBlob){
        if(blobBytes(v,"isBlob")){
            const name=filename===undefined?undefined:bounded(scalar(filename),MAX_BODY);
            return blobBytes(v,"asFile",undefined,name);
        }
        if(mustBeBlob)throw new Type("Filename requires a Blob");
        return bounded(scalar(v),MAX_BODY);
    }
    function appendPair(list,size,pair){
        const v=pair[1];
        size+=pair[0].length+(typeof v==="string"?v.length:blobSize(v)+fileName(v).length+blobType(v).length);
        if(list.length>=1024||size>MAX_BODY)throw new Type("FormData limit");
        add(list,pair);
        return size;
    }
    function formEdit(form, name, value, mode, filename, mustBeBlob=false) {
        const data = required(formData,form);
        name = bounded(scalar(name),MAX_BODY);
        const pair=mode==="delete"?null:tuple(name,field(value,filename,mustBeBlob));
        // Conversions may have edited the form. Read the current size only
        // after them, and publish edits only after all quota checks pass.
        if(mode==="append"){
            data.size=appendPair(data.list,data.size,pair);
            data.edited=true;
            return;
        }
        const list=bare([],null),previous=data.list;
        let size=0,placed=false;
        function add(p){size=appendPair(list,size,p)}
        for(let i=0;i<previous.length;i++){
            const item=previous[i];
            if(item[0]!==name)add(item);
            else if(pair&&!placed){add(pair);placed=true}
        }
        if(pair&&!placed)add(pair);
        data.list = list;
        data.size = size;
        data.edited = true;
    }
    function lookup(form,key,argc,all){
        const data=required(formData,form);
        if(!argc)throw new Type("Missing form field name");
        const name=scalar(key), list=data.list, out=all?bare([],null):null;
        for(let i=0;i<list.length;i++){
            const item=list[i];
            if(item[0]!==name)continue;
            if(!all)return item[1];
            add(out,item[1]);
        }
        return all?bare(out,P.arrayPrototype):null;
    }
    const dispatchForm=P.dispatchEvent;
    const constructing=new C.WeakSet(), activeForm=C.activeForm, beginForm=C.beginForm, endForm=C.endForm;
    const Exception=P.DOMException;
    function setEventData(event,data){
        bare(event,FormDataEvent.prototype);
        return edited(event,{__proto__:null,formData:data});
    }
    class FormDataEvent extends P.Event {
        constructor(type,init){
            super(type,init);
            const data=init?.formData;
            if(!get(formData,data))throw new Type("Expected formData");
            setEventData(this,data);
        }
    }
    const edited=P.fields(FormDataEvent.prototype,["formData"]);
    function populate(fd,form,submitter){
        const items=formControls(form,submitter), data=get(formData,fd);
        function append(k,v){data.size=appendPair(data.list,data.size,tuple(k,v))}
        for(let i=0;i<items.length;i+=2){
            const name=items[i],value=items[i+1];
            if(name===null){
                const entries=customEntries(value);
                if(entries)for(let j=0;j<entries.length;j++){
                    const pair=entries[j];
                    if(pair[0])append(pair[0],pair[1]);
                }
            }else if(typeof value==="string"){
                append(name,value);
            }else if(value===null){
                append(name,blobBytes(new AB(0),"fromBytes","application/octet-stream","",0));
            }else{
                const files=value.files;
                for(let j=0;j<files.length;j++)append(name,files[j]);
            }
        }
    }
    class FormData {
        constructor(form=undefined,submitter=null){
            const data={__proto__:null,list:bare([],null),size:0,edited:false};
            set(formData,this,data);
            if(form===undefined)return;
            if(activeForm(constructing,form))throw new Exception("Already constructing","InvalidStateError");
            beginForm(constructing,form);
            try{
                populate(this,form,submitter);
                // The public constructor may have a different superclass by now.
                const event=new P.Event("formdata",{__proto__:null,bubbles:true});
                dispatchForm(form,setEventData(event,this));
            }finally{endForm(constructing,form)}
        }
        append(k,v,filename=undefined) {
            if (arguments.length<2) throw new Type("Missing form field");
            formEdit(this,k,v,"append",filename,arguments.length>2);
        }
        set(k,v,filename=undefined) {
            if (arguments.length<2) throw new Type("Missing form field");
            formEdit(this,k,v,"set",filename,arguments.length>2);
        }
        delete(k) {
            if(!arguments.length)throw new Type("Missing form field name");
            formEdit(this,k,"","delete");
        }
        get(k) {return lookup(this,k,arguments.length,false);}
        has(k) {return lookup(this,k,arguments.length,false)!==null;}
        getAll(k) {return lookup(this,k,arguments.length,true);}
    }
    iterable(FormData.prototype,formData,"FormData");

    function extract(body, headers) {
        if (body === undefined || body === null) return null;
        let value, type;
        if (get(formData,body)) {
            const parts=encodeParts(get(formData,body).list);
            value=parts[0];type=parts[1];
        }
        else if (body instanceof Params) {
            value=params(body);
            type="application/x-www-form-urlencoded;charset=UTF-8";
        } else {
            value=str(body);
            type="text/plain;charset=UTF-8";
        }
        if (find(headers,"content-type")===null) edit(headers,"content-type",type,"set");
        return typeof value==="string"?bounded(value,MAX_BODY):value;
    }

    // Headers holding a copy of a list another Headers already checked.
    function copied(entries, guard) {
        const headers = new Headers(), h = get(headerData,headers);
        h.list = copy(entries);
        h.guard = guard;
        return headers;
    }
    // Headers filled from the host's pairs by index, under `guard` while filling.
    function hostHeaders(entries, guard) {
        const headers = new Headers(), h = get(headerData,headers);
        h.guard = guard;
        for (let i = 0; i < entries.length; ++i) edit(headers,entries[i][0],entries[i][1],"append");
        return headers;
    }
    function requestHeaders(raw) {
        const headers = hostHeaders(C.headerEntries(raw.headers), "none");
        const h = get(headerData,headers);
        h.guard="request";
        h.raw=raw;
        return headers;
    }
    const AB=C.ArrayBuffer, isView=C.isView, bufferOf=P.typedBuffer, bufferLength=P.byteLength;
    function copyBuffer(buffer){
        const copy=new Bytes(bufferLength(buffer));
        setBytes(copy,new Bytes(buffer));
        return bufferOf(copy);
    }
    function upload(item,h){
        if(blobBytes(item,"isBlob")){
            const parts=blobBytes(item,true),buffer=parts[1],type=parts[2];
            if(type&&find(h,"content-type")===null)edit(h,"content-type",type,"set");
            return buffer;
        }
        if(isView(item)||item instanceof AB)return uploadBytes(item);
        return extract(item,h);
    }
    const viewKind=C.viewKind, setBytes=P.typedSet, byteCount=P.typedLength;
    let bodyReads=0;
    function chunkSize(chunk){
        if(!isView(chunk)||viewKind(chunk)!=="Uint8Array")throw new Type("Expected Uint8Array");
        return byteCount(chunk);
    }
    // Default streams may carry any cloneable value. Only a body reader
    // (including upload) requires Uint8Array. Use the captured, bounded
    // structured clone for the second branch, retaining view offsets and
    // the graph of shared buffers. Byte streams copy in the tee itself.
    const cloneChunk=P.structuredClone;
    function bodyUsed(s){
        return s.used||!!s.stream&&streamApi().disturbed(s.stream);
    }
    async function bufferStream(s){
        const api=streamApi(),signal=s.raw?.signal;
        if(unavailable(s)||bodyReads>=16)throw new Type("Unavailable body stream");
        if(signal!==undefined)checkAbort(signal);
        let reader,total=0;
        const pieces=bare([],null);
        async function stop(reason){
            try{await owned(api.cancel(reader,reason))}catch{}
        }
        // Reserve the subscription before disturbing or locking the stream.
        const unsubscribe=signal===undefined?null:api.watch(signal,stop);
        try{
            reader=api.reader(s.stream);
            s.used=true;bodyReads++;
            for(;;){
                const part=await owned(api.read(reader));if(signal!==undefined)checkAbort(signal);
                if(part.done)break;
                const length=chunkSize(part.value);
                if(pieces.length>=4096||length>16777216-total)throw new Type("Body stream limit");
                add(pieces,new Bytes(part.value));total+=length;
            }
            const out=new Bytes(total);let index=0;
            for(let i=0;i<pieces.length;i++){setBytes(out,pieces[i],index);index+=byteCount(pieces[i])}
            return {__proto__:null,data:bufferOf(out)};
        }catch(e){if(reader)stop(e);throw e}
        finally{
            unsubscribe?.();
            if(reader){bodyReads--;api.release(reader)}
        }
    }
    function unavailable(s){
        return bodyUsed(s)||!!s.stream&&locked(s.stream);
    }
    function usedBuffer(s){
        s.used=true;
        s.body=null;
        if(s.controller)streamApi().finishConsumed(s.controller);
    }
    // Validate the dictionary even on local objects, before any body is
    // transferred. Keep the enum tables separate from Object.prototype.
    const cacheModes={__proto__:null,default:true,"no-store":true,reload:true,
        "no-cache":true,"force-cache":true,"only-if-cached":true};
    const priorities={__proto__:null,high:true,low:true,auto:true};
    const redirects={__proto__:null,follow:true,error:true,manual:true};
    function option(value,choices,fallback){
        if(value===undefined)return fallback;
        const key=domString(value);
        if(choices[key]!==true)throw new Type("Invalid request option");
        return key;
    }
    function makeRequest(target,input,init,clone,purpose="local") {
        const previous=get(requests,input);
        if (init == null) init={__proto__:null};
        if (typeof init !== "object") throw new Type("Invalid request options");
        const cache=option(init.cache,cacheModes,previous?.cache??"default");
        const fields=init.headers;
        const h=fields===undefined && previous ? copied(get(headerData,previous.headers).list,"none") : new Headers(fields);
        const item=init.body;
        const inherit=previous&&item==null;
        if(inherit&&unavailable(previous))throw new Type("Body already used");
        const persist=init.keepalive;
        const keepalive=!!(persist===undefined?previous?.keepalive:persist);
        const duplexValue=init.duplex;
        const duplex=duplexValue===undefined?undefined:domString(duplexValue);
        if(duplex!==undefined&&duplex!=="half")throw new Type("Invalid duplex");
        option(init.priority,priorities);
        const redirect=option(init.redirect,redirects,previous?.redirect??"follow");
        if(init.window!=null)throw new Type("Invalid request window");
        const supplied=item!=null&&typeof item==="object"&&streamApi().readable(item);
        let stream=supplied?item:item==null&&previous?.streaming?previous.stream:null;
        if(stream&&(keepalive||supplied&&duplex!=="half"||locked(stream)||streamApi().disturbed(stream)))throw new Type("Invalid request stream");
        const body=stream?new AB(0):item==null?previous?.body??null:upload(item,h);
        const options={__proto__:null,method:init.method,mode:init.mode,credentials:init.credentials,
            referrerPolicy:init.referrerPolicy,signal:init.signal,headers:get(headerData,h).list,body};
        const raw=new RawRequest(previous ? previous.raw : input,options,purpose);
        if(cache==="only-if-cached"&&raw.mode!=="same-origin")
            throw new Type("Only-if-cached requires same-origin mode");
        // The fetch host cannot perform a cache-only lookup or expose a
        // manual redirect. Do not silently contact a server or follow a
        // redirect that the caller has ruled out.
        if(purpose==="send"&&(cache==="only-if-cached"||redirect==="manual"))
            throw new Type("Unsupported fetch policy");
        // Option getters and conversions can consume or lock the source.
        if(inherit&&(get(requests,input)!==previous||unavailable(previous)))throw new Type("Body already used");
        if(supplied&&(locked(stream)||streamApi().disturbed(stream)))throw new Type("Invalid request stream");
        if(stream&&raw.mode==="no-cors")throw new Type("Stream needs CORS mode");
        if(stream&&!supplied&&clone){
            const branches=streamApi().tee(stream,cloneChunk);previous.stream=branches[0];stream=branches[1];
        }
        const headers=requestHeaders(raw);
        if(inherit&&body!==null&&!clone){
            // Move the entire record. A previously exposed byte stream has
            // pull/cancel closures bound to it. Its new owner must observe
            // those reads, and the old owner must never get the stream back.
            set(requests,input,{__proto__:null,...previous,used:true,transferred:true,
                body:null,controller:null,stream:null,streaming:false});
            previous.raw=raw;previous.headers=headers;previous.keepalive=keepalive;
            previous.cache=cache;previous.redirect=redirect;
            set(requests,target,previous);
            return;
        }
        set(requests,target,{__proto__:null,raw,headers,cache,redirect,body,stream,streaming:!!stream,used:false,keepalive});
    }
    class Request {
        constructor(input,init = undefined) {
            if (!arguments.length) throw new Type("Expected a request or URL");
            makeRequest(this,input,init,false);
        }
        get url(){return required(requests,this).raw.url}
        get method(){return required(requests,this).raw.method}
        get mode(){return required(requests,this).raw.mode}
        get credentials(){return required(requests,this).raw.credentials}
        get headers(){return required(requests,this).headers}
        get signal(){return required(requests,this).raw.signal}
        get cache(){return required(requests,this).cache}
        get redirect(){return required(requests,this).redirect}
        get isReloadNavigation(){required(requests,this);return false}
        get isHistoryNavigation(){required(requests,this);return false}
        get destination(){required(requests,this);return ""}
        get referrer(){required(requests,this);return "about:client"}
        get referrerPolicy(){return required(requests,this).raw.referrerPolicy}
        get integrity(){required(requests,this);return ""}
        get keepalive(){return required(requests,this).keepalive}
        get duplex(){required(requests,this);return "half"}
        get bodyUsed(){return bodyUsed(required(requests,this))}
        get body(){return bodyStream(required(requests,this))}
        clone(){
            required(requests,this);
            const out=create(Request.prototype);
            makeRequest(out,this,null,true);
            return out;
        }
    }

    function responseHeaders(init,immutable) {
        const h=new Headers(), data=get(headerData,h);
        data.guard="response";
        fill(h,init);
        if (immutable) data.guard="immutable";
        return h;
    }
    function makeResponse(s) {
        const obj=create(Response.prototype);
        set(responses,obj,s);
        return obj;
    }
    function initResponse(target,body,init,json) {
        if(init!=null&&typeof init!=="object"&&typeof init!=="function")throw new Type("Expected ResponseInit");
        const raw=init?.status, status=raw===undefined?200:(+raw & 0xffff);
        const reason=init?.statusText, statusText=reason===undefined?"":domString(reason);
        if (statusText.length>65536 || token(/[^\t\x20-\x7e\x80-\xff]/,statusText)) throw new Type("Invalid status text");
        if (status<200 || status>599) throw new Range("Invalid status");
        if (body!=null && (status===204 || status===205 || status===304)) throw new Type("Status forbids a body");
        const headers=responseHeaders(init?.headers,false);
        if (json && find(headers,"content-type")===null) edit(headers,"content-type","application/json","set");
        // A local response can own a script stream. The network path
        // still supplies only filtered, buffered results from the host.
        const isBlob=blobBytes(body,"isBlob");
        const stream=body!==null&&typeof body==="object"&&!isBlob&&!isView(body)
            &&!get(formData,body)&&streamApi().readable(body)?body:null;
        if(stream&&(locked(stream)||streamApi().disturbed(stream)))throw new Type("Invalid response stream");
        const value=stream?null:isBlob?body:upload(body,headers);
        if (blobBytes(value,"isBlob") && blobType(value) && find(headers,"content-type")===null)
            edit(headers,"content-type",blobType(value),"set");
        set(responses,target,{__proto__:null,status,statusText,type:"default",url:"",redirected:false,
            headers,body:value,stream,streaming:!!stream,used:false});
    }
    class Response {
        constructor(body=null,init=undefined) {initResponse(this,body,init,false)}
        get status(){return required(responses,this).status}
        get statusText(){return required(responses,this).statusText}
        get ok(){const s=required(responses,this).status;return s>=200 && s<300}
        get type(){return required(responses,this).type}
        get url(){return required(responses,this).url}
        get redirected(){return required(responses,this).redirected}
        get headers(){return required(responses,this).headers}
        get bodyUsed(){return bodyUsed(required(responses,this))}
        get body(){return bodyStream(required(responses,this))}
        clone(){
            const s=required(responses,this);
            if (unavailable(s)) throw new Type("Body already used");
            const from=get(headerData,s.headers);
            const headers=copied(from.list,from.guard==="immutable"?"immutable":"response");
            let stream=null;
            if(s.streaming){
                const branches=streamApi().tee(s.stream,cloneChunk);
                s.stream=branches[0];stream=branches[1];
            }
            return makeResponse({__proto__:null,...s,headers,stream,controller:null});
        }
        static json(data,init=undefined){
            const value=stringify(data);
            if (value===undefined) throw new Type("Not serializable");
            const response=create(Response.prototype);
            initResponse(response,value,init,true);
            return response;
        }
        static error(){
            return makeResponse({__proto__:null,status:0,statusText:"",type:"error",url:"",redirected:false,
                headers:responseHeaders(undefined,true),body:null,used:false});
        }
        static redirect(url,status=302){
            if (!arguments.length) throw new Type("Expected redirect URL");
            url=scalar(url);
            status=+status & 0xffff;
            if (!(status===301 || status===302 || status===303 || status===307 || status===308))
                throw new Range("Invalid redirect status");
            const location=new RawRequest(url).url;
            return makeResponse({__proto__:null,status,statusText:"",type:"default",url:"",redirected:false,
                headers:responseHeaders({__proto__:null,location},true),body:null,used:false});
        }
    }
    function snapshot(data){
        return blobBytes(data,"isBlob")?blobBytes(data,true)[1]:copyBuffer(data);
    }
    function bodyStream(s){
        if(s.stream)return s.stream;
        if(s.body===null&&!s.used)return null;
        const api=streamApi();
        let rest=null,at=0;
        // Only already filtered, complete responses reach this point.
        s.stream=new api.ReadableStream({__proto__:null,type:"bytes",
            start(c){s.controller=c},
            pull(c){
                // In parts, as a stream's queue is bounded. None holds the body's own buffer.
                if(rest===null){
                    const data=consume(s,true);
                    rest=blobBytes(data,"isBlob")?blobBytes(data,true)[1]:data;
                }
                const left=bufferLength(rest)-at,size=left<1048576?left:1048576;
                if(size){
                    api.enqueueByte(c,new Bytes(new Bytes(rest,at,size)));
                    at+=size;
                }
                if(at===bufferLength(rest)){rest=null;api.finishByte(c)}
            },
            cancel(){s.used=true;s.body=rest=null}
        },{__proto__:null,highWaterMark:0});
        // A consumed body still has a stream even if this is its first
        // access. Only a null body should return null.
        if(s.used)api.finishConsumed(s.controller);
        // A transferred request exposes a separate disturbed, locked stream.
        if(s.transferred)api.reader(s.stream);
        return s.stream;
    }
    // The shared byte buffer is never exposed. A clone can be consumed independently.
    function consume(s,streamRead=false) {
        if (streamRead?s.used:unavailable(s)) throw new Type("Body already used");
        if (s.body===null) return new AB(0);
        const body=s.body;
        if(streamRead){s.used=true;s.body=null}
        else usedBuffer(s);
        return typeof body==="string" ? bufferOf(encode(body)) : body;
    }
    function readText(data) {
        return decodeText(blobBytes(data,"isBlob")?blobBytes(data,true)[1]:data);
    }
    function decodeText(bytes,label) {
        let dec;
        // A label no encoding has means UTF-8.
        try{if(label!==undefined)dec=new Decoder(label)}catch(_){}
        if(dec===undefined)dec=new Decoder();
        let text="", i=0;
        while (i+524288<bufferLength(bytes)) {
            text+=decode(dec,new Bytes(bytes,i,524288),{stream:true});
            i+=524288;
        }
        return text+decode(dec,new Bytes(bytes,i));
    }
    function bodyMethods(proto,store,name) {
        const methods={
            async text(){
                const s=required(store,this);
                return readText(s.streaming?(await owned(bufferStream(s))).data:consume(s));
            },
            async json(){
                const s=required(store,this);
                return parse(readText(s.streaming?(await owned(bufferStream(s))).data:consume(s)));
            },
            async formData(){
                const s=required(store,this),data=s.streaming?(await owned(bufferStream(s))).data:consume(s);
                const bytes=blobBytes(data,"isBlob")?blobBytes(data,true)[1]:data;
                const fields=decodeForm(bytes,find(s.headers,"content-type")??"");
                const form=new FormData(), entries=get(formData,form);
                for(let i=0;i<fields.length;i+=4){
                    const name=fields[i],raw=fields[i+1],filename=fields[i+2];
                    const value=filename===undefined?raw:
                        blobBytes(raw,"fromBytes",fields[i+3],filename,P.dateTime(new P.Date()));
                    entries.size=appendPair(entries.list,entries.size,tuple(name,value));
                }
                return form;
            },
            async blob(){
                const s=required(store,this);
                const data=s.streaming?(await owned(bufferStream(s))).data:consume(s);
                const type=mediaType(find(s.headers,"content-type"),false);
                return blobBytes(data,"serializedBytes",type===null?"":type[0]);
            },
            async bytes(){
                const s=required(store,this),data=s.streaming?(await owned(bufferStream(s))).data:consume(s);
                return new Bytes(snapshot(data));
            },
            async arrayBuffer(){
                const s=required(store,this),data=s.streaming?(await owned(bufferStream(s))).data:consume(s);
                return snapshot(data);
            }
        };
        const names=keys(methods);
        for(let i=0;i<names.length;i++){
            const key=names[i];
            define(proto,key,{__proto__:null,value:methods[key],writable:true,configurable:true});
        }
        define(proto,tag,{__proto__:null,value:name,configurable:true});
    }
    bodyMethods(Request.prototype,requests,"Request");
    bodyMethods(Response.prototype,responses,"Response");

    // The transport supplies the numeric status only. Use conventional phrases
    // for the common codes and the empty string for other status codes.
    const immutable=h=>{get(headerData,h).guard="immutable";return h};
    const phrases={__proto__:null,200:"OK",201:"Created",202:"Accepted",204:"No Content",205:"Reset Content",
        206:"Partial Content",301:"Moved Permanently",302:"Found",303:"See Other",304:"Not Modified",
        307:"Temporary Redirect",308:"Permanent Redirect",400:"Bad Request",401:"Unauthorized",
        403:"Forbidden",404:"Not Found",405:"Method Not Allowed",408:"Request Timeout",409:"Conflict",
        410:"Gone",413:"Content Too Large",415:"Unsupported Media Type",418:"I'm a teapot",
        422:"Unprocessable Content",429:"Too Many Requests",500:"Internal Server Error",
        501:"Not Implemented",502:"Bad Gateway",503:"Service Unavailable",504:"Gateway Timeout"};
    const xhrToken={__proto__:null};
    // A filtered host response; `empty` for a head without its body.
    function wrap(result,empty){
        const status=result.status;
        return makeResponse({__proto__:null,status,statusText:phrases[status] || "",type:result.type,url:result.url,
            redirected:result.redirected,headers:immutable(hostHeaders(C.headerEntries(result.headers),"response")),
            body:empty ? null : result.takeBytes(),used:false});
    }
    // Check send eligibility before taking ownership of a stream or
    // reading it. Native start checks the extracted request again.
    function forSend(input,init){
        const req=create(Request.prototype);
        makeRequest(req,input,init,false,"send");
        return get(requests,req);
    }
    async function fetch(input,init=undefined) {
        if (!arguments.length) throw new Type("Expected a request or URL");
        const state=forSend(input,init);
        let raw=state.raw;
        checkAbort(raw.signal);
        if(state.streaming){
            const payload=(await owned(bufferStream(state))).data;
            checkAbort(raw.signal);
            raw=new RawRequest(raw,{__proto__:null,body:payload});
        }else if(state.stream){
            // The host has the bytes already. An exposed stream now belongs
            // to fetch and must not provide a second copy to a saved reader.
            usedBuffer(state);
            streamApi().reader(state.stream);
        }
        // XHR passes a private record: its progress sink and its upload listener flag.
        const hooks=arguments[2]===xhrToken?arguments[3]:null;
        const notify=hooks?(kind,loaded,head)=>hooks.notify(kind,loaded,head===undefined?undefined:wrap(head,true)):undefined;
        const result=await owned(start(raw,undefined,state.keepalive,!!hooks,notify,!!hooks&&hooks.preflight,
            state.redirect==="error"));
        const status=result.status;
        const empty=raw.method==="HEAD" || status===0 || status===204 || status===205 || status===304;
        const response=wrap(result,empty);
        // Resolving XHR's private promise must never consult a page-added
        // Response.prototype.then. Public fetch still resolves with the Response.
        return arguments[2]===xhrToken?{__proto__:null,response}:response;
    }
    expose(P.NavigatorPrototype,"sendBeacon",{__proto__:null,configurable:true,writable:true,value:function sendBeacon(url,data=null){
        if(this!==P.navigator)throw new Type("Illegal invocation");
        if(!arguments.length)throw new Type("Missing beacon URL");
        try{
            const r=forSend(url,{__proto__:null,method:"POST",mode:"cors",credentials:"include",body:data,keepalive:true});
            return beacon(r.raw);
        }catch(e){
            if(e.name==="QuotaExceededError"||e.name==="RangeError")return false;
            throw e;
        }
    }});
    // The edited list as JSON pairs (a File as its name, for the text encodings) and, in a
    // private array, the File of each entry that has one, for multipart/form-data.
    function submit(form,button){
        const data=get(formData,new FormData(form,button));
        if(!data.edited)return null;
        const out=bare([],null),files=bare([],null);
        for(let i=0;i<data.list.length;i++){
            const item=data.list[i],v=item[1],text=typeof v==="string";
            out[i]=bare([item[0],text?v:fileName(v)],null);
            files[i]=text?null:v;
        }
        return bare([stringify(out),files],null);
    }
    const api={Headers,FormData,FormDataEvent,Request,Response,fetch}, names=keys(api);
    for(let i=0;i<names.length;i++){
        const name=names[i];
        expose(P.global,name,{__proto__:null,value:api[name],configurable:true,writable:true});
    }
    // XHR only receives original request and response operations. Install
    // them from the new local classes before exposing them to the page.
    const readXHR={__proto__:null,
        send:(req,hooks)=>owned(fetch(req,undefined,xhrToken,hooks)),
        // The byte length of a request's extracted body, or null without a body.
        length(req){
            const body=required(requests,req).body;
            if(body===null)return null;
            return typeof body==="string"?byteCount(encode(body)):bufferLength(body);
        },
        read(response){
            const body=consume(required(responses,response));
            const bytes=blobBytes(body,"isBlob")?blobBytes(body,true)[1]:body;
            return {__proto__:null,bytes,loaded:bufferLength(bytes)};
        },
        text:decodeText,
        copy:snapshot,
        mediaType,
        blob:(bytes,type)=>blobBytes(bytes,"serializedBytes",type)
    };
    const accessor=(ctor,k)=>P.uncurry(P.getOwnPropertyDescriptor(ctor.prototype,k).get);
    const xhr=P.freeze({__proto__:null,
        openRequest(url,method){
            const request=create(Request.prototype);
            makeRequest(request,url,{__proto__:null,method},false,"xhr");
            return request;
        },
        readXHR,Request,Controller:C.Controller,progress:C.progress,
        timer:C.timer,clear:C.clear,now:C.now,min:C.min,
        append:(h,k,v)=>edit(h,k,v,"append",true),header:P.uncurry(Headers.prototype.get),
        each:P.uncurry(Headers.prototype.forEach),cancel:C.cancel,signal:C.signal,
        requestHeaders:accessor(Request,"headers"),requestMethod:accessor(Request,"method"),
        responseHeaders:accessor(Response,"headers"),responseStatus:accessor(Response,"status"),
        responseStatusText:accessor(Response,"statusText"),responseUrl:accessor(Response,"url")
    });
    // Pairs never change. History, controls and restored FormData each
    // own their list so fast appends cannot alter an earlier snapshot.
    function formSnapshot(value){
        const data=get(formData,value);
        return data?copy(data.list):null;
    }
    function restoreForm(entries){
        const result=new FormData(), data=get(formData,result);
        for(let i=0;i<entries.length;i++)data.size=appendPair(data.list,data.size,entries[i]);
        return result;
    }
    // For the Cache API: what a response is made of, and responses made of that.
    const cacheable=P.freeze({__proto__:null,
        Request,fetch,owned,
        request:v=>get(requests,v),
        response:v=>get(responses,v),
        // The value of a header by its name in lower case, which may be none that is valid.
        find:(headers,name)=>joined(get(headerData,headers).list,name),
        // Reads the body to its end, as any reader does.
        async take(response,limit){
            const s=required(responses,response),streaming=s.streaming;
            if(unavailable(s))throw new Type("Body already used");
            const empty=!streaming&&s.body===null;
            const data=streaming?(await owned(bufferStream(s))).data:empty?null:consume(s);
            const body=empty?null:blobBytes(data,"isBlob")?blobBytes(data,true)[1]:data;
            const list=get(headerData,s.headers).list;
            let size=empty?0:bufferLength(body);
            for(let i=0;i<list.length;i++)size+=list[i][0].length+list[i][1].length;
            if(size>limit)throw new P.DOMException("Cache limit","QuotaExceededError");
            return {__proto__:null,status:s.status,statusText:s.statusText,type:s.type,url:s.url,
                redirected:s.redirected,headers:copied(list,"immutable"),body,size};
        },
        give:r=>makeResponse({__proto__:null,status:r.status,statusText:r.statusText,type:r.type,url:r.url,
            redirected:r.redirected,headers:copied(get(headerData,r.headers).list,"immutable"),
            body:r.body,used:false})
    });
    return {__proto__:null,xhr,cacheable,submit,formSnapshot,restoreForm};
})
