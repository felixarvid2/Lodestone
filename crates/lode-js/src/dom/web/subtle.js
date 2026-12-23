(function(P,expose,op){
    "use strict";
    const slots=new P.WeakMap(),token={__proto__:null},str=P.String,freeze=P.freeze;
    const upper=P.toUpper,get=P.weakMapGet,set=P.weakMapSet,integer=P.isSafeInteger,E=P.DOMException;
    const bare=P.setPrototypeOf;
    function includes(list,item){
        for(let i=0;i<list.length;i++)if(list[i]===item)return true;
        return false;
    }
    function fail(name){throw new E("Web Crypto operation rejected",name)}
    const unsupported=()=>fail("NotSupportedError"),bad=()=>fail("OperationError"),invalid=()=>fail("DataError");
    function name(a){return upper(str(typeof a==="string"?a:a?.name))}
    function hash(a){
        const h=name(a);
        if(!includes(["SHA-1","SHA-256","SHA-384","SHA-512"],h))unsupported();
        return h;
    }
    // The keys that only derive others.
    const kdf=n=>n==="PBKDF2"||n==="HKDF";
    const jwkName=h=>h==="SHA-1"?"HS1":h==="SHA-256"?"HS256":h==="SHA-384"?"HS384":"HS512";
    class CryptoKey{
        constructor(t){if(t!==token)throw new P.TypeError("Illegal constructor")}
        get type(){info(this);return "secret"}
        get algorithm(){return info(this).algorithm}
        get extractable(){return info(this).extractable}
        get usages(){return info(this).usages}
    }
    function info(key,alg,usage){
        const k=get(slots,key);
        if(!k)throw new P.TypeError("Expected CryptoKey");
        if(alg!==undefined&&(k.algorithm.name!==alg||!includes(k.usages,usage)))fail("InvalidAccessError");
        return k;
    }
    function meta(a,ext,list,importing){
        const kind=name(a);
        let allowed,algorithm={__proto__:null,name:kind};
        if(kdf(kind)&&importing){
            if(ext)fail("SyntaxError");
            allowed=["deriveBits","deriveKey"];
        }else if(kind==="HMAC"){
            allowed=["sign","verify"];
            const h=hash(a.hash);
            algorithm.hash=freeze({name:h});
            // Options are page dictionaries. Look up optional members afresh
            // if the page has changed their prototype between two calls.
            algorithm.length=P.reflectGet(a,"length")??(importing?0:h==="SHA-384"||h==="SHA-512"?1024:512);
        }else if(kind==="AES-GCM"){
            allowed=["encrypt","decrypt"];
            algorithm.length=importing?0:a.length;
            if(!importing&&algorithm.length!==128&&algorithm.length!==256)bad();
        }else unsupported();
        if(!kdf(kind)&&(!integer(algorithm.length)||algorithm.length<0||algorithm.length>32768||
            algorithm.length%8||(!algorithm.length&&!importing)))bad();
        const usages=bare([],null);
        for(const v of list){
            if(!includes(allowed,v)||usages.length===2||includes(usages,v))fail("SyntaxError");
            usages[usages.length]=v;
        }
        if(!usages.length)fail("SyntaxError");
        return {__proto__:null,algorithm,extractable:!!ext,usages:freeze(bare(usages,P.arrayPrototype))};
    }
    function wrap(meta,handle){
        const a=meta.algorithm,bits=op("size","",handle)*8;
        if(a.name==="AES-GCM"&&bits!==128&&bits!==256)invalid();
        if(a.name==="HMAC"&&(!bits||(a.length&&a.length!==bits)))invalid();
        if(!kdf(a.name))a.length=bits;
        freeze(bare(a,P.ObjectPrototype));
        const key=new CryptoKey(token);
        set(slots,key,{__proto__:null,algorithm:meta.algorithm,extractable:meta.extractable,usages:meta.usages,handle});
        return key;
    }
    function mac(usage,a,key,data,sig){
        if(name(a)!=="HMAC")unsupported();
        const k=info(key,"HMAC",usage);
        return op(usage,k.algorithm.hash.name,k.handle,data,sig);
    }
    function aes(usage,a,key,data){
        if(name(a)!=="AES-GCM")unsupported();
        const k=info(key,"AES-GCM",usage);
        if((a.tagLength??128)!==128)bad();
        return op(usage,"",k.handle,data,a.iv,a.additionalData);
    }
    function derive(a,key,len,meta){
        const kind=name(a);
        if(!kdf(kind))unsupported();
        const usage=meta?"deriveKey":"deriveBits",k=info(key,kind,usage);
        // PBKDF2 has a number here, HKDF the bytes that say what the key is for.
        const h=hash(a.hash),extra=kind==="HKDF"?a.info:a.iterations,salt=a.salt;
        if(kind==="HKDF"){
            if(salt===undefined||extra===undefined)throw new P.TypeError("HKDF needs salt and info");
        }else if(!integer(extra)||extra<=0||salt===undefined)bad();
        if(!integer(len)||len%8||len<=0)bad();
        const result=op(kind,h,k.handle,salt,extra,len/8,!!meta?.extractable,!!meta);
        return meta?wrap(meta,result):result;
    }
    // Read each supplied dictionary member once. Never iterate our usage
    // snapshot through page code, even when exporting a public copy.
    function jwk(data,m) {
        const {kty,k,ext,use,alg,key_ops:ops}=data;
        if(kty!=="oct"||typeof k!=="string"||(ext===false&&m.extractable)||
            (use!==undefined&&use!=="sig")||
            (alg!==undefined&&alg!==jwkName(m.algorithm.hash.name)))invalid();
        if(ops!==undefined){
            if(!P.isArray(ops))invalid();
            const count=ops.length;
            if(!integer(count)||count<0||count>8)invalid();
            const allowed=bare([],null);
            for(let i=0;i<count;i++)allowed[i]=ops[i];
            for(let i=0;i<m.usages.length;i++)if(!includes(allowed,m.usages[i]))invalid();
        }
        return k;
    }
    function check(receiver) {
        if(receiver!==subtle)throw new P.TypeError("Expected SubtleCrypto");
    }
    class SubtleCrypto{
        constructor(t){if(t!==token)throw new P.TypeError("Illegal constructor")}
        async digest(a,data){check(this);return op("digest",hash(a),data)}
        async generateKey(a,ext,u){
            check(this);
            const m=meta(a,ext,u,false);
            return wrap(m,op("random","",m.algorithm.length/8,m.extractable));
        }
        async importKey(format,data,a,ext,u){
            check(this);
            const m=meta(a,ext,u,true);
            if(format==="jwk"&&m.algorithm.name==="HMAC"){
                data=jwk(data,m);
            }else if(format!=="raw")unsupported();
            return wrap(m,op(format,"",data,m.extractable));
        }
        async exportKey(format,key){
            check(this);
            const k=info(key);
            if(!k.extractable)fail("InvalidAccessError");
            if(format==="raw")return op("export","",k.handle,false);
            if(format!=="jwk"||k.algorithm.name!=="HMAC")unsupported();
            const ops=bare([],null);
            for(let i=0;i<k.usages.length;i++)ops[i]=k.usages[i];
            return {kty:"oct",k:op("export","",k.handle,true),ext:true,key_ops:bare(ops,P.arrayPrototype),alg:jwkName(k.algorithm.hash.name)};
        }
        async sign(a,k,data){check(this);return mac("sign",a,k,data)}
        async verify(a,k,sig,data){check(this);return mac("verify",a,k,data,sig)}
        async encrypt(a,k,data){check(this);return aes("encrypt",a,k,data)}
        async decrypt(a,k,data){check(this);return aes("decrypt",a,k,data)}
        async deriveBits(a,k,len){check(this);return derive(a,k,len)}
        async deriveKey(a,k,b,ext,u){check(this);const m=meta(b,ext,u,false);return derive(a,k,m.algorithm.length,m)}
    }
    const subtle=new SubtleCrypto(token);
    expose(P.global,"CryptoKey",{__proto__:null,value:CryptoKey,writable:true,configurable:true});
    expose(P.global,"SubtleCrypto",{__proto__:null,value:SubtleCrypto,writable:true,configurable:true});
    return subtle;
})
