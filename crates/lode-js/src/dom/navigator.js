(function (agent,touches,online,estimate) {
    "use strict";
    const define = Object.defineProperty;
    class Navigator { constructor() { throw new TypeError("Illegal constructor"); } }
    const nav = Object.create(Navigator.prototype);
    const ua = agent();
    const fields = {userAgent:ua, appName:"Netscape", appVersion:ua, platform:"", vendor:"",
        language:"en-US", languages:Object.freeze(["en-US","en"]),
        cookieEnabled:false, hardwareConcurrency:2, webdriver:false};
    for (const [k,v] of Object.entries(fields))
        define(Navigator.prototype,k,{__proto__:null,get:()=>v,configurable:true,enumerable:true});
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
