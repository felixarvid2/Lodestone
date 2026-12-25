// Public access and trusted form, click, Escape and details delivery share
// one per-document installer. Only the native document owns layer state.
(function(P,share,C,layer,invoker,follow){
    "use strict";
    const H=C.H,D=C.D,F=C.F,def=P.defineProperty,str=P.String;
    const attr=P.attr,set=P.attribute,remove=C.remove,find=C.find;
    // In the element or in a shadow tree inside it.
    const contains=(el,n)=>layer(el,13,n),closest=C.closest,send=P.dispatchEvent,focus=C.focus,E=P.Event,ME=C.MouseEvent;
    const get=P.weakMapGet,save=P.weakMapSet,lower=P.lower,ends=C.ends,starts=C.starts;
    const local=C.local,root=C.root,Invalid=P.TypeError;
    const composed=P.freeze({__proto__:null,composed:true});
    const onPage=el=>root(el,composed)===page,open=el=>attr(el,"open")!==null;
    const Exception=P.DOMException, returns=new P.WeakMap(), previous=new P.WeakMap(), sources=new P.WeakMap(), toggles=new P.WeakMap();
    const busy=new P.WeakMap(), page=P.page;
    const dialog=el=>layer(el,10);
    function method(p,k,value){share(p,k,{__proto__:null,value,writable:true,configurable:true})}
    function prop(p,k,get,set){share(p,k,{__proto__:null,get,set,configurable:true,enumerable:true})}
    function invalid(name="InvalidStateError"){throw new Exception("Invalid top layer state",name)}
    const setProto=P.setPrototypeOf;
    class SubmitEvent extends E {
        constructor(type,init){super(type,init);setProto(this,new.target.prototype);
            def(this,"submitter",{__proto__:null,value:init?.submitter??null,enumerable:true})}
    }
    class ToggleEvent extends E {
        constructor(type,init){super(type,init);setProto(this,new.target.prototype);
            save(toggles,this,{__proto__:null,oldState:str(init?.oldState??""),newState:str(init?.newState??""),
                source:init?.source??null})}
        get oldState(){return toggled(this).oldState}
        get newState(){return toggled(this).newState}
        get source(){return toggled(this).source}
    }
    def(ToggleEvent.prototype,"oldState",{__proto__:null,enumerable:true});
    def(ToggleEvent.prototype,"newState",{__proto__:null,enumerable:true});
    def(ToggleEvent.prototype,"source",{__proto__:null,enumerable:true});
    function toggled(e){
        const t=get(toggles,e);
        if(!t)throw new Invalid("Illegal invocation");
        return t;
    }
    // The toggle events the bindings fire are made by the original Event constructor, so that a
    // parent the page swaps under ToggleEvent never runs and never gets the init record.
    const construct=C.construct;
    function toggleEvent(type,init){
        const e=construct(E,[type,init],ToggleEvent);
        setProto(e,ToggleEvent.prototype);
        save(toggles,e,{__proto__:null,oldState:init.oldState,newState:init.newState,source:init.source??null});
        return e;
    }
    method(P.global,"SubmitEvent",SubmitEvent);
    method(P.global,"ToggleEvent",ToggleEvent);
    const submitEvent=e=>setProto(e,SubmitEvent.prototype);
    function details(){
        const batch=layer(8);
        for(let i=0;i<batch.length;i+=3)
            send(batch[i],toggleEvent("toggle",{__proto__:null,
                oldState:batch[i+1]?"open":"closed",newState:batch[i+2]?"open":"closed"}));
    }
    const mode=el=>{
        const raw=attr(el,"popover");
        if(raw===null)return null;
        const v=lower(raw);
        return v==="manual"||v==="hint"?v:"auto";
    };
    function fire(el,type,open,source=null){
        const e=toggleEvent(type,{__proto__:null,cancelable:type==="beforetoggle"&&open,
            oldState:open?"closed":"open",newState:open?"open":"closed",source});
        return send(el,e);
    }
    function dismiss(target,source,hintsOnly=false){
        const list=layer();
        for(let i=list.length-1;i>=0;i--){
            const n=list[i];
            if(layer(n)!==2)continue;
            if(hintsOnly && mode(n)!=="hint")break;
            if((target&&contains(n,target))||(source&&contains(n,source)))break;
            pop(n,false);
        }
    }
    function pop(el,open,source=null){
        const kind=mode(el);
        if(!kind)invalid("NotSupportedError");
        if(!onPage(el)||layer(el)===1||layer(el)===5)invalid();
        if(get(busy,el)||open===(layer(el)>1))return layer(el)>1;
        save(busy,el,true);
        try{
            if(!fire(el,"beforetoggle",open,source)||!onPage(el)||!mode(el))return layer(el)>1;
            if(kind!=="manual"){
                if(open)dismiss(el,source,kind==="hint");
                else {
                    const list=layer();
                    for(let i=list.length-1;i>=0&&list[i]!==el;i--)
                        if(layer(list[i])===2)pop(list[i],false);
                }
            }
            layer(el,open?(kind==="manual"?3:2):0);
            save(sources,el,open?source:null);
            fire(el,"toggle",open,source);
            return open;
        }finally{save(busy,el,false)}
    }
    prop(H,"popover",function(){return mode(this)},function(v){if(v===null)remove(this,"popover");else set(this,"popover",v)});
    method(H,"showPopover",function(o){pop(this,true,o?.source)});
    method(H,"hidePopover",function(){pop(this,false)});
    method(H,"togglePopover",function(arg){
        const force=typeof arg==="object"?arg?.force:arg;
        return pop(this,force===undefined?!layer(this):!!force,arg?.source);
    });
    function openDialog(el,modal,source=null){
        if(get(busy,el))return;
        save(busy,el,true);
        try{show(el,modal,source)}finally{save(busy,el,false)}
    }
    function show(el,modal,source){
        if(open(el)){
            if(modal!==(layer(el)===1))invalid();
            return;
        }
        if(layer(el)||(modal&&(!onPage(el))))invalid();
        if(!fire(el,"beforetoggle",true,source)||open(el)||(modal&&!onPage(el)))return;
        save(previous,el,C.active(page));
        if(modal)layer(el,1);
        set(el,"open","");
        focus(layer(el,12)??el);
        fire(el,"toggle",true,source);
    }
    function close(el,value,request,source=null){
        if(!open(el)||get(busy,el))return;
        save(busy,el,true);
        try{finish(el,value,request,source)}finally{save(busy,el,false)}
    }
    function finish(el,value,request,source){
        if(request&&!send(el,new E("cancel",{__proto__:null,cancelable:true})))return;
        if(!open(el))return;
        fire(el,"beforetoggle",false,source);
        if(value!==undefined)save(returns,el,str(value));
        remove(el,"open");
        const old=get(previous,el);
        if(old&&onPage(old))focus(old);
        fire(el,"toggle",false,source);
        send(el,new E("close"));
    }
    function closedBy(el){
        const v=lower(attr(el,"closedby")??"");
        if(v==="any"||v==="none"||v==="closerequest")return v;
        return layer(el)===1?"closerequest":"none";
    }
    prop(D,"closedBy",function(){return closedBy(dialog(this))},function(v){set(dialog(this),"closedby",v)});
    prop(D,"open",function(){return open(dialog(this))},function(v){
        const el=dialog(this);
        if(v)set(el,"open","");else remove(el,"open");
    });
    prop(D,"returnValue",function(){return get(returns,dialog(this))??""},function(v){save(returns,dialog(this),str(v))});
    method(D,"show",function(){openDialog(dialog(this),false)});
    method(D,"showModal",function(){openDialog(dialog(this),true)});
    method(D,"close",function(v){close(dialog(this),v,false)});
    method(D,"requestClose",function(v){close(dialog(this),v,true)});
    function submit(form,button){
        const method=(button&&attr(button,"formmethod"))??attr(form,"method");
        if(lower(method??"")!=="dialog")return false;
        const el=closest(form,"dialog");
        if(!el)return false;
        close(el,button?attr(button,"value")??"":undefined,false);
        return true;
    }
    const rawSubmit=C.submit;
    method(F,"submit",function(){if(!submit(this,null))rawSubmit(this)});
    const rect=C.rect;
    const popTarget=el=>invoker(el,true);
    for(let i=0;i<2;i++){
        const proto=i?C.input:C.button;
        prop(proto,"popoverTargetElement",function(){return popTarget(this)},function(v){invoker(this,true,v)});
        prop(proto,"popoverTargetAction",function(){
            const v=lower(attr(this,"popovertargetaction")??"");
            return v==="show"||v==="hide"?v:"toggle";
        },function(v){set(this,"popovertargetaction",v)});
    }
    const buttonProto=C.button;
    const commands={__proto__:null,"show-modal":1,close:1,"request-close":1,"show-popover":1,"hide-popover":1,"toggle-popover":1};
    function command(button){
        const raw=attr(button,"command")??"";
        if(starts(raw,"--"))return raw;
        const k=lower(raw);return commands[k]?k:"";
    }
    prop(buttonProto,"command",function(){return command(this)},function(v){set(this,"command",v)});
    prop(buttonProto,"commandForElement",function(){return invoker(this,false)},function(v){invoker(this,false,v)});
    function CommandEvent(type,init){
        if(!new.target)throw new Invalid("Expected new");
        const e=construct(E,[type,init],new.target);
        setProto(e,new.target.prototype);
        def(e,"command",{__proto__:null,value:str(init?.command??"")});
        const source=init?.source??null;
        if(source!==null)local(source);
        def(e,"source",{__proto__:null,value:source});
        return e;
    }
    setProto(CommandEvent.prototype,E.prototype);
    method(P.global,"CommandEvent",CommandEvent);
    function invoke(button){
        const el=invoker(button,false),k=command(button);
        if(!k||!el||!onPage(el)||layer(button,9))return;
        const custom=starts(k,"--"),popover=ends(k,"popover");
        if(!custom&&(popover?!mode(el):local(el)!=="dialog"))return;
        if(!send(el,new CommandEvent("command",{__proto__:null,cancelable:true,command:k,source:button})))return;
        // The handler can remove the target or its popover attribute.
        if(custom||!onPage(el))return;
        if(k==="show-modal"){if(!open(el))openDialog(el,true,button)}
        else if(k==="close"||k==="request-close")close(el,attr(button,"value")??"",k==="request-close",button);
        else if(mode(el))pop(el,k==="show-popover"||k==="toggle-popover"&&!layer(el),button);
    }
    function activate(target,event){
        const invoker=closest(target,"button[commandfor]");
        if(invoker){invoke(invoker);return true}
        const button=closest(target,"button[popovertarget],input[popovertarget]");
        const el=button&&popTarget(button);
        if(!el||!mode(el)||layer(button,9)){
            // Only the user's click dismisses, not one that a script makes.
            if(!event?.isTrusted)return false;
            dismiss(target);
            const list=layer();
            for(let i=list.length-1;i>=0;i--){
                const n=list[i];if(layer(n)!==1)continue;
                if(closedBy(n)==="any"){
                    const r=rect(n);
                    if(!contains(n,target)||(target===n&&event&&
                        (event.clientX<r.left||event.clientX>=r.right||event.clientY<r.top||event.clientY>=r.bottom)))
                        close(n,undefined,true);
                }
                break;
            }
            return false;
        }
        const action=lower(attr(button,"popovertargetaction")??"");
        pop(el,action==="show"||action!=="hide"&&!layer(el),button);
        return true;
    }
    const clicking=new P.WeakMap();
    method(H,"click",function(){
        if(layer(this,9)||layer(this,4)||get(clicking,this))return;
        save(clicking,this,true);
        try{click(this)}finally{save(clicking,this,false)}
    });
    function click(target){
        const name=local(target);
        // Legacy pre-activation makes the new checkedness visible to click listeners.
        const checkbox=name==="input"&&C.inputType(target)==="checkbox";
        const before=checkbox&&C.checked(target);
        if(checkbox)C.setChecked(target,!before);
        if(!send(target,new ME("click",{__proto__:null,bubbles:true,cancelable:true}))){
            if(checkbox)C.setChecked(target,before);
            return;
        }
        if(activate(target))return;
        if(checkbox){
            if(onPage(target)&&C.inputType(target)==="checkbox"){
                send(target,new E("input",{__proto__:null,bubbles:true,composed:true}));
                send(target,new E("change",{__proto__:null,bubbles:true}));
            }
            return;
        }
        const link=closest(target,"a[href],area[href]");
        if(link&&name!=="button"&&name!=="input"&&name!=="select"&&name!=="textarea"){follow(link);return}
        if(name==="button"||name==="input"){
            const form=name==="button"?C.buttonForm(target):C.inputForm(target);
            if(!form)return;
            const type=name==="button"?C.buttonType(target):C.inputType(target);
            if(type==="submit"||type==="image")C.request(form,target);
            else if(type==="reset")C.reset(form);
        }else if(name==="summary"){
            const parent=C.parent(target);
            if(parent&&local(parent)==="details"&&find(parent,"summary")===target){
                if(open(parent))remove(parent,"open");else set(parent,"open","");
            }
        }
    }
    function handle(target,e){
        if(e.type==="submit"){
            if(submit(target,e.submitter))return false;
            if(!layer(target,7))return true;
            const entries=P.global.__lodeSubmitData?.(target,e.submitter);
            if(entries!=null){layer(target,6,e.submitter,entries[0],entries[1]);return false}
            return true;
        }
        if(e.type==="click"&&C.nodeType(target)===1)return !activate(target,e);
        if(e.type==="keydown"&&e.key==="Escape"){
            const list=layer();
            for(let i=list.length-1;i>=0;i--){
                const el=list[i], kind=layer(el);
                if(kind===2){pop(el,false,get(sources,el));return false}
                if(kind===1){if(closedBy(el)!=="none")close(el,undefined,true);return false}
                if(kind===5){C.exit();return false}
            }
        }
        return true;
    }
    return P.freeze({__proto__:null,details,submitEvent,handle});
})
