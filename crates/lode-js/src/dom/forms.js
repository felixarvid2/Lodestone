// The editor, form submission and the bindings operate on the same live
// control state. Do Web IDL conversions before taking a document borrow.
(function(P,share,C,collection,owner,reset,changeFocus,selection,numeric,control,snapshotControls,count,trust){
    "use strict";
    const get=P.attr,set=P.attribute,toggle=C.toggle,has=(el,name)=>get(el,name)!==null;
    // What the browser reports of a control is its own event, also when a script caused it.
    const send=P.dispatchEvent,dispatch=(el,e)=>send(el,trust(e)),E=P.Event,F=C.FocusEvent;
    const lower=P.lower,includes=C.includes,apply=P.reflectApply;
    const store=P.weakMapSet,read=P.weakMapGet;
    const enter=(map,el)=>store(map,el,true),leave=C.forget,busy=read,resetting=new P.WeakMap();
    const input=C.input,area=C.area,select=C.select,option=C.option,button=C.button,form=C.form;
    const details=C.details,output=C.output,html=C.html;
    const names=new P.Map();
    P.mapSet(names,input,"input");P.mapSet(names,area,"textarea");
    P.mapSet(names,select,"select");P.mapSet(names,option,"option");
    P.mapSet(names,button,"button");P.mapSet(names,form,"form");
    P.mapSet(names,details,"details");P.mapSet(names,output,"output");
    function brand(p,obj){
        if(p===C.event)C.data(obj);
        // The focus operation itself wants an element.
        else if(p!==C.svg&&p!==C.math)control(obj,P.mapGet(names,p));
    }
    function prop(p,name,read,write) {
        share(p,name,{__proto__:null,configurable:true,enumerable:true,
            get:function(){brand(p,this);return apply(read,this,[])},
            set:write?function(v){brand(p,this);apply(write,this,[v])}:undefined
        });
    }
    function method(p,name,fn) {
        share(p,name,{__proto__:null,configurable:true,writable:true,
            value:function(){brand(p,this);return apply(fn,this,arguments)}
        });
    }
    function each(list,f){for(let i=0;i<list.length;i++)f(list[i])}
    function reflected(p, name, bool = false) {
        const attr = lower(name);
        prop(p, name, function () { return bool ? has(this,attr) : get(this,attr) ?? ""; },
            function (value) { if (bool) toggle(this,attr,!!value); else set(this,attr,value); });
    }
    function list(p,name,kind) {
        const cache = new P.WeakMap();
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
    each([input,area,select,option,button],p=>{
        reflected(p,"disabled",true);
        prop(p,"form",function () { return owner(this); });
        if (p !== option) {
            reflected(p,"name");
            list(p,"labels",2);
        }
    });
    each([input,area,select],p=>reflected(p,"required",true));
    each([input,select],p=>reflected(p,"multiple",true));
    function dimension(p,name,fallback){
        prop(p,name,function(){
            const raw=get(this,name);
            if(raw===null)return fallback;
            const m=P.regexpExec(/^[\t\n\f\r ]*\+?([0-9]+)/,raw);
            const n=m?+m[1]:0;
            return n>0&&n<=2147483647?n:fallback;
        },function(value){
            const n=value>>>0;
            if(p===input&&!n)throw new P.DOMException("Invalid input size","IndexSizeError");
            set(this,name,n);
        });
    }
    dimension(input,"size",20);
    dimension(select,"size",0);
    dimension(area,"rows",2);
    dimension(area,"cols",20);
    reflected(button,"value");
    reflected(form,"name");
    reflected(form,"target");
    const DateCtor=P.Date,getTime=P.dateTime;
    prop(input,"valueAsNumber",function(){return numeric(this,0)},function(n){numeric(this,2,+n)});
    prop(input,"valueAsDate",function(){
        const ms=numeric(this,1);return ms===null?null:new DateCtor(ms);
    },function(date){numeric(this,3,date==null?NaN:getTime(date))});
    method(input,"stepUp",function(n=1){numeric(this,4,n|0)});
    method(input,"stepDown",function(n=1){numeric(this,4,-(n|0))});
    each([button,input],p=>{
        reflected(p,"formTarget");
        prop(p,"formAction",function(){
            const s=get(this,"formaction");if(!s)return C.url(C.owner(this));
            try{return C.href(new C.URL(s,C.base(this)))}catch{return s}
        },function(v){set(this,"formaction",v)});
        function choice(name,allowed){
            const k=lower(name);
            prop(p,name,function(){const v=lower(get(this,k)??"");return includes(allowed,v)?v:allowed[0]},function(v){set(this,k,v)});
        }
        choice("formMethod",["get","post","dialog"]);
        choice("formEnctype",["application/x-www-form-urlencoded","multipart/form-data","text/plain"]);
    });
    reflected(details,"open",true);
    reflected(details,"name");
    function hint(name,allowed){
        const k=lower(name);
        prop(html,name,function(){
            let v=lower(get(this,k)??"");
            if(name==="autocapitalize"&&v)v=v==="off"?"none":includes(allowed,v)?v:"sentences";
            return includes(allowed,v)?v:"";
        },function(v){set(this,k,v)});
    }
    hint("inputMode",["none","text","decimal","numeric","tel","search","email","url"]);
    hint("enterKeyHint",["enter","done","go","next","previous","search","send"]);
    hint("autocapitalize",["none","sentences","words","characters"]);
    each(["autocorrect","spellcheck"],k=>prop(html,k,function(){
        return lower(get(this,k)??"")!==(k==="autocorrect"?"off":"false")
    },function(v){set(this,k,k==="autocorrect"?v?"on":"off":v?"true":"false")}));
    prop(html,"translate",function(){
        for(let node=this;node;node=C.parentElement(node)){
            const value=get(node,"translate");
            if(value===null)continue;
            const key=lower(value);
            if(key==="no")return false;
            if(key===""||key==="yes")return true;
        }
        return true;
    },function(v){set(this,"translate",v?"yes":"no")});
    reflected(html,"inert",true);
    reflected(html,"autofocus",true);
    prop(option,"defaultSelected",function () { return has(this,"selected"); },
        function (value) { toggle(this,"selected",!!value); });
    prop(area,"type",() => "textarea");
    reflected(input,"alt");
    prop(input,"src",function(){
        const raw=get(this,"src");
        if(raw===null)return "";
        try{return C.href(new C.URL(raw,C.base(this)))}catch{return raw}
    },function(value){set(this,"src",P.wellFormed(domString(value)))});
    prop(select,"type",function () { return has(this,"multiple") ? "select-multiple" : "select-one"; });
    // The specialized options and elements objects are installed by elements.js.
    prop(form,"length",function () { return count(this); });
    const types = ["hidden","text","search","tel","url","email","password","date","month","week",
        "time","datetime-local","number","range","color","checkbox","radio","file","submit","image","reset","button"];
    each([input,button],p=>prop(p,"type",function () {
        const t = lower(get(this,"type") ?? "");
        if (p === button) return t === "reset" || t === "button" ? t : "submit";
        return includes(types,t) ? t : "text";
    },function (v) { set(this,"type",v); }));

    const min=C.min,max=C.max,cut=P.stringSlice,code=C.code;
    const Err=P.DOMException,Type=P.TypeError,string=P.String;
    const pending=new P.WeakMap(),queue=P.queueMicrotask??(async f=>{await 0;f()});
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
    each([input,area],p=>{
        const multiline=p===area;
        const getValue=multiline?C.getArea:C.getInput,setValue=multiline?C.setArea:C.setInput;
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
        prop(p,"textLength",function(){return getValue(this).length});
        reflected(p,"dirName");
        if(multiline)reflected(p,"wrap");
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
    });
    // Output name and form are defined once with the constraint surface.
    const defaults=new P.WeakMap();
    prop(output,"type",()=>"output");
    prop(output,"value",function(){return C.text(this)},function(v){
        const value=domString(v);
        if(read(defaults,this)===undefined)store(defaults,this,C.text(this));
        C.putText(this,value);
    });
    prop(output,"defaultValue",function(){return read(defaults,this)??C.text(this)},function(v){
        const value=domString(v);
        if(read(defaults,this)===undefined)C.putText(this,value);else store(defaults,this,value);
    });
    method(form,"reset",function () {
        if (busy(resetting,this)) return;
        enter(resetting,this);
        try {
            if (dispatch(this,new E("reset",{__proto__:null,bubbles:true,cancelable:true}))) {
                reset(this);
                P.global.__lodeCustom();
                const controls=snapshotControls(this);
                for(let i=0;i<controls.length;i++){
                    const n=controls[i];
                    const initial=read(defaults,n);
                    if(initial!==undefined){C.forget(defaults,n);C.putText(n,initial)}
                }
            }
        } finally { leave(resetting,this); }
    });

    const reveal=C.reveal;
    method(C.event,"getTargetRanges",function(){return []});
    function move(node,focus,preventScroll,visible) {
        const result = changeFocus(node,focus,visible);
        if (!result) return;
        const old = result[0], next = result[2];
        if (old) {
            if (result[1]) dispatch(old,new E("change",{__proto__:null,bubbles:true}));
            dispatch(old,new F("blur",{__proto__:null,relatedTarget:next,composed:true}));
            dispatch(old,new F("focusout",{__proto__:null,relatedTarget:next,bubbles:true,composed:true}));
        }
        if (next && changeFocus(next,null)) {
            if (!preventScroll) reveal(next,{__proto__:null,block:"nearest",inline:"nearest"});
            dispatch(next,new F("focus",{__proto__:null,relatedTarget:old,composed:true}));
            if (changeFocus(next,null))
                dispatch(next,new F("focusin",{__proto__:null,relatedTarget:old,bubbles:true,composed:true}));
        }
    }
    for(let i=0;i<3;i++){
        const target=i===0?html:i===1?C.svg:C.math;
        method(target,"focus",function (options) {
            const visible=options?.focusVisible;
            move(this,true,!!options?.preventScroll,visible===undefined?visible:!!visible);
        });
        method(target,"blur",function () { move(this,false); });
    }
    prop(form,"autocomplete",function(){
        return lower(get(this,"autocomplete")??"")==="off"?"off":"on";
    },function(v){set(this,"autocomplete",domString(v))});
    prop(form,"acceptCharset",function(){return get(this,"accept-charset")??""},
        function(v){set(this,"accept-charset",domString(v))});
})
