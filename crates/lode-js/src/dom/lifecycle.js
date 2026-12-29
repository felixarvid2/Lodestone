(function(meta){
    "use strict";
    const def=Object.defineProperty,str=String;
    def(globalThis,"name",{__proto__:null,get(){return meta()},set(v){meta(str(v))},enumerable:true,configurable:true});
    const date=new Date(meta(true)??Date.now()),pad=n=>str(n).padStart(2,"0");
    const stamp=pad(date.getMonth()+1)+"/"+pad(date.getDate())+"/"+str(date.getFullYear()).padStart(4,"0")+" "+
        pad(date.getHours())+":"+pad(date.getMinutes())+":"+pad(date.getSeconds());
    def(Document.prototype,"lastModified",{__proto__:null,get(){return stamp},enumerable:true,configurable:true});
})
