(function(op){
    "use strict";
    const def=Object.defineProperty,str=String;
    const method=(p,k,v)=>def(p,k,{__proto__:null,value:v,configurable:true,writable:true});
    const parser=new DOMParser(),parse=Function.call.bind(DOMParser.prototype.parseFromString);
    method(Document,"parseHTMLUnsafe",function(input){
        if(!arguments.length)throw new TypeError("Expected markup");
        return parse(parser,input,"text/html");
    });
    class XMLSerializer{
        serializeToString(node){return op("serialize",node)}
    }
    method(globalThis,"XMLSerializer",XMLSerializer);
    const doc=Document.prototype,getter=k=>Object.getOwnPropertyDescriptor(doc,k).get;
    for(const name of ["charset","inputEncoding"])def(doc,name,{__proto__:null,get:getter("characterSet"),configurable:true,enumerable:true});
    def(doc,"documentURI",{__proto__:null,get:getter("URL"),enumerable:true,configurable:true});
    def(doc,"dir",{__proto__:null,configurable:true,enumerable:true,
        get(){return this.documentElement?.dir??""},set(value){const root=this.documentElement;if(root)root.dir=value}});
    const create=(d,ns,name)=>op("create",d,str(ns??""),str(name));
    const impls=new WeakMap(),bind=f=>Function.call.bind(f),read=bind(WeakMap.prototype.get),save=bind(WeakMap.prototype.set);
    for(const k of ["name","publicId","systemId"])def(DocumentType.prototype,k,{__proto__:null,configurable:true,get(){return op(k,this)}});
    def(doc,"doctype",{__proto__:null,configurable:true,get(){return op("doctypeOf",this)}});
    method(doc,"open",function(){return op("open",this)});
    method(doc,"close",function(){return op("close",this)});
    const implKey={__proto__:null};
    class DOMImplementation{
        constructor(t,d){if(t!==implKey)throw new TypeError();save(impls,this,d)}
        hasFeature(){return true}
        createHTMLDocument(title){
            const d=parse(parser,"<!doctype html><html><head></head><body></body></html>","text/html");
            if(title!==undefined)d.title=str(title);
            return d;
        }
        createDocumentType(q,p="",s=""){return op("doctype",read(impls,this),str(q),str(p),str(s))}
        createDocument(ns,name,doctype=null){
            if(doctype!==null&&doctype.nodeType!==10)throw new TypeError("Expected doctype");
            const d=op("new"),root=name?create(d,ns,name):null;
            if(doctype)d.appendChild(d.adoptNode(doctype));
            if(root)d.appendChild(root);
            return d;
        }
    }
    method(globalThis,"DOMImplementation",DOMImplementation);
    def(doc,"implementation",{__proto__:null,get(){
        let impl=read(impls,this);
        if(!impl){impl=new DOMImplementation(implKey,this);save(impls,this,impl)}
        return impl;
    }});
    def(Document.prototype,"contentType",{__proto__:null,get(){return op("mime",this)}});
    method(Document.prototype,"createElementNS",function(ns,name){return create(this,ns,name)});
    const E=Element.prototype;
    def(E,"namespaceURI",{__proto__:null,get(){return op("uri",this)}});
    def(E,"prefix",{__proto__:null,get(){const v=this.nodeName,i=v.indexOf(":");return i<0?null:v.slice(0,i)}});
    method(E,"lookupNamespaceURI",function(prefix){return op("lookup",this,str(prefix??""))});
    method(E,"getAttributeNS",function(ns,local){
        if(!ns)return this.getAttribute(local);
        for(const name of this.getAttributeNames()){
            const i=name.indexOf(":");
            if(i>=0&&name.slice(i+1)===local&&op("lookup",this,name.slice(0,i))===ns)return this.getAttribute(name);
        }
        return null;
    });
})
