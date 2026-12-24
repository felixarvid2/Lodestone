(function(size){
    const names=["innerWidth","innerHeight","devicePixelRatio"];
    for(let i=0;i<names.length;i++)Object.defineProperty(globalThis,names[i],
        {__proto__:null,get:()=>size(i),enumerable:true,configurable:true});
})
