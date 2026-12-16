// Bind the HTML interfaces to the editor's live control and focus state.
// Keep the document borrow out of attribute conversion and event callbacks.
(function (collection, owner, reset, changeFocus, selection, numeric) {
    "use strict";
    const define = Object.defineProperty, bind = fn => Function.call.bind(fn);
    const get = bind(Element.prototype.getAttribute), set = bind(Element.prototype.setAttribute);
    const toggle = bind(Element.prototype.toggleAttribute), has = bind(Element.prototype.hasAttribute);
    const dispatch = bind(EventTarget.prototype.dispatchEvent), E = Event, F = FocusEvent;
    const active = bind(Object.getOwnPropertyDescriptor(Document.prototype, "activeElement").get);
    const lower = bind(String.prototype.toLowerCase), includes = bind(Array.prototype.includes);
    const store = bind(WeakMap.prototype.set), read = bind(WeakMap.prototype.get);
    const enter = bind(WeakSet.prototype.add), leave = bind(WeakSet.prototype.delete);
    const busy = bind(WeakSet.prototype.has), resetting = new WeakSet();
    const input = HTMLInputElement.prototype, area = HTMLTextAreaElement.prototype;
    const select = HTMLSelectElement.prototype, option = HTMLOptionElement.prototype;
    const button = HTMLButtonElement.prototype, form = HTMLFormElement.prototype;
    function prop(p, name, get, set) { define(p,name,{__proto__:null,get,set,configurable:true,enumerable:true}); }
    function method(p, name, value) { define(p,name,{__proto__:null,value,configurable:true,writable:true}); }
    function reflected(p, name, bool = false) {
        const attr = lower(name);
        prop(p, name, function () { return bool ? has(this,attr) : get(this,attr) ?? ""; },
            function (value) { if (bool) toggle(this,attr,!!value); else set(this,attr,value); });
    }
    function list(p,name,kind) {
        const cache = new WeakMap();
        prop(p,name,function () {
            if (kind === 2 && p === input && lower(get(this,"type") ?? "") === "hidden") return null;
            let value = read(cache,this);
            if (!value) {
                value = collection(this,kind);
                store(cache,this,value);
            }
            return value;
        });
    }
    for (const p of [input, area, select, option, button]) {
        reflected(p,"disabled",true);
        prop(p,"form",function () { return owner(this); });
        if (p !== option) {
            reflected(p,"name");
            list(p,"labels",2);
        }
    }
    for (const p of [input, area, select]) reflected(p,"required",true);
    for (const p of [input, select]) reflected(p,"multiple",true);
    reflected(button,"value");
    reflected(form,"name");
    reflected(form,"target");
    const DateCtor=Date,getTime=bind(Date.prototype.getTime);
    prop(input,"valueAsNumber",function(){return numeric(this,0)},function(n){numeric(this,2,+n)});
    prop(input,"valueAsDate",function(){
        const ms=numeric(this,1);return ms===null?null:new DateCtor(ms);
    },function(date){numeric(this,3,date==null?NaN:getTime(date))});
    method(input,"stepUp",function(n=1){numeric(this,4,n|0)});
    method(input,"stepDown",function(n=1){numeric(this,4,-(n|0))});
    for(const p of [button,input]){
        reflected(p,"formTarget");
        prop(p,"formAction",function(){
            const s=get(this,"formaction");if(!s)return this.ownerDocument.URL;
            try{return new URL(s,this.ownerDocument.baseURI).href}catch{return s}
        },function(v){set(this,"formaction",v)});
        for(const [name,allowed] of [["formMethod",["get","post","dialog"]],["formEnctype",["application/x-www-form-urlencoded","multipart/form-data","text/plain"]]]){
            const k=lower(name);
            prop(p,name,function(){const v=lower(get(this,k)??"");return includes(allowed,v)?v:allowed[0]},function(v){set(this,k,v)});
        }
    }
    const details=HTMLDetailsElement.prototype;
    reflected(details,"open",true);
    reflected(details,"name");
    for(const [name,allowed] of [["inputMode",["none","text","decimal","numeric","tel","search","email","url"]],
        ["enterKeyHint",["enter","done","go","next","previous","search","send"]],
        ["autocapitalize",["none","sentences","words","characters"]]]){
        const k=lower(name);
        prop(HTMLElement.prototype,name,function(){
            let v=lower(get(this,k)??"");
            if(name==="autocapitalize"&&v)v=v==="off"?"none":includes(allowed,v)?v:"sentences";
            return includes(allowed,v)?v:"";
        },function(v){set(this,k,v)});
    }
    for(const k of ["autocorrect","spellcheck"])prop(HTMLElement.prototype,k,function(){
        return lower(get(this,k)??"")!==(k==="autocorrect"?"off":"false")
    },function(v){set(this,k,k==="autocorrect"?v?"on":"off":v?"true":"false")});
    reflected(HTMLElement.prototype,"inert",true);
    reflected(HTMLElement.prototype,"autofocus",true);
    prop(option,"defaultSelected",function () { return has(this,"selected"); },
        function (value) { toggle(this,"selected",!!value); });
    prop(area,"type",() => "textarea");
    prop(select,"type",function () { return has(this,"multiple") ? "select-multiple" : "select-one"; });
    list(select,"options",1);
    list(form,"elements",0);
    prop(select,"length",function () { return this.options.length; });
    prop(form,"length",function () { return this.elements.length; });
    const types = ["hidden","text","search","tel","url","email","password","date","month","week",
        "time","datetime-local","number","range","color","checkbox","radio","file","submit","image","reset","button"];
    for (const p of [input,button]) prop(p,"type",function () {
        const t = lower(get(this,"type") ?? "");
        if (p === button) return t === "reset" || t === "button" ? t : "submit";
        return includes(types,t) ? t : "text";
    },function (v) { set(this,"type",v); });

    const min=Math.min,max=Math.max,cut=bind(String.prototype.slice),code=bind(String.prototype.charCodeAt);
    const Err=DOMException, Type=TypeError, string=String;
    const pending=new WeakSet(), queue=globalThis.queueMicrotask??(async f=>{await 0;f()});
    function domString(v){
        if(typeof v==="symbol")throw new Type("Expected a string");
        return string(v);
    }
    function boundary(v,x){
        x=min(v.length,x);
        // Native values are valid Unicode. Match the editor at a split pair.
        const c=code(v,x);
        return c>=0xdc00&&c<=0xdfff?x-1:x;
    }
    for (const p of [input,area]) {
        const multiline=p===area;
        const value=Object.getOwnPropertyDescriptor(p,"value");
        const getValue=bind(value.get),setValue=bind(value.set);
        const snapshot=el=>selection(el,multiline);
        function current(el){
            const s=snapshot(el);
            if(!s)throw new Err("Unsupported control","InvalidStateError");
            return s;
        }
        function change(el,old,i,j,dir){
            const now=selection(el,multiline,i,j,dir==="backward"?-1:dir==="forward"?1:0);
            if(old[0]===now[0]&&old[1]===now[1]&&old[2]===now[2]||busy(pending,el))return;
            enter(pending,el);
            queue(()=>{
                leave(pending,el);
                dispatch(el,new E("select",{__proto__:null,bubbles:true}));
                dispatch(el,new E("selectionchange",{__proto__:null,bubbles:true}));
            });
        }
        reflected(p,"placeholder");
        method(p,"setRangeText",function(text,start,end,mode="preserve"){
            if(arguments.length===0||arguments.length===2)throw new Type("Expected text or text and a range");
            // Argument conversion can edit the value, selection and input type.
            text=domString(text);
            start>>>=0;end>>>=0;
            mode=domString(mode);
            if(mode!=="select"&&mode!=="start"&&mode!=="end"&&mode!=="preserve")throw new Type("Invalid mode");
            const s=current(this);
            if(arguments.length===1){start=s[0];end=s[1]}
            if(start>end)throw new Err("Inverted range","IndexSizeError");
            const v=getValue(this);
            start=boundary(v,start);end=boundary(v,end);
            setValue(this,cut(v,0,start)+text+cut(v,end));
            const next=start+text.length,delta=next-end;
            let a=start,b=next;
            if(mode==="start")b=a;
            else if(mode==="end")a=b;
            else if(mode==="preserve"){
                a=s[0]>end?s[0]+delta:min(s[0],start);
                b=s[1]>end?s[1]+delta:s[1]>start?next:s[1];
            }
            change(this,s,a,b,"none");
        });
        reflected(p,"readOnly",true);
        method(p,"select",function () {
            const s=snapshot(this);
            if(s)change(this,s,0,0xffffffff,"none");
        });
        method(p,"setSelectionRange",function(start,end,direction){
            if(arguments.length<2)throw new Type("Expected start and end");
            start>>>=0;end>>>=0;
            const dir=domString(direction);
            change(this,current(this),start,end,dir);
        });
        prop(p,"selectionStart",function () { return snapshot(this)?.[0] ?? null; },
            function (v) { const i=v>>>0,s=current(this);change(this,s,i,max(i,s[1]),s[2]); });
        prop(p,"selectionEnd",function () { return snapshot(this)?.[1] ?? null; },
            function (v) { const j=v>>>0,s=current(this);change(this,s,s[0],j,s[2]); });
        prop(p,"selectionDirection",function () { return snapshot(this)?.[2] ?? null; },
            function (v) { const dir=domString(v),s=current(this);change(this,s,s[0],s[1],dir); });
    }
    const output=HTMLOutputElement.prototype, forget=bind(WeakMap.prototype.delete);
    const defaults=new WeakMap();
    reflected(output,"name");
    prop(output,"type",()=>"output");
    prop(output,"form",function(){return owner(this)});
    prop(output,"value",function(){return this.textContent},function(v){
        if(read(defaults,this)===undefined)store(defaults,this,this.textContent);
        this.textContent=String(v);
    });
    prop(output,"defaultValue",function(){return read(defaults,this)??this.textContent},function(v){
        if(read(defaults,this)===undefined)this.textContent=String(v);else store(defaults,this,String(v));
    });
    method(form,"reset",function () {
        if (busy(resetting,this)) return;
        enter(resetting,this);
        try {
            if (dispatch(this,new E("reset",{__proto__:null,bubbles:true,cancelable:true}))) {
                reset(this);
                __lodeCustom();
                for(const n of collection(this,0)){
                    const initial=read(defaults,n);
                    if(initial!==undefined){forget(defaults,n);n.textContent=initial}
                }
            }
        } finally { leave(resetting,this); }
    });

    const reveal=bind(Element.prototype.scrollIntoView);
    method(InputEvent.prototype,"getTargetRanges",function(){return []});
    function move(node,focus,preventScroll) {
        const result = changeFocus(node,focus);
        if (!result) return;
        const old = result[0], next = focus ? node : null;
        if (old) {
            if (result[1]) dispatch(old,new E("change",{__proto__:null,bubbles:true}));
            dispatch(old,new F("blur",{__proto__:null,relatedTarget:next}));
            dispatch(old,new F("focusout",{__proto__:null,relatedTarget:next,bubbles:true}));
        }
        if (next && active(document) === next) {
            if (!preventScroll) reveal(next,{__proto__:null,block:"nearest",inline:"nearest"});
            dispatch(next,new F("focusin",{__proto__:null,relatedTarget:old,bubbles:true}));
            if (active(document) === next)
                dispatch(next,new F("focus",{__proto__:null,relatedTarget:old}));
        }
    }
    method(HTMLElement.prototype,"focus",function (options) { move(this,true,!!options?.preventScroll); });
    method(HTMLElement.prototype,"blur",function () { move(this,false); });
})
