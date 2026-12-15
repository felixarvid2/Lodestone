// Installed lazily with streams.js (lazy.rs): `C` is its record, `Stream` its TransformStream.
(function(C,share,Stream,open,step){
    "use strict";
    const str=C.String;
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
    share(C.global,"CompressionStream",{__proto__:null,value:CompressionStream,writable:true,configurable:true});
    share(C.global,"DecompressionStream",{__proto__:null,value:DecompressionStream,writable:true,configurable:true});
})
