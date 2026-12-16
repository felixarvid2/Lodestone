(function () {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get), set = bind(WeakMap.prototype.set);
    const define = Object.defineProperty, descriptor = Object.getOwnPropertyDescriptor;
    const cache = (p, key) => {
        const original = bind(descriptor(p,key).get), memo = new WeakMap();
        define(p,key,{__proto__:null,configurable:true, enumerable:true, get(){
            let v=get(memo,this);
            if (!v) {v=original(this);set(memo,this,v);}
            return v;
        }});
    };
    cache(Node.prototype,"childNodes");
    for (const key of ["forms","images","links","scripts"]) cache(Document.prototype,key);
    for (const p of [Element.prototype,Document.prototype,DocumentFragment.prototype]) cache(p,"children");

    // Private attribute state is shared with XPath even when the page
    // replaces a public descriptor before the first attribute lookup.
    return Object.freeze({__proto__:null,Node,E:Element.prototype,create:Object.create,has:Reflect.has,
        names:bind(Element.prototype.getAttributeNames),read:bind(Element.prototype.getAttribute),
        owner:bind(descriptor(Node.prototype,"ownerDocument").get),attrs:new WeakMap()});
})()
