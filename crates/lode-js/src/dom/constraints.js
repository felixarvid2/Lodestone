// Keep the interactive path and the public methods on the same live state.
// A form may submit through a saved stand-in even if the page hides the method.
(function(P,share,C,op,owner,snapshot,checkSubmitter){
    "use strict";
    const get=P.weakMapGet,set=P.weakMapSet,attr=P.attr,str=P.String;
    const dispatch=P.dispatchEvent,focus=C.focus,EventCtor=P.Event,Invalid=P.TypeError;
    const key={__proto__:null},validSlots=new P.WeakMap();
    function validityHost(o){
        const el=get(validSlots,o);
        if(!el)throw new Invalid("Illegal invocation");
        return el;
    }
    const flags=C.flags;
    function method(p,k,value){share(p,k,{__proto__:null,value,writable:true,configurable:true})}
    const cache=new P.WeakMap();
    class ValidityState{
        constructor(t,el){if(t!==key)throw new Invalid();set(validSlots,this,el)}
        get valid(){return !op(validityHost(this),0)}
    }
    for(let i=0;i<flags.length;i++){
        P.defineProperty(ValidityState.prototype,flags[i],{__proto__:null,configurable:true,enumerable:true,
            get:function(){return !!(op(validityHost(this),0)&(1<<i))}
        });
    }
    const validity=el=>{
        let v=get(cache,el);
        if(!v){v=new ValidityState(key,el);set(cache,el,v)}
        return v;
    };
    const validating=new P.WeakMap();
    function check(el,report,form=false,interactive=false){
        if(get(validating,el))return false;
        set(validating,el,true);
        try{
            let first=null,valid=true;
            // Obtain the bounded controls in a single walk. A listener can
            // change form ownership or append a new control between events.
            const list=form?snapshot(el):[el];
            for(let i=0;i<list.length;i++){
                const c=list[i];
                if(!op(c,1))continue;
                if(interactive)op(c,9);
                if(!op(c,0))continue;
                valid=false;
                if(dispatch(c,new EventCtor("invalid",{__proto__:null,cancelable:true}))&&!first)first=c;
            }
            if(first&&report){op(first,4);focus(first)}
            return valid;
        }finally{set(validating,el,false)}
    }
    const targets=C.targets;
    function brand(el,i){return op(el,10,i)}
    function prop(i,key,read,write){
        share(targets[i],key,{__proto__:null,enumerable:true,configurable:true,
            get:function(){return read(brand(this,i))},
            set:write?function(v){write(brand(this,i),v)}:undefined
        });
    }
    function reflect(i,key,name,bool){
        prop(i,key,el=>bool?attr(el,name)!==null:attr(el,name)??"",
            (el,v)=>{if(bool)C.toggle(el,name,!!v);else P.attribute(el,name,v)});
    }
    const input=0,textarea=1,button=3,fieldset=4,object=6,form=7;
    // The firing-submission-events flag belongs to the form, including
    // during interactive validation. Listeners can adopt it into another
    // document, so release the flag by wrapper identity in all cases.
    const submitting=new P.WeakMap();
    method(targets[form],"requestSubmit",function(submitter=null){
        const el=brand(this,form);
        if(!checkSubmitter(el,submitter)||get(submitting,el))return;
        set(submitting,el,true);
        try{
            if(attr(el,"novalidate")!==null||(submitter&&attr(submitter,"formnovalidate")!==null)||check(el,true,true,true)){
                C.request(el,submitter);
            }
        }finally{set(submitting,el,false)}
    });
    reflect(form,"noValidate","novalidate",true);
    const constraints=["min","max","step","pattern"];
    for(let i=0;i<constraints.length;i++)reflect(input,constraints[i],constraints[i],false);
    function lengthProperty(i,key,name){
        prop(i,key,el=>op(el,11,name),(el,v)=>{
            const n=v|0;
            if(n<0)throw new P.DOMException("Negative control length","IndexSizeError");
            P.attribute(el,name,n);
        });
    }
    for(let i=input;i<=textarea;i++){
        lengthProperty(i,"maxLength","maxlength");
        lengthProperty(i,"minLength","minlength");
    }
    reflect(input,"formNoValidate","formnovalidate",true);
    reflect(button,"formNoValidate","formnovalidate",true);
    for(let i=fieldset;i<=object;i++){
        prop(i,"form",el=>owner(el));
        reflect(i,"name","name",false);
    }
    reflect(fieldset,"disabled","disabled",true);
    for(let i=0;i<targets.length;i++){
        const p=targets[i];
        prop(i,"validity",validity);
        prop(i,"willValidate",el=>op(el,1));
        prop(i,"validationMessage",el=>op(el,2));
        method(p,"setCustomValidity",function(value){
            const el=brand(this,i);
            if(!arguments.length||typeof value==="symbol")throw new Invalid("Expected validation message");
            const message=str(value);
            op(el,3,message,message?512:0);
        });
        method(p,"checkValidity",function(){return check(brand(this,i),false,i===form)});
        method(p,"reportValidity",function(){return check(brand(this,i),true,i===form)});
    }
    method(P.global,"ValidityState",ValidityState);
    return P.freeze({__proto__:null,validity,check});
})
