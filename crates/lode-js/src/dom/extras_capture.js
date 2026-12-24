(function(){
    const get=(p,k)=>Function.call.bind(Object.getOwnPropertyDescriptor(p,k).get);
    const E=Element.prototype;
    return Object.freeze({__proto__:null,local:get(E,"localName"),
        first:get(E,"firstElementChild"),next:get(E,"nextElementSibling"),
        text:get(Node.prototype,"textContent"),kind:get(HTMLTrackElement.prototype,"kind")});
})()
