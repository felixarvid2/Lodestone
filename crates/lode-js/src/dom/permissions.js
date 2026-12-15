(function(ask){
    "use strict";
    const def=Object.defineProperty,str=String,doc=document,ex=DOMException,E=Event;
    const dispatch=Function.call.bind(EventTarget.prototype.dispatchEvent);
    function deny(){throw new ex("Host did not grant clipboard access","NotAllowedError")}
    class PermissionStatus extends EventTarget{
        constructor(name,state){super();def(this,"name",{__proto__:null,value:name});def(this,"state",{__proto__:null,value:state});this.onchange=null}
    }
    def(globalThis,"PermissionStatus",{__proto__:null,value:PermissionStatus,configurable:true,writable:true});
    def(navigator,"permissions",{__proto__:null,value:{
        async query(descriptor){
            const name=str(descriptor.name);
            if(name!=="clipboard-read"&&name!=="clipboard-write"&&name!=="geolocation"&&name!=="notifications")
                throw new TypeError("Unknown permission");
            return new PermissionStatus(name,ask("query",name));
        }
    }});
    function read(){const v=ask("read");return v===null?deny():v}
    function write(text){text=str(text);if(text.length>65536||!ask("write",text))deny()}
    const bind=f=>Function.call.bind(f),slots=new WeakMap(),get=bind(WeakMap.prototype.get),set=bind(WeakMap.prototype.set);
    const B=Blob,textOf=bind(B.prototype.text),bytes=bind(B.prototype.arrayBuffer);
    const freeze=Object.freeze,keys=Object.keys,resolve=Promise.resolve.bind(Promise);
    const activation=freeze({get isActive(){return ask("active")},get hasBeenActive(){return ask("ever")}});
    def(navigator,"userActivation",{__proto__:null,value:activation});
    class ClipboardItem {
        constructor(items){
            const types=keys(items),table={__proto__:null};
            if(!types.length||types.length>2)throw new TypeError("Expected clipboard data");
            for(let i=0;i<types.length;i++){
                const k=types[i];if(k!=="text/plain"&&k!=="image/png")throw new ex("Unsupported type","NotSupportedError");
                table[k]=resolve(items[k]);
            }
            set(slots,this,table);
            def(this,"types",{__proto__:null,value:freeze(types)});
        }
        static supports(k){return k==="text/plain"||k==="image/png"}
        get presentationStyle(){return "unspecified"}
        async getType(type){
            const entry=get(slots,this)?.[type];
            if(!entry)throw new ex("Unknown type","NotFoundError");
            const v=await entry;
            if(v instanceof B)return v;
            if(typeof v!=="string")throw new TypeError("Expected Blob or string");
            return new B([v],{__proto__:null,type});
        }
    }
    const readType=bind(ClipboardItem.prototype.getType);
    def(globalThis,"ClipboardItem",{__proto__:null,value:ClipboardItem,writable:true,configurable:true});
    def(navigator,"clipboard",{__proto__:null,value:{
        async writeText(text){write(text)},
        async readText(){return read()},
        async read(){
            const v=ask("item");if(v===null)deny();
            const type=typeof v==="string"?"text/plain":"image/png";
            return [new ClipboardItem({__proto__:null,[type]:new B([v],{__proto__:null,type})})];
        },
        async write(items){
            if(items.length!==1||!ask("active"))deny();
            const item=items[0],entry=get(slots,item);
            if(!entry)throw new TypeError("Expected ClipboardItem");
            if(entry["image/png"]){
                const blob=await readType(item,"image/png");
                if(blob.type!=="image/png"||blob.size>1048576||!ask("png",await bytes(blob)))deny();
            }else write(await textOf(await readType(item,"text/plain")));
        }
    }});
    const exec=bind(Document.prototype.execCommand??doc.execCommand);
    def(doc,"execCommand",{__proto__:null,configurable:true,writable:true,value:function(command,ui,value){
        ask("deprecatedExecCommand");
        if(str(command).toLowerCase()!=="copy")return exec(this,command,ui,value);
        if(!ask("active"))return false;
        const el=doc.activeElement??doc.body,data=new DataTransfer();
        const ok=dispatch(el,new ClipboardEvent("copy",{__proto__:null,bubbles:true,cancelable:true,clipboardData:data}));
        const text=ok?str(doc.getSelection()):data.getData("text");
        return text.length<=65536&&ask("write",text);
    }});
    const notify=(el,name)=>dispatch(el??doc,new E(name,{bubbles:true}));
    def(doc,"fullscreenEnabled",{__proto__:null,get(){return ask("enabled")}});
    def(doc,"fullscreenElement",{__proto__:null,get(){return ask("current")}});
    def(Element.prototype,"requestFullscreen",{__proto__:null,configurable:true,writable:true,value:async function(){
        if(!ask("enter",this)){
            notify(this.isConnected?this:doc,"fullscreenerror");
            throw new TypeError("Fullscreen unavailable");
        }
        notify(this,"fullscreenchange");
    }});
    def(doc,"exitFullscreen",{__proto__:null,configurable:true,writable:true,value:async function(){
        const el=ask("leave");if(!el)throw new TypeError("Document is not fullscreen");
        notify(el,"fullscreenchange");
    }});
})
