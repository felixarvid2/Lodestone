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
        Float32Array,Float64Array,BigInt64Array,BigUint64Array,DataView];
    const arrays=proto(Uint8Array.prototype), buffer=getter(arrays,"buffer"),offset=getter(arrays,"byteOffset");
    const length=getter(arrays,"length"), view=DataView.prototype, viewBuffer=getter(view,"buffer");
    const viewOffset=getter(view,"byteOffset"), viewLength=getter(view,"byteLength");
    const boxes=[Number,String,Boolean,BigInt], unbox=boxes.map(c=>bind(c.prototype.valueOf));
    const errors=[Error,EvalError,RangeError,ReferenceError,SyntaxError,TypeError,URIError,AggregateError];
    const M=Map,S=Set,R=RegExp,D=Date,B=Blob,F=File,O=Object,Exception=DOMException,define=Object.defineProperty;
    const setProto=Object.setPrototypeOf;
    function inspect(o){
        const binary=blob(o);
        if(binary)return binary;
        // The record handed back to the writer has no prototype, so that no index accessor on
        // Array.prototype sees it while it grows.
        const p=proto(o),out=setProto([],null);
        function cap(){if(out.length>2049)throw new Exception("Collection size","QuotaExceededError")}
        if(p===M.prototype){push(out,"Map");map(o,(v,k)=>{push(out,k,v);cap()});return out}
        if(p===S.prototype){push(out,"Set");set(o,v=>{push(out,v);cap()});return out}
        if(p===D.prototype)return ["Date",time(o)];
        if(p===R.prototype){
            let f="";
            for(let i=0;i<flags.length;i++)if(flags[i][0](o))f+=flags[i][1];
            return ["RegExp",source(o),f];
        }
        for(let i=0;i<types.length;i++)if(p===types[i].prototype)
            return p===view?["View",i,viewBuffer(o),viewOffset(o),viewLength(o)]:["View",i,buffer(o),offset(o),length(o)];
        for(let i=0;i<boxes.length;i++)if(p===boxes[i].prototype)return ["Box",unbox[i](o)];
        for(let i=0;i<errors.length;i++)if(p===errors[i].prototype){
            const msg=desc(o,"message"),cause=desc(o,"cause"),list=desc(o,"errors");
            return ["Error",i,typeof msg?.value==="string"?msg.value:undefined,!!cause,cause?.value,list?.value];
        }
        return null;
    }
    return function(mode,o,tag,a){
        if(!mode)return inspect(o);
        if(mode===1){
            switch(tag){
                case "Map":return new M();
                case "Set":return new S();
                case "Date":return new D(a[0]);
                case "RegExp":return new R(a[0],a[1]);
                case "Box":return O(a[0]);
                case "Blob":return new B([a[0]],{__proto__:null,type:a[1]});
                case "File":return new F([a[0]],a[2],{__proto__:null,type:a[1],lastModified:a[3]});
                case "View":return new types[a[0]](a[1],a[2],a[3]);
                case "Error":return a[0]===7?new errors[7]([],a[1]):new errors[a[0]](a[1]);
            }
        }
        if(tag==="Map")for(let i=0;i<a.length;i+=2)put(o,a[i],a[i+1]);
        if(tag==="Set")for(let i=0;i<a.length;i++)add(o,a[i]);
        if(tag==="Error"){
            if(a[2])define(o,"cause",{__proto__:null,value:a[3],writable:true,configurable:true});
            if(a[0]===7)define(o,"errors",{__proto__:null,value:a[4],writable:true,configurable:true});
        }
    };
})
