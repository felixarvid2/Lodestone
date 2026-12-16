// Async XHR uses exactly the Fetch entry point, its response filtering and
// its real abort hook. A stale completion cannot affect a reopened object.
(function (P,share,ensureFetch) {
    "use strict";
    const K=ensureFetch().xhr;
    const get=P.weakMapGet,set=P.weakMapSet,slots=new P.WeakMap();
    const dispatch=P.dispatchEvent,listen=P.addEventListener,unlisten=P.removeEventListener;
    const EventCtor=P.Event,Exception=P.DOMException,Invalid=P.TypeError;
    const define=P.defineProperty,str=P.String,parse=P.parse;
    const isSafe=P.isSafeInteger,exec=P.regexpExec;
    const {Request,Controller,readXHR,progress,timer,clear,now,min,append,header,each,
        cancel,signal,requestHeaders,requestMethod,responseHeaders,responseStatus,
        responseStatusText,responseUrl}=K;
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
        s.json=null;
    }
    function stop(s) {
        const active=s.active;
        s.active=null;
        if (active) {
            clear(active.timer);
            cancel(active.controller);
        }
    }
    function fail(xhr,s,active,type) {
        if (s.active!==active) return;
        stop(s);
        reset(s);
        transition(xhr,s,4);
        fire(xhr,type);
        fire(xhr,"loadend");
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
            response=(await readXHR.send(s.request,{__proto__:null,body,credentials:s.credentials?"include":"same-origin",
                signal:signal(active.controller)})).response;
            if (s.active!==active) return;
            s.incoming=response;
            transition(xhr,s,2);
            if (s.active!==active) return;
            const size=header(responseHeaders(response),"content-length");
            if (size!==null && exec(/^[0-9]+$/,size) && isSafe(+size)) total=+size;
            result=readXHR.read(response);
        } catch (_) {
            fail(xhr,s,active,"error");
            return;
        }
        if (s.active!==active) return;
        const text=result.text,loaded=result.loaded;
        s.text=text;
        // The host delivers one bounded buffer, never partial network data.
        if (loaded) {
            transition(xhr,s,3);
            if (s.active!==active) return;
        }
        fire(xhr,"progress",loaded,total);
        if (s.active!==active) return;
        if (s.type==="json") {
            try {s.json=parse(text)} catch (_) {s.json=null}
        }
        clear(active.timer);
        s.active=null;
        transition(xhr,s,4);
        fire(xhr,"load",loaded,total);
        fire(xhr,"loadend",loaded,total);
    }
    class XMLHttpRequest extends P.EventTarget {
        constructor() {
            super();
            set(slots,this,{__proto__:null,ready:0,active:null,request:null,type:"",timeout:0,credentials:false,
                text:"",json:null,incoming:null,handlers:{__proto__:null}});
        }
        open(method,url,async=true) {
            if (arguments.length<2) throw new Invalid("Expected method and URL");
            if (!async) throw new Exception("Synchronous XHR is disabled","NotSupportedError");
            const s=state(this);
            const req=new Request(str(url),{__proto__:null,method:str(method)});
            stop(s);
            reset(s);
            s.request=req;
            if (s.ready!==1) transition(this,s,1);
        }
        setRequestHeader(name,value) {
            const s=state(this);
            opened(s);
            if (arguments.length<2) throw new Invalid("Expected name and value");
            append(requestHeaders(s.request),name,value);
        }
        send(data=null) {
            const s=state(this);
            opened(s);
            const method=requestMethod(s.request);
            const active={__proto__:null,controller:new Controller(),start:now(),timer:undefined};
            s.active=active;
            try {arm(this,s)} catch(e) {stop(s);throw e}
            fire(this,"loadstart");
            if (s.active===active) send(this,s,active,method==="GET" || method==="HEAD" ? null : data);
        }
        abort() {
            const s=state(this);
            if (s.active) fail(this,s,s.active,"abort");
            if (s.ready===4) {s.ready=0;reset(s);}
        }
        get readyState() {return state(this).ready}
        get status() {const r=state(this).incoming;return r?responseStatus(r):0}
        get statusText() {const r=state(this).incoming;return r?responseStatusText(r):""}
        get responseURL() {const r=state(this).incoming;return r?responseUrl(r):""}
        get responseType() {return state(this).type}
        set responseType(value) {
            const s=state(this);
            if (s.ready>=3) invalid();
            value=str(value);
            if (value!=="" && value!=="text" && value!=="json")
                throw new Exception("Only text and json are supported","NotSupportedError");
            s.type=value;
        }
        get responseText() {
            const s=state(this);
            if (s.type==="json") invalid();
            return s.text;
        }
        get response() {
            const s=state(this);
            return s.type==="json" ? s.json : s.text;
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
            const r=state(this).incoming;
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
    const events=["readystatechange","loadstart","progress","load","error","abort","timeout","loadend"];
    for(let i=0;i<events.length;++i){
        const type=events[i];
        define(proto,"on"+type,{__proto__:null,enumerable:true,configurable:true,
            get(){return state(this).handlers[type] ?? null},
            set(fn) {
                const h=state(this).handlers;
                if (h[type]) unlisten(this,type,h[type]);
                h[type]=typeof fn==="function" ? fn : null;
                if (h[type]) listen(this,type,h[type]);
            }
        });
    }
    share(P.global,"XMLHttpRequest",{__proto__:null,value:XMLHttpRequest,configurable:true,writable:true});
})
