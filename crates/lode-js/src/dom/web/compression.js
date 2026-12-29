// Installed lazily with streams.js (lazy.rs): `C` is its record, `Stream` its TransformStream, `sides`
// what gives both ends of one and `enqueue` its controller's enqueue (uncurried).
(function(C,share,Stream,sides,enqueue,open,step){
    "use strict";
    const str=C.String,build=C.construct;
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
        get readable(){return sides(this).readable}
        get writable(){return sides(this).writable}
    }
    class DecompressionStream{
        constructor(format){return build(Stream,[transformer(format,true),{__proto__:null},{__proto__:null,highWaterMark:1}],new.target)}
        get readable(){return sides(this).readable}
        get writable(){return sides(this).writable}
    }
    share(C.global,"CompressionStream",{__proto__:null,value:CompressionStream,writable:true,configurable:true});
    share(C.global,"DecompressionStream",{__proto__:null,value:DecompressionStream,writable:true,configurable:true});
})
