// Consume a trusted action only once. Installing the editor should not
// be necessary to handle a drag, file picker, notification or history edit.
(function(take,host){
    "use strict";
    const bind=fn=>Function.call.bind(fn);
    const getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const doc=document,html=HTMLElement.prototype,active=getter(Document.prototype,"activeElement");
    const body=getter(Document.prototype,"body"),includes=bind(Array.prototype.includes);
    const transfers=["copy","cut","clipboardPaste","dragstart","drag","drop","dragend"];
    return function(transfer,device,ranges){
        let editor,click;
        const copy=()=>transfer()("copy",active(doc)??body(doc)??doc);
        function deliver(){
            const a=take();if(!a)return;
            const cmd=a[0],el=a[1],n=a[2],data=a[3],x=a[4],y=a[5];
            if(cmd==="notice"||cmd==="picker")return device(cmd,el,x,data);
            if(cmd==="accesskey"){click(el);return true}
            if(cmd==="externalDrop")return transfer()(cmd,el,n,data,x,y,a[7]);
            if(!includes(transfers,cmd))return editor().input(cmd,el,n,data,x,a[6]);
            const result=transfer()(cmd,el,n,data,x,y);
            if(result!==undefined||!el||cmd!=="cut"&&cmd!=="copy")return result;
            const root=host(el);
            if(!root)return;
            const r=ranges(),s=r.snapshot();
            if(!s||s.collapsed||!r.nodes.contains(root,s.anchor)||!r.nodes.contains(root,s.focus))return;
            const text=r.text();
            if(cmd==="cut"&&text&&text.length<=65536)editor().command(root,"cut","");
            return text;
        }
        Object.defineProperty(globalThis,"__lodeInput",{__proto__:null,value:deliver});
        return Object.freeze({__proto__:null,ranges,html,active,body,InputEvent,UIEvent,
            navigator,copy,includes,construct:Reflect.construct,local:getter(Element.prototype,"localName"),
            edit:(name,value)=>editor().edit(name,value),
            connect:ensure=>{editor=ensure},connectClick:()=>{click=bind(html.click)},
            connected:getter(Node.prototype,"isConnected"),text:bind(Blob.prototype.text),
            resolve:Promise.resolve.bind(Promise),remove:bind(Element.prototype.removeAttribute),
            pop:bind(Array.prototype.pop),find:bind(Array.prototype.find),index:bind(Array.prototype.indexOf)
        });
    };
})
