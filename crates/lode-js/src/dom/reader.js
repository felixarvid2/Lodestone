// Installed on demand. Only the private Blob byte hook supplies data.
// XHR reaches progressEvent through the same per-realm installation.
(function(P,share,K,base64,blob,binary,charset,handler){
    "use strict";
    const slots=new P.WeakMap(), progress=new P.WeakMap();
    const get=P.weakMapGet, set=P.weakMapSet;
    const dispatch=P.dispatchEvent, EventCtor=P.Event, define=P.defineProperty;
    const size=K.size, mime=K.mime, Decode=K.Decoder, decode=K.decode;
    const Exception=P.DOMException, construct=K.construct;
    const queue=P.queueMicrotask??(async f=>{await 0;f()});
    function count(value){
        const n=value===undefined?0:+value;
        if(!P.isFinite(n))throw new P.TypeError("Expected finite progress");
        return n;
    }
    class ProgressEvent extends EventCtor {
        constructor(type,init={}) {
            if(!arguments.length)throw new P.TypeError("Expected event type");
            super(type,init);
            set(progress,this,{__proto__:null,lengthComputable:!!init?.lengthComputable,
                loaded:count(init?.loaded),total:count(init?.total)});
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
    function decoder(buffer,file,encoding){
        // File API packaging uses BOM sniffing even when a caller has
        // supplied a different label. The decoder removes the BOM once.
        const bytes=new P.Uint8Array(buffer);
        if(bytes[0]===0xef&&bytes[1]===0xbb&&bytes[2]===0xbf)return new Decode();
        if(bytes[0]===0xff&&bytes[1]===0xfe)return new Decode("utf-16le");
        if(bytes[0]===0xfe&&bytes[1]===0xff)return new Decode("utf-16be");
        if(encoding!==undefined){
            try{return new Decode(encoding)}catch{}
        }
        try{return new Decode(charset(mime(file)))}catch{return new Decode()}
    }
    function start(r,file,mode,encoding){
        const s=state(r), total=size(file);
        if(encoding!==undefined){
            if(typeof encoding==="symbol")throw new P.TypeError("Expected an encoding label");
            encoding=P.String(encoding);
        }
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
                    s.result=decode(decoder(buffer,file,encoding),buffer);
                }else if(mode==="binary"){
                    s.result=binary(buffer);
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
        constructor(){super();set(slots,this,{__proto__:null,ready:0,id:0,result:null,error:null})}
        get readyState(){return state(this).ready}
        get result(){return state(this).result}
        get error(){return state(this).error}
        readAsText(blob,encoding=undefined){start(this,blob,"text",encoding)}
        readAsBinaryString(blob){start(this,blob,"binary")}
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
            get(){state(this);return handler(this,type)},
            set(fn){state(this);handler(this,type,fn)}
        });
    }
    share(P.global,"FileReader",{__proto__:null,value:FileReader,writable:true,configurable:true});
    share(P.global,"ProgressEvent",{__proto__:null,value:ProgressEvent,writable:true,configurable:true});
    return progressEvent;
})
