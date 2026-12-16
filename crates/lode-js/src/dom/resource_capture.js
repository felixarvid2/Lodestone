(function(){
    "use strict";
    const bind=fn=>Function.call.bind(fn),field=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const E=Element.prototype,N=Node.prototype;
    return Object.freeze({__proto__:null,
        image:HTMLImageElement.prototype,video:HTMLVideoElement.prototype,
        audio:HTMLAudioElement.prototype,source:HTMLSourceElement.prototype,
        rect:bind(E.getBoundingClientRect),rectData:bind(DOMRectReadOnly.prototype.toJSON),
        first:field(E,"firstElementChild"),next:field(E,"nextElementSibling"),
        connected:field(N,"isConnected"),base:field(N,"baseURI"),URL,href:field(URL.prototype,"href"),
        remove:bind(E.removeAttribute),toggle:bind(E.toggleAttribute),Promise,parseInt,max:Math.max
    });
})()
