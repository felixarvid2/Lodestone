(function(op){
    const send=Function.call.bind(EventTarget.prototype.dispatchEvent),E=Event,w=globalThis;
    Object.defineProperty(w,"print",{__proto__:null,configurable:true,writable:true,value:function print(){
        if(!op(0))return;
        try{send(w,new E("beforeprint"));op(1);send(w,new E("afterprint"))}finally{op(2)}
    }})
})
