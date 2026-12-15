(function(gate,remaining,hits){
    "use strict";
    const define=Object.defineProperty, bind=f=>Function.call.bind(f), now=globalThis.performance?.now??(()=>0);
    const queue=new Map(), put=bind(Map.prototype.set), del=bind(Map.prototype.delete);
    const get=bind(Map.prototype.get), each=bind(Map.prototype.forEach);
    const size=bind(Object.getOwnPropertyDescriptor(Map.prototype,"size").get);
    const bare=Object.setPrototypeOf, key={}, deadlines=new WeakMap(), set=bind(WeakMap.prototype.set), data=bind(WeakMap.prototype.get);
    let next=0, period=0;
    class IdleDeadline {
        constructor(token,expired){
            if(token!==key)throw new TypeError("Illegal constructor");
            set(deadlines,this,{__proto__:null,expired,period});
        }
        get didTimeout(){return data(deadlines,this).expired}
        timeRemaining(){
            const s=data(deadlines,this);
            return s.period===period&&!s.expired?remaining():0;
        }
    }
    function requestIdleCallback(callback,options={}){
        if(typeof callback!=="function")throw new TypeError("Expected callback");
        const timeout=options?.timeout>>>0;
        if(size(queue)>=128)throw new DOMException("Idle callback limit","QuotaExceededError");
        put(queue,++next,{__proto__:null,callback,due:timeout?now()+timeout:Infinity});
        gate(true);
        return next;
    }
    function cancelIdleCallback(id){del(queue,+id);gate(size(queue)>0)}
    define(globalThis,"__lodeIdle",{__proto__:null,value:function(){
        if(!gate())return false;
        const batch=bare([],null);
        each(queue,(_,id)=>{batch[batch.length]=id});
        period++;
        let ran=false;
        for(let i=0;i<batch.length;i++){
            const id=batch[i], s=get(queue,id);
            if(!s)continue;
            const expired=s.due<=now();
            if(!expired&&!remaining())continue;
            del(queue,id);
            ran=true;
            const callback=s.callback;
            try{callback(new IdleDeadline(key,expired))}catch(e){try{console.error(e)}catch{}}
        }
        gate(size(queue)>0);
        return ran;
    }});
    for(const f of [requestIdleCallback,cancelIdleCallback,IdleDeadline])
        define(globalThis,f.name,{__proto__:null,value:f,writable:true,configurable:true});
    const page=document;
    for(const name of ["elementFromPoint","elementsFromPoint"])
        define(Document.prototype,name,{__proto__:null,configurable:true,writable:true,value:function(x,y){
            const result=this===page?hits(+x,+y):[];
            return name==="elementFromPoint"?(result[0]??null):result;
        }});
})
