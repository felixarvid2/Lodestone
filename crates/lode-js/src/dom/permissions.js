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
            if(!["clipboard-read","clipboard-write","geolocation","notifications"].includes(name))
                throw new TypeError("Unknown permission");
            return new PermissionStatus(name,ask("query",name));
        }
    }});
    function read(){const v=ask("read");return v===null?deny():v}
    function write(text){text=str(text);if(text.length>65536||!ask("write",text))deny()}
    def(navigator,"clipboard",{__proto__:null,value:{
        async writeText(text){write(text)},
        async readText(){return read()},
        async read(){
            const text=read();
            return [{types:["text/plain"],async getType(type){
                if(type!=="text/plain")throw new ex("Unknown type","NotFoundError");
                return new Blob([text],{type});
            }}];
        },
        async write(items){
            const item=items[0];
            if(!item||!item.types?.includes("text/plain"))deny();
            const blob=await item.getType("text/plain");
            write(await blob.text());
        }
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
