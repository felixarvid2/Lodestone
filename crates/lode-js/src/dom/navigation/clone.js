// The writer stores only scalar fields and graph indices, never realm objects.
// Capture the intrinsics before a script can replace their methods.
(function(blob){
    "use strict";
    const bind=f=>Function.call.bind(f), proto=Object.getPrototypeOf, desc=Object.getOwnPropertyDescriptor;
    const getter=(o,k)=>bind(desc(o,k).get), push=bind(Array.prototype.push);
    const map=bind(Map.prototype.forEach),set=bind(Set.prototype.forEach);
    const add=bind(Set.prototype.add),put=bind(Map.prototype.set);
    const time=bind(Date.prototype.getTime), source=getter(RegExp.prototype,"source");
    const flags=[];
    for(const [k,v] of [["hasIndices","d"],["global","g"],["ignoreCase","i"],["multiline","m"],
        ["dotAll","s"],["unicode","u"],["unicodeSets","v"],["sticky","y"]])
        if(desc(RegExp.prototype,k))push(flags,[getter(RegExp.prototype,k),v]);
    const types=[Uint8Array,Int8Array,Uint8ClampedArray,Uint16Array,Int16Array,Uint32Array,Int32Array,
        Float32Array,Float64Array,BigInt64Array,BigUint64Array,
        ...typeof Float16Array==="function"?[Float16Array]:[],DataView];
    const arrays=proto(Uint8Array.prototype), buffer=getter(arrays,"buffer"),offset=getter(arrays,"byteOffset");
    const length=getter(arrays,"length"), view=DataView.prototype, viewBuffer=getter(view,"buffer");
    const viewOffset=getter(view,"byteOffset"), viewLength=getter(view,"byteLength");
    const boxes=[Number,String,Boolean,BigInt], unbox=boxes.map(c=>bind(c.prototype.valueOf));
    const errors=[Error,EvalError,RangeError,ReferenceError,SyntaxError,TypeError,URIError,AggregateError];
    const M=Map,S=Set,R=RegExp,D=Date,O=Object,Exception=DOMException,define=Object.defineProperty;
    const names=errors.map(e=>e.name),isError=Error.isError,stack=getter(Error.prototype,"stack");
    const domName=getter(Exception.prototype,"name"),domMessage=getter(Exception.prototype,"message");
    const typeName=getter(arrays,Symbol.toStringTag);
    // Each throws for an object without the data that makes it one of the kind.
    const sized=getter(M.prototype,"size"),counted=getter(S.prototype,"size");
    const brands=[["Map",sized],["Set",counted],["Date",time],["RegExp",source],
        ["Exception",domName]].concat(boxes.map((c,i)=>["Box",unbox[i]]));
    const arrayNames=types.map(t=>t.name);
    const setProto=Object.setPrototypeOf;
    // What `o` is by the data it holds: a changed prototype or a subclass makes no difference.
    function kind(o){
        for(let i=0;i<brands.length;i++)try{brands[i][1](o);return brands[i][0]}catch{}
        return isError(o)?"Error":null;
    }
    function inspect(lent,o,ordinary,moved){
        const binary=blob(o);
        if(binary)return binary;
        if(ordinary){
            const module=lent?.handleOf?.(o);
            if(module)return ["Module",module];
            if(module===null)throw new Exception("A WebAssembly object cannot be cloned","DataCloneError");
            const key=lent?.keyOf?.(o);
            if(key)return key;
            const canvas=lent?.canvasOf?.(o,moved);
            if(canvas)return canvas;
            const r=lent?.imageOf?.(o),d=r?.data;
            return d?["ImageData",buffer(d),offset(d),length(d),r.width,r.height]:null;
        }
        // The record handed back to the writer has no prototype, so that no index accessor on
        // Array.prototype sees it while it grows.
        const tag=typeName(o),out=setProto([],null);
        if(tag){
            for(let i=0;i<types.length;i++)if(arrayNames[i]===tag)return ["View",i,buffer(o),offset(o),length(o)];
            return null;
        }
        let view=true;
        try{viewBuffer(o)}catch{view=false}
        if(view)return ["View",types.length-1,viewBuffer(o),viewOffset(o),viewLength(o)];
        const k=kind(o);
        function cap(){if(out.length>524289)throw new Exception("Collection size","QuotaExceededError")}
        if(k==="Map"){push(out,"Map");map(o,(v,k)=>{push(out,k,v);cap()});return out}
        if(k==="Set"){push(out,"Set");set(o,v=>{push(out,v);cap()});return out}
        if(k==="Date")return ["Date",time(o)];
        if(k==="RegExp"){
            let f="";
            for(let i=0;i<flags.length;i++)if(flags[i][0](o))f+=flags[i][1];
            return ["RegExp",source(o),f];
        }
        if(k==="Box")for(let i=0;i<boxes.length;i++)try{return ["Box",unbox[i](o)]}catch{}
        if(k==="Exception")return ["Exception",domMessage(o),domName(o)];
        if(k==="Error"){
            const name=o.name;
            let i=names.length-1;
            while(i>0&&names[i]!==name)i--;
            const msg=desc(o,"message"),cause=desc(o,"cause"),list=desc(o,"errors"),trace=stack(o);
            return ["Error",i,typeof msg?.value==="string"?msg.value:undefined,!!cause,cause?.value,
                i===7?list?.value:undefined,typeof trace==="string"?trace:undefined];
        }
        return null;
    }
    return function(lent,mode,o,tag,a){
        if(!mode)return inspect(lent,o,tag,a);
        // The transfer list: whether `o` is an object of a lazy binding that can move, and its move.
        if(mode===3)return lent?.movable?.(o)??false;
        if(mode===4)return lent.move(o);
        if(mode===1){
            switch(tag){
                case "Map":return new M();
                case "Set":return new S();
                case "Date":return new D(a[0]);
                case "RegExp":return new R(a[0],a[1]);
                case "Box":return O(a[0]);
                case "Blob":return blob(a[0],"serializedBytes",a[1]);
                case "File":return blob(a[0],"serializedBytes",a[1],a[2],a[3]);
                case "View":return new types[a[0]](a[1],a[2],a[3]);
                case "Exception":return new Exception(a[0],a[1]);
                case "ImageData":
                    if(!lent)throw new Exception("No ImageData here","DataCloneError");
                    lent.canvas();
                    return new lent.ImageData(new types[2](a[0],a[1],a[2]),a[3],a[4]);
                case "ImageBitmap":
                case "OffscreenCanvas":
                    if(!lent?.canvas)throw new Exception("No canvas here","DataCloneError");
                    lent.canvas();
                    return tag==="ImageBitmap"?lent.bitmapFrom(a[0],a[1],a[2]):new lent.OffscreenCanvas(a[0],a[1]);
                case "CryptoKey":
                    if(!lent?.crypto)throw new Exception("No Web Crypto here","DataCloneError");
                    lent.crypto();
                    return lent.keyFrom(a[0],a[1],a[2],a[3],a[4],a[5],a[6],a[7]);
                case "Module":
                    if(!lent?.wasm)throw new Exception("No WebAssembly here","DataCloneError");
                    lent.wasm();
                    return lent.moduleOf(a[0]);
                case "Error":return a[0]===7?new errors[7]([],a[1]):new errors[a[0]](a[1]);
            }
        }
        if(tag==="Map")for(let i=0;i<a.length;i+=2)put(o,a[i],a[i+1]);
        if(tag==="Set")for(let i=0;i<a.length;i++)add(o,a[i]);
        if(tag==="Error"){
            if(a[5]!==undefined)define(o,"stack",{__proto__:null,value:a[5],writable:true,configurable:true});
            if(a[2])define(o,"cause",{__proto__:null,value:a[3],writable:true,configurable:true});
            if(a[0]===7)define(o,"errors",{__proto__:null,value:a[4],writable:true,configurable:true});
        }
    };
})
