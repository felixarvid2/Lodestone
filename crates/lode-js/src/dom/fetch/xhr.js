// Async XHR uses exactly the Fetch entry point, its response filtering and
// its real abort hook. A stale completion cannot affect a reopened object.
// Progress comes from the host only for a response that passed every check:
// the upload completion, the filtered head and bounded body counts.
(function (P,share,ensureFetch,handler,listened,parseResponse) {
    "use strict";
    const K=ensureFetch().xhr;
    const get=P.weakMapGet,set=P.weakMapSet,slots=new P.WeakMap();
    const dispatch=P.dispatchEvent;
    const EventCtor=P.Event,Exception=P.DOMException,Invalid=P.TypeError;
    const define=P.defineProperty,str=P.String,parse=P.parse;
    const isSafe=P.isSafeInteger,exec=P.regexpExec;
    const {Request,openRequest,Controller,readXHR,progress,timer,clear,now,min,append,header,each,
        cancel,signal,requestHeaders,requestMethod,responseHeaders,responseStatus,
        responseStatusText,responseUrl}=K;
    function bytes(value){
        if(typeof value==="symbol")throw new Invalid("Expected a byte string");
        const text=str(value);
        if(exec(/[^\x00-\xff]/,text))throw new Invalid("Expected a byte string");
        return text;
    }
    function scalar(value){
        if(typeof value==="symbol")throw new Invalid("Expected a string");
        return P.wellFormed(str(value));
    }
    function state(xhr) {
        const s=get(slots,xhr);
        if (!s) throw new Invalid("Illegal invocation");
        return s;
    }
    function fire(xhr,type,loaded=0,total=0) {
        dispatch(xhr,progress(type,loaded,total));
    }
    function transition(xhr,s,n) {
        s.ready=n;
        dispatch(xhr,new EventCtor("readystatechange"));
    }
    function invalid() {
        throw new Exception("Invalid request state","InvalidStateError");
    }
    function opened(s) {
        if (s.ready!==1 || s.active) invalid();
    }
    function reset(s) {
        s.incoming=null;
        s.text="";
        s.bytes=s.value=null;
    }
    const types={__proto__:null,"":1,arraybuffer:1,blob:1,document:1,json:1,text:1};
    // The final MIME type: the page's override, else the response's, else XML (XHR §3.7.6).
    function finalType(s) {
        const own=s.mime===null?header(responseHeaders(s.incoming),"content-type"):s.mime;
        return own===null||own===""?"text/xml":own;
    }
    function charset(type) {
        const m=exec(/;[\t ]*charset[\t ]*=[\t ]*"?([^\t ;"]+)/i,type);
        return m===null?undefined:m[1];
    }
    // The document of the response, or null: XML by its type, HTML only when asked for a document.
    function documentOf(s,html) {
        if (s.bytes===null) return null;
        const type=finalType(s),m=exec(/^[\t ]*([^\t ;]*)/,type);
        return parseResponse(readXHR.text(s.bytes,charset(type)),m[1],html);
    }
    // Made on the first read, and the same object from then on.
    function value(s) {
        if (s.value===null && s.ready===4 && s.bytes!==null) {
            if (s.type==="arraybuffer") s.value={__proto__:null,v:readXHR.copy(s.bytes)};
            else if (s.type==="blob") s.value={__proto__:null,v:readXHR.blob(s.bytes,finalType(s))};
            else if (s.type==="document") s.value={__proto__:null,v:documentOf(s,true)};
            else {
                let v=null;
                try {v=parse(readXHR.text(s.bytes))} catch (_) {}
                s.value={__proto__:null,v};
            }
        }
        return s.value===null?null:s.value.v;
    }
    function stop(s) {
        const active=s.active;
        s.active=null;
        if (active) {
            clear(active.timer);
            cancel(active.controller);
        }
    }
    // Upload events go only to a target that had listeners at send() (the
    // upload listener flag, which also forced a CORS preflight).
    function fireUpload(s,active,type,loaded,total) {
        if (active.listened) dispatch(s.upload,progress(type,loaded,total));
    }
    function fail(xhr,s,active,type) {
        if (s.active!==active) return;
        stop(s);
        reset(s);
        transition(xhr,s,4);
        if (!active.uploaded) {
            active.uploaded=true;
            fireUpload(s,active,type,0,0);
            fireUpload(s,active,"loadend",0,0);
        }
        fire(xhr,type);
        fire(xhr,"loadend");
    }
    // Request end-of-body: progress, load and loadend at the upload target.
    function uploaded(s,active) {
        if (active.uploaded) return;
        active.uploaded=true;
        const n=active.length;
        fireUpload(s,active,"progress",n,n);
        if (s.active!==active) return;
        fireUpload(s,active,"load",n,n);
        if (s.active!==active) return;
        fireUpload(s,active,"loadend",n,n);
    }
    function expected(response) {
        const size=header(responseHeaders(response),"content-length");
        return size!==null && exec(/^[0-9]+$/,size) && isSafe(+size) ? +size : 0;
    }
    // A host notification for the active request; stale ones are ignored.
    function notice(xhr,s,active,kind,loaded,head) {
        if (s.active!==active) return;
        if (kind==="upload") {
            uploaded(s,active);
        } else if (kind==="head") {
            uploaded(s,active);
            if (s.active!==active || s.ready!==1) return;
            s.incoming=head;
            transition(xhr,s,2);
        } else if (kind==="body" && s.ready>=2) {
            if (s.ready===2) {
                transition(xhr,s,3);
                if (s.active!==active) return;
            }
            fire(xhr,"progress",loaded,expected(s.incoming));
        }
    }
    function arm(xhr,s) {
        const active=s.active;
        if (!active) return;
        clear(active.timer);
        if (s.timeout) {
            const remaining=s.timeout-(now()-active.start);
            active.timer=timer(()=>fail(xhr,s,active,"timeout"),min(2147483647,remaining));
        }
    }
    async function send(xhr,s,active,body) {
        let response, result, total=0;
        try {
            const req=new Request(s.request,{__proto__:null,body,credentials:s.credentials?"include":"same-origin",
                signal:signal(active.controller)});
            // Converting the body ran page code, which may have aborted or reopened the request.
            if (s.active!==active) return;
            const length=readXHR.length(req);
            // A request without a body has completed its upload.
            if (length===null) active.uploaded=true;
            else {
                active.length=length;
                fireUpload(s,active,"loadstart",0,length);
                if (s.active!==active) return;
            }
            const hooks={__proto__:null,preflight:active.listened,
                notify:(kind,loaded,head)=>notice(xhr,s,active,kind,loaded,head)};
            response=(await readXHR.send(req,hooks)).response;
            if (s.active!==active) return;
            uploaded(s,active);
            if (s.active!==active) return;
            s.incoming=response;
            if (s.ready<2) {
                transition(xhr,s,2);
                if (s.active!==active) return;
            }
            total=expected(response);
            result=readXHR.read(response);
        } catch (_) {
            fail(xhr,s,active,"error");
            return;
        }
        if (s.active!==active) return;
        const loaded=result.loaded;
        s.bytes=result.bytes;
        if (s.type===""||s.type==="text") s.text=readXHR.text(s.bytes,charset(finalType(s)));
        if (loaded && s.ready<3) {
            transition(xhr,s,3);
            if (s.active!==active) return;
        }
        fire(xhr,"progress",loaded,total);
        if (s.active!==active) return;
        clear(active.timer);
        s.active=null;
        transition(xhr,s,4);
        fire(xhr,"load",loaded,total);
        fire(xhr,"loadend",loaded,total);
    }
    // XMLHttpRequestEventTarget and XMLHttpRequestUpload have no public
    // constructor: only XMLHttpRequest (or a page subclass of it) and this
    // binding create instances.
    let making=false;
    class XMLHttpRequestEventTarget extends P.EventTarget {
        constructor() {
            if (!making) throw new Invalid("Illegal constructor");
            making=false;
            super();
        }
    }
    class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {
        constructor() {
            if (!making) throw new Invalid("Illegal constructor");
            super();
        }
    }
    const uploads=new P.WeakMap();
    function upload(s) {
        if (s.upload===null) {
            making=true;
            try {s.upload=new XMLHttpRequestUpload()} finally {making=false}
            set(uploads,s.upload,true);
        }
        return s.upload;
    }
    class XMLHttpRequest extends XMLHttpRequestEventTarget {
        constructor() {
            making=true;
            try {super()} finally {making=false}
            set(slots,this,{__proto__:null,ready:0,active:null,request:null,type:"",timeout:0,credentials:false,
                text:"",bytes:null,value:null,mime:null,incoming:null,upload:null});
        }
        open(method,url,async=true,username=null,password=null) {
            if (arguments.length<2) throw new Invalid("Expected method and URL");
            const s=state(this);
            method=bytes(method);
            url=scalar(url);
            // Web IDL conversions run in order even though the host never
            // accepts credentials supplied in a URL.
            if(username!==null)scalar(username);
            if(password!==null)scalar(password);
            if(!method.length||exec(/[^!#$%&'*+.^_\x60|~0-9A-Za-z-]/,method))
                throw new Exception("Invalid method","SyntaxError");
            if(exec(/^(connect|trace|track)$/i,method))
                throw new Exception("Forbidden method","SecurityError");
            if (!async) throw new Exception("Synchronous XHR is disabled","NotSupportedError");
            const req=openRequest(url,method);
            stop(s);
            reset(s);
            s.request=req;
            if (s.ready!==1) transition(this,s,1);
        }
        setRequestHeader(name,value) {
            const s=state(this);
            if (arguments.length<2) throw new Invalid("Expected name and value");
            name=bytes(name);value=bytes(value);
            opened(s);
            append(requestHeaders(s.request),name,value);
        }
        send(data=null) {
            const s=state(this);
            opened(s);
            const method=requestMethod(s.request);
            const body=method==="GET" || method==="HEAD" ? null : data;
            // The upload listener flag is sampled natively, before loadstart. Without a
            // body the upload is complete at once.
            const active={__proto__:null,controller:new Controller(),start:now(),timer:undefined,
                listened:s.upload!==null && listened(s.upload),uploaded:body===null,length:0};
            s.active=active;
            try {arm(this,s)} catch(e) {stop(s);throw e}
            fire(this,"loadstart");
            if (s.active===active) send(this,s,active,body);
        }
        abort() {
            const s=state(this);
            if (s.active) fail(this,s,s.active,"abort");
            if (s.ready===4) {s.ready=0;reset(s);}
        }
        get upload() {return upload(state(this))}
        get readyState() {return state(this).ready}
        get status() {const r=state(this).incoming;return r?responseStatus(r):0}
        get statusText() {const r=state(this).incoming;return r?responseStatusText(r):""}
        get responseURL() {const r=state(this).incoming;return r?responseUrl(r):""}
        get responseType() {return state(this).type}
        set responseType(value) {
            const s=state(this);
            if (s.ready>=3) invalid();
            value=str(value);
            // An unknown keyword is ignored, as for every enumeration attribute.
            if (types[value]) s.type=value;
        }
        get responseText() {
            const s=state(this);
            if (s.type!=="" && s.type!=="text") invalid();
            return s.text;
        }
        get response() {
            const s=state(this);
            return s.type==="" || s.type==="text" ? s.text : value(s);
        }
        get responseXML() {
            const s=state(this);
            if (s.type==="document") return value(s);
            if (s.type!=="") invalid();
            if (s.value===null && s.ready===4 && s.bytes!==null)
                s.value={__proto__:null,v:documentOf(s,false)};
            return s.value===null?null:s.value.v;
        }
        overrideMimeType(mime) {
            const s=state(this);
            if (!arguments.length) throw new Invalid("Expected a MIME type");
            mime=str(mime);
            if (s.ready>=3) invalid();
            s.mime=exec(/^[\t\n\r ]*[^\t\n\r \/;]+\/[^\t\n\r \/;]+[\t\n\r ]*(;|$)/,mime)===null
                ?"application/octet-stream":mime;
        }
        get timeout() {return state(this).timeout}
        set timeout(value) {
            const s=state(this);
            s.timeout=value>>>0;
            arm(this,s);
        }
        get withCredentials() {return state(this).credentials}
        set withCredentials(value) {
            const s=state(this);
            if (s.ready>1 || s.active) invalid();
            s.credentials=!!value;
        }
        getResponseHeader(name) {
            const s=state(this);
            if(!arguments.length)throw new Invalid("Missing header name");
            name=bytes(name);
            const r=s.incoming;
            if (!r) return null;
            try {return header(responseHeaders(r),name)} catch (_) {return null}
        }
        getAllResponseHeaders() {
            const r=state(this).incoming;
            let text="";
            if (r) each(responseHeaders(r),(v,k)=>{text+=k+": "+v+"\r\n"});
            return text;
        }
    }
    const proto=XMLHttpRequest.prototype;
    const names=["UNSENT","OPENED","HEADERS_RECEIVED","LOADING","DONE"];
    for(let i=0;i<names.length;++i) {
        define(proto,names[i],{__proto__:null,value:i,enumerable:true});
        define(XMLHttpRequest,names[i],{__proto__:null,value:i,enumerable:true});
    }
    // Handlers of XMLHttpRequestEventTarget check the brand of either target.
    const branded=t=>{if (!get(uploads,t)) state(t)};
    const events=["loadstart","progress","load","error","abort","timeout","loadend"];
    const base=XMLHttpRequestEventTarget.prototype;
    for(let i=0;i<=events.length;++i){
        const type=i<events.length?events[i]:"readystatechange", target=i<events.length?base:proto;
        define(target,"on"+type,{__proto__:null,enumerable:true,configurable:true,
            get(){branded(this);return handler(this,type)},
            set(fn){branded(this);handler(this,type,fn)}
        });
    }
    share(P.global,"XMLHttpRequest",{__proto__:null,value:XMLHttpRequest,configurable:true,writable:true});
    share(P.global,"XMLHttpRequestEventTarget",{__proto__:null,value:XMLHttpRequestEventTarget,configurable:true,writable:true});
    share(P.global,"XMLHttpRequestUpload",{__proto__:null,value:XMLHttpRequestUpload,configurable:true,writable:true});
})
