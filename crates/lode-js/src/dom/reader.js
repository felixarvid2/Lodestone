(function(base64){
    "use strict";
    const bind=f=>Function.call.bind(f), slots=new WeakMap(), progress=new WeakMap();
    const get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const dispatch=bind(EventTarget.prototype.dispatchEvent), EventCtor=Event, define=Object.defineProperty;
    const bytes=bind(Blob.prototype.arrayBuffer), size=bind(Object.getOwnPropertyDescriptor(Blob.prototype,"size").get);
    const mime=bind(Object.getOwnPropertyDescriptor(Blob.prototype,"type").get), Decode=TextDecoder;
    const decode=bind(Decode.prototype.decode), Exception=DOMException, construct=Reflect.construct;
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
        if (!s) throw new TypeError("Illegal invocation");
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
        bytes(file).then(buffer=>{
            if(s.id!==id)return;
            fire(r,"loadstart",0,total);
            if(s.id!==id)return;
            fire(r,"progress",total,total);
            if(s.id!==id)return;
            try{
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
    class FileReader extends EventTarget{
        constructor(){super();set(slots,this,{__proto__:null,ready:0,id:0,result:null,error:null,handlers:{__proto__:null}})}
        get readyState(){return state(this).ready}
        get result(){return state(this).result}
        get error(){return state(this).error}
        readAsText(blob,encoding){start(this,blob,"text",encoding===undefined?undefined:String(encoding))}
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
    for(const [name,value] of [["EMPTY",0],["LOADING",1],["DONE",2]])
        for(const target of [FileReader,FileReader.prototype])define(target,name,{__proto__:null,value,enumerable:true});
    for(const type of ["loadstart","progress","load","error","abort","loadend"])
        define(FileReader.prototype,"on"+type,{__proto__:null,configurable:true,enumerable:true,
            get(){return state(this).handlers[type]??null},
            set(fn){
                const h=state(this).handlers;
                if(h[type])this.removeEventListener(type,h[type]);
                h[type]=typeof fn==="function"?fn:null;
                if(h[type])this.addEventListener(type,fn);
            }
        });
    for(const ctor of [FileReader,ProgressEvent])define(globalThis,ctor.name,{__proto__:null,value:ctor,writable:true,configurable:true});
    define(globalThis,"__lodeProgressEvent",{__proto__:null,value:progressEvent});
})
