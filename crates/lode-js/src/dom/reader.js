// Installed on demand. Only the private Blob byte hook supplies data.
// XHR reaches progressEvent through the same per-realm installation.
(function(P,share,K,base64,blob){
    "use strict";
    const slots=new P.WeakMap(), progress=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet;
    const dispatch=P.dispatchEvent, EventCtor=P.Event, define=P.defineProperty;
    const size=K.size, mime=K.mime, Decode=K.Decoder, decode=K.decode;
    const Exception=P.DOMException, construct=K.construct;
    const queue=P.queueMicrotask??(async f=>{await 0;f()});
    class ProgressEvent extends EventCtor {
        constructor(type,init={}) {
            super(type,init);
            set(progress,this,{__proto__:null,lengthComputable:!!init?.lengthComputable,
                loaded:+(init?.loaded ?? 0),total:+(init?.total ?? 0)});
        }
        get lengthComputable() {return get(progress,this).lengthComputable}
        get loaded() {return get(progress,this).loaded}
        get total() {return get(progress,this).total}
    }

    // The events the bindings fire are made by the original Event constructor, so that a parent
    // the page swaps under ProgressEvent never runs, and get no init record.
    function progressEvent(type,loaded=0,total=0){
        const event=construct(EventCtor,[type],ProgressEvent);
        set(progress,event,{__proto__:null,lengthComputable:total>0,loaded,total});
        return event;
    }
    function state(reader){
        const s=get(slots,reader);
        if (!s) throw new P.TypeError("Illegal invocation");
        return s;
    }
    function fire(reader,type,loaded=0,total=0){
        dispatch(reader,progressEvent(type,loaded,total));
    }
    function start(r,file,mode,encoding){
        const s=state(r), total=size(file);
        if(s.ready===1) throw new Exception("Already reading","InvalidStateError");
        s.ready=1; s.result=s.error=null;
        const id=++s.id;
        // A listener can abort and start another read, including at loadstart.
        queue(()=>{
            if(s.id!==id)return;
            fire(r,"loadstart",0,total);
            if(s.id!==id)return;
            fire(r,"progress",total,total);
            if(s.id!==id)return;
            try{
                const buffer=blob(file,true)[1];
                if(mode==="text"){
                    let decoder;
                    try{decoder=new Decode(encoding)}catch{decoder=new Decode()}
                    s.result=decode(decoder,buffer);
                }else if(mode==="url"){
                    s.result="data:"+(mime(file)||"application/octet-stream")+";base64,"+base64(buffer);
                }else s.result=buffer;
            }catch(e){s.error=new Exception("Read failed","NotReadableError")}
            s.ready=2;
            fire(r,s.error?"error":"load",total,total);
            if(s.id===id)fire(r,"loadend",total,total);
        });
    }
    class FileReader extends P.EventTarget{
        constructor(){super();set(slots,this,{__proto__:null,ready:0,id:0,result:null,error:null,handlers:{__proto__:null}})}
        get readyState(){return state(this).ready}
        get result(){return state(this).result}
        get error(){return state(this).error}
        readAsText(blob,encoding){start(this,blob,"text",encoding===undefined?undefined:P.String(encoding))}
        readAsArrayBuffer(blob){start(this,blob,"buffer")}
        readAsDataURL(blob){start(this,blob,"url")}
        abort(){
            const s=state(this);
            s.result=null;
            if(s.ready!==1)return;
            s.ready=2;
            const id=++s.id;
            fire(this,"abort");
            if(s.id===id)fire(this,"loadend");
        }
    }
    const names=["EMPTY","LOADING","DONE"];
    for(let i=0;i<names.length;i++){
        const d={__proto__:null,value:i,enumerable:true};
        define(FileReader,names[i],d);define(FileReader.prototype,names[i],d);
    }
    const types=["loadstart","progress","load","error","abort","loadend"];
    for(let i=0;i<types.length;i++){
        const type=types[i];
        define(FileReader.prototype,"on"+type,{__proto__:null,configurable:true,enumerable:true,
            get(){return state(this).handlers[type]??null},
            set(fn){
                const h=state(this).handlers;
                if(h[type])P.removeEventListener(this,type,h[type]);
                h[type]=typeof fn==="function"?fn:null;
                if(h[type])P.addEventListener(this,type,fn);
            }
        });
    }
    share(P.global,"FileReader",{__proto__:null,value:FileReader,writable:true,configurable:true});
    share(P.global,"ProgressEvent",{__proto__:null,value:ProgressEvent,writable:true,configurable:true});
    return progressEvent;
})
