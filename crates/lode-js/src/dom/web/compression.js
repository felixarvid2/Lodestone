(function(open,step){
    "use strict";
    const Stream=TransformStream, str=String,build=Reflect.construct;
    const enqueue=Function.call.bind(TransformStreamDefaultController.prototype.enqueue);
    function transformer(format,decode){
        const codec=open(str(format),decode);
        function send(c,last,value){
            const data=step(codec,last,value);
            if(data)enqueue(c,data);
        }
        return {__proto__:null,transform(v,c){send(c,false,v)},flush(c){send(c,true)}};
    }
    class CompressionStream{
        constructor(format){return build(Stream,[transformer(format,false),{__proto__:null},{__proto__:null,highWaterMark:1}],new.target)}
    }
    class DecompressionStream{
        constructor(format){return build(Stream,[transformer(format,true),{__proto__:null},{__proto__:null,highWaterMark:1}],new.target)}
    }
    for(const c of [CompressionStream,DecompressionStream])
        Object.defineProperty(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
})
