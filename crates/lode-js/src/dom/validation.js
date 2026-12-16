// Called before the custom element registry is exposed. Control data used by
// submission and selectors lives in the document, not on script-settable fields.
(function(op,owner,collection){
    "use strict";
    // Private collections are used only through methods taken before any page script.
    const weakSetHas=Function.call.bind(WeakSet.prototype.has),weakSetAdd=Function.call.bind(WeakSet.prototype.add),weakSetDelete=Function.call.bind(WeakSet.prototype.delete);
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), str=String, E=DOMException, bare=Object.setPrototypeOf;
    const get=bind(WeakMap.prototype.get),set=bind(WeakMap.prototype.set);
    const attr=bind(Element.prototype.getAttribute),dispatch=bind(EventTarget.prototype.dispatchEvent);
    const focus=bind(HTMLElement.prototype.focus), EventCtor=Event;
    const Invalid=TypeError, apply=Reflect.apply;
    const contains=bind(Node.prototype.contains);
    const connected=bind(Object.getOwnPropertyDescriptor(Node.prototype,"isConnected").get);
    const slots=new WeakMap(), hosts=new WeakMap(), controls=bare([],null), key={__proto__:null};
    const validSlots=new WeakMap(),stateSlots=new WeakMap();
    function requireSlot(table,o){
        const value=get(table,o);
        if(!value)throw new Invalid("Illegal invocation");
        return value;
    }
    const internalsHost=o=>requireSlot(slots,o);
    const validityHost=o=>requireSlot(validSlots,o);
    const states=o=>requireSlot(stateSlots,o);
    const flags=["valueMissing","typeMismatch","patternMismatch","tooLong","tooShort","rangeUnderflow","rangeOverflow","stepMismatch","badInput","customError"];
    function prop(p,k,read,write){def(p,k,{__proto__:null,get:read,set:write,configurable:true,enumerable:true})}
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true})}
    function fail(name){throw new E(name,name)}
    const cache=new WeakMap();
    class ValidityState{
        constructor(t,el){if(t!==key)throw new Invalid();set(validSlots,this,el)}
        get valid(){return !op(validityHost(this),0)}
    }
    flags.forEach((name,i)=>prop(ValidityState.prototype,name,function(){return !!(op(validityHost(this),0)&(1<<i))}));
    const validity=el=>{
        let v=get(cache,el);
        if(!v){v=new ValidityState(key,el);set(cache,el,v)}
        return v;
    };
    const validating=new WeakSet();
    function check(el,report,form=false,interactive=false){
        if(weakSetHas(validating,el))return false;
        weakSetAdd(validating,el);
        try{
            let first=null,valid=true;
            // A snapshot, without prototype: invalid event listeners may change the form.
            const list=bare([],null);
            if(form){const all=collection(el,0),n=all.length;for(let i=0;i<n;i++)list[i]=all[i];}
            else list[0]=el;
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
        }finally{weakSetDelete(validating,el)}
    }
    const form=HTMLFormElement.prototype,input=HTMLInputElement.prototype;
    const request=bind(form.requestSubmit);
    method(form,"requestSubmit",function(button){
        if(button!=null){
            if(!(button instanceof HTMLInputElement||button instanceof HTMLButtonElement)||(button.type!=="submit"&&button.type!=="image"))throw new Invalid("Expected submit button");
            if(owner(button)!==this)fail("NotFoundError");
        }
        if(attr(this,"novalidate")!==null||(button&&attr(button,"formnovalidate")!==null)||check(this,true,true,true))request(this,button);
    });
    function reflect(p,k,name,bool){
        prop(p,k,function(){return bool?attr(this,name)!==null:attr(this,name)??""},function(v){
            if(bool)this.toggleAttribute(name,!!v);else this.setAttribute(name,v)
        });
    }
    reflect(form,"noValidate","novalidate",true);
    for(const k of ["min","max","step","pattern"])reflect(input,k,k,false);
    for(const p of [input,HTMLTextAreaElement.prototype]){
        for(const k of ["maxLength","minLength"]){
            const name=k.toLowerCase();
            prop(p,k,function(){return attr(this,name)===null?-1:+attr(this,name)},function(v){if(v<0)fail("IndexSizeError");this.setAttribute(name,v|0)});
        }
    }
    for(const p of [input,HTMLButtonElement.prototype])reflect(p,"formNoValidate","formnovalidate",true);
    for(const ctor of [HTMLFieldSetElement,HTMLOutputElement,HTMLObjectElement]){
        prop(ctor.prototype,"form",function(){return owner(this)});
        reflect(ctor.prototype,"name","name",false);
    }
    reflect(HTMLFieldSetElement.prototype,"disabled","disabled",true);
    for(const ctor of [HTMLInputElement,HTMLTextAreaElement,HTMLSelectElement,HTMLButtonElement,HTMLFieldSetElement,HTMLOutputElement,HTMLObjectElement,HTMLFormElement]){
        const p=ctor.prototype;
        prop(p,"validity",function(){return validity(this)});
        prop(p,"willValidate",function(){return op(this,1)});
        prop(p,"validationMessage",function(){return op(this,2)});
        method(p,"setCustomValidity",function(value){value=str(value);op(this,3,value,value?512:0)});
        method(p,"checkValidity",function(){return check(this,false,p===form)});
        method(p,"reportValidity",function(){return check(this,true,p===form)});
    }
    function host(o){
        const el=internalsHost(o);
        if(!get(hosts,el)?.associated)fail("NotSupportedError");
        return el;
    }
    // A Web IDL setlike object, with its backing Set private. Borrowed
    // Set methods cannot insert names without updating :state() and its quota.
    const NativeSet=Set, proto=NativeSet.prototype;
    const add=bind(proto.add), remove=bind(proto.delete), has=bind(proto.has);
    const clear=bind(proto.clear), each=bind(proto.forEach);
    const values=bind(proto.values), pairs=bind(proto.entries);
    const sizeOf=bind(Object.getOwnPropertyDescriptor(proto,"size").get);
    class CustomStateSet{
        constructor(t,el){
            if(t!==key)throw new Invalid("Illegal constructor");
            set(stateSlots,this,{__proto__:null,el,names:new NativeSet()});
        }
        get size(){return sizeOf(states(this).names)}
        has(value){return has(states(this).names,str(value))}
        add(value){
            const s=states(this),name=str(value);
            op(s.el,7,name,true);
            add(s.names,name);
            return this;
        }
        delete(value){
            const s=states(this),name=str(value);
            if(!has(s.names,name))return false;
            op(s.el,7,name,false);
            return remove(s.names,name);
        }
        clear(){
            const s=states(this);
            each(s.names,name=>op(s.el,7,name,false));
            clear(s.names);
        }
        entries(){return pairs(states(this).names)}
        values(){return values(states(this).names)}
        forEach(callback,receiver){
            const s=states(this);
            if(typeof callback!=="function")throw new Invalid("Expected callback");
            each(s.names,name=>apply(callback,receiver,[name,name,this]));
        }
    }
    method(CustomStateSet.prototype,"keys",CustomStateSet.prototype.values);
    method(CustomStateSet.prototype,Symbol.iterator,CustomStateSet.prototype.values);
    def(CustomStateSet.prototype,Symbol.toStringTag,{__proto__:null,value:"CustomStateSet",configurable:true});
    const encode=JSON.stringify,desc=Object.getOwnPropertyDescriptor;
    const fileName=bind(desc(File.prototype,"name").get),blobSize=bind(desc(Blob.prototype,"size").get);
    // Fetch is attached after the document. Its private installer is
    // available only in realms with a form data implementation.
    let ensureFetch;
    const history=bare([],null);
    let used=0,historySize=0;
    function fields(value){
        const list=bare([],null);
        if(value!==null&&typeof value==="object"){
            let file=false;
            try{fileName(value);file=true}catch{}
            if(file){
                list[0]=bare(["",value],null);
                return {__proto__:null,list,multi:false};
            }
            if(ensureFetch){
                const entries=ensureFetch().formSnapshot(value);
                if(entries)return {__proto__:null,list:entries,multi:true};
            }
        }
        if(value!==null)list[0]=bare(["",str(value)],null);
        return {__proto__:null,list,multi:false};
    }
    function cost(list){
        let size=0;
        for(let i=0;i<list.length;i++){
            const item=list[i],v=item[1];size+=32+item[0].length*2+(typeof v==="string"?v.length*2:blobSize(v)+fileName(v).length*2);
        }
        return size;
    }
    function stateValue(state){
        if(!state.multi)return state.list.length?state.list[0][1]:null;
        return ensureFetch().restoreForm(state.list);
    }
    class ElementInternals{
        constructor(t,el){if(t!==key)throw new Invalid();set(slots,this,el);def(this,"states",{__proto__:null,value:new CustomStateSet(key,el)})}
        get form(){return owner(host(this))}
        get labels(){return collection(host(this),2)}
        get validity(){return validity(host(this))}
        get willValidate(){return op(host(this),1)}
        get validationMessage(){return op(host(this),2)}
        checkValidity(){return check(host(this),false)}
        reportValidity(){return check(host(this),true)}
        setValidity(errors={},message="",anchor){
            const el=host(this);let bits=0;
            for(let i=0;i<flags.length;i++)if(errors[flags[i]])bits|=1<<i;
            if(bits&&!message)throw new Invalid("Missing validation message");
            if(anchor&&!contains(el,anchor))fail("NotFoundError");
            op(el,3,str(message),bits);
        }
        setFormValue(v,state=v){
            const el=host(this),s=get(hosts,el),submission=fields(v),saved=state===v?submission:fields(state);
            const items=submission.list;
            const size=cost(items)+(submission===saved?0:cost(saved.list));
            if(used-s.size+size>4194304)fail("QuotaExceededError");
            const text=bare([],null);
            for(let i=0;i<items.length;i++){
                const v=items[i][1];text[i]=bare([items[i][0],typeof v==="string"?v:fileName(v)],null);
            }
            op(el,6,encode(text));
            used+=size-s.size;s.size=size;s.items=items;
            s.state=saved;
        }
    }
    method(HTMLElement.prototype,"attachInternals",function(){
        const h=get(hosts,this);if(!h||h.internals)fail("NotSupportedError");
        return h.internals=new ElementInternals(key,this);
    });
    function entries(el){
        const h=get(hosts,el);if(!h?.associated)return null;
        const result=bare([],null);
        if(!op(el,8))for(let i=0;i<h.items.length;i++){
            const item=h.items[i];result[i]=[item[0]||attr(el,"name"),item[1]];
        }
        return result;
    }
    for(const K of [ElementInternals,CustomStateSet,ValidityState])def(globalThis,K.name,{__proto__:null,value:K,configurable:true,writable:true});
    return {
        __proto__:null, entries, host:internalsHost,
        connectFormData(ensure){ensureFetch=ensure},
        init(el,associated){
            set(hosts,el,{__proto__:null,associated,form:null,disabled:false,items:bare([],null),size:0});
            if(associated){op(el,5);controls[controls.length]=el}
        },
        transition(from,to,kind,invoke){
            if(!controls.length||kind==="replace")return;
            const saved=bare([],null);
            let restore=null;
            for(let i=history.length-1;i>=0;i--){
                const entry=history[i];
                if(entry.key===to)restore=entry.saved;
                if(entry.key===from||entry.key===to){
                    historySize-=entry.size;
                    for(let j=i+1;j<history.length;j++)history[j-1]=history[j];
                    history.length--;
                }
            }
            let size=0;
            for(let i=0;i<controls.length;i++){
                const h=get(hosts,controls[i]);if(!h.state)continue;
                saved[saved.length]=bare([controls[i],h.state],null);size+=cost(h.state.list)+32;
            }
            while(history.length&&(history.length>=32||historySize+size>4194304)){
                historySize-=history[0].size;
                for(let j=1;j<history.length;j++)history[j-1]=history[j];
                history.length--;
            }
            if(size&&size<=4194304){
                history[history.length]={__proto__:null,key:from,saved,size};
                historySize+=size;
            }
            if(kind==="traverse"&&restore)for(let i=0;i<restore.length;i++){
                const pair=restore[i],el=pair[0];if(!connected(el))continue;
                invoke(el,"formStateRestoreCallback",[stateValue(pair[1]),"restore"]);
            }
        },
        sync(invoke){
            for(let i=0;i<controls.length;i++){const el=controls[i];
                const h=get(hosts,el),f=owner(el),disabled=op(el,8);
                if(h.form!==f){h.form=f;invoke(el,"formAssociatedCallback",[f])}
                if(h.disabled!==disabled){h.disabled=disabled;invoke(el,"formDisabledCallback",[disabled])}
            }
        }
    };
})
