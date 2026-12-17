// Only the factory creates brands. A brand never bypasses a native sink's policy.
// The native sink checks (dom/trusted.rs) reach the brands and the default policy only
// through the frozen record handed to attach.
(function(P,share,isHandler,policyName,attach,madeScript){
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
        const data=type===TrustedScriptURL?P.wellFormed(result):result;
        if(type===TrustedScript)madeScript(1,data);else if(type===TrustedScriptURL)madeScript(2,data);
        return make(type,data);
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
    madeScript(1,"");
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
            if(name.length>256||count>=64)fail();
            // CSP trusted-types first (it reports), then the default slot.
            if(!policyName(name,false))fail();
            if(name==="default"&&defaultPolicy)fail();
            policyName(name,true);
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
    const types=P.setPrototypeOf([TrustedHTML,TrustedScript,TrustedScriptURL],null);
    const names=P.setPrototypeOf(["TrustedHTML","TrustedScript","TrustedScriptURL"],null);
    const methods=P.setPrototypeOf(["createHTML","createScript","createScriptURL"],null);
    // For the native sinks only: the data of a brand of the expected type, and the default
    // policy's conversion (null without one, without its function, or for a null result).
    attach(P.freeze({__proto__:null,
        unwrap(kind,v){const r=get(brands,v);return r&&r.type===types[kind]?r.value:null},
        apply(kind,v,sink){
            if(!defaultPolicy)return null;
            const fn=get(policies,defaultPolicy)[methods[kind]];
            if(!fn)return null;
            const a=P.setPrototypeOf([],null);a[0]=v;a[1]=names[kind];a[2]=sink;
            const output=P.reflectApply(fn,undefined,a);
            if(output===null||output===undefined)return null;
            const result=input(output);
            return kind===2?P.wellFormed(result):result;
        }}));
    const expose=(k,v)=>{
        P.defineProperty(v.prototype,P.toStringTag,{__proto__:null,value:k,configurable:true});
        share(P.global,k,{__proto__:null,value:v,writable:true,configurable:true});
    };
    expose("TrustedHTML",TrustedHTML);expose("TrustedScript",TrustedScript);expose("TrustedScriptURL",TrustedScriptURL);
    expose("TrustedTypePolicy",TrustedTypePolicy);expose("TrustedTypePolicyFactory",TrustedTypePolicyFactory);
    share(P.global,"trustedTypes",{__proto__:null,value:factory,configurable:true});
})
