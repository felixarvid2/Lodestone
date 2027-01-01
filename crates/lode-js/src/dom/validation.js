// Called before the custom element registry is exposed. Control data used by
// submission and selectors lives in the document, not on script-settable fields.
(function(op,owner,collection){
    "use strict";
    // Private collections are used only through methods taken before any page script.
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), str=String, E=DOMException, bare=Object.setPrototypeOf;
    const get=bind(WeakMap.prototype.get),set=bind(WeakMap.prototype.set);
    const attr=bind(Element.prototype.getAttribute);
    const Invalid=TypeError, apply=Reflect.apply;
    const contains=bind(Node.prototype.contains);
    const connected=bind(Object.getOwnPropertyDescriptor(Node.prototype,"isConnected").get);
    const slots=new WeakMap(), sets=new WeakMap(), hosts=new WeakMap(), controls=bare([],null), key={__proto__:null};
    const stateSlots=new WeakMap();
    function requireSlot(table,o){
        const value=get(table,o);
        if(!value)throw new Invalid("Illegal invocation");
        return value;
    }
    const internalsHost=o=>requireSlot(slots,o);
    const states=o=>requireSlot(stateSlots,o);
    const flags=["valueMissing","typeMismatch","patternMismatch","tooLong","tooShort","rangeUnderflow","rangeOverflow","stepMismatch","badInput","customError"];
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true,enumerable:typeof k==="string"})}
    function fail(name){throw new E(name,name)}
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
    let ensureFetch,ensureConstraints;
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
        constructor(t,el){if(t!==key)throw new Invalid();set(slots,this,el);set(sets,this,new CustomStateSet(key,el))}
        get states(){const v=get(sets,this);if(!v)throw new Invalid("Illegal invocation");return v}
        get form(){return owner(host(this))}
        get labels(){return collection(host(this),2)}
        get shadowRoot(){const el=get(slots,this);if(!el)throw new Invalid();return op(el,12)}
        get validity(){return ensureConstraints().validity(host(this))}
        get willValidate(){return op(host(this),1)}
        get validationMessage(){return op(host(this),2)}
        checkValidity(){return ensureConstraints().check(host(this),false)}
        reportValidity(){return ensureConstraints().check(host(this),true)}
        setValidity(errors={},message="",anchor){
            const el=host(this);let bits=0;
            if(errors!=null&&typeof errors!=="object"&&typeof errors!=="function")throw new Invalid("Expected validity flags");
            for(let i=0;i<flags.length;i++)if(errors?.[flags[i]])bits|=1<<i;
            if(typeof message==="symbol")throw new Invalid("Expected a validation message");
            const text=str(message);
            if(bits&&!text)throw new Invalid("Missing validation message");
            if(anchor&&!contains(el,anchor))fail("NotFoundError");
            op(el,3,bits?text:"",bits);
        }
        setFormValue(v,state=v){
            const el=host(this);
            if(!arguments.length)throw new Invalid("Missing form value");
            const s=get(hosts,el),submission=fields(v),saved=state===v?submission:fields(state);
            const items=submission.list;
            const size=cost(items)+(submission===saved?0:cost(saved.list));
            // Room for 16 MiB of files, or as many UTF-16 units of text, in all of the document.
            if(used-s.size+size>33554432)fail("QuotaExceededError");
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
        const h=get(hosts,this);if(!h||!h.allowed||h.internals)fail("NotSupportedError");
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
    for(const K of [ElementInternals,CustomStateSet])def(globalThis,K.name,{__proto__:null,value:K,configurable:true,writable:true});
    return {
        __proto__:null, entries, host:internalsHost,
        flags:Object.freeze(flags),
        connectValidation(ensure){ensureConstraints=ensure},
        connectFormData(ensure){ensureFetch=ensure},
        init(el,associated,allowed){
            set(hosts,el,{__proto__:null,associated,form:null,disabled:false,items:bare([],null),size:0,allowed:allowed!==false,internals:null});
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
