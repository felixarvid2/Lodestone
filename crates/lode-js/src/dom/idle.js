(function(P,expose,C,gate,remaining,hits){
    "use strict";
    const now=C.now, queue=new P.Map(), put=P.mapSet, del=P.mapDelete;
    const get=P.mapGet, each=C.each, size=C.size;
    const key={__proto__:null}, deadlines=new P.WeakMap(), set=P.weakMapSet, data=P.weakMapGet;
    function deadline(receiver){
        const s=data(deadlines,receiver);
        if(!s)throw new P.TypeError("Expected IdleDeadline");
        return s;
    }
    let next=0, period=0;
    class IdleDeadline {
        constructor(token,expired){
            if(token!==key)throw new P.TypeError("Illegal constructor");
            set(deadlines,this,{__proto__:null,expired,period});
        }
        get didTimeout(){return deadline(this).expired}
        timeRemaining(){
            const s=deadline(this);
            return s.period===period&&!s.expired?remaining():0;
        }
    }
    function requestIdleCallback(callback,options={__proto__:null}){
        if(typeof callback!=="function")throw new P.TypeError("Expected callback");
        const timeout=options?.timeout>>>0;
        if(size(queue)>=4096)throw new P.DOMException("Idle callback limit","QuotaExceededError");
        put(queue,++next,{__proto__:null,callback,due:timeout?now()+timeout:Infinity});
        gate(true);
        return next;
    }
    function cancelIdleCallback(id){del(queue,+id);gate(size(queue)>0)}
    function deliver(){
        if(!gate())return false;
        const batch=P.setPrototypeOf([],null);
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
            try{callback(new IdleDeadline(key,expired))}catch(e){try{C.log?.(e)}catch{}}
        }
        gate(size(queue)>0);
        return ran;
    }
    const api=[requestIdleCallback,cancelIdleCallback,IdleDeadline];
    for(let i=0;i<api.length;i++)
        expose(P.global,api[i].name,{__proto__:null,value:api[i],writable:true,configurable:true});
    function coordinate(value){
        const n=+value;
        // The layout host receives CSS pixels as f32. Values at the
        // halfway point above the largest finite float round to infinity.
        if(!P.isFinite(n)||n>=3.4028235677973366e38||n<=-3.4028235677973366e38)
            throw new P.TypeError("Expected finite coordinates");
        return n;
    }
    const names=["elementFromPoint","elementsFromPoint"];
    for(let i=0;i<4;i++){
        const name=names[i%2],shadow=i>1;
        expose(shadow?P.ShadowRootPrototype:P.DocumentPrototype,name,{__proto__:null,configurable:true,writable:true,value:function(x,y){
            if(arguments.length<2)throw new P.TypeError("Expected two coordinates");
            x=coordinate(x);y=coordinate(y);
            const result=(shadow?P.ownerDocument(this):this)===P.page?hits(x,y,this):[];
            return name==="elementFromPoint"?(result.length?result[0]:null):result;
        }});
    }
    return deliver;
})
