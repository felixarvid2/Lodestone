(function (agent,touches) {
    "use strict";
    const define = Object.defineProperty;
    class Navigator { constructor() { throw new TypeError("Illegal constructor"); } }
    const nav = Object.create(Navigator.prototype);
    const ua = agent();
    const fields = {userAgent:ua, appName:"Netscape", appVersion:ua, platform:"", vendor:"",
        language:"en-US", languages:Object.freeze(["en-US","en"]), onLine:true,
        cookieEnabled:false, hardwareConcurrency:2, webdriver:false};
    for (const [k,v] of Object.entries(fields))
        define(Navigator.prototype,k,{__proto__:null,get:()=>v,configurable:true,enumerable:true});
    define(Navigator.prototype,"maxTouchPoints",{__proto__:null,get:()=>touches(),configurable:true,enumerable:true});
    define(window,"Navigator",{__proto__:null,value:Navigator,configurable:true,writable:true});
    define(window,"navigator",{__proto__:null,get:()=>nav,configurable:true,enumerable:true});
})
