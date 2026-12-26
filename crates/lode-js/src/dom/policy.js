// Same-page reports only. Only native denials reach the observer buffer.
(function(P,share,take){
    "use strict";
    const records=new P.WeakMap(),arr=()=>P.setPrototypeOf([],null),observers=arr(),history=arr();
    const read=o=>P.weakMapGet(records,o),save=(o,r)=>P.weakMapSet(records,o,r);
    const fields=P.setPrototypeOf(["documentURI","referrer","blockedURI","violatedDirective","effectiveDirective","originalPolicy","sourceFile","sample","disposition"],null);
    const numbers=P.setPrototypeOf(["statusCode","lineNumber","columnNumber"],null);
    function fill(event,init){
        const row={__proto__:null};
        for(let i=0;i<fields.length;i++){
            const k=fields[i];row[k]=P.String(init?.[k]??(k==="disposition"?"enforce":""));
        }
        for(let i=0;i<numbers.length;i++)row[numbers[i]]=init?.[numbers[i]]>>>0;
        return violations(event,row);
    }
    class SecurityPolicyViolationEvent extends P.Event{
        constructor(type,init={__proto__:null}){
            super(type,init);
            fill(this,init);
        }
    }
    const violations=P.fields(SecurityPolicyViolationEvent.prototype,["documentURI","referrer","blockedURI",
        "violatedDirective","effectiveDirective","originalPolicy","sourceFile","sample","disposition","statusCode",
        "lineNumber","columnNumber"]);
    function add(r,report){
        if((!r.types||r.types[report.type])&&r.q.length<64)r.q[r.q.length]=report;
    }
    function drain(r){
        const q=r.q;r.q=arr();const result=[];
        for(let i=0;i<q.length;i++)P.defineProperty(result,i,{__proto__:null,value:q[i],configurable:true,writable:true,enumerable:true});
        return result;
    }
    function deliver(){
        const batch=arr();
        for(let i=0;i<observers.length;i++)batch[i]=observers[i];
        for(let i=0;i<batch.length;i++){
            const o=batch[i],r=read(o);
            if(r.active&&r.q.length)try{P.reflectApply(r.fn,undefined,[drain(r),o])}catch{}
        }
    }
    class ReportingObserver{
        constructor(fn,options={}){
            if(typeof fn!=="function")throw new P.TypeError();
            const types=options.types,t=types?{__proto__:null}:null;
            if(t){let n=0;for(const k of types){if(++n>32)throw new P.RangeError();if(k==="csp-violation"||k==="deprecation")t[k]=true}}
            save(this,{__proto__:null,fn,types:t,buffered:!!options.buffered,q:arr(),active:false});
        }
        observe(){
            const r=read(this);if(r.active)return;
            if(observers.length>=32)throw new P.DOMException("Observers","QuotaExceededError");
            r.active=true;observers[observers.length]=this;
            if(r.buffered){r.buffered=false;for(let i=0;i<history.length;i++)add(r,history[i]);if(r.q.length&&P.queueMicrotask)P.queueMicrotask(deliver)}
        }
        disconnect(){
            const r=read(this);r.active=false;r.q=arr();
            for(let i=0;i<observers.length;i++)if(observers[i]===this){observers[i]=observers[observers.length-1];observers.length--;break}
        }
        takeRecords(){return drain(read(this))}
    }
    function record(type,url,body){
        const report=P.freeze({type,url,body,toJSON(){return {type:this.type,url:this.url,body:this.body}}});
        if(history.length===64){for(let j=1;j<64;j++)history[j-1]=history[j];history.length=63}
        history[history.length]=report;
        for(let j=0;j<observers.length;j++)add(read(observers[j]),report);
    }
    function flush(){
        const rows=take(),url=rows[0],referrer=rows[1];
        for(let i=2;i<rows.length;i+=9){
            const directive=rows[i],blocked=rows[i+1];
            if(directive==="deprecation"){
                record("deprecation",url,P.freeze({id:blocked,message:"Document.execCommand is deprecated.",anticipatedRemoval:null,sourceFile:null,lineNumber:null,columnNumber:null}));
                continue;
            }
            const originalPolicy=rows[i+2],sample=rows[i+3],sourceFile=rows[i+4];
            const lineNumber=rows[i+5],columnNumber=rows[i+6],statusCode=rows[i+7];
            const disposition=rows[i+8]?"report":"enforce";
            const data={__proto__:null,documentURI:url,referrer,blockedURI:blocked,
                violatedDirective:directive,effectiveDirective:directive,disposition,
                originalPolicy,sample,sourceFile,lineNumber,columnNumber,statusCode};
            const body=P.freeze({documentURL:url,referrer:data.referrer,blockedURL:blocked,effectiveDirective:directive,
                disposition,sample:sample||null,sourceFile:sourceFile||null,
                lineNumber:lineNumber||null,columnNumber:columnNumber||null,statusCode,originalPolicy});
            record("csp-violation",url,body);
            // A swapped superclass must never run on a host-initiated dispatch.
            const event=P.setPrototypeOf(new P.Event("securitypolicyviolation",{__proto__:null,bubbles:true}),
                SecurityPolicyViolationEvent.prototype);
            P.dispatchEvent(P.page,fill(event,data));
        }
        deliver();
    }
    const expose=(k,v)=>share(P.global,k,{__proto__:null,value:v,writable:true,configurable:true});
    expose("SecurityPolicyViolationEvent",SecurityPolicyViolationEvent);expose("ReportingObserver",ReportingObserver);
    share(P.global,"__lodePolicy",{__proto__:null,value:()=>flush()});
})
