// Copy and count dictionaries once. Only user-supplied sequences are iterated.
// The parser applies the non-configurable exclusions before matching this copy.
(function(P,share,apply){
    "use strict";
    const cache=new P.WeakMap();
    const quota=()=>{throw new P.DOMException("Configuration limit","QuotaExceededError")};
    const invalid=()=>{throw new P.TypeError("Invalid sanitizer configuration")};
    function encode(options){
        if(options==null||options==="default")options={__proto__:null};
        if(typeof options!=="object"&&typeof options!=="function")invalid();
        let count=0;
        function bounded(value){
            if(typeof value==="symbol")invalid();
            const text=P.String(value);
            if(text.length>128)quota();
            return text;
        }
        function names(values,attribute,local){
            if(values===undefined)return;
            const out=P.setPrototypeOf([],null);
            for(const item of values){
                if(++count>256)quota();
                const dict=item!==null&&(typeof item==="object"||typeof item==="function");
                const raw=dict?item.name:item;
                if(raw==null)invalid();
                const name=P.lower(bounded(raw));
                if(!name)invalid();
                if(name.length>128)quota();
                const ns=dict?item.namespace:undefined;
                const namespace=ns===undefined?(attribute?null:"http://www.w3.org/1999/xhtml"):ns===null?null:bounded(ns);
                if(dict){
                    const rule={__proto__:null,name,namespace};
                    if(local)attributes(rule,item);
                    out[out.length]=rule;
                }else out[out.length]=name;
            }
            return out;
        }
        function attributes(target,options){
            const allow=names(options.attributes,true,false);
            const remove=names(options.removeAttributes,true,false);
            if(allow&&remove)invalid();
            if(allow)target.attributes=allow;
            if(remove)target.removeAttributes=remove;
        }
        const c={__proto__:null,comments:!!options.comments,dataAttributes:!!options.dataAttributes};
        c.elements=names(options.elements,false,true);
        c.removeElements=names(options.removeElements,false,false);
        if(c.elements&&c.removeElements)invalid();
        c.replaceWithChildrenElements=names(options.replaceWithChildrenElements,false,false);
        attributes(c,options);
        const s=P.stringify(c);
        if(s.length>16384)quota();
        return s;
    }
    class Sanitizer{
        constructor(config){P.weakMapSet(cache,this,encode(config))}
        get(){
            const s=P.weakMapGet(cache,this);
            if(!s)invalid();
            return P.parse(s);
        }
    }
    const defaults=encode(null);
    function config(o){
        const s=o?.sanitizer??"default";
        return s==="default"?defaults:P.weakMapGet(cache,s)??encode(s);
    }
    function setHTML(input,options){
        if(!arguments.length||this==null)throw new P.TypeError();
        apply(this,input,config(options));
    }
    function parseHTML(input,options){if(!arguments.length)throw new P.TypeError();return apply(null,input,config(options))}
    const expose=(o,k,v)=>share(o,k,{__proto__:null,value:v,writable:true,configurable:true});
    expose(P.global,"Sanitizer",Sanitizer);expose(P.ElementPrototype,"setHTML",setHTML);expose(P.Document,"parseHTML",parseHTML);
})
