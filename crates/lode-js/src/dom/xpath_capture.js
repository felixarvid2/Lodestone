(function(tree,base,attributes){
    "use strict";
    const bind=f=>Function.call.bind(f),getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const D=Document.prototype, E=Element.prototype;
    return Object.freeze({__proto__:null,tree,base,attributes,
        byId:bind(D.getElementById),mime:getter(D,"contentType"),element:getter(D,"documentElement"),
        local:getter(E,"localName"),uri:getter(E,"namespaceURI"),
        contains:bind(Node.prototype.contains),text:getter(Node.prototype,"textContent")});
})
