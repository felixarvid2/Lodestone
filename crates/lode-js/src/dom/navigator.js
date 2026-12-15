(function (agent,touches) {
    "use strict";
    const define = Object.defineProperty;
    class Navigator { constructor() { throw new TypeError("Illegal constructor"); } }
    const nav = Object.create(Navigator.prototype);
    const ua = agent();
    const fields = {userAgent:ua, appName:"Netscape", appVersion:ua, platform:"", vendor:"",
        language:"en-US", languages:Object.freeze(["en-US","en"]), onLine:true,
        cookieEnabled:false, hardwareConcurrency:2,  webdriver:false};
    for (const [k,v] of Object.entries(fields))
        define(Navigator.prototype,k,{get:()=>v,configurable:true,enumerable:true});
    define(Navigator.prototype,"maxTouchPoints",{get:()=>touches(),configurable:true,enumerable:true});
    define(window,"Navigator",{value:Navigator,configurable:true,writable:true});
    define(window,"navigator",{get:()=>nav,configurable:true,enumerable:true});
})
