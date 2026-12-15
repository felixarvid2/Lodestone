// The factory brands values privately. A brand never bypasses a native sink's policy.
(function(P,share){
    "use strict";
    const brands=new P.WeakMap(),policies=new P.WeakMap(),key={__proto__:null};
    const get=P.weakMapGet,set=P.weakMapSet,str=P.String,fail=()=>{throw new P.TypeError("Invalid Trusted Types operation")};
    const input=s=>{const t=str(s);if(t.length>1048576)throw new P.RangeError();return t};
    class Value{
        constructor(k,v){if(k!==key)fail();set(brands,this,{__proto__:null,value:v,type:new.target})}
        toString(){return get(brands,this).value}
        toJSON(){return get(brands,this).value}
    }
    class TrustedHTML extends Value{}
    class TrustedScript extends Value{}
    class TrustedScriptURL extends Value{}
    function create(o,k,C,v,args){
        const fn=get(policies,o)[k];if(!fn)fail();
        const a=P.setPrototypeOf([],null);a[0]=input(v);
        for(let i=0;i<args.length;i++)a[i+1]=args[i];
        const output=P.reflectApply(fn,undefined,a);
        return new C(key,input(output??""));
    }
    class TrustedTypePolicy{
        constructor(k,r){if(k!==key)fail();set(policies,this,r)}
        get name(){return get(policies,this).name}
        createHTML(v,...a){return create(this,"createHTML",TrustedHTML,v,a)}
        createScript(v,...a){return create(this,"createScript",TrustedScript,v,a)}
        createScriptURL(v,...a){return create(this,"createScriptURL",TrustedScriptURL,v,a)}
    }
    let count=0,defaultPolicy=null;
    const emptyHTML=new TrustedHTML(key,""),emptyScript=new TrustedScript(key,"");
    class TrustedTypePolicyFactory{
        constructor(k){if(k!==key)fail()}
        createPolicy(name,options={}){
            name=str(name);
            const r={__proto__:null,name,createHTML:options.createHTML,createScript:options.createScript,createScriptURL:options.createScriptURL};
            const keys=P.keys(r);
            for(let i=1;i<keys.length;i++){const f=r[keys[i]];if(f!==undefined&&typeof f!=="function")fail()}
            if((name==="default"&&defaultPolicy)||name.length>256||count>=64)fail();
            count++;
            const policy=new TrustedTypePolicy(key,r);if(name==="default")defaultPolicy=policy;return policy;
        }
        get defaultPolicy(){return defaultPolicy}
        get emptyHTML(){return emptyHTML}
        get emptyScript(){return emptyScript}
        isHTML(x){return get(brands,x)?.type===TrustedHTML}
        isScript(x){return get(brands,x)?.type===TrustedScript}
        isScriptURL(x){return get(brands,x)?.type===TrustedScriptURL}
        getPropertyType(tag,property){
            const name=P.lower(str(tag));
            if(property==="innerHTML"||property==="outerHTML"||(name==="iframe"&&property==="srcdoc"))return "TrustedHTML";
            if(name==="script"&&property==="src")return "TrustedScriptURL";
            if(name==="script"&&(property==="text"||property==="innerText"||property==="textContent"))return "TrustedScript";
            return null;
        }
        getAttributeType(tag,name){
            tag=P.lower(str(tag));name=P.lower(str(name));
            if(tag==="iframe"&&name==="srcdoc")return "TrustedHTML";
            if(tag==="script"&&name==="src")return "TrustedScriptURL";
            return P.cut(name,0,2)==="on"?"TrustedScript":null;
        }
    }
    const expose=(k,v)=>share(P.global,k,{__proto__:null,value:v,writable:true,configurable:true});
    expose("TrustedHTML",TrustedHTML);expose("TrustedScript",TrustedScript);expose("TrustedScriptURL",TrustedScriptURL);
    expose("TrustedTypePolicy",TrustedTypePolicy);expose("TrustedTypePolicyFactory",TrustedTypePolicyFactory);
    share(P.global,"trustedTypes",{__proto__:null,value:new TrustedTypePolicyFactory(key),configurable:true});
})
