(function(meta){
    "use strict";
    const def=Object.defineProperty,str=String;
    def(globalThis,"name",{__proto__:null,get(){return meta()},set(v){meta(str(v))},enumerable:true,configurable:true});
    const date=new Date(meta(true)??Date.now()),pad=n=>str(n).padStart(2,"0");
    const stamp=pad(date.getUTCMonth()+1)+"/"+pad(date.getUTCDate())+"/"+str(date.getUTCFullYear()).padStart(4,"0")+" "+
        pad(date.getUTCHours())+":"+pad(date.getUTCMinutes())+":"+pad(date.getUTCSeconds());
    def(Document.prototype,"lastModified",{__proto__:null,get(){return stamp},enumerable:true,configurable:true});
})
