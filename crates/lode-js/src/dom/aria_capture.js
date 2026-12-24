(function(names,host){
    const bind=fn=>Function.call.bind(fn), N=Node.prototype;
    const field=key=>bind(Object.getOwnPropertyDescriptor(N,key).get);
    return Object.freeze({__proto__:null,names:Object.freeze(names),host,internals:ElementInternals.prototype,
        type:field("nodeType"),first:field("firstChild"),parent:field("parentNode"),next:field("nextSibling"),
        root:bind(N.getRootNode),remove:bind(Element.prototype.removeAttribute),ends:bind(String.prototype.endsWith),
        docId:bind(Document.prototype.getElementById),fragmentId:bind(DocumentFragment.prototype.getElementById)
    });
})
