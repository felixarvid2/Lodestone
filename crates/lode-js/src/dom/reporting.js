// The tracker owns the batch until delivery. Do not construct host events
// through a superclass that page code can replace.
(function(P,expose,batch,cancel){
    "use strict";
    const E=P.Event, define=P.defineProperty, setProto=P.setPrototypeOf;
    function fields(event,promise,reason){
        define(event,"promise",{__proto__:null,value:promise,enumerable:true});
        define(event,"reason",{__proto__:null,value:reason,enumerable:true});
    }
    class PromiseRejectionEvent extends E {
        constructor(type,init){
            super(type,init);
            const promise=init?.promise;
            if(promise===null||typeof promise!=="object"&&typeof promise!=="function")
                throw new P.TypeError("Expected a promise object");
            setProto(this,new.target.prototype);
            fields(this,promise,init.reason);
        }
    }
    expose(P.global,"PromiseRejectionEvent",{__proto__:null,value:PromiseRejectionEvent,configurable:true,writable:true});
    return function(){
        const rows=batch();
        if(!rows)return;
        for(let i=0;i<rows.length;i+=4){
            const late=rows[i+2];
            const event=new E(late?"rejectionhandled":"unhandledrejection",{__proto__:null,cancelable:!late});
            setProto(event,PromiseRejectionEvent.prototype);
            fields(event,rows[i],rows[i+1]);
            if(!P.sendWindow(event)&&!late)cancel(rows[i+3]);
        }
    };
})
