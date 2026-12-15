(function(batch,cancel){
    "use strict";
    const define=Object.defineProperty, dispatch=Function.call.bind(EventTarget.prototype.dispatchEvent);
    class PromiseRejectionEvent extends Event {
        constructor(type,init){
            super(type,init);
            if(!init||!init.promise)throw new TypeError("Promise expected");
            define(this,"promise",{__proto__:null,value:init.promise,enumerable:true});
            define(this,"reason",{__proto__:null,value:init.reason,enumerable:true});
        }
    }
    define(window,"PromiseRejectionEvent",{__proto__:null,value:PromiseRejectionEvent,configurable:true,writable:true});
    define(window,"__lodeRejections",{__proto__:null,value:function(){
        const rows=batch();
        if(!rows)return;
        for(let i=0;i<rows.length;i+=4){
            const late=rows[i+2];
            const event=new PromiseRejectionEvent(late?"rejectionhandled":"unhandledrejection",
                {__proto__:null,promise:rows[i],reason:rows[i+1],cancelable:!late});
            if(!dispatch(window,event)&&!late)cancel(rows[i+3]);
        }
    }});
})
