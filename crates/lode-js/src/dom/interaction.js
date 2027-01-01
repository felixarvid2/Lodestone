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
    const SCAN_LIMIT=8192;
    const placeholders=new P.WeakMap();
    let paragraphSeparator="p";
    let typingItalic=false,typingAt=null;
    function placeholder(K){
        const br=P.createElement(doc,"br");
        P.weakMapSet(placeholders,br,true);
        return br;
    }
    // A block created empty carries one marked <br> placeholder; typing into it
    // replaces that placeholder instead of keeping an empty line.
    function dropPlaceholder(parent,K){
        const list=K.children(parent),n=K.count(list);
        for(let i=0;i<n&&i<SCAN_LIMIT;i++){
            const c=K.item(list,i);
            if(K.type(c)===1&&C.local(c)==="br"&&P.weakMapGet(placeholders,c)){
                K.remove(parent,c);return true;
            }
        }
        return false;
    }
    function dropNearest(n,K){
        let e=isText(n,K)?K.parentElement(n):(K.type(n)===1?n:null);
        for(let i=0;e&&i<512;i++,e=K.parentElement(e)){
            if(dropPlaceholder(e,K))return;
        }
    }
    // The computed style the editing commands read. A full edit returns a stray
    // exception as defaults: no layout host means no style, which keeps block
    // and collapsible white-space behaviour.
    function styleText(node,prop,K){
        const e=isText(node,K)?K.parentElement(node):(K.type(node)===1?node:null);
        if(!e)return "";
        try{return P.computedGet(P.computedStyle(e),prop)}catch(_e){return ""}
    }
    function blockLevel(node,K){
        const d=styleText(node,"display",K);
        if(!d)return true;
        return d!=="inline"&&d!=="inline-block"&&d!=="inline-flex"&&d!=="inline-grid"&&d!=="inline-table"&&d!=="contents";
    }
    // CSS Text 4 §4.1: preserve, preserve-breaks and break-spaces keep segment
    // breaks; preserve-spaces turns them into spaces.
    function keepsNewlines(node,K){
        const c=styleText(node,"white-space-collapse",K);
        return c==="preserve"||c==="preserve-breaks"||c==="break-spaces";
    }
    function contentNode(n,K){
        if(isText(n,K))return K.data(n).length>0;
        return K.type(n)===1;
    }
    // Bounded scans for whether the caret has content before or after it in its
    // block; on a huge sibling list they stop conservatively.
    function hasBefore(container,n,x,K){
        let steps=0;
        if(isText(n,K)){if(x>0)return true}
        else{
            const list=K.children(n),cnt=K.count(list);
            for(let i=0;i<x&&i<cnt;i++){
                if(++steps>SCAN_LIMIT)return true;
                if(contentNode(K.item(list,i),K))return true;
            }
        }
        let cur=n;
        while(cur&&cur!==container){
            for(let s=K.previous(cur);s;s=K.previous(s)){
                if(++steps>SCAN_LIMIT)return true;
                if(contentNode(s,K))return true;
            }
            cur=K.parent(cur);
        }
        return false;
    }
    function hasAfter(container,n,x,K){
        let steps=0;
        if(isText(n,K)){if(x<K.data(n).length)return true}
        else{
            const list=K.children(n),cnt=K.count(list);
            for(let i=x;i<cnt;i++){
                if(++steps>SCAN_LIMIT)return true;
                if(contentNode(K.item(list,i),K))return true;
            }
        }
        let cur=n;
        while(cur&&cur!==container){
            for(let s=K.next(cur);s;s=K.next(s)){
                if(++steps>SCAN_LIMIT)return true;
                if(contentNode(s,K))return true;
            }
            cur=K.parent(cur);
        }
        return false;
    }
    // The nearest splittable block (p, div or li) below the editing host.
    function splitParent(el,n,K){
        let e=isText(n,K)?K.parentElement(n):n;
        if(!e||K.type(e)!==1||e===el||!K.contains(el,e))return null;
        for(let i=0;e&&e!==el&&i<SCAN_LIMIT;i++){
            const name=C.local(e);
            if(name==="p"||name==="div"||name==="li")return e;
            e=K.parentElement(e);
        }
        return null;
    }
    function firstText(root,K){
        const stack=bare([root],null);let seen=0;
        while(stack.length){
            const node=pop(stack);
            if(++seen>SCAN_LIMIT)return null;
            if(isText(node,K))return node;
            if(K.type(node)===1||K.type(node)===11){
                for(let c=K.last(node);c;c=K.previous(c)){
                    if(stack.length>=SCAN_LIMIT)return null;
                    push(stack,c);
                }
            }
        }
        return null;
    }
    function childIndex(parent,node,K){
        let i=0;
        for(let c=K.first(parent);c&&c!==node&&i<SCAN_LIMIT;c=K.next(c))i++;
        return i;
    }
    function placeIn(r,target,K){
        const t=firstText(target,K);
        if(t)r.place(t,0);else r.place(target,0);
    }
    // insertLineBreak and insertParagraph in an inline editing host: a line feed
    // where white-space keeps newlines, else <br>. A trailing break adds one more
    // so the last line stays visible.
    function insertBreak(el,n,x,r,K){
        const par=splitParent(el,n,K),box=par??el;
        const end=!hasAfter(box,n,x,K);
        if(keepsNewlines(n,K)){
            const text=end?"\n\n":"\n";
            if(isText(n,K)){K.insertData(n,x,text);r.place(n,x+1)}
            else{
                const t=K.textNode(doc,text);
                K.insert(n,t,K.item(K.children(n),x));
                r.place(t,1);
            }
            return;
        }
        let parent,ref;
        if(isText(n,K)){
            parent=K.parent(n);
            const len=K.data(n).length;
            if(x<=0)ref=n;
            else if(x>=len)ref=K.next(n);
            else ref=K.split(n,x);
        }else{parent=n;ref=K.item(K.children(n),x)}
        const br=P.createElement(doc,"br");K.insert(parent,br,ref);
        if(end){const br2=P.createElement(doc,"br");K.insert(parent,br2,ref)}
        r.place(parent,childIndex(parent,br,K)+1);
    }
    function insertTextAt(n,x,text,r,K,italic){
        if(!text){r.place(n,x);return}
        dropNearest(n,K);
        if(italic&&isText(n,K)){
            const parent=K.parent(n);
            if(parent&&K.type(parent)===1&&C.local(parent)==="i"){
                K.insertData(n,x,text);r.place(n,x+text.length);
                return;
            }
        }
        if(italic){
            let parent,ref;
            if(isText(n,K)){
                parent=K.parent(n);
                const len=K.data(n).length;
                if(x<=0)ref=n;
                else if(x>=len)ref=K.next(n);
                else ref=K.split(n,x);
            }else{
                parent=n;
                const list=K.children(n);
                if(K.count(list)===1){
                    const only=K.item(list,0);
                    if(K.type(only)===1&&C.local(only)==="br")K.remove(n,only);
                }
                ref=K.item(K.children(n),x);
            }
            const i=P.createElement(doc,"i"),t=K.textNode(doc,text);
            K.append(i,t);K.insert(parent,i,ref);
            r.place(t,text.length);
            return;
        }
        if(isText(n,K)){K.insertData(n,x,text);r.place(n,x+text.length);return}
        const list=K.children(n);
        if(K.count(list)===1){
            const only=K.item(list,0);
            if(K.type(only)===1&&C.local(only)==="br")K.remove(n,only);
        }
        const t=K.textNode(doc,text);
        K.insert(n,t,K.item(K.children(n),x));
        r.place(t,text.length);
    }
    function splitParagraph(par,n,x,r,K){
        const block=blockLevel(par,K);
        if(!hasBefore(par,n,x,K)){
            let holder,target;
            if(block){holder=K.clone(par,false);target=holder}
            else{holder=P.createElement(doc,"div");target=K.clone(par,false);K.append(holder,target)}
            K.append(target,placeholder(K));
            K.insert(K.parent(par),holder,par);
            r.place(target,0);
            return;
        }
        const end=!hasAfter(par,n,x,K);
        const contents=r.extract(n,x,par);
        let outer,container;
        if(block){outer=K.clone(par,false);container=outer}
        else{outer=P.createElement(doc,"div");container=K.clone(par,false);K.append(outer,container)}
        if(contents)K.append(container,contents);
        if(end)K.append(container,placeholder(K));
        K.insert(K.parent(par),outer,K.next(par));
        placeIn(r,container,K);
    }
    function splitHost(el,n,x,r,K){
        if(!hasBefore(el,n,x,K)){
            const sep=P.createElement(doc,paragraphSeparator);
            K.append(sep,placeholder(K));
            K.insert(el,sep,K.first(el));
            r.place(sep,0);
            return;
        }
        const end=!hasAfter(el,n,x,K);
        const contents=r.extract(n,x,el);
        const sep=P.createElement(doc,paragraphSeparator);
        if(contents)K.append(sep,contents);
        if(end)K.append(sep,placeholder(K));
        K.append(el,sep);
        placeIn(r,sep,K);
    }
    function paragraph(el,n,x,r,K){
        const par=splitParent(el,n,K);
        if(par)splitParagraph(par,n,x,r,K);
        else if(blockLevel(el,K))splitHost(el,n,x,r,K);
        else insertBreak(el,n,x,r,K);
    }
    function samePosition(a,b){
        return !!a&&!!b&&a.collapsed&&b.collapsed&&a.start===b.start&&a.startOffset===b.startOffset;
    }
    const input={__proto__:null,insertFromComposition:"insertFromComposition",insertText:"insertText",insertParagraph:"insertParagraph",insertLineBreak:"insertLineBreak",delete:"deleteContentBackward",
        forwardDelete:"deleteContentForward",paste:"insertFromPaste",cut:"deleteByCut"};
    let editing=false;
    function command(el,cmd,value,extend=false){
        if(!el||editing||value.length>65536)return false;
        const r=ranges(),K=r.nodes,initial=r.snapshot();
        if(!initial||!K.contains(el,initial.anchor)||!K.contains(el,initial.focus)){
            const nodes=textNodes(el,K),end=nodes[nodes.length-1];
            r.collapse(end??el,end?K.data(end).length:0);
        }
        if(cmd==="defaultParagraphSeparator"){
            const v=lower(value);
            if(v!=="div"&&v!=="p")return false;
            paragraphSeparator=v;return true;
        }
        if(cmd==="italic"){
            const s=r.snapshot();
            if(!s||!s.collapsed)return false;
            if(typingItalic&&samePosition(s,typingAt)){typingItalic=false;typingAt=null}
            else{typingItalic=true;typingAt=s}
            return true;
        }
        if(!input[cmd]){typingItalic=false;typingAt=null;return move(el,cmd,extend)}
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
            if(typingItalic&&!samePosition(s,typingAt)){typingItalic=false;typingAt=null}
            const n=s.start,x=s.startOffset,plain=content(el)==="plaintext-only";
            if(cmd==="insertLineBreak"){
                if(plain)insertTextAt(n,x,"\n",r,K,false);
                else insertBreak(el,n,x,r,K);
            }else if(cmd==="insertParagraph"||(cmd==="insertText"&&data==="\n")){
                if(plain)insertTextAt(n,x,"\n",r,K,false);
                else paragraph(el,n,x,r,K);
            }else if(data!==null){
                insertTextAt(n,x,data,r,K,typingItalic&&cmd==="insertText");
            }
            if(typingItalic){
                const after=r.snapshot();
                if(after&&after.collapsed)typingAt=after;
                else{typingItalic=false;typingAt=null}
            }
            dispatch(el,event("input"));return true;
        }finally{editing=false}
    }
    const commands=["insertText","delete","forwardDelete","insertParagraph","insertLineBreak","selectAll","italic","defaultParagraphSeparator"];
    function edit(name,value=""){
        const c=C.find(commands,k=>lower(k)===name);
        if(!c)return false;
        value=str(value);
        if(lower(c)==="defaultparagraphseparator"){
            if(value.length>65536)return false;
            const v=lower(value);
            if(v!=="div"&&v!=="p")return false;
            paragraphSeparator=v;return true;
        }
        const el=C.active(doc)??C.body(doc);
        return !!el&&command(host(el),c,value);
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
