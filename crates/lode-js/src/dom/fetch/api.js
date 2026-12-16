// Trusted bootstrap. Keep the network constructors private and route every
// request and every request-header edit through the host's normalizer.
(function (P, expose, C, beacon, blobBytes, encodeParts, uploadBytes) {
    "use strict";
    const RawRequest=C.RawRequest, start=C.start, streams=C.streams;
    const get=P.weakMapGet, set=P.weakMapSet, WeakMap=P.WeakMap;
    const str=P.String, lower=P.lower, trim=P.trim, sort=P.sort;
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
    const apply=P.reflectApply, iterator=P.iterator, tag=C.tag;
    const Type=P.TypeError, Range=P.RangeError, finite=P.isFinite;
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
    function bounded(text, n) {
        if (text.length > n || byteCount(encode(text)) > n) throw new Type("Fetch size limit");
        return text;
    }
    function headerName(name) {
        const k = str(name);
        if (k.length > 65536 || !token(/^[!#$%&'*+.^_\x60|~0-9A-Za-z-]+$/, k))
            throw new Type("Invalid header name");
        return lower(k);
    }
    function headerValue(value) {
        const v = str(value);
        if (v.length > 65536 || token(/[^\t\x20-\x7e]/, v)) throw new Type("Invalid header value");
        return trim(v);
    }

    // One entry per name except Set-Cookie. The transport never exposes cookies.
    function edit(h, name, value, mode) {
        const data = required(headerData, h);
        const k = headerName(name), v = mode === "delete" ? "" : headerValue(value);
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
            list = copy(C.headerEntries(new RawRequest(data.raw, {__proto__:null,headers:list}).headers));
        }
        data.list = sort(list, byName);
    }
    const byName = (a,b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0;
    function fill(h, init) {
        if (init === undefined) return;
        if (init === null || (typeof init !== "object" && typeof init !== "function"))
            throw new Type("Invalid headers");
        let count = 0;
        if (init[iterator] !== undefined) {
            for (const pair of init) {
                if (++count > 128) throw new Type("Too many headers");
                if (!pair || typeof pair !== "object") throw new Type("Expected a header pair");
                const fields = bare([], null);
                for (const field of pair) {
                    if (fields.length === 2) throw new Type("Expected two fields");
                    add(fields,field);
                }
                if (fields.length !== 2) throw new Type("Expected two fields");
                edit(h,fields[0],fields[1],"append");
            }
        } else {
            const names = keys(init);
            if (names.length > 128) throw new Type("Too many headers");
            for (let i = 0; i < names.length; ++i) edit(h,names[i],init[names[i]],"append");
        }
    }
    function find(h, name) {
        const k = headerName(name), list = required(headerData,h).list;
        let value = null;
        for (let i = 0; i < list.length; ++i) {
            const pair = list[i];
            if (pair[0] === k) value = value === null ? pair[1] : value + ", " + pair[1];
        }
        return value;
    }
    function* iterate(store, obj, which) {
        const data = required(store, obj);
        for (let i = 0; i < data.list.length; ++i) {
            const pair = data.list[i];
            yield which === 2 ? [pair[0],pair[1]] : pair[which];
        }
    }
    function iterable(proto, store, name) {
        const methods = {
            entries() { return iterate(store,this,2); },
            keys() { return iterate(store,this,0); },
            values() { return iterate(store,this,1); },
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
            define(proto,key,{__proto__:null,value:methods[key],configurable:true,writable:true});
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
            const out = [], list = required(headerData,this).list;
            for (let i = 0; i < list.length; ++i)
                if (list[i][0] === "set-cookie") out[out.length]=list[i][1];
            return out;
        }
    }
    iterable(Headers.prototype,headerData,"Headers");

    const customEntries=C.customEntries, fileName=C.fileName, blobSize=C.blobSize;
    function field(v,filename,mustBeBlob){
        if(blobBytes(v,"isBlob")){
            const name=filename===undefined?undefined:bounded(str(filename),1048576);
            return blobBytes(v,"asFile",undefined,name);
        }
        if(mustBeBlob)throw new Type("Filename requires a Blob");
        return bounded(str(v),1048576);
    }
    function formEdit(form, name, value, mode, filename, mustBeBlob=false) {
        const data = required(formData,form);
        name = bounded(str(name),1048576);
        const pair=mode==="delete"?null:bare([name,field(value,filename,mustBeBlob)],null);
        const list=bare([],null),previous=data.list;
        let size=0,placed=false;
        function add(p){
            const v=p[1];
            size+=p[0].length+(typeof v==="string"?v.length:blobSize(v)+fileName(v).length+blobType(v).length);
            if(list.length>=1024||size>1048576)throw new Type("FormData limit");
            list[list.length]=p;
        }
        for(let i=0;i<previous.length;i++){
            const item=previous[i];
            if(mode==="append"||item[0]!==name)add(item);
            else if(pair&&!placed){add(pair);placed=true}
        }
        if(pair&&!placed)add(pair);
        data.list = list;
    }
    const dispatchForm=P.dispatchEvent;
    const constructing=new C.WeakSet(), activeForm=C.activeForm, beginForm=C.beginForm, endForm=C.endForm;
    const FormCtor=C.Form, HTMLButtonElement=C.Button, HTMLInputElement=C.Input, Exception=P.DOMException;
    function setEventData(event,data){
        bare(event,FormDataEvent.prototype);
        define(event,"formData",{__proto__:null,value:data,enumerable:true});
        return event;
    }
    class FormDataEvent extends P.Event {
        constructor(type,init){
            super(type,init);
            const data=init?.formData;
            if(!get(formData,data))throw new Type("Expected formData");
            setEventData(this,data);
        }
    }
    function populate(fd,form,submitter){
        const controls=form.elements;
        for(let i=0;i<controls.length;i++){
            const c=controls[i],name=c.getAttribute("name");
            const entries=customEntries(c);
            if(entries){
                for(let j=0;j<entries.length;j++){
                    const pair=entries[j];if(pair[0])formEdit(fd,pair[0],pair[1],"append");
                }
                continue;
            }
            if(c.matches(":disabled")||c.hasAttribute("disabled"))continue;
            if(c===submitter){
                if(c.type==="image"){
                    const prefix=name?name+".":"";
                    formEdit(fd,prefix+"x","0","append");formEdit(fd,prefix+"y","0","append");
                }else if(name)formEdit(fd,name,c.value,"append");
                continue;
            }
            if(!name||!token(/^(input|select|textarea)$/,c.localName))continue;
            const t=lower(c.getAttribute("type")||"text");
            if(token(/^(button|reset|submit|image)$/,t))continue;
            if(t==="file"){
                const files=c.files;
                if(!files?.length)formEdit(fd,name,blobBytes(new AB(0),"fromBytes","application/octet-stream","",0),"append");
                else for(let j=0;j<files.length;j++)formEdit(fd,name,files[j],"append");
            }else if(c.localName==="select"){
                const opts=c.selectedOptions;
                for(let j=0;j<opts.length;j++)if(!opts[j].matches(":disabled"))formEdit(fd,name,opts[j].value,"append");
            }else {
                const check=t==="checkbox"||t==="radio";
                if(!check||c.checked)formEdit(fd,name,check&&!c.hasAttribute("value")?"on":c.value,"append");
            }
        }
    }
    class FormData {
        constructor(form=undefined,submitter=null){
            const data={__proto__:null,list:bare([],null)};
            set(formData,this,data);
            if(form===undefined)return;
            if(!(form instanceof FormCtor))throw new Type("Expected a form");
            if(submitter!=null){
                if(!(submitter instanceof HTMLButtonElement||submitter instanceof HTMLInputElement)||!token(/^(submit|image)$/,submitter.type))throw new Type("Expected a submitter");
                if(submitter.form!==form)throw new Exception("Different form","NotFoundError");
            }
            if(activeForm(constructing,form))throw new Exception("Already constructing","InvalidStateError");
            beginForm(constructing,form);
            try{
                populate(this,form,submitter);
                data.initial=data.list;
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
        delete(k) {formEdit(this,k,"","delete");}
        get(k) {
            k = str(k);
            const list = required(formData,this).list;
            for (let i=0; i<list.length; ++i) if(list[i][0]===k) return list[i][1];
            return null;
        }
        has(k) {return this.get(k)!==null;}
        getAll(k) {
            k=str(k);
            const list = required(formData,this).list, out=[];
            for (let i=0; i<list.length; ++i) if(list[i][0]===k) out[out.length]=list[i][1];
            return out;
        }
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
        return typeof value==="string"?bounded(value,1048576):value;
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
    let uploads=0;
    async function bufferStream(s){
        const api=streamApi(),signal=s.raw.signal;
        if(s.used||locked(s.stream)||api.disturbed(s.stream)||uploads>=16)throw new Type("Unavailable request stream");
        checkAbort(signal);
        let reader,total=0;
        const pieces=bare([],null);
        async function stop(reason){
            try{await owned(api.cancel(reader,reason))}catch{}
        }
        // Reserve the subscription before disturbing or locking the stream.
        const unsubscribe=api.watch(signal,stop);
        try{
            reader=api.reader(s.stream);
            s.used=true;uploads++;
            for(;;){
                const part=await owned(api.read(reader));checkAbort(signal);
                if(part.done)break;
                if(!isView(part.value)||viewKind(part.value)!=="Uint8Array")throw new Type("Expected Uint8Array");
                const length=byteCount(part.value);
                if(pieces.length>=4096||length>1048576-total)throw new Type("Request stream limit");
                add(pieces,new Bytes(part.value));total+=length;
            }
            const out=new Bytes(total);let index=0;
            for(let i=0;i<pieces.length;i++){setBytes(out,pieces[i],index);index+=byteCount(pieces[i])}
            return {__proto__:null,data:bufferOf(out)};
        }catch(e){if(reader)stop(e);throw e}
        finally{
            unsubscribe?.();
            if(reader){uploads--;api.release(reader)}
        }
    }
    function makeRequest(target,input,init,clone) {
        const previous=get(requests,input);
        if (previous?.used||previous?.stream&&(locked(previous.stream)||streamApi().disturbed(previous.stream))) throw new Type("Body already used");
        if (init == null) init={__proto__:null};
        if (typeof init !== "object") throw new Type("Invalid request options");
        const fields=init.headers;
        const h=fields===undefined && previous ? copied(get(headerData,previous.headers).list,"none") : new Headers(fields);
        const item=init.body;
        const keepalive=!!(init.keepalive??previous?.keepalive);
        const duplex=init.duplex;
        if(duplex!==undefined&&duplex!=="half")throw new Type("Invalid duplex");
        const supplied=item!=null&&typeof item==="object"&&streamApi().readable(item);
        let stream=supplied?item:item==null&&previous?.upload?previous.stream:null;
        if(stream&&(keepalive||supplied&&duplex!=="half"||locked(stream)||streamApi().disturbed(stream)))throw new Type("Invalid request stream");
        const body=stream?new AB(0):item==null?previous?.body??null:upload(item,h);
        const options={__proto__:null,method:init.method,mode:init.mode,credentials:init.credentials,
            signal:init.signal,headers:get(headerData,h).list,body};
        const raw=new RawRequest(previous ? previous.raw : input,options);
        if(stream&&raw.mode==="no-cors")throw new Type("Stream needs CORS mode");
        if(stream&&!supplied&&clone){
            const branches=streamApi().tee(stream);previous.stream=branches[0];stream=branches[1];
        }
        if (previous && item==null && body!==null && !clone) previous.used=true;
        set(requests,target,{__proto__:null,raw,headers:requestHeaders(raw),body,stream,upload:!!stream,used:false,keepalive});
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
        get cache(){return "default"}
        get redirect(){return "follow"}
        get destination(){return ""}
        get referrer(){return "about:client"}
        get referrerPolicy(){return ""}
        get integrity(){return ""}
        get keepalive(){return required(requests,this).keepalive}
        get duplex(){return "half"}
        get bodyUsed(){const s=required(requests,this);return s.used||!!s.stream&&streamApi().disturbed(s.stream)}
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
        const status=+(init?.status ?? 200);
        if (!finite(status) || status<200 || status>599 || status%1) throw new Range("Invalid status");
        const statusText=str(init?.statusText ?? "");
        if (statusText.length>65536 || token(/[^\t\x20-\x7e]/,statusText)) throw new Type("Invalid status text");
        if (body!=null && (status===204 || status===205 || status===304)) throw new Type("Status forbids a body");
        const headers=responseHeaders(init?.headers,false);
        if (json && find(headers,"content-type")===null) edit(headers,"content-type","application/json","set");
        const value=blobBytes(body,"isBlob")?body:upload(body,headers);
        if (blobBytes(value,"isBlob") && blobType(value) && find(headers,"content-type")===null)
            edit(headers,"content-type",blobType(value),"set");
        set(responses,target,{__proto__:null,status,statusText,type:"default",url:"",redirected:false,
            headers,body:value,used:false});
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
        get bodyUsed(){return required(responses,this).used}
        get body(){return bodyStream(required(responses,this))}
        clone(){
            const s=required(responses,this);
            if (s.used || (s.stream&&locked(s.stream))) throw new Type("Body already used");
            const from=get(headerData,s.headers);
            const headers=copied(from.list,from.guard==="immutable"?"immutable":"response");
            return makeResponse({__proto__:null,...s,headers,stream:null,controller:null});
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
            status=+status;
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
        if(s.body===null)return null;
        const api=streamApi();
        // Only already filtered, complete responses reach this point.
        s.stream=new api.ReadableStream({__proto__:null,type:"bytes",
            start(c){s.controller=c},
            pull(c){
                const bytes=new Bytes(snapshot(consume(s,true)));
                if(byteCount(bytes))api.enqueueByte(c,bytes);
                api.finishByte(c);
            },
            cancel(){s.used=true;s.body=null}
        },{__proto__:null,highWaterMark:0});
        return s.stream;
    }
    // The shared byte buffer is never exposed. A clone can be consumed independently.
    function consume(s,streamRead=false) {
        if (s.used || (!streamRead&&s.stream&&locked(s.stream))) throw new Type("Body already used");
        if (s.body===null) return new AB(0);
        s.used=true;
        if(!streamRead&&s.controller)streamApi().finishByte(s.controller);
        const body=s.body;
        s.body=null;
        return typeof body==="string" ? bufferOf(encode(body)) : body;
    }
    function readText(data) {
        return decodeText(blobBytes(data,"isBlob")?blobBytes(data,true)[1]:data);
    }
    function decodeText(bytes) {
        const dec=new Decoder();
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
                return readText(s.upload?(await owned(bufferStream(s))).data:consume(s));
            },
            async json(){
                const s=required(store,this);
                return parse(readText(s.upload?(await owned(bufferStream(s))).data:consume(s)));
            },
            async blob(){
                const s=required(store,this);
                return blobBytes(s.upload?(await owned(bufferStream(s))).data:consume(s),"fromBytes",find(s.headers,"content-type")??"");
            },
            async bytes(){
                const s=required(store,this),data=s.upload?(await owned(bufferStream(s))).data:consume(s);
                return new Bytes(snapshot(data));
            },
            async arrayBuffer(){
                const s=required(store,this),data=s.upload?(await owned(bufferStream(s))).data:consume(s);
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
    async function fetch(input,init=undefined) {
        if (!arguments.length) throw new Type("Expected a request or URL");
        const req=new Request(input,init),state=get(requests,req);
        let raw=state.raw;
        checkAbort(raw.signal);
        if(state.upload){
            const payload=(await owned(bufferStream(state))).data;
            checkAbort(raw.signal);
            raw=new RawRequest(raw,{__proto__:null,body:payload});
        }
        const result=await owned(start(raw,undefined,state.keepalive));
        const status=result.status;
        const empty=raw.method==="HEAD" || status===0 || status===204 || status===205 || status===304;
        const response=makeResponse({__proto__:null,status,statusText:phrases[status] || "",type:result.type,url:result.url,
            redirected:result.redirected,headers:immutable(hostHeaders(C.headerEntries(result.headers),"response")),
            body:empty ? null : result.takeBytes(),used:false});
        // Resolving XHR's private promise must never consult a page-added
        // Response.prototype.then. Public fetch still resolves with the Response.
        return arguments[2]===xhrToken?{__proto__:null,response}:response;
    }
    expose(C.navigator,"sendBeacon",{__proto__:null,configurable:true,writable:true,value:function sendBeacon(url,data=null){
        if(!arguments.length)throw new Type("Missing beacon URL");
        try{
            const r=new Request(url,{__proto__:null,method:"POST",mode:"cors",credentials:"include",body:data,keepalive:true});
            return beacon(get(requests,r).raw);
        }catch(e){
            if(e.name==="QuotaExceededError"||e.name==="RangeError")return false;
            throw e;
        }
    }});
    function submit(form,button){
        const data=get(formData,new FormData(form,button));
        if(data.initial===data.list)return null;
        const out=bare([],null);
        for(let i=0;i<data.list.length;i++){
            const item=data.list[i],v=item[1];
            out[i]=bare([item[0],typeof v==="string"?v:fileName(v)],null);
        }
        return stringify(out);
    }
    const api={Headers,FormData,FormDataEvent,Request,Response,fetch}, names=keys(api);
    for(let i=0;i<names.length;i++){
        const name=names[i];
        expose(P.global,name,{__proto__:null,value:api[name],configurable:true,writable:true});
    }
    // XHR only receives original request and response operations. Install
    // them from the new local classes before exposing them to the page.
    const readXHR={__proto__:null,
        send:(req,init)=>owned(fetch(req,init,xhrToken)),
        read(response){
            const bytes=consume(required(responses,response));
            return {__proto__:null,text:decodeText(bytes),loaded:bufferLength(bytes)};
        }
    };
    const accessor=(ctor,k)=>P.uncurry(P.getOwnPropertyDescriptor(ctor.prototype,k).get);
    const xhr=P.freeze({__proto__:null,
        readXHR,Request,Controller:C.Controller,progress:C.progress,
        timer:C.timer,clear:C.clear,now:C.now,min:C.min,
        append:P.uncurry(Headers.prototype.append),header:P.uncurry(Headers.prototype.get),
        each:P.uncurry(Headers.prototype.forEach),cancel:C.cancel,signal:C.signal,
        requestHeaders:accessor(Request,"headers"),requestMethod:accessor(Request,"method"),
        responseHeaders:accessor(Response,"headers"),responseStatus:accessor(Response,"status"),
        responseStatusText:accessor(Response,"statusText"),responseUrl:accessor(Response,"url")
    });
    // Only branded FormData reaches here. Edits replace the list and
    // never mutate a pair. History and the control each own their list.
    function formSnapshot(value){
        const data=get(formData,value);
        return data?copy(data.list):null;
    }
    function restoreForm(entries){
        const result=new FormData();
        get(formData,result).list=copy(entries);
        return result;
    }
    return {__proto__:null,xhr,submit,formSnapshot,restoreForm};
})
