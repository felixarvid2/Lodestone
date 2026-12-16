// The parser and tree operations belong to this realm. Hidden documents,
// implementation slots and doctype transfers never pass through page hooks.
(function(P,share,C,op){
    "use strict";
    const str=P.String,Invalid=P.TypeError,read=P.weakMapGet,save=P.weakMapSet;
    const doc=P.DocumentPrototype,E=P.ElementPrototype;
    function method(p,k,value){share(p,k,{__proto__:null,value,configurable:true,writable:true})}
    function string(value){
        if(typeof value==="symbol")throw new Invalid("Expected string");
        return str(value);
    }
    method(P.Document,"parseHTMLUnsafe",function(input){
        if(!arguments.length)throw new Invalid("Expected markup");
        return C.parse(input,"text/html");
    });
    const serializers=new P.WeakMap();
    class XMLSerializer{
        constructor(){save(serializers,this,true)}
        serializeToString(node){
            if(!read(serializers,this))throw new Invalid("Illegal invocation");
            return op("serialize",node);
        }
    }
    method(P.global,"XMLSerializer",XMLSerializer);
    function alias(name,get){share(doc,name,{__proto__:null,get,configurable:true,enumerable:true})}
    alias("charset",C.charset);
    alias("inputEncoding",C.charset);
    alias("documentURI",C.url);
    share(doc,"dir",{__proto__:null,configurable:true,enumerable:true,
        get(){const root=C.root(this);return root?C.readDir(root):""},
        set(value){const root=C.root(this);if(root)C.writeDir(root,value)}
    });
    const impls=new P.WeakMap(),owners=new P.WeakMap();
    function owner(o){
        const d=read(owners,o);
        if(!d)throw new Invalid("Illegal invocation");
        return d;
    }
    const fields=["name","publicId","systemId"];
    for(let i=0;i<fields.length;i++){
        const key=fields[i];
        share(C.doctype,key,{__proto__:null,configurable:true,get(){return op(key,this)}});
    }
    share(doc,"doctype",{__proto__:null,configurable:true,get(){return op("doctypeOf",this)}});
    method(doc,"open",function(){return op("open",this)});
    method(doc,"close",function(){return op("close",this)});
    const implKey={__proto__:null};
    class DOMImplementation{
        constructor(t,d){if(t!==implKey)throw new Invalid("Illegal constructor");save(owners,this,d)}
        hasFeature(){owner(this);return true}
        createHTMLDocument(title){
            owner(this);
            const value=title===undefined?undefined:string(title);
            const d=C.parse("<!doctype html><html><head></head><body></body></html>","text/html");
            if(value!==undefined)C.title(d,value);
            return d;
        }
        createDocumentType(q,p="",s=""){return op("doctype",owner(this),string(q),string(p),string(s))}
        createDocument(ns,name,doctype=null){
            owner(this);
            ns=string(ns??"");name=string(name??"");
            if(doctype!==null&&C.kind(doctype)!==10)throw new Invalid("Expected doctype");
            const d=op("new"),root=name?op("create",d,ns,name):null;
            if(doctype)C.append(d,C.adopt(d,doctype));
            if(root)C.append(d,root);
            return d;
        }
    }
    method(P.global,"DOMImplementation",DOMImplementation);
    share(doc,"implementation",{__proto__:null,get(){
        op("document",this);
        let impl=read(impls,this);
        if(!impl){impl=new DOMImplementation(implKey,this);save(impls,this,impl)}
        return impl;
    }});
    share(doc,"contentType",{__proto__:null,get(){return op("mime",this)}});
    method(doc,"createElementNS",function(ns,name){
        op("document",this);
        if(arguments.length<2)throw new Invalid("Expected namespace and name");
        return op("create",this,string(ns??""),string(name));
    });
    share(E,"namespaceURI",{__proto__:null,get(){return op("uri",this)}});
    share(E,"prefix",{__proto__:null,get(){return op("prefix",this)}});
    method(E,"lookupNamespaceURI",function(prefix){
        op("element",this);
        return op("lookup",this,string(prefix??""));
    });
    method(E,"hasAttributeNS",function(ns,local){
        op("element",this);
        if(arguments.length<2)throw new Invalid("Expected namespace and local name");
        return op("hasAttribute",this,string(ns??""),string(local));
    });
    method(E,"getAttributeNS",function(ns,local){
        op("element",this);
        if(arguments.length<2)throw new Invalid("Expected namespace and local name");
        return op("attribute",this,string(ns??""),string(local));
    });
    method(E,"removeAttributeNS",function(ns,local){
        op("element",this);
        if(arguments.length<2)throw new Invalid("Expected namespace and local name");
        return op("removeAttribute",this,string(ns??""),string(local));
    });
})
