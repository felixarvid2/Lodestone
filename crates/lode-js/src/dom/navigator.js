(function (agent,touches,online,estimate,cookies) {
    "use strict";
    const define = Object.defineProperty, Type = TypeError, Refused = DOMException, document = globalThis.document;
    // The script engine's own kind of error, which only Firefox shows pages: some take it for Firefox.
    delete globalThis.InternalError;
    // Memory shared between threads makes an exact clock. Pages that are not isolated from other
    // origins do not have it, and none is here (`crossOriginIsolated`).
    delete globalThis.SharedArrayBuffer;
    class Navigator { constructor() { throw new TypeError("Illegal constructor"); } }
    const nav = Object.create(Navigator.prototype);
    const ua = agent();
    const fields = {userAgent:ua, appName:"Netscape", appVersion:ua.replace(/^Mozilla\//,""), platform:"", vendor:"",
        language:"en-US", languages:Object.freeze(["en-US","en"]),
        hardwareConcurrency:2, webdriver:false, pdfViewerEnabled:false, doNotTrack:null,
        // The values every browser gives.
        product:"Gecko", productSub:"20030107", vendorSub:"", appCodeName:"Mozilla"};
    for (const [k,v] of Object.entries(fields))
        define(Navigator.prototype,k,{__proto__:null,get:()=>v,configurable:true,enumerable:true});
    define(Navigator.prototype,"cookieEnabled",{__proto__:null,get:()=>cookies(),configurable:true,enumerable:true});
    // Whether this document has its cookies and storage. The host decides that alone: asking for them
    // changes nothing, so a frame of another site is refused as a user who says no would.
    const inner=typeof Document==="function"&&Document.prototype;
    const asks={
        async hasStorageAccess(){if(this!==document)throw new Type("Illegal invocation");return cookies()},
        async requestStorageAccess(){
            if(this!==document)throw new Type("Illegal invocation");
            if(!cookies())throw new Refused("Storage access is refused","NotAllowedError");
        },
    };
    if(inner)for(const k of ["hasStorageAccess","requestStorageAccess"])
        define(inner,k,{__proto__:null,value:asks[k],writable:true,configurable:true,enumerable:true});
    define(Navigator.prototype,"javaEnabled",{__proto__:null,value:{javaEnabled(){return false}}.javaEnabled,
        writable:true,configurable:true,enumerable:true});
    // There is no plugin and no PDF viewer: both lists are empty.
    let making=false;
    function list(name,element){
        const C={[name]:class{
            constructor(){if(!making)throw new TypeError("Illegal constructor")}
            get length(){return 0}
            item(){return null}
            namedItem(){return null}
        }}[name];
        if(name==="PluginArray")define(C.prototype,"refresh",{__proto__:null,value:{refresh(){}}.refresh,
            writable:true,configurable:true,enumerable:true});
        const E={[element]:class{constructor(){throw new TypeError("Illegal constructor")}}}[element];
        define(C.prototype,Symbol.iterator,{__proto__:null,value:Array.prototype.values,writable:true,configurable:true});
        define(window,name,{__proto__:null,value:C,writable:true,configurable:true});
        define(window,element,{__proto__:null,value:E,writable:true,configurable:true});
        making=true;
        const value=new C();
        making=false;
        return value;
    }
    const plugins=list("PluginArray","Plugin"),types=list("MimeTypeArray","MimeType");
    define(Navigator.prototype,"plugins",{__proto__:null,get:()=>plugins,configurable:true,enumerable:true});
    define(Navigator.prototype,"mimeTypes",{__proto__:null,get:()=>types,configurable:true,enumerable:true});
    class StorageManager {
        async estimate(){const r=estimate();return {usage:r[0],quota:r[1]}}
        async persist(){return false}
        async persisted(){return false}
    }
    const storage=new StorageManager();
    define(window,"StorageManager",{__proto__:null,value:StorageManager,writable:true,configurable:true});
    define(Navigator.prototype,"storage",{__proto__:null,get:()=>storage,configurable:true,enumerable:true});
    define(Navigator.prototype,"onLine",{__proto__:null,get:()=>online(),configurable:true,enumerable:true});
    define(Navigator.prototype,"maxTouchPoints",{__proto__:null,get:()=>touches(),configurable:true,enumerable:true});
    define(window,"Navigator",{__proto__:null,value:Navigator,configurable:true,writable:true});
    define(window,"navigator",{__proto__:null,get:()=>nav,configurable:true,enumerable:true});
})
