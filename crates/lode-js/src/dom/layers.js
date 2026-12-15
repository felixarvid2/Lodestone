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
    const mode=el=>{
        const v=attr(el,"popover")?.toLowerCase();
        if(v===undefined)return null;
        return v==="manual"||v==="hint"?v:"auto";
    };
    function fire(el,type,open,source=null){
        const e=new E(type,{cancelable:type==="beforetoggle"&&open});
        def(e,"oldState",{__proto__:null,value:open?"closed":"open"});
        def(e,"newState",{__proto__:null,value:open?"open":"closed"});
        def(e,"source",{__proto__:null,value:source});
        return send(el,e);
    }
    function dismiss(target,source){
        const list=layer();
        for(let i=list.length-1;i>=0;i--){
            const n=list[i];
            if(layer(n)!==2)continue;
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
            if(kind==="auto"){
                if(open)dismiss(el,source);
                else {
                    const list=layer();
                    for(let i=list.length-1;i>=0&&list[i]!==el;i--)
                        if(layer(list[i])===2)pop(list[i],false);
                }
            }
            layer(el,open?(kind==="auto"?2:3):0);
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
        if(request&&!send(el,new E("cancel",{cancelable:true})))return;
        if(!el.open)return;
        fire(el,"beforetoggle",false);
        if(value!==undefined)el.returnValue=value;
        remove(el,"open");
        const old=get(previous,el);
        if(old?.isConnected)focus(old);
        fire(el,"toggle",false);
        send(el,new E("close"));
    }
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
    function activate(target){
        const button=closest(target,"button[popovertarget],input[popovertarget]");
        const el=button&&page.getElementById(attr(button,"popovertarget"));
        if(!el||!mode(el)||button.disabled){dismiss(target);return false}
        const action=attr(button,"popovertargetaction")?.toLowerCase();
        pop(el,action==="show"||action!=="hide"&&!layer(el),button);
        return true;
    }
    method(H,"click",function(){
        if(this.disabled||layer(this,4)||!send(this,new ME("click",{bubbles:true,cancelable:true})))return;
        if(!activate(this)&&this.form&&this.type==="submit")this.form.requestSubmit(this);
    });
    def(globalThis,"__lodeLayerDefault",{__proto__:null,value:function(target,e){
        if(e.type==="submit")return !submit(target,e.submitter);
        if(e.type==="click"&&target.nodeType===1)return !activate(target);
        if(e.type==="keydown"&&e.key==="Escape"){
            const list=layer();
            for(let i=list.length-1;i>=0;i--){
                const el=list[i], kind=layer(el);
                if(kind===2){pop(el,false,get(sources,el));return false}
                if(kind===1){close(el,undefined,true);return false}
                if(kind===5){page.exitFullscreen();return false}
            }
        }
        return true;
    }});
})
