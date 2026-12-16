// Only the factory creates brands. A brand never bypasses a native sink's policy.
(function(P,share,isHandler){
    "use strict";
    const brands=new P.WeakMap(),policies=new P.WeakMap(),key={__proto__:null};
    const get=P.weakMapGet,set=P.weakMapSet;
    const fail=()=>{throw new P.TypeError("Invalid Trusted Types operation")};
    const str=v=>typeof v==="symbol"?fail():P.String(v);
    const input=v=>{const s=str(v);if(s.length>1048576)throw new P.RangeError();return s};
    const html="http://www.w3.org/1999/xhtml",svg="http://www.w3.org/2000/svg";
    const xlink="http://www.w3.org/1999/xlink";

    // No constructor or swappable superclass in the allocation path. In particular,
    // the page cannot see a private key by replacing the parent of TrustedHTML.
    function make(type,value){
        const o=P.create(type.prototype);
        set(brands,o,{__proto__:null,type,value});
        return o;
    }
    function value(o,type){
        const record=get(brands,o);
        if(!record||record.type!==type)fail();
        return record.value;
    }
    class TrustedHTML{
        constructor(){fail()}
        toString(){return value(this,TrustedHTML)}
        toJSON(){return value(this,TrustedHTML)}
    }
    class TrustedScript{
        constructor(){fail()}
        toString(){return value(this,TrustedScript)}
        toJSON(){return value(this,TrustedScript)}
    }
    class TrustedScriptURL{
        constructor(){fail()}
        toString(){return value(this,TrustedScriptURL)}
        toJSON(){return value(this,TrustedScriptURL)}
    }
    function create(o,k,type,v,args){
        const fn=get(policies,o)?.[k];if(!fn)fail();
        const a=P.setPrototypeOf([],null);a[0]=input(v);
        for(let i=0;i<args.length;i++)a[i+1]=args[i];
        const output=P.reflectApply(fn,undefined,a);
        const result=input(output??"");
        // URL outputs are scalar strings. HTML and script retain DOMString data.
        return make(type,type===TrustedScriptURL?P.wellFormed(result):result);
    }
    class TrustedTypePolicy{
        constructor(k,r){if(k!==key)fail();set(policies,this,r)}
        get name(){return get(policies,this).name}
        createHTML(v,...a){if(!arguments.length)fail();return create(this,"createHTML",TrustedHTML,v,a)}
        createScript(v,...a){if(!arguments.length)fail();return create(this,"createScript",TrustedScript,v,a)}
        createScriptURL(v,...a){if(!arguments.length)fail();return create(this,"createScriptURL",TrustedScriptURL,v,a)}
    }
    let count=0,defaultPolicy=null;
    const emptyHTML=make(TrustedHTML,""),emptyScript=make(TrustedScript,"");
    function check(receiver){if(receiver!==factory)fail()}
    function callback(fn){if(fn!==undefined&&typeof fn!=="function")fail();return fn}
    class TrustedTypePolicyFactory{
        constructor(k){if(k!==key)fail()}
        createPolicy(name,options=undefined){
            check(this);
            if(!arguments.length)fail();
            name=str(name);
            if(options!=null&&typeof options!=="object"&&typeof options!=="function")fail();
            const r={__proto__:null,name,createHTML:callback(options?.createHTML),
                createScript:callback(options?.createScript),createScriptURL:callback(options?.createScriptURL)};
            // Read and convert the dictionary first. A getter can re-enter this factory.
            if((name==="default"&&defaultPolicy)||name.length>256||count>=64)fail();
            count++;
            const policy=new TrustedTypePolicy(key,r);
            if(name==="default")defaultPolicy=policy;
            return policy;
        }
        get defaultPolicy(){check(this);return defaultPolicy}
        get emptyHTML(){check(this);return emptyHTML}
        get emptyScript(){check(this);return emptyScript}
        isHTML(x){check(this);if(!arguments.length)fail();return get(brands,x)?.type===TrustedHTML}
        isScript(x){check(this);if(!arguments.length)fail();return get(brands,x)?.type===TrustedScript}
        isScriptURL(x){check(this);if(!arguments.length)fail();return get(brands,x)?.type===TrustedScriptURL}
        getPropertyType(tag,property,ns=undefined){
            check(this);if(arguments.length<2)fail();
            tag=P.lower(str(tag));property=str(property);ns=ns==null?html:str(ns)||html;
            if(property==="innerHTML"||property==="outerHTML")return "TrustedHTML";
            if(ns!==html)return null;
            if(tag==="iframe"&&property==="srcdoc")return "TrustedHTML";
            if(tag==="script"&&property==="src")return "TrustedScriptURL";
            if(tag==="script"&&(property==="text"||property==="innerText"||property==="textContent"))return "TrustedScript";
            return null;
        }
        getAttributeType(tag,name,ns=undefined,attrNS=undefined){
            check(this);if(arguments.length<2)fail();
            tag=P.lower(str(tag));name=P.lower(str(name));
            ns=ns==null?html:str(ns)||html;attrNS=attrNS==null?"":str(attrNS);
            if(ns===svg&&tag==="script"&&name==="href"&&(!attrNS||attrNS===xlink))return "TrustedScriptURL";
            if(attrNS)return null;
            if(ns===html&&tag==="iframe"&&name==="srcdoc")return "TrustedHTML";
            if(ns===html&&tag==="script"&&name==="src")return "TrustedScriptURL";
            return isHandler(name)?"TrustedScript":null;
        }
    }
    const factory=new TrustedTypePolicyFactory(key);
    const expose=(k,v)=>{
        P.defineProperty(v.prototype,P.toStringTag,{__proto__:null,value:k,configurable:true});
        share(P.global,k,{__proto__:null,value:v,writable:true,configurable:true});
    };
    expose("TrustedHTML",TrustedHTML);expose("TrustedScript",TrustedScript);expose("TrustedScriptURL",TrustedScriptURL);
    expose("TrustedTypePolicy",TrustedTypePolicy);expose("TrustedTypePolicyFactory",TrustedTypePolicyFactory);
    share(P.global,"trustedTypes",{__proto__:null,value:factory,configurable:true});
})
