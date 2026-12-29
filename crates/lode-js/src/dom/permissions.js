// A lazy interface to the existing host capabilities. Activation and all
// host grants are checked by the native entry, including after an await.
(function(P, expose, ops, ask, blob) {
    "use strict";
    const C=ops[0], ranges=ops[1], nav=P.NavigatorPrototype, doc=P.page, documents=P.DocumentPrototype;
    const def=P.defineProperty, str=P.String, E=P.Event, dispatch=P.dispatchEvent;
    const Type=P.TypeError, Exception=P.DOMException;
    const global=(key,value)=>expose(P.global,key,{__proto__:null,value,configurable:true,writable:true});
    const method=(target,key,value)=>expose(target,key,{__proto__:null,value,configurable:true,writable:true});
    function deny(){throw new Exception("Host did not grant clipboard access","NotAllowedError")}
    class PermissionStatus extends P.EventTarget {
        constructor(){throw new Type("Illegal constructor")}
    }
    global("PermissionStatus",PermissionStatus);
    const only={__proto__:null};
    const lock=k=>{if(k!==only)throw new Type("Illegal constructor")};
    class Permissions {
        constructor(k){lock(k)}
        async query(descriptor) {
            const name=str(descriptor.name);
            if(name!=="clipboard-read" && name!=="clipboard-write" && name!=="geolocation" && name!=="notifications")
                throw new Type("Unknown permission");
            const state=ask("query",name);
            const status=P.setPrototypeOf(new P.EventTarget(),PermissionStatus.prototype);
            return granted(status,{__proto__:null,name,state,onchange:null});
        }
    }
    const granted=P.fields(PermissionStatus.prototype,["name","state","onchange"]);
    const statusOf=o=>{const s=granted(o);if(!s)throw new Type("Illegal invocation");return s};
    def(PermissionStatus.prototype,"onchange",P.accessor("onchange",o=>statusOf(o).onchange,
        (o,v)=>{statusOf(o).onchange=typeof v==="function"?v:null}));
    global("Permissions",Permissions);
    const permissions=new Permissions(only);
    expose(nav,"permissions",P.ofNavigator("permissions",()=>permissions));
    class UserActivation {
        constructor(k){lock(k)}
        get isActive(){return ask("active")}
        get hasBeenActive(){return ask("ever")}
    }
    global("UserActivation",UserActivation);
    const activation=P.freeze(new UserActivation(only));
    expose(nav,"userActivation",P.ofNavigator("userActivation",()=>activation));

    const slots=new P.WeakMap(), get=P.weakMapGet;
    function write(text){text=str(text);if(text.length>65536||!ask("write",text))deny()}
    async function readType(item,type) {
        const entry=get(slots,item)?.[type];
        if(!entry)throw new Exception("Unknown type","NotFoundError");
        const v=await entry;
        if(blob(v,"isBlob"))return v;
        if(typeof v!=="string")throw new Type("Expected Blob or string");
        return blob(v,"fromBytes",type);
    }
    const styles=new P.WeakMap();
    class ClipboardItem {
        constructor(items,options=undefined) {
            const types=P.keys(items),table={__proto__:null};
            if(!types.length||types.length>2)throw new Type("Expected clipboard data");
            for(let i=0;i<types.length;i++){
                const k=types[i];
                if(k!=="text/plain"&&k!=="image/png")throw new Exception("Unsupported type","NotSupportedError");
                table[k]=C.resolve(items[k]);
            }
            if(options!=null&&typeof options!=="object"&&typeof options!=="function")throw new Type("Invalid options");
            const v=options?.presentationStyle,style=v===undefined?"unspecified":str(v);
            if(style!=="unspecified"&&style!=="inline"&&style!=="attachment")throw new Type("Invalid presentation style");
            P.weakMapSet(styles,this,style);
            P.weakMapSet(slots,this,table);
            offered(this,{__proto__:null,types:P.freeze(types)});
        }
        static supports(k){return k==="text/plain"||k==="image/png"}
        get presentationStyle(){
            const style=get(styles,this);
            if(style===undefined)throw new Type("Expected ClipboardItem");
            return style;
        }
        getType(type){return readType(this,str(type))}
    }
    const offered=P.fields(ClipboardItem.prototype,["types"]);
    global("ClipboardItem",ClipboardItem);
    class Clipboard extends P.EventTarget {
        constructor(k){lock(k);super()}
        async writeText(text){write(text)}
        async readText(){const v=ask("read");return v===null?deny():v}
        async read(){
            const v=ask("item");
            if(v===null)deny();
            const type=typeof v==="string"?"text/plain":"image/png";
            return [new ClipboardItem({__proto__:null,[type]:blob(v,"fromBytes",type)})];
        }
        async write(items){
            if(items.length!==1||!ask("active"))deny();
            const item=items[0],entry=get(slots,item);
            if(!entry)throw new Type("Expected ClipboardItem");
            if(entry["image/png"]){
                const snapshot=blob(await readType(item,"image/png"),true);
                if(!snapshot||snapshot[2]!=="image/png"||!ask("png",snapshot[1]))deny();
            }else write(await C.text(await readType(item,"text/plain")));
        }
    }
    global("Clipboard",Clipboard);
    const clipboard=new Clipboard(only);
    expose(nav,"clipboard",P.ofNavigator("clipboard",()=>clipboard));
    method(documents,"execCommand",function execCommand(command,ui,value){
        P.ownerDocument(this);
        if(this!==doc)return false;
        ask("deprecatedExecCommand");
        const name=P.toLower(str(command));
        if(name!=="copy")return C.edit(name,value);
        if(!ask("active"))return false;
        // The keyboard and command paths share the transfer's access mode,
        // event factory, original getData and close-on-return behavior.
        const supplied=C.copy();
        const text=supplied===undefined?ranges().text():supplied;
        return text.length<=65536&&ask("write",text);
    });
    const notify=(el,name)=>dispatch(el??doc,new E(name,{__proto__:null,bubbles:true}));
    // Only the document of the page can have one. `ownerDocument` throws for what is no node.
    const mine=o=>{P.ownerDocument(o);return o===doc};
    expose(documents,"fullscreenEnabled",P.accessor("fullscreenEnabled",o=>mine(o)&&ask("enabled")));
    expose(documents,"fullscreenElement",P.accessor("fullscreenElement",o=>mine(o)?ask("current"):null));
    method(P.ElementPrototype,"requestFullscreen",async function(){
        if(!ask("enter",this)){
            notify(C.connected(this)?this:doc,"fullscreenerror");
            throw new Type("Fullscreen unavailable");
        }
        notify(this,"fullscreenchange");
    });
    method(documents,"exitFullscreen",async function exitFullscreen(){
        const el=mine(this)?ask("leave"):null;
        if(!el)throw new Type("Document is not fullscreen");
        notify(el,"fullscreenchange");
    });
})
