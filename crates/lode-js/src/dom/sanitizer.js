// Configuration is copied once. Sanitization runs on the parsed tree before import.
(function(P,share,apply){
    "use strict";
    const cache=new P.WeakMap();
    function encode(options){
        const c={__proto__:null,comments:!!options.comments,dataAttributes:!!options.dataAttributes};
        const keys=["elements","removeElements","replaceWithChildrenElements","attributes","removeAttributes"];
        let count=0;
        for(let i=0;i<keys.length;i++){
            const k=keys[i],values=options[k];
            if(values===undefined)continue;
            const a=P.setPrototypeOf([],null);c[k]=a;
            for(const item of values){
                const name=P.lower(P.String(item?.name??item));
                if(++count>256||name.length>128)throw new P.DOMException("Configuration limit","QuotaExceededError");
                a[a.length]=name;
            }
        }
        if((c.elements&&c.removeElements)||(c.attributes&&c.removeAttributes))throw new P.TypeError("Conflicting configuration");
        const s=P.stringify(c);
        if(s.length>16384)throw new P.DOMException("Configuration limit","QuotaExceededError");
        return s;
    }
    class Sanitizer{
        constructor(config={}){P.weakMapSet(cache,this,encode(config))}
        get(){return P.parse(P.weakMapGet(cache,this))}
    }
    function config(o){
        const s=o?.sanitizer??"default";
        return s==="default"?encode({__proto__:null}):P.weakMapGet(cache,s)??encode(s);
    }
    function setHTML(input,options){if(!arguments.length)throw new P.TypeError();apply(this,input,config(options))}
    function parseHTML(input,options){if(!arguments.length)throw new P.TypeError();return apply(null,input,config(options))}
    const expose=(o,k,v)=>share(o,k,{__proto__:null,value:v,writable:true,configurable:true});
    expose(P.global,"Sanitizer",Sanitizer);expose(P.ElementPrototype,"setHTML",setHTML);expose(P.Document,"parseHTML",parseHTML);
})
