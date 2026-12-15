(function(op){
    "use strict";
    const def=Object.defineProperty,key={},handlers=new WeakMap(),str=String;
    const add=Function.call.bind(EventTarget.prototype.addEventListener);
    const remove=Function.call.bind(EventTarget.prototype.removeEventListener);
    class MessagePort extends EventTarget{
        constructor(token){if(token!==key)throw new TypeError("Illegal constructor");super()}
        postMessage(value,transfer){
            op("post",this,value,Array.isArray(transfer)?transfer:transfer?.transfer);
        }
        start(){op("start",this)}
        close(){op("close",this)}
    }
    class MessageChannel{
        constructor(){
            const a=new MessagePort(key),b=new MessagePort(key);
            op("open",a,b);
            def(this,"port1",{__proto__:null,value:a,enumerable:true});def(this,"port2",{__proto__:null,value:b,enumerable:true});
        }
    }
    class BroadcastChannel extends EventTarget{
        constructor(name){
            super();name=str(name);
            op("broadcast",this,name);
            def(this,"name",{__proto__:null,value:name,enumerable:true});
        }
        postMessage(value){op("publish",this,value)}
        close(){op("close",this)}
    }
    for(const c of [MessagePort,BroadcastChannel]){
        for(const name of ["message","messageerror"]){
            def(c.prototype,"on"+name,{__proto__:null,configurable:true,enumerable:true,
                get(){return handlers.get(this)?.[name]??null},
                set(fn){
                    let state=handlers.get(this);
                    if(!state){state=Object.create(null);handlers.set(this,state)}
                    if(state[name])remove(this,name,state[name]);
                    state[name]=typeof fn==="function"?fn:null;
                    if(state[name]){
                        add(this,name,fn);
                        if(c===MessagePort&&name==="message")op("start",this);
                    }
                }
            });
        }
    }
    for(const c of [MessagePort,MessageChannel,BroadcastChannel])
        def(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    return MessagePort.prototype;
})
