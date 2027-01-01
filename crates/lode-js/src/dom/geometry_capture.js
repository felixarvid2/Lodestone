(function(){
    const bind=f=>Function.call.bind(f);
    const getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    return Object.freeze({__proto__:null, Number, rect:bind(Element.prototype.getBoundingClientRect),
        rectData:bind(DOMRectReadOnly.prototype.toJSON),
        parent:getter(Node.prototype,"parentElement"),root:getter(Document.prototype,"documentElement"),
        mode:getter(Document.prototype,"compatMode"),
        type:getter(Node.prototype,"nodeType"),owner:getter(Node.prototype,"ownerDocument"),
        TextProto:Text.prototype,DocumentProto:Document.prototype,PseudoProto:CSSPseudoElement.prototype
    });
})()
