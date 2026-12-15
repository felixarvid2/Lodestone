(function(op){
    "use strict";
    const def=Object.defineProperty,str=String;
    const method=(p,k,v)=>def(p,k,{__proto__:null,value:v,configurable:true,writable:true});
    class XMLSerializer{
        serializeToString(node){return op("serialize",node)}
    }
    method(globalThis,"XMLSerializer",XMLSerializer);
    const create=(d,ns,name)=>op("create",d,str(ns??""),str(name));
    const implementation=Object.freeze({
        createDocument(ns,name,doctype=null){
            if(doctype!==null)throw new DOMException("Doctype import unavailable","NotSupportedError");
            const d=op("new");if(name)d.appendChild(create(d,ns,name));return d;
        }
    });
    def(Document.prototype,"implementation",{__proto__:null,value:implementation});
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
