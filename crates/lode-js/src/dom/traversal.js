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
    for (const key of ["forms","images","links","scripts","anchors","embeds"]) cache(Document.prototype,key);
    const embeds=descriptor(Document.prototype,"embeds").get;
    define(Document.prototype,"plugins",{__proto__:null,configurable:true,enumerable:true,get:embeds});
    for (const p of [Element.prototype,Document.prototype,DocumentFragment.prototype]) cache(p,"children");

    // Attr wrappers have no arena id. Test both brands without consulting
    // the prototype chain, and keep the original node type check.
    const attrs=new WeakMap(), type=bind(descriptor(Node.prototype,"nodeType").get), Invalid=TypeError;
    function check(node) { if (!get(attrs,node)) type(node); }
    define(Node.prototype,"isSameNode",{__proto__:null,writable:true,configurable:true,enumerable:true,
        value:function isSameNode(other){
            check(this);
            if (!arguments.length) throw new Invalid("Expected node");
            if (other!=null) check(other);
            return this===other;
        }
    });

    // Private attribute state is shared with XPath even when the page
    // replaces a public descriptor before the first attribute lookup.
    return Object.freeze({__proto__:null,Node,E:Element.prototype,create:Object.create,has:Reflect.has,
        names:bind(Element.prototype.getAttributeNames),read:bind(Element.prototype.getAttribute),
        owner:bind(descriptor(Node.prototype,"ownerDocument").get),attrs});
})()
