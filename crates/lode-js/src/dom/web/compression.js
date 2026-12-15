(function(open,step){
    "use strict";
    const Stream=TransformStream, str=String;
    function transformer(format,decode){
        const codec=open(str(format),decode);
        function send(c,last,value){
            const data=step(codec,last,value);
            if(data)c.enqueue(data);
        }
        return {transform(v,c){send(c,false,v)},flush(c){send(c,true)}};
    }
    class CompressionStream extends Stream{
        constructor(format){super(transformer(format,false),{},{highWaterMark:1})}
    }
    class DecompressionStream extends Stream{
        constructor(format){super(transformer(format,true),{},{highWaterMark:1})}
    }
    for(const c of [CompressionStream,DecompressionStream])
        Object.defineProperty(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
})
