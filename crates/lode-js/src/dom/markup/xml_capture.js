(function(){
    "use strict";
    const bind=fn=>Function.call.bind(fn),desc=Object.getOwnPropertyDescriptor;
    const D=Document.prototype,N=Node.prototype,H=HTMLElement.prototype;
    const dir=desc(H,"dir");
    return Object.freeze({__proto__:null,doctype:DocumentType.prototype,
        parse:DOMParser.prototype.parseFromString.bind(new DOMParser()),
        charset:desc(D,"characterSet").get,url:desc(D,"URL").get,
        root:bind(desc(D,"documentElement").get),kind:bind(desc(N,"nodeType").get),
        readDir:bind(dir.get),writeDir:bind(dir.set),title:bind(desc(D,"title").set),
        append:bind(N.appendChild),adopt:bind(D.adoptNode)
    });
})()
