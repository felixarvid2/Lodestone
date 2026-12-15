(function(op){
    "use strict";
    const bind=f=>Function.call.bind(f),slots=new WeakMap(),token={},str=String,freeze=Object.freeze,
        upper=bind(String.prototype.toUpperCase),includes=bind(Array.prototype.includes),get=bind(WeakMap.prototype.get),
        set=bind(WeakMap.prototype.set),integer=Number.isSafeInteger,E=DOMException;
    function fail(name){throw new E("Web Crypto operation rejected",name)}
    const unsupported=()=>fail("NotSupportedError"),bad=()=>fail("OperationError"),invalid=()=>fail("DataError");
    function name(a){return upper(str(typeof a==="string"?a:a?.name))}
    function hash(a){
        const h=name(a);
        if(!includes(["SHA-1","SHA-256","SHA-384","SHA-512"],h))unsupported();
        return h;
    }
    const jwkName=h=>h==="SHA-1"?"HS1":h==="SHA-256"?"HS256":h==="SHA-384"?"HS384":"HS512";
    class CryptoKey{
        constructor(t){if(t!==token)throw new TypeError("Illegal constructor")}
        get type(){info(this);return "secret"}
        get algorithm(){return info(this).algorithm}
        get extractable(){return info(this).extractable}
        get usages(){return info(this).usages}
    }
    function info(key,alg,usage){
        const k=get(slots,key);
        if(!k)throw new TypeError("Expected CryptoKey");
        if(alg!==undefined&&(k.algorithm.name!==alg||!includes(k.usages,usage)))fail("InvalidAccessError");
        return k;
    }
    function meta(a,ext,list,importing){
        const kind=name(a);
        let allowed,algorithm={name:kind};
        if(kind==="PBKDF2"&&importing){
            if(ext)fail("SyntaxError");
            allowed=["deriveBits","deriveKey"];
        }else if(kind==="HMAC"){
            allowed=["sign","verify"];
            const h=hash(a.hash);
            algorithm.hash=freeze({name:h});
            algorithm.length=a.length??(importing?0:h==="SHA-384"||h==="SHA-512"?1024:512);
        }else if(kind==="AES-GCM"){
            allowed=["encrypt","decrypt"];
            algorithm.length=importing?0:a.length;
            if(!importing&&algorithm.length!==128&&algorithm.length!==256)bad();
        }else unsupported();
        if(kind!=="PBKDF2"&&(!integer(algorithm.length)||algorithm.length<0||algorithm.length>32768||
            algorithm.length%8||(!algorithm.length&&!importing)))bad();
        const usages=[];
        for(const v of list){
            if(!includes(allowed,v)||usages.length===2||includes(usages,v))fail("SyntaxError");
            usages[usages.length]=v;
        }
        if(!usages.length)fail("SyntaxError");
        return {__proto__:null,algorithm,extractable:!!ext,usages:freeze(usages)};
    }
    function wrap(meta,handle){
        const a=meta.algorithm,bits=op("size","",handle)*8;
        if(a.name==="AES-GCM"&&bits!==128&&bits!==256)invalid();
        if(a.name==="HMAC"&&(!bits||(a.length&&a.length!==bits)))invalid();
        if(a.name!=="PBKDF2")a.length=bits;
        freeze(a);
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
        if(name(a)!=="PBKDF2")unsupported();
        const usage=meta?"deriveKey":"deriveBits",k=info(key,"PBKDF2",usage),n=a.iterations;
        if(!integer(len)||len%8||len<=0||!integer(n)||n<=0||a.salt===undefined)bad();
        const result=op(usage,hash(a.hash),k.handle,a.salt,n,len/8,!!meta?.extractable);
        return meta?wrap(meta,result):result;
    }
    class SubtleCrypto{
        constructor(t){if(t!==token)throw new TypeError("Illegal constructor")}
        async digest(a,data){return op("digest",hash(a),data)}
        async generateKey(a,ext,u){
            const m=meta(a,ext,u,false);
            return wrap(m,op("random","",m.algorithm.length/8,m.extractable));
        }
        async importKey(format,data,a,ext,u){
            const m=meta(a,ext,u,true);
            if(format==="jwk"&&m.algorithm.name==="HMAC"){
                if(data.kty!=="oct"||typeof data.k!=="string"||(data.ext===false&&ext)||
                    (data.use!==undefined&&data.use!=="sig")||
                    (data.alg!==undefined&&data.alg!==jwkName(m.algorithm.hash.name)))invalid();
                if(data.key_ops!==undefined)for(const usage of m.usages)if(!includes(data.key_ops,usage))invalid();
                data=data.k;
            }else if(format!=="raw")unsupported();
            return wrap(m,op(format,"",data,m.extractable));
        }
        async exportKey(format,key){
            const k=info(key);
            if(!k.extractable)fail("InvalidAccessError");
            if(format==="raw")return op("export","",k.handle,false);
            if(format!=="jwk"||k.algorithm.name!=="HMAC")unsupported();
            return {kty:"oct",k:op("export","",k.handle,true),ext:true,key_ops:[...k.usages],alg:jwkName(k.algorithm.hash.name)};
        }
        async sign(a,k,data){return mac("sign",a,k,data)}
        async verify(a,k,sig,data){return mac("verify",a,k,data,sig)}
        async encrypt(a,k,data){return aes("encrypt",a,k,data)}
        async decrypt(a,k,data){return aes("decrypt",a,k,data)}
        async deriveBits(a,k,len){return derive(a,k,len)}
        async deriveKey(a,k,b,ext,u){const m=meta(b,ext,u,false);return derive(a,k,m.algorithm.length,m)}
    }
    for(const c of [CryptoKey,SubtleCrypto])Object.defineProperty(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    Object.defineProperty(crypto,"subtle",{__proto__:null,value:new SubtleCrypto(token),enumerable:true});
})
