// Trusted input is consumed once. An editable selection uses live DOM
// offsets (UTF-16), including after a scripted change to the same range.
(function(take,host,ensureTransfer,device){
    "use strict";
    const def=Object.defineProperty, bind=f=>Function.call.bind(f), str=String;
    const bare=Object.setPrototypeOf,exec=bind(RegExp.prototype.exec);
    const pop=bind(Array.prototype.pop),push=bind(Array.prototype.push);
    const find=bind(Array.prototype.find),indexOf=bind(Array.prototype.indexOf);
    const attr=bind(Element.prototype.getAttribute), dispatch=bind(EventTarget.prototype.dispatchEvent);
    // Saving a lazy method keeps the original callable even when the page
    // later deletes or replaces the property. Editing first calls it on use.
    const doc=document, getSelection=bind(Document.prototype.getSelection), E=DOMException;
    const createRange=bind(Document.prototype.createRange);
    let cache;
    const current=()=>cache??=getSelection(doc);
    const editor=HTMLElement.prototype;
    def(editor,"contentEditable",{__proto__:null,configurable:true,get(){
        const v=attr(this,"contenteditable")?.toLowerCase();
        if(v==="")return "true";
        return ["true","false","plaintext-only"].includes(v)?v:"inherit";
    },set(value){
        value=str(value).toLowerCase();
        if(value==="inherit")this.removeAttribute("contenteditable");
        else if(["true","false","plaintext-only"].includes(value))this.setAttribute("contenteditable",value);
        else throw new E("Invalid contentEditable","SyntaxError");
    }});
    def(editor,"isContentEditable",{__proto__:null,configurable:true,get(){return !!host(this)}});
    def(doc,"designMode",{__proto__:null,configurable:true,get(){return host()?"on":"off"},set(v){
        v=str(v).toLowerCase();if(v==="on"||v==="off")host(v==="on");
    }});
    const Input=InputEvent, UI=UIEvent, construct=Reflect.construct, setProtoOf=Object.setPrototypeOf;
    class CompositionEvent extends UIEvent{
        constructor(type,options={__proto__:null}){
            super(type,options);
            def(this,"data",{__proto__:null,value:str(options?.data??""),enumerable:true});
        }
    }
    def(globalThis,"CompositionEvent",{__proto__:null,value:CompositionEvent,writable:true,configurable:true});
    function textNodes(root){
        const nodes=bare([],null),stack=bare([root],null);let seen=0;
        while(stack.length){
            const n=pop(stack);
            if(++seen>8192)throw new E("Editor subtree limit","QuotaExceededError");
            if(n.nodeType===3){push(nodes,n);continue}
            if(n.nodeType!==1 || host(n)!==root || exec(/^(script|style|template|select|textarea)$/,n.localName))continue;
            for(let c=n.lastChild;c;c=c.previousSibling){
                if(stack.length>=8192)throw new E("Editor subtree limit","QuotaExceededError");
                push(stack,c);
            }
        }
        return nodes;
    }
    function move(el,cmd,extend){
        const selection=current();
        const nodes=textNodes(el);
        let n=selection.focusNode,x=selection.focusOffset;
        if(cmd==="selectAll"){
            const end=nodes[nodes.length-1];
            selection.setBaseAndExtent(nodes[0]??el,0,end??el,end?.data.length??0);return true;
        }
        if(!nodes.length)return false;
        const left=cmd==="left"||cmd==="up"||cmd==="home";
        let i=indexOf(nodes,n);
        if(i<0){i=left?0:nodes.length-1;n=nodes[i];x=left?0:n.data.length}
        if(!extend&&!selection.isCollapsed&&(cmd==="left"||cmd==="right")){
            const r=selection.getRangeAt(0);
            n=left?r.startContainer:r.endContainer;x=left?r.startOffset:r.endOffset;
        }else if(cmd==="home")x=n.data.lastIndexOf("\n",x-1)+1;
        else if(cmd==="end"){const k=n.data.indexOf("\n",x);x=k<0?n.data.length:k}
        else if(cmd==="up"||cmd==="down"){
            const s=n.data,start=s.lastIndexOf("\n",x-1)+1,end=s.indexOf("\n",x);
            if(left&&start)x=Math.min(start-1,s.lastIndexOf("\n",start-2)+1+x-start);
            else if(!left&&end>=0){const next=s.indexOf("\n",end+1);x=Math.min(next<0?s.length:next,end+1+x-start)}
            else if(nodes[i+(left?-1:1)]){n=nodes[i+(left?-1:1)];x=Math.min(n.data.length,x-start)}
            else x=left?0:s.length;
        }else if(left){
            if(!x&&i){n=nodes[i-1];x=n.data.length}
            if(x)x-=x>1&&n.data.codePointAt(x-2)>65535?2:1;
        }else{
            if(x===n.data.length&&i<nodes.length-1){n=nodes[i+1];x=0}
            if(x<n.data.length)x+=n.data.codePointAt(x)>65535?2:1;
        }
        if(extend)selection.extend(n,x);else selection.setBaseAndExtent(n,x,n,x);
        return true;
    }
    function paragraph(el,n,x){
        const parent=n.nodeType===3?n.parentElement:n;
        const block=parent.closest("p,div,li");
        const split=block&&block!==el&&el.contains(block)?block:el;
        const r=createRange(doc);r.setStart(n,x);r.setEnd(split,split.childNodes.length);
        const p=doc.createElement("p");p.append(r.extractContents());
        if(!p.firstChild)p.append(doc.createElement("br"));
        if(split===el)el.append(p);else split.after(p);
        current().collapse(find(textNodes(el),t=>p.contains(t))??p,0);
    }
    const input={__proto__:null,insertFromComposition:"insertFromComposition",insertText:"insertText",insertParagraph:"insertParagraph",delete:"deleteContentBackward",
        forwardDelete:"deleteContentForward",paste:"insertFromPaste",cut:"deleteByCut"};
    let editing=false;
    function command(el,cmd,value,extend=false){
        if(!el||editing||value.length>65536)return false;
        const s=current();
        if(!s.rangeCount||!el.contains(s.anchorNode)||!el.contains(s.focusNode)){
            const nodes=textNodes(el),end=nodes[nodes.length-1];s.collapse(end??el,end?.data.length??0);
        }
        if(!input[cmd])return move(el,cmd,extend);
        const kind=input[cmd], data=cmd==="insertText"||cmd==="insertFromComposition"||cmd==="paste"?value:null;
        const event=type=>new Input(type,{__proto__:null,bubbles:true,cancelable:type==="beforeinput",inputType:kind,data});
        editing=true;
        try{
            if(!dispatch(el,event("beforeinput"))||host(el)!==el||!s.rangeCount)return false;
            if(cmd==="delete"||cmd==="forwardDelete"){
                if(s.isCollapsed)move(el,cmd==="delete"?"left":"right",true);
                if(s.isCollapsed)return false;
            }
            const r=s.getRangeAt(0);
            if(!el.contains(r.startContainer)||!el.contains(r.endContainer))return false;
            for(const n of [r.startContainer,r.endContainer])if(host(n.nodeType===3?n.parentElement:n)!==el)return false;
            if(!r.collapsed)r.deleteContents();
            let n=r.startContainer,x=r.startOffset;
            if(cmd==="insertParagraph"&&el.contentEditable!=="plaintext-only")paragraph(el,n,x);
            else if(data!==null||cmd==="insertParagraph"){
                const text=data??"\n";
                if(n.nodeType===3){n.insertData(x,text);x+=text.length}
                else{
                    if(n.firstChild?.localName==="br"&&n.childNodes.length===1)n.firstChild.remove();
                    const t=doc.createTextNode(text);n.insertBefore(t,n.childNodes[x]??null);n=t;x=text.length;
                }
                s.setBaseAndExtent(n,x,n,x);
            }else s.setBaseAndExtent(n,x,n,x);
            dispatch(el,event("input"));return true;
        }finally{editing=false}
    }
    const getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const active=getter(Document.prototype,"activeElement"),body=getter(Document.prototype,"body");
    const lower=bind(String.prototype.toLowerCase), includes=bind(Array.prototype.includes);
    function edit(name,value=""){
        const c=find(["insertText","delete","forwardDelete","insertParagraph","selectAll"],k=>lower(k)===name);
        const el=active(doc)??body(doc);
        return !!c&&!!el&&command(host(el),c,str(value));
    }
    def(globalThis,"__lodeInput",{__proto__:null,value:function(){
        const a=take();if(!a)return;
        // Never iterate a host record through a page-replaceable iterator.
        const cmd=a[0],el=a[1],n=a[2],data=a[3],x=a[4],y=a[5],extend=a[6];
        if(cmd==="externalDrop")return ensureTransfer()(cmd,el,n,data,x,y,a[7]);
        if(includes(["copy","cut","clipboardPaste","dragstart","drag","drop","dragend"],cmd))
            {
                const result=ensureTransfer()(cmd,el,n,data,x,y);
                if(result===undefined&&(cmd==="cut"||cmd==="copy")&&el&&host(el)
                    &&!current().isCollapsed&&host(el).contains(current().anchorNode)&&host(el).contains(current().focusNode)){
                    const text=current().toString();
                    if(cmd==="cut"&&text&&text.length<=65536)command(host(el),"cut","");
                    return text;
                }
                return result;
            }
        if(cmd==="notice"||cmd==="picker")return device(cmd,el,x,data);
        if(cmd==="compositionstart"||cmd==="compositionupdate"||cmd==="compositionend"||cmd==="cancelComposition"){
            // Made by the original UIEvent constructor, so that a swapped parent never runs.
            const send=kind=>{
                const e=construct(UI,[kind,{__proto__:null,bubbles:true}],CompositionEvent);
                setProtoOf(e,CompositionEvent.prototype);
                def(e,"data",{__proto__:null,value:str(data??""),enumerable:true});
                return dispatch(el,e);
            };
            if(cmd==="compositionstart"||cmd==="compositionend")return send(cmd);
            const cancel=cmd==="cancelComposition";
            if(!cancel)send(cmd);
            const inputType=cancel?"deleteCompositionText":"insertCompositionText";
            for(const type of ["beforeinput","input"])
                dispatch(el,new Input(type,{__proto__:null,bubbles:true,inputType,data,isComposing:true}));
            return true;
        }
        if(cmd==="accesskey"){el.click();return true}
        if(cmd==="place"){
            const selection=current();
            if(extend&&selection.rangeCount&&el.contains(selection.anchorNode))selection.extend(n,x);
            else selection.setBaseAndExtent(n,x,n,x);
            return true;
        }
        return command(el,cmd,data,extend);
    }});
    return Object.freeze({__proto__:null,edit,navigator,
        copy:()=>ensureTransfer()("copy",active(doc)??body(doc)??doc),
        connected:getter(Node.prototype,"isConnected"),
        text:bind(Blob.prototype.text),resolve:Promise.resolve.bind(Promise)
    });
})
