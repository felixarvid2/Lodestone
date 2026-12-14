// Async XHR uses exactly the Fetch entry point, its response filtering and
// its real abort hook. A stale completion cannot affect a reopened object.
(function (fetch, Request, Controller) {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get), set = bind(WeakMap.prototype.set);
    const dispatch = bind(EventTarget.prototype.dispatchEvent);
    const listen = bind(EventTarget.prototype.addEventListener);
    const unlisten = bind(EventTarget.prototype.removeEventListener);
    const append = bind(Headers.prototype.append), header = bind(Headers.prototype.get);
    const each = bind(Headers.prototype.forEach);
    const cancel = bind(Controller.prototype.abort);
    const signal = bind(Object.getOwnPropertyDescriptor(Controller.prototype,"signal").get);
    const EventCtor = Event, Exception = DOMException, Invalid = TypeError;
    const define = Object.defineProperty, str = String, parse = JSON.parse;
    const timer = setTimeout, clear = clearTimeout, now = performance.now, min = Math.min;
    const slots = new WeakMap(), progress = new WeakMap();
    const isSafe = Number.isSafeInteger, digits = bind(RegExp.prototype.test);
    class ProgressEvent extends EventCtor {
        constructor(type,init={}) {
            super(type,init);
            set(progress,this,{lengthComputable:!!init?.lengthComputable,
                loaded:+(init?.loaded ?? 0),total:+(init?.total ?? 0)});
        }
        get lengthComputable() {return get(progress,this).lengthComputable}
        get loaded() {return get(progress,this).loaded}
        get total() {return get(progress,this).total}
    }
    function state(xhr) {
        const s=get(slots,xhr);
        if (!s) throw new Invalid("Illegal invocation");
        return s;
    }
    function fire(xhr,type,loaded=0,total=0) {
        dispatch(xhr,new ProgressEvent(type,{loaded,total,lengthComputable:total>0}));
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
            response=await fetch(s.request,{body,credentials:s.credentials?"include":"same-origin",
                signal:signal(active.controller)});
            if (s.active!==active) return;
            s.incoming=response;
            transition(xhr,s,2);
            if (s.active!==active) return;
            const size=header(response.headers,"content-length");
            if (size!==null && digits(/^[0-9]+$/,size) && isSafe(+size)) total=+size;
            result=readXHR(response);
        } catch (_) {
            fail(xhr,s,active,"error");
            return;
        }
        if (s.active!==active) return;
        const {text,loaded}=result;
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
    class XMLHttpRequest extends EventTarget {
        constructor() {
            super();
            set(slots,this,{ready:0,active:null,request:null,type:"",timeout:0,credentials:false,
                text:"",json:null,incoming:null,handlers:Object.create(null)});
        }
        open(method,url,async=true) {
            if (arguments.length<2) throw new Invalid("Expected method and URL");
            if (!async) throw new Exception("Synchronous XHR is disabled","NotSupportedError");
            const s=state(this);
            const req=new Request(str(url),{method:str(method)});
            stop(s);
            reset(s);
            s.request=req;
            if (s.ready!==1) transition(this,s,1);
        }
        setRequestHeader(name,value) {
            const s=state(this);
            opened(s);
            if (arguments.length<2) throw new Invalid("Expected name and value");
            append(s.request.headers,name,value);
        }
        send(data=null) {
            const s=state(this);
            opened(s);
            const method=s.request.method;
            const active={controller:new Controller(),start:now(),timer:undefined};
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
        get status() {return state(this).incoming?.status ?? 0}
        get statusText() {return state(this).incoming?.statusText ?? ""}
        get responseURL() {return state(this).incoming?.url ?? ""}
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
            try {return header(r.headers,name)} catch (_) {return null}
        }
        getAllResponseHeaders() {
            const r=state(this).incoming;
            let text="";
            if (r) each(r.headers,(v,k)=>{text+=k+": "+v+"\r\n"});
            return text;
        }
    }
    const proto=XMLHttpRequest.prototype;
    const names=["UNSENT","OPENED","HEADERS_RECEIVED","LOADING","DONE"];
    for(let i=0;i<names.length;++i) {
        define(proto,names[i],{value:i,enumerable:true});
        define(XMLHttpRequest,names[i],{value:i,enumerable:true});
    }
    for (const type of ["readystatechange","loadstart","progress","load","error","abort","timeout","loadend"]) {
        define(proto,"on"+type,{enumerable:true,configurable:true,
            get(){return state(this).handlers[type] ?? null},
            set(fn) {
                const h=state(this).handlers;
                if (h[type]) unlisten(this,type,h[type]);
                h[type]=typeof fn==="function" ? fn : null;
                if (h[type]) listen(this,type,h[type]);
            }
        });
    }
    define(globalThis,"ProgressEvent",{value:ProgressEvent,configurable:true,writable:true});
    define(globalThis,"XMLHttpRequest",{value:XMLHttpRequest,configurable:true,writable:true});
})(fetch, Request, AbortController);
