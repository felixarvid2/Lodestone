(function(op){
    "use strict";
    // Private collections are used only through methods taken before any page script.
    const weakGet=Function.call.bind(WeakMap.prototype.get),weakSet=Function.call.bind(WeakMap.prototype.set),weakHas=Function.call.bind(WeakMap.prototype.has);
    const def=Object.defineProperty,key={},handlers=new WeakMap(),str=String;
    const Type=TypeError, array=Array.isArray, create=Object.create;
    const ports=new WeakMap(), broadcasts=new WeakMap(), pairs=new WeakMap();
    function requireReceiver(map,receiver){
        if(weakHas(map,receiver))return;
        // A transferred port is constructed natively. Check its identity before
        // inspecting any transfer option, then remember the brand across close().
        if(map!==ports||!op("isPort",receiver))throw new Type("Illegal invocation");
        weakSet(ports,receiver,true);
    }
    const add=Function.call.bind(EventTarget.prototype.addEventListener);
    const remove=Function.call.bind(EventTarget.prototype.removeEventListener);
    class MessagePort extends EventTarget{
        constructor(token){if(token!==key)throw new Type("Illegal constructor");super();weakSet(ports,this,true)}
        postMessage(value,transfer=undefined){
            requireReceiver(ports,this);
            if(!arguments.length)throw new Type("Expected a message");
            op("post",this,value,array(transfer)?transfer:transfer?.transfer);
        }
        start(){requireReceiver(ports,this);op("start",this)}
        close(){requireReceiver(ports,this);op("close",this)}
    }
    class MessageChannel{
        constructor(){
            const a=new MessagePort(key),b=new MessagePort(key);
            op("open",a,b);
            weakSet(pairs,this,{__proto__:null,port1:a,port2:b});
        }
        get port1(){return pairOf(this).port1}
        get port2(){return pairOf(this).port2}
    }
    function pairOf(channel){
        const p=weakGet(pairs,channel);
        if(!p)throw new Type("Illegal invocation");
        return p;
    }
    class BroadcastChannel extends EventTarget{
        constructor(name){
            super();
            if(!arguments.length||typeof name==="symbol")throw new Type("Expected a channel name");
            name=str(name);
            weakSet(broadcasts,this,{__proto__:null,name});
            op("broadcast",this,name);
        }
        get name(){requireReceiver(broadcasts,this);return weakGet(broadcasts,this).name}
        postMessage(value){
            requireReceiver(broadcasts,this);
            if(!arguments.length)throw new Type("Expected a message");
            op("publish",this,value);
        }
        close(){requireReceiver(broadcasts,this);op("close",this)}
    }
    for(const k of ["port1","port2"])def(MessageChannel.prototype,k,{__proto__:null,enumerable:true});
    def(BroadcastChannel.prototype,"name",{__proto__:null,enumerable:true});
    for(const c of [MessagePort,BroadcastChannel]){
        const receivers=c===MessagePort?ports:broadcasts;
        for(const name of ["message","messageerror"]){
            def(c.prototype,"on"+name,{__proto__:null,configurable:true,enumerable:true,
                get(){requireReceiver(receivers,this);return weakGet(handlers,this)?.[name]??null},
                set(fn){
                    requireReceiver(receivers,this);
                    let state=weakGet(handlers,this);
                    if(!state){state=create(null);weakSet(handlers,this,state)}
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
    return [MessagePort.prototype, function(o){ return weakHas(ports, o); }];
})
