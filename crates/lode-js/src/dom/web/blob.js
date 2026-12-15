(function(allocate, append, read, discard, objectURL, revokeURL){
    "use strict";
    const blobs=new WeakMap(), files=new WeakMap(), bind=f=>Function.call.bind(f);
    const get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const Decode=TextDecoder, decode=bind(Decode.prototype.decode), str=String;
    const buffer=ArrayBuffer, view=buffer.isView, now=Date.now, define=Object.defineProperty;
    const min=Math.min, max=Math.max, trunc=Math.trunc, integer=n=>trunc(+n)||0;
    const only=(map,o)=>{const s=get(map,o); if(!s) throw new TypeError("Illegal invocation");return s};
    const lower=bind(String.prototype.toLowerCase), create=Object.create;
    const mime=t=>{t=str(t);return /[^\x20-\x7e]/.test(t)?"":lower(t)};
    class Blob {
        constructor(parts=[],options={}) {
            if (parts===null || typeof parts!=="object") throw new TypeError("Expected a sequence");
            const endings=str(options?.endings??"transparent");
            if (endings!=="transparent" && endings!=="native") throw new TypeError("Invalid endings");
            const data=allocate(), type=mime(options?.type??"");
            let size=0,count=0;
            try {
                for(const part of parts){
                    if (++count>4096) throw new DOMException("Blob parts limit","QuotaExceededError");
                    const existing=get(blobs,part);
                    let value=existing?.data??part;
                    if (!existing && !(part instanceof buffer) && !view(part)){
                        value=str(part);
                        if (endings==="native") value=value.replace(/\r\n?/g,"\n");
                    }
                    size=append(data,value);
                }
            } catch(e) {discard(data);throw e}
            set(blobs,this,{__proto__:null,data,type,size});
        }
        get size(){return only(blobs,this).size}
        get type(){return only(blobs,this).type}
        slice(start=0,end=undefined,type=""){
            const s=only(blobs,this), relative=n=>n<0?max(s.size+n,0):min(n,s.size);
            const a=relative(integer(start)), b=end===undefined?s.size:relative(integer(end));
            // Made without the public constructor, which would iterate a parts array and read an
            // options record with page-replaceable built-ins.
            const out=create(Blob.prototype), data=allocate();
            let size;
            try {size=append(data,s.data,a,max(a,b))} catch(e) {discard(data);throw e}
            set(blobs,out,{__proto__:null,data,type:mime(type),size});
            return out;
        }
        async text(){return decode(new Decode(),read(only(blobs,this).data))}
        async bytes(){return read(only(blobs,this).data)}
        async arrayBuffer(){return read(only(blobs,this).data).buffer}
        get [Symbol.toStringTag](){return "Blob"}
    }
    class File extends Blob {
        constructor(parts,name,options={}){
            if (arguments.length<2) throw new TypeError("Missing File arguments");
            super(parts,options);
            const last=options?.lastModified;
            set(files,this,{__proto__:null,name:str(name),last:last===undefined?now():integer(last)});
        }
        get name(){return only(files,this).name}
        get lastModified(){return only(files,this).last}
        get [Symbol.toStringTag](){return "File"}
    }
    for (const ctor of [Blob,File]) define(globalThis,ctor.name,{__proto__:null,value:ctor,writable:true,configurable:true});
    // The core store decides origin, caps and revocation; these only pass the bytes.
    define(URL,"createObjectURL",{__proto__:null,value:function createObjectURL(obj){
        if (arguments.length<1) throw new TypeError("Missing argument");
        const s=only(blobs,obj);
        return objectURL(s.data,s.type);
    },writable:true,configurable:true});
    define(URL,"revokeObjectURL",{__proto__:null,value:function revokeObjectURL(url){
        if (arguments.length<1) throw new TypeError("Missing argument");
        revokeURL(str(url));
    },writable:true,configurable:true});
    // Only the native multipart encoder requests the upload budget.
    return function(o,upload=false){
        const s=get(blobs,o), f=get(files,o);
        if(!s)return null;
        if(s.size>(upload===true?1048576:65536))throw new DOMException("Clone size limit","QuotaExceededError");
        return f?["File",read(s.data).buffer,s.type,f.name,f.last]:["Blob",read(s.data).buffer,s.type];
    };
})
