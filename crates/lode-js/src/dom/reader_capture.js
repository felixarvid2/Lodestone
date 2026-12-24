(function(){
    "use strict";
    const bind=f=>Function.call.bind(f),getter=k=>bind(Object.getOwnPropertyDescriptor(Blob.prototype,k).get);
    return Object.freeze({__proto__:null,size:getter("size"),mime:getter("type"),
        Decoder:TextDecoder,decode:bind(TextDecoder.prototype.decode),construct:Reflect.construct});
})()
