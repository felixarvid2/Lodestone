(function(layer){
    "use strict";
    const H=HTMLElement.prototype,D=HTMLDialogElement.prototype,F=HTMLFormElement.prototype;
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), str=String;
    const attr=bind(Element.prototype.getAttribute), set=bind(Element.prototype.setAttribute);
    const remove=bind(Element.prototype.removeAttribute), find=bind(Element.prototype.querySelector);
    const contains=bind(Node.prototype.contains), closest=bind(Element.prototype.closest);
    const send=bind(EventTarget.prototype.dispatchEvent), focus=bind(H.focus), E=Event, ME=MouseEvent;
    const get=bind(WeakMap.prototype.get),save=bind(WeakMap.prototype.set);
    const Exception=DOMException, returns=new WeakMap(), previous=new WeakMap(), sources=new WeakMap();
    const busy=new WeakMap(), page=document;
    function method(p,k,value){def(p,k,{__proto__:null,value,writable:true,configurable:true})}
    function prop(p,k,get,set){def(p,k,{__proto__:null,get,set,configurable:true,enumerable:true})}
    function invalid(name="InvalidStateError"){throw new Exception("Invalid top layer state",name)}
    const setProto=Object.setPrototypeOf;
    class SubmitEvent extends E {
        constructor(type,init){super(type,init);setProto(this,SubmitEvent.prototype);
            def(this,"submitter",{__proto__:null,value:init?.submitter??null,enumerable:true})}
    }
    class ToggleEvent extends E {
        constructor(type,init){super(type,init);setProto(this,ToggleEvent.prototype);
            def(this,"oldState",{__proto__:null,value:str(init?.oldState??"")});
            def(this,"newState",{__proto__:null,value:str(init?.newState??"")});
            def(this,"source",{__proto__:null,value:init?.source??null})}
    }
    // The toggle events the bindings fire are made by the original Event constructor, so that a
    // parent the page swaps under ToggleEvent never runs and never gets the init record.
    const construct=Reflect.construct;
    function toggleEvent(type,init){
        const e=construct(E,[type,init],ToggleEvent);
        setProto(e,ToggleEvent.prototype);
        def(e,"oldState",{__proto__:null,value:init.oldState});
        def(e,"newState",{__proto__:null,value:init.newState});
        def(e,"source",{__proto__:null,value:init.source??null});
        return e;
    }
    def(globalThis,"SubmitEvent",{__proto__:null,value:SubmitEvent,configurable:true,writable:true});
    def(globalThis,"ToggleEvent",{__proto__:null,value:ToggleEvent,configurable:true,writable:true});
    def(globalThis,"__lodeSubmitEvent",{__proto__:null,value:e=>setProto(e,SubmitEvent.prototype)});
    const Detail=HTMLDetailsElement;
    def(globalThis,"__lodeDetails",{__proto__:null,value:function(){
        const batch=layer(8);
        for(let i=0;i<batch.length;i+=3)
            send(batch[i],toggleEvent("toggle",{__proto__:null,
                oldState:batch[i+1]?"open":"closed",newState:batch[i+2]?"open":"closed"}));
    }});
    const mode=el=>{
        const v=attr(el,"popover")?.toLowerCase();
        if(v===undefined)return null;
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
        if(!el.isConnected||el.ownerDocument!==page||layer(el)===1||layer(el)===5)invalid();
        if(get(busy,el)||open===(layer(el)>1))return layer(el)>1;
        save(busy,el,true);
        try{
            if(!fire(el,"beforetoggle",open,source)||!el.isConnected||!mode(el))return layer(el)>1;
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
    function openDialog(el,modal){
        if(get(busy,el))return;
        save(busy,el,true);
        try{show(el,modal)}finally{save(busy,el,false)}
    }
    function show(el,modal){
        if(el.open){
            if(modal!==(layer(el)===1))invalid();
            return;
        }
        if(layer(el)||(modal&&(!el.isConnected||el.ownerDocument!==page)))invalid();
        if(!fire(el,"beforetoggle",true)||el.open)return;
        save(previous,el,page.activeElement);
        if(modal)layer(el,1);
        set(el,"open","");
        focus(find(el,"[autofocus]")||find(el,"button:not(:disabled),input:not(:disabled),select,textarea,[tabindex]")||el);
        fire(el,"toggle",true);
    }
    function close(el,value,request){
        if(!el.open||get(busy,el))return;
        save(busy,el,true);
        try{finish(el,value,request)}finally{save(busy,el,false)}
    }
    function finish(el,value,request){
        if(request&&!send(el,new E("cancel",{__proto__:null,cancelable:true})))return;
        if(!el.open)return;
        fire(el,"beforetoggle",false);
        if(value!==undefined)el.returnValue=value;
        remove(el,"open");
        const old=get(previous,el);
        if(old?.isConnected)focus(old);
        fire(el,"toggle",false);
        send(el,new E("close"));
    }
    function closedBy(el){
        const v=attr(el,"closedby")?.toLowerCase();
        if(v==="any"||v==="none"||v==="closerequest")return v;
        return layer(el)===1?"closerequest":"none";
    }
    prop(D,"closedBy",function(){return closedBy(this)},function(v){set(this,"closedby",v)});
    prop(D,"open",function(){return attr(this,"open")!==null},function(v){if(v)set(this,"open","");else remove(this,"open")});
    prop(D,"returnValue",function(){return get(returns,this)??""},function(v){save(returns,this,str(v))});
    method(D,"show",function(){openDialog(this,false)});
    method(D,"showModal",function(){openDialog(this,true)});
    method(D,"close",function(v){close(this,v,false)});
    method(D,"requestClose",function(v){close(this,v,true)});
    function submit(form,button){
        const method=(button&&attr(button,"formmethod"))??attr(form,"method");
        if(method?.toLowerCase()!=="dialog")return false;
        const el=closest(form,"dialog");
        if(!el)return false;
        close(el,button?attr(button,"value")??"":undefined,false);
        return true;
    }
    const rawSubmit=bind(F.submit);
    method(F,"submit",function(){if(!submit(this,null))rawSubmit(this)});
    const rect=bind(Element.prototype.getBoundingClientRect);
    const assigned=new WeakMap();
    function popTarget(el){
        if(attr(el,"popovertarget")===null)return null;
        return get(assigned,el)??page.getElementById(attr(el,"popovertarget"));
    }
    for(const proto of [HTMLButtonElement.prototype,HTMLInputElement.prototype]){
        prop(proto,"popoverTargetElement",function(){return popTarget(this)},function(v){
            if(v==null){save(assigned,this,null);remove(this,"popovertarget");return}
            if(!(v instanceof Element))throw new TypeError("Expected Element");
            save(assigned,this,v);set(this,"popovertarget","");
        });
        prop(proto,"popoverTargetAction",function(){
            const v=attr(this,"popovertargetaction")?.toLowerCase();
            return v==="show"||v==="hide"?v:"toggle";
        },function(v){set(this,"popovertargetaction",v)});
    }
    const buttonProto=HTMLButtonElement.prototype,targets=new WeakMap(),lower=bind(String.prototype.toLowerCase),starts=bind(String.prototype.startsWith);
    const commands={__proto__:null,"show-modal":1,close:1,"request-close":1,"show-popover":1,"hide-popover":1,"toggle-popover":1};
    function command(button){
        const raw=attr(button,"command")??"";
        if(starts(raw,"--"))return raw;
        const k=lower(raw);return commands[k]?k:"";
    }
    function targetOf(button){
        const id=attr(button,"commandfor");
        return id===null?null:id?button.ownerDocument.getElementById(id):get(targets,button)??null;
    }
    prop(buttonProto,"command",function(){return command(this)},function(v){set(this,"command",v)});
    prop(buttonProto,"commandForElement",function(){return targetOf(this)},function(v){
        if(v!=null&&v.nodeType!==1)throw new TypeError("Expected Element");
        save(targets,this,v);
        if(v==null)remove(this,"commandfor");else set(this,"commandfor","");
    });
    function CommandEvent(type,init){
        if(!new.target)throw new TypeError("Expected new");
        const e=construct(E,[type,init],new.target);
        setProto(e,new.target.prototype);
        def(e,"command",{__proto__:null,value:str(init?.command??"")});
        def(e,"source",{__proto__:null,value:init?.source??null});
        return e;
    }
    setProto(CommandEvent.prototype,E.prototype);
    def(globalThis,"CommandEvent",{__proto__:null,value:CommandEvent,writable:true,configurable:true});
    function invoke(button){
        const el=targetOf(button),k=command(button);
        if(!k||!el||!el.isConnected||button.disabled||el.ownerDocument!==button.ownerDocument)return;
        if(!starts(k,"--")&&(k.endsWith("popover")?!mode(el):el.localName!=="dialog"))return;
        if(!send(el,new CommandEvent("command",{__proto__:null,cancelable:true,command:k,source:button})))return;
        if(k==="show-modal"){if(!el.open)openDialog(el,true)}
        else if(k==="close"||k==="request-close")close(el,button.value,k==="request-close");
        else if(!starts(k,"--"))pop(el,k==="show-popover"||k==="toggle-popover"&&!layer(el),button);
    }
    function activate(target,event){
        const invoker=closest(target,"button[commandfor]");
        if(invoker){invoke(invoker);return true}
        const button=closest(target,"button[popovertarget],input[popovertarget]");
        const el=button&&popTarget(button);
        if(!el||!mode(el)||button.disabled){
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
        const action=attr(button,"popovertargetaction")?.toLowerCase();
        pop(el,action==="show"||action!=="hide"&&!layer(el),button);
        return true;
    }
    method(H,"click",function(){
        if(this.disabled||layer(this,4)||!send(this,new ME("click",{__proto__:null,bubbles:true,cancelable:true})))return;
        if(activate(this))return;
        if(this.form&&this.type==="submit")this.form.requestSubmit(this);
        else if(this.form&&this.type==="reset")this.form.reset();
        else if(this.localName==="summary"&&this.parentElement instanceof Detail&&find(this.parentElement,"summary")===this)
            this.parentElement.open=!this.parentElement.open;
    });
    def(globalThis,"__lodeLayerDefault",{__proto__:null,value:function(target,e){
        if(e.type==="submit"){
            if(submit(target,e.submitter))return false;
            if(!layer(target,7))return true;
            const entries=globalThis.__lodeSubmitData?.(target,e.submitter);
            if(entries!=null){layer(target,6,e.submitter,entries);return false}
            return true;
        }
        if(e.type==="click"&&target.nodeType===1)return !activate(target,e);
        if(e.type==="keydown"&&e.key==="Escape"){
            const list=layer();
            for(let i=list.length-1;i>=0;i--){
                const el=list[i], kind=layer(el);
                if(kind===2){pop(el,false,get(sources,el));return false}
                if(kind===1){if(closedBy(el)!=="none")close(el,undefined,true);return false}
                if(kind===5){page.exitFullscreen();return false}
            }
        }
        return true;
    }});
})
