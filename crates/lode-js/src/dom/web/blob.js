(function(allocate, append, read, discard, objectURL, revokeURL, execute){
    "use strict";
    const blobs=new WeakMap(), files=new WeakMap(), bind=f=>Function.call.bind(f);
    const get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const Decode=TextDecoder, decode=bind(Decode.prototype.decode), str=String;
    const buffer=ArrayBuffer, view=buffer.isView, now=Date.now, define=Object.defineProperty;
    const min=Math.min, max=Math.max, trunc=Math.trunc, floor=Math.floor;
    const Type=TypeError;
    const only=(map,o)=>{const s=get(map,o); if(!s) throw new Type("Illegal invocation");return s};
    const lower=bind(String.prototype.toLowerCase), create=Object.create;
    const bufferOf=bind(Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype),"buffer").get);
    const exec=bind(execute),Exception=DOMException;
    const bare=Object.setPrototypeOf;
    const byteLength=bind(Object.getOwnPropertyDescriptor(buffer.prototype,"byteLength").get);
    function string(value){
        if(typeof value==="symbol")throw new Type("Expected a string");
        return str(value);
    }
    const mime=t=>{t=string(t);return exec(/[^\x20-\x7e]/,t)?"":lower(t)};
    const object=o=>o!==null&&(typeof o==="object"||typeof o==="function");
    function bufferSource(value){
        if(!object(value))return false;
        if(view(value))return true;
        try{byteLength(value);return true}catch{return false}
    }
    function initialize(target,parts,options,file,name){
        // Convert the sequence before reading the property bag. Keep references
        // to BufferSources until all getters (which can detach them) have run.
        const values=bare([],null);
        let units=0;
        if(parts!==undefined||file){
            if(!object(parts))throw new Type("Expected a sequence");
            for(const part of parts){
                if(values.length===4096)throw new Exception("Blob parts limit","QuotaExceededError");
                const existing=get(blobs,part);
                let value=existing?.data??part;
                if(!existing&&!bufferSource(part)){
                    value=string(part);
                    units+=value.length;
                    if(units>33554432)throw new Exception("Blob text limit","QuotaExceededError");
                }
                values[values.length]=value;
            }
        }
        if(file)name=string(name);
        if(options!=null&&!object(options))throw new Type("Expected a property bag");
        const mode=options?.endings,endings=mode===undefined?"transparent":string(mode);
        if(endings!=="transparent"&&endings!=="native")throw new Type("Invalid endings");
        const kind=options?.type,type=kind===undefined?"":mime(kind);
        let last;
        if(file){
            const stamp=options?.lastModified;
            last=stamp===undefined?now():trunc(+stamp)||0;
        }
        const data=allocate();
        let size=0;
        try{
            for(let i=0;i<values.length;i++)size=append(data,values[i],endings==="native");
        }catch(e){discard(data);throw e}
        set(blobs,target,{__proto__:null,data,type,size});
        if(file)set(files,target,{__proto__:null,name,last});
    }
    // [Clamp] rounds a halfway value to the nearest even integer.
    function offset(value,size){
        const n=min(size,max(-size,+value||0)),lo=floor(n),fraction=n-lo;
        const i=fraction>0.5||(fraction===0.5&&lo%2!==0)?lo+1:lo;
        return i<0?size+i:i;
    }
    class Blob {
        constructor(parts=undefined,options) {
            initialize(this,parts,options,false);
        }
        get size(){return only(blobs,this).size}
        get type(){return only(blobs,this).type}
        slice(start=0,end=undefined,type=""){
            const s=only(blobs,this);
            const a=offset(start,s.size), b=end===undefined?s.size:offset(end,s.size);
            const kind=mime(type);
            // Made without the public constructor, which would iterate a parts array and read an
            // options record with page-replaceable built-ins.
            const out=create(Blob.prototype), data=allocate();
            let size;
            try {size=append(data,s.data,a,max(a,b))} catch(e) {discard(data);throw e}
            set(blobs,out,{__proto__:null,data,type:kind,size});
            return out;
        }
        async text(){return decode(new Decode(),read(only(blobs,this).data))}
        async bytes(){return read(only(blobs,this).data)}
        async arrayBuffer(){return bufferOf(read(only(blobs,this).data))}
        get [Symbol.toStringTag](){return "Blob"}
    }
    class File {
        constructor(parts,name,options=undefined){
            if (arguments.length<2) throw new Type("Missing File arguments");
            initialize(this,parts,options,true,name);
        }
        get name(){return only(files,this).name}
        get lastModified(){return only(files,this).last}
        get [Symbol.toStringTag](){return "File"}
    }
    // Share Blob's surface without invoking a replaceable superclass between
    // argument conversion and storage initialization.
    bare(File.prototype,Blob.prototype);
    bare(File,Blob);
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
    // Private operations for structured clone, Fetch and multipart encoding.
    // Avoid exposing internal parts to a changed iterator or File superclass.
    return function(o,mode,type,name,last){
        const s=get(blobs,o),f=get(files,o);
        if(mode==="isBlob")return !!s;
        if(mode==="range")return read(only(blobs,o).data,type,name);
        if(mode==="asFile"){
            if(!s)return null;
            if(f&&name===undefined)return o;
            const out=create(File.prototype);
            set(blobs,out,s); // Immutable data shared with the source, charged once.
            set(files,out,{__proto__:null,name:name??"blob",last:f?.last??now()});
            return out;
        }
        if(mode==="fromBytes"||mode==="serializedBytes"){
            const file=name!==undefined,out=create(file?File.prototype:Blob.prototype);
            const data=allocate();
            try{
                const size=append(data,s?s.data:o);
                // Fetch and XHR have already serialized a parsed MIME type.
                // Parameter values (a multipart boundary, for example) keep case.
                // Check the byte range on restore from structured clone too.
                const kind=mode==="serializedBytes"
                    ?(exec(/[^\t\x20-\x7e\x80-\xff]/,type)?"":type):mime(type);
                set(blobs,out,{__proto__:null,data,type:kind,size});
                if(file)set(files,out,{__proto__:null,name,last});
                return out;
            }catch(e){discard(data);throw e}
        }
        if(!s)return null;
        // A number is the caller's remaining budget (multipart files), never above 16 MiB.
        const limit=typeof mode==="number"?min(max(mode,0),16777216):16777216;
        if(s.size>limit)throw new Exception("Clone size limit","QuotaExceededError");
        const bytes=bufferOf(read(s.data));
        return f?["File",bytes,s.type,f.name,f.last]:["Blob",bytes,s.type];
    };
})
