// Trusted editing uses native live boundaries. A beforeinput listener may
// change either the tree or selection, so re-read both before every write.
(function(P,share,C,host){
    "use strict";
    const def=P.defineProperty,str=P.String,lower=P.lower,attr=P.attr,dispatch=P.dispatchEvent;
    const doc=P.page,E=P.DOMException,editor=C.html,ranges=C.ranges;
    const bare=P.setPrototypeOf,exec=P.regexpExec,push=P.arrayPush,pop=C.pop;
    const modes=["true","false","plaintext-only"];
    function content(el){
        const raw=attr(el,"contenteditable");
        if(raw===null)return "inherit";
        const v=lower(raw);
        if(v==="")return "true";
        return C.includes(modes,v)?v:"inherit";
    }
    share(editor,"contentEditable",{__proto__:null,configurable:true,get(){return content(this)},set(value){
        value=lower(str(value));
        if(value==="inherit")C.remove(this,"contenteditable");
        else if(C.includes(modes,value))P.attribute(this,"contenteditable",value);
        else throw new E("Invalid contentEditable","SyntaxError");
    }});
    share(editor,"isContentEditable",{__proto__:null,configurable:true,get(){return !!host(this)}});
    share(doc,"designMode",{__proto__:null,configurable:true,get(){return host()?"on":"off"},set(v){
        v=lower(str(v));if(v==="on"||v==="off")host(v==="on");
    }});
    const Input=C.InputEvent,UI=C.UIEvent;
    class CompositionEvent extends UI{
        constructor(type,options={__proto__:null}){
            super(type,options);
            bare(this,new.target.prototype);
            compose(this,{__proto__:null,data:str(options?.data??"")});
        }
    }
    const compose=P.fields(CompositionEvent.prototype,["data"]);
    share(P.global,"CompositionEvent",{__proto__:null,value:CompositionEvent,writable:true,configurable:true});
    // UI Events §5.2.3.2 (legacy): the arguments are (type, bubbles, cancelable, view, data), and
    // an event that is being dispatched keeps its values. `type` is required.
    const initUI=UI.prototype.initUIEvent,apply=P.reflectApply;
    function legacyInit(fields,event,args,name){
        if(fields(event)===undefined)throw new P.TypeError("Illegal invocation");
        if(args.length<1)throw new P.TypeError("Failed to execute '"+name+"': 1 argument required, but only 0 present.");
        const data=args.length>4?str(args[4]):"";
        if(event.eventPhase!==0)return;
        apply(initUI,event,[args[0],args[1],args[2],args[3]]);
        fields(event,{__proto__:null,data});
    }
    def(CompositionEvent.prototype,"initCompositionEvent",{__proto__:null,configurable:true,writable:true,value:function initCompositionEvent(type){
        legacyInit(compose,this,arguments,"initCompositionEvent");
    }});
    // UI Events §5.2.3.1: TextEvent, with a legacy initialiser (type, bubbles, cancelable, view,
    // data, inputMethod). Deviation: the input method is accepted and not kept.
    class TextEvent extends UI{
        constructor(type,options={__proto__:null}){
            super(type,options);
            bare(this,new.target.prototype);
            text(this,{__proto__:null,data:""});
        }
    }
    const text=P.fields(TextEvent.prototype,["data"]);
    def(TextEvent.prototype,"initTextEvent",{__proto__:null,configurable:true,writable:true,value:function initTextEvent(type){
        legacyInit(text,this,arguments,"initTextEvent");
    }});
    share(P.global,"TextEvent",{__proto__:null,value:TextEvent,writable:true,configurable:true});
    // Text, or a CDATA section (which is one).
    function isText(n,K){const t=K.type(n);return t===3||t===4;}
    function textNodes(root,K){
        const nodes=bare([],null),stack=bare([root],null);let seen=0;
        while(stack.length){
            const n=pop(stack);
            if(++seen>8192)throw new E("Editor subtree limit","QuotaExceededError");
            if(isText(n,K)){push(nodes,n);continue}
            if(K.type(n)!==1||host(n)!==root||exec(/^(script|style|template|select|textarea)$/,C.local(n)))continue;
            for(let c=K.last(n);c;c=K.previous(c)){
                if(stack.length>=8192)throw new E("Editor subtree limit","QuotaExceededError");
                push(stack,c);
            }
        }
        return nodes;
    }
    function move(el,cmd,extend){
        const r=ranges(),K=r.nodes,s=r.snapshot(),nodes=textNodes(el,K);
        if(cmd==="selectAll"){
            const end=nodes[nodes.length-1];
            r.place(nodes[0]??el,0,end??el,end?K.data(end).length:0);return true;
        }
        if(!nodes.length||!s)return false;
        let n=s.focus,x=s.focusOffset;
        const left=cmd==="left"||cmd==="up"||cmd==="home";
        let i=C.index(nodes,n);
        if(i<0){i=left?0:nodes.length-1;n=nodes[i];x=left?0:K.data(n).length}
        if(!extend&&!s.collapsed&&(cmd==="left"||cmd==="right")){
            n=left?s.start:s.end;x=left?s.startOffset:s.endOffset;
        }else if(cmd==="home")x=x?K.lastIndex(K.data(n),"\n",x-1)+1:0;
        else if(cmd==="end"){
            const text=K.data(n),k=P.indexString(text,"\n",x);x=k<0?text.length:k;
        }else if(cmd==="up"||cmd==="down"){
            const text=K.data(n),start=x?K.lastIndex(text,"\n",x-1)+1:0,end=P.indexString(text,"\n",x);
            if(left&&start)x=K.min(start-1,(start>1?K.lastIndex(text,"\n",start-2)+1:0)+x-start);
            else if(!left&&end>=0){
                const next=P.indexString(text,"\n",end+1);x=K.min(next<0?text.length:next,end+1+x-start);
            }else if(nodes[i+(left?-1:1)]){
                n=nodes[i+(left?-1:1)];x=K.min(K.data(n).length,x-start);
            }else x=left?0:text.length;
        }else if(left){
            if(!x&&i){n=nodes[i-1];x=K.data(n).length}
            if(x)x-=x>1&&K.codePoint(K.data(n),x-2)>65535?2:1;
        }else{
            if(x===K.data(n).length&&i<nodes.length-1){n=nodes[i+1];x=0}
            if(x<K.data(n).length)x+=K.codePoint(K.data(n),x)>65535?2:1;
        }
        if(extend)r.place(s.anchor,s.anchorOffset,n,x);else r.place(n,x);
        return true;
    }
    function paragraph(el,n,x,r,K){
        const parent=isText(n,K)?K.parentElement(n):n;
        const block=K.closest(parent,"p,div,li");
        const split=block&&block!==el&&K.contains(el,block)?block:el;
        const contents=r.extract(n,x,split);
        const p=P.createElement(doc,"p");K.append(p,contents);
        if(!K.first(p))K.append(p,P.createElement(doc,"br"));
        if(split===el)K.append(el,p);else K.insert(K.parent(split),p,K.next(split));
        r.collapse(C.find(textNodes(el,K),t=>K.contains(p,t))??p,0);
    }
    const input={__proto__:null,insertFromComposition:"insertFromComposition",insertText:"insertText",insertParagraph:"insertParagraph",delete:"deleteContentBackward",
        forwardDelete:"deleteContentForward",paste:"insertFromPaste",cut:"deleteByCut"};
    let editing=false;
    function command(el,cmd,value,extend=false){
        if(!el||editing||value.length>65536)return false;
        const r=ranges(),K=r.nodes,initial=r.snapshot();
        if(!initial||!K.contains(el,initial.anchor)||!K.contains(el,initial.focus)){
            const nodes=textNodes(el,K),end=nodes[nodes.length-1];
            r.collapse(end??el,end?K.data(end).length:0);
        }
        if(!input[cmd])return move(el,cmd,extend);
        const kind=input[cmd], data=cmd==="insertText"||cmd==="insertFromComposition"||cmd==="paste"?value:null;
        const event=type=>new Input(type,{__proto__:null,bubbles:true,cancelable:type==="beforeinput",inputType:kind,data});
        const inside=n=>K.contains(el,n)&&host(isText(n,K)?K.parentElement(n):n)===el;
        editing=true;
        try{
            if(!dispatch(el,event("beforeinput"))||host(el)!==el)return false;
            let s=r.snapshot();
            if(!s||!inside(s.start)||!inside(s.end))return false;
            if(cmd==="delete"||cmd==="forwardDelete"){
                if(s.collapsed){
                    move(el,cmd==="delete"?"left":"right",true);
                    s=r.snapshot();
                }
                if(!s||s.collapsed||!inside(s.start)||!inside(s.end))return false;
            }
            if(!s.collapsed){
                r.erase();
                s=r.snapshot();
                if(!s||!inside(s.start))return false;
            }
            let n=s.start,x=s.startOffset;
            if(cmd==="insertParagraph"&&content(el)!=="plaintext-only")paragraph(el,n,x,r,K);
            else{
                if(data!==null||cmd==="insertParagraph"){
                    const text=data??"\n";
                    if(isText(n,K)){K.insertData(n,x,text);x+=text.length}
                    else{
                        const first=K.first(n),list=K.children(n);
                        if(first&&K.type(first)===1&&C.local(first)==="br"&&K.count(list)===1)K.remove(n,first);
                        const t=K.textNode(doc,text);K.insert(n,t,K.item(list,x));n=t;x=text.length;
                    }
                }
                r.place(n,x);
            }
            dispatch(el,event("input"));return true;
        }finally{editing=false}
    }
    const commands=["insertText","delete","forwardDelete","insertParagraph","selectAll"];
    function edit(name,value=""){
        const c=C.find(commands,k=>lower(k)===name);
        const el=C.active(doc)??C.body(doc);
        return !!c&&!!el&&command(host(el),c,str(value));
    }
    function deliver(cmd,el,n,data,x,extend){
        if(cmd==="compositionstart"||cmd==="compositionupdate"||cmd==="compositionend"||cmd==="cancelComposition"){
            const send=kind=>{
                const e=C.construct(UI,[kind,{__proto__:null,bubbles:true}],CompositionEvent);
                bare(e,CompositionEvent.prototype);
                compose(e,{__proto__:null,data:str(data??"")});
                return dispatch(el,e);
            };
            if(cmd==="compositionstart"||cmd==="compositionend")return send(cmd);
            const cancel=cmd==="cancelComposition";
            if(!cancel)send(cmd);
            const inputType=cancel?"deleteCompositionText":"insertCompositionText";
            const fire=type=>dispatch(el,new Input(type,{__proto__:null,bubbles:true,inputType,data,isComposing:true}));
            fire("beforeinput");fire("input");
            return true;
        }
        if(cmd==="place"){
            const r=ranges(),s=r.snapshot();
            if(extend&&s&&r.nodes.contains(el,s.anchor))r.place(s.anchor,s.anchorOffset,n,x);
            else r.place(n,x);
            return true;
        }
        return command(el,cmd,data,extend);
    }
    return P.freeze({__proto__:null,edit,input:deliver,command});
})
