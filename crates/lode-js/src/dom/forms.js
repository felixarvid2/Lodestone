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

    const min=Math.min,max=Math.max,cut=bind(String.prototype.slice),string=String,Err=DOMException;
    const pending=new WeakSet(),directions=new WeakMap(),queue=Promise.prototype.then.bind(Promise.resolve());
    function change(el,i,j,dir,old=selection(el)){
        selection(el,i,j,dir==="backward");
        const now=selection(el);
        const direction=dir==="forward"||dir==="backward"?dir:"none";
        store(directions,el,{__proto__:null,a:now[0],b:now[1],direction});
        if(old&&old[0]===now[0]&&old[1]===now[1]&&old[2]===direction||busy(pending,el))return;
        enter(pending,el);
        queue(()=>{
            leave(pending,el);
            dispatch(el,new E("select",{__proto__:null,bubbles:true}));
            dispatch(el,new E("selectionchange",{__proto__:null,bubbles:true}));
        });
    }
    function direction(el){
        const s=selection(el),last=read(directions,el);
        return s&&last&&s[0]===last.a&&s[1]===last.b?last.direction:s?.[2]??null;
    }
    for (const p of [input,area]) {
        reflected(p,"placeholder");
        method(p,"setRangeText",function(text,start,end,mode="preserve"){
            const s=selection(this);
            if(!s)throw new Err("Unsupported control","InvalidStateError");
            if(arguments.length===0||arguments.length===2)throw new TypeError("Expected text or text and a range");
            const v=this.value;
            text=string(text);
            if(arguments.length===1){start=s[0];end=s[1]}
            start>>>=0;end>>>=0;
            if(start>end)throw new Err("Inverted range","IndexSizeError");
            if(mode!=="select"&&mode!=="start"&&mode!=="end"&&mode!=="preserve")throw new TypeError("Invalid mode");
            start=min(start,v.length);end=min(end,v.length);
            this.value=cut(v,0,start)+text+cut(v,end);
            const next=start+text.length,delta=next-end;
            let a=start,b=next;
            if(mode==="start")b=a;
            else if(mode==="end")a=b;
            else if(mode==="preserve"){
                a=s[0]>end?s[0]+delta:min(s[0],start);
                b=s[1]>end?s[1]+delta:s[1]>start?next:s[1];
            }
            change(this,a,b,"none",s);
        });
        reflected(p,"readOnly",true);
        method(p,"select",function () { if (selection(this)) change(this,0,0xffffffff,"none"); });
        method(p,"setSelectionRange",function (start,end,direction) {
            change(this,start,end,direction);
        });
        prop(p,"selectionStart",function () { return selection(this)?.[0] ?? null; },
            function (value) { const i = value >>> 0; change(this,i,max(i,this.selectionEnd),direction(this)); });
        prop(p,"selectionEnd",function () { return selection(this)?.[1] ?? null; },
            function (value) { change(this,this.selectionStart,value,direction(this)); });
        prop(p,"selectionDirection",function () { return direction(this); },
            function (value) { change(this,this.selectionStart,this.selectionEnd,value); });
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
