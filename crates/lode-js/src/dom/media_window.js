(function(size){
    const define=Object.defineProperty,names=["innerWidth","innerHeight","devicePixelRatio"];
    for(let i=0;i<names.length;i++)define(globalThis,names[i],
        {__proto__:null,get:()=>size(i),set(value){
            define(globalThis,names[i],{__proto__:null,value,writable:true,enumerable:true,configurable:true});
        },enumerable:true,configurable:true});
})
