// The algorithms, their parameters and the JSON Web Keys of Web Crypto. `op` works on key handles,
// which hold the secret bytes. Every member of a page's dictionary is read once, in the order of
// Web IDL, before the data is copied.
(function(P,expose,op){
    "use strict";
    const slots=new P.WeakMap(),token={__proto__:null},freeze=P.freeze,E=P.DOMException,T=P.TypeError;
    const upper=P.toUpper,lower=P.toLower,get=P.weakMapGet,set=P.weakMapSet,bare=P.setPrototypeOf,G=P.global;
    const SIGN=["sign","verify"],SEAL=["encrypt","decrypt","wrapKey","unwrapKey"],DERIVE=["deriveKey","deriveBits"];
    const USAGES=["encrypt","decrypt","sign","verify","deriveKey","deriveBits","wrapKey","unwrapKey"];
    // Usages of a draft. They are words of the enumeration, but no algorithm here has them.
    const NAMED=["encrypt","decrypt","sign","verify","deriveKey","deriveBits","wrapKey","unwrapKey",
        "encapsulateKey","encapsulateBits","decapsulateKey","decapsulateBits"];
    const FORMATS=["raw","spki","pkcs8","jwk"];
    // What can be done with each algorithm: `all` for secret keys, or the usages of the two halves
    // of a key pair, and then the operations that take parameters of the algorithm.
    const rsa={__proto__:null,family:"RSA",pub:["verify"],priv:["sign"]};
    const ec={__proto__:null,family:"EC",pub:["verify"],priv:["sign"]};
    const none=[],agree={__proto__:null,pub:none,priv:DERIVE};
    const table={__proto__:null,
        "AES-CBC":{__proto__:null,family:"AES",all:SEAL,cipher:true},
        "AES-CTR":{__proto__:null,family:"AES",all:SEAL,cipher:true},
        "AES-GCM":{__proto__:null,family:"AES",all:SEAL,cipher:true},
        "AES-KW":{__proto__:null,family:"AES",all:["wrapKey","unwrapKey"]},
        "HMAC":{__proto__:null,family:"HMAC",all:SIGN,signs:true},
        "RSASSA-PKCS1-v1_5":{...rsa,__proto__:null,signs:true},
        "RSA-PSS":{...rsa,__proto__:null,signs:true},
        "RSA-OAEP":{__proto__:null,family:"RSA",pub:["encrypt","wrapKey"],priv:["decrypt","unwrapKey"],cipher:true},
        "ECDSA":{...ec,__proto__:null,signs:true},
        "ECDH":{...agree,__proto__:null,family:"EC",derives:true},
        "Ed25519":{__proto__:null,family:"OKP",pub:["verify"],priv:["sign"],signs:true},
        "X25519":{...agree,__proto__:null,family:"OKP",derives:true},
        "HKDF":{__proto__:null,family:"KDF",all:DERIVE,derives:true},
        "PBKDF2":{__proto__:null,family:"KDF",all:DERIVE,derives:true},
        "SHA-1":{__proto__:null,family:"SHA"},"SHA-256":{__proto__:null,family:"SHA"},
        "SHA-384":{__proto__:null,family:"SHA"},"SHA-512":{__proto__:null,family:"SHA"},
    };
    const names={__proto__:null},listed=P.reflectOwnKeys(table);
    for(let i=0;i<listed.length;i++)names[upper(listed[i])]=listed[i];
    // The second word of the `alg` of a JSON Web Key.
    const digits={__proto__:null,"SHA-1":"1","SHA-256":"256","SHA-384":"384","SHA-512":"512"};
    const curveAlg={__proto__:null,"P-256":"ES256","P-384":"ES384","P-521":"ES512"};
    function includes(list,item){
        for(let i=0;i<list.length;i++)if(list[i]===item)return true;
        return false;
    }
    function fail(name,why){throw new E(why??"Web Crypto operation rejected",name)}
    const unsupported=()=>fail("NotSupportedError"),bad=()=>fail("OperationError");
    const invalid=()=>fail("DataError"),denied=()=>fail("InvalidAccessError"),syntax=()=>fail("SyntaxError");

    // Web IDL's conversions.
    function need(given,wanted){if(given<wanted)throw new T(`${wanted} arguments required, but only ${given} present`)}
    function text(v,what){if(v===undefined)throw new T(`${what} is missing`);return `${v}`}
    function integer(v,max,what){
        if(v===undefined)throw new T(`${what} is missing`);
        let n=+v;
        if(!P.isFinite(n))throw new T(`${what} is not a finite number`);
        n=n<0?-P.floor(-n):P.floor(n);
        if(n<0||n>max)throw new T(`${what} is out of range`);
        return n+0;
    }
    const long=(v,what)=>integer(v,4294967295,what),short=(v,what)=>integer(v,65535,what),octet=(v,what)=>integer(v,255,what);
    function bytes(v,what){if(v===undefined)throw new T(`${what} is missing`);return op("copy",v)}
    function choice(v,list,what){
        const s=`${v}`;
        if(!includes(list,s))throw new T(`'${s}' is not a ${what}`);
        return s;
    }
    function usagesOf(v){
        if((typeof v!=="object"&&typeof v!=="function")||v===null)throw new T("The usages are not a sequence");
        const given=bare([],null);
        for(const item of v){
            const s=choice(item,NAMED,"key usage");
            if(!includes(given,s))given[given.length]=s;
        }
        return given;
    }
    // Names are compared without case in ASCII only: neither ſ nor the Kelvin sign is a letter of one.
    function called(a){
        const object=(typeof a==="object"&&a!==null)||typeof a==="function";
        const given=object?text(a.name,"The name of the algorithm"):`${a}`,name=names[upper(given)];
        if(name===undefined||lower(name)!==lower(given))fail("NotSupportedError","Unrecognized algorithm name");
        return name;
    }
    function hashOf(v){
        if(v===undefined)throw new T("The hash is missing");
        const name=called(v);
        if(table[name].family!=="SHA")unsupported();
        return name;
    }
    function keyOf(v,what){
        const k=typeof v==="object"&&v!==null?get(slots,v):undefined;
        if(!k)throw new T(`${what} is not a CryptoKey`);
        return k;
    }
    // The algorithm with the parameters that `use` of it has.
    function normalize(use,a){
        const name=called(a),kind=table[name],family=kind.family,r={__proto__:null,name};
        switch(use){
            case "digest":
                if(family!=="SHA")unsupported();
                break;
            case "generate":
                if(family==="AES")r.length=short(a.length,"The length");
                else if(family==="HMAC"){r.hash=hashOf(a.hash);r.length=length(a)}
                else if(family==="RSA"){
                    r.modulus=long(a.modulusLength,"The modulus length");
                    r.exponent=exponent(a.publicExponent);
                    r.hash=hashOf(a.hash);
                }else if(family==="EC")r.curve=text(a.namedCurve,"The named curve");
                else if(family!=="OKP")unsupported();
                break;
            case "import":
                if(family==="HMAC"){r.hash=hashOf(a.hash);r.length=length(a)}
                else if(family==="RSA")r.hash=hashOf(a.hash);
                else if(family==="EC")r.curve=text(a.namedCurve,"The named curve");
                else if(family==="SHA")unsupported();
                break;
            case "length":
                if(family==="AES")r.length=short(a.length,"The length");
                else if(family==="HMAC"){r.hash=hashOf(a.hash);r.length=length(a)}
                else if(family!=="KDF")unsupported();
                break;
            case "sign":
                if(!kind.signs)unsupported();
                if(name==="ECDSA")r.hash=hashOf(a.hash);
                if(name==="RSA-PSS")r.salt=long(a.saltLength,"The salt length");
                break;
            case "wrap":
                if(name==="AES-KW")break;
                // Falls through: any cipher can hold a key.
            case "cipher":
                if(!kind.cipher)unsupported();
                if(name==="AES-CBC")r.iv=bytes(a.iv,"The iv");
                else if(name==="AES-CTR"){r.iv=bytes(a.counter,"The counter");r.length=octet(a.length,"The length")}
                else if(name==="AES-GCM"){
                    const data=a.additionalData;
                    if(data!==undefined)r.data=bytes(data);
                    r.iv=bytes(a.iv,"The iv");
                    const tag=a.tagLength;
                    r.length=tag===undefined?128:octet(tag,"The tag length");
                }else{const label=a.label;if(label!==undefined)r.iv=bytes(label)}
                break;
            case "derive":
                if(!kind.derives)unsupported();
                if(name==="HKDF"){
                    r.hash=hashOf(a.hash);r.info=bytes(a.info,"The info");r.salt=bytes(a.salt,"The salt");
                }else if(name==="PBKDF2"){
                    r.hash=hashOf(a.hash);r.info=long(a.iterations,"The iterations");r.salt=bytes(a.salt,"The salt");
                }else r.public=keyOf(a.public,"The public key");
        }
        return r;
    }
    function length(a){const v=a.length;return v===undefined?undefined:long(v,"The length")}
    function exponent(v){
        let ok=false;
        try{ok=P.typedName(v)==="Uint8Array"}catch{}
        if(!ok)throw new T("The public exponent is not a Uint8Array");
        return op("copy",v);
    }

    function CryptoKey(){throw new T("Illegal constructor")}
    // The objects that show a key's algorithm and usages are made when the page asks, and then stay.
    const kept=(name,make)=>P.accessor(name,key=>{
        const k=keyOf(key,"The receiver"),slot="shown "+name;
        return k[slot]??=make(k);
    });
    const shown=(name,read)=>P.accessor(name,key=>read(keyOf(key,"The receiver")));
    const put=(o,name,value)=>P.defineProperty(o,name,{__proto__:null,value,writable:true,enumerable:true,configurable:true});
    const proto=CryptoKey.prototype;
    P.defineProperty(proto,"type",shown("type",k=>k.type));
    P.defineProperty(proto,"extractable",shown("extractable",k=>k.extractable));
    P.defineProperty(proto,"algorithm",kept("algorithm",k=>{
        const a={},r=k.algorithm,family=table[r.name].family;
        put(a,"name",r.name);
        if(family==="RSA"){
            put(a,"modulusLength",op("modulus",k.handle));
            put(a,"publicExponent",new P.Uint8Array(op("exponent",k.handle)));
        }
        if(r.hash!==undefined){const h={};put(h,"name",r.hash);put(a,"hash",freeze(h))}
        if(r.curve!==undefined)put(a,"namedCurve",r.curve);
        if(r.length!==undefined)put(a,"length",r.length);
        return freeze(a);
    }));
    P.defineProperty(proto,"usages",kept("usages",k=>freeze(copy(k.usages))));
    P.defineProperty(CryptoKey,"prototype",{__proto__:null,writable:false});
    function copy(list){
        const out=bare([],null);
        for(let i=0;i<list.length;i++)out[i]=list[i];
        return bare(out,P.arrayPrototype);
    }
    function wrap(type,algorithm,extractable,usages,handle){
        const key=P.create(proto);
        set(slots,key,{__proto__:null,type,algorithm,extractable,usages,handle});
        return key;
    }
    // Those of `given` that `allowed` has, in the order of the specification.
    function common(given,allowed){
        const out=bare([],null);
        for(let i=0;i<USAGES.length;i++)
            if(includes(given,USAGES[i])&&includes(allowed,USAGES[i]))out[out.length]=USAGES[i];
        return out;
    }
    function only(given,allowed){for(let i=0;i<given.length;i++)if(!includes(allowed,given[i]))syntax()}
    // The key for `usage` with this algorithm.
    function usable(k,name,usage){
        if(k.algorithm.name!==name||!includes(k.usages,usage))denied();
        return k;
    }
    const aesLength=n=>n===128||n===192||n===256;
    const known=curve=>curve==="P-256"||curve==="P-384"||curve==="P-521";
    // What `op` calls the kind of a key pair.
    const pairKind=a=>table[a.name].family==="RSA"?"RSA":a.curve??a.name;

    function generate(a,extractable,usages){
        const kind=table[a.name];
        if(kind.all){
            only(usages,kind.all);
            const r={__proto__:null,name:a.name};
            if(kind.family==="AES"){
                if(!aesLength(a.length))bad();
            }else{
                r.hash=a.hash;
                a.length??=a.hash==="SHA-1"||a.hash==="SHA-256"?512:1024;
                if(!a.length)bad();
            }
            r.length=a.length;
            const handle=op("random",r.length,extractable);
            if(!usages.length)syntax();
            return wrap("secret",r,extractable,common(usages,kind.all),handle);
        }
        for(let i=0;i<usages.length;i++)if(!includes(kind.pub,usages[i])&&!includes(kind.priv,usages[i]))syntax();
        if(kind.family==="EC"&&!known(a.curve))unsupported();
        const mine=common(usages,kind.priv);
        const pair=op("pair",pairKind(a),extractable,a.modulus,a.exponent);
        if(!mine.length)syntax();
        const r={__proto__:null,name:a.name,hash:a.hash,curve:a.curve},out={};
        put(out,"privateKey",wrap("private",r,extractable,mine,pair[0]));
        put(out,"publicKey",wrap("public",r,true,common(usages,kind.pub),pair[1]));
        return out;
    }

    // The members of a JSON Web Key as the page gave them, in the order Web IDL reads them.
    const MEMBERS=["alg","crv","d","dp","dq","e","ext","k","key_ops","kty","n","oth","p","q","qi","use","x","y"];
    function webKey(data){
        if(data!==undefined&&data!==null&&typeof data!=="object"&&typeof data!=="function")throw new T("The key is not a JsonWebKey");
        const out={__proto__:null};
        if(data===undefined||data===null)return out;
        for(let i=0;i<MEMBERS.length;i++){
            const m=MEMBERS[i],v=data[m];
            if(v===undefined)continue;
            if(m==="ext")out[m]=!!v;
            else if(m==="key_ops"||m==="oth"){
                if((typeof v!=="object"&&typeof v!=="function")||v===null)throw new T(`${m} is not a sequence`);
                const list=bare([],null);
                for(const item of v){
                    if(list.length>64)invalid();
                    list[list.length]=m==="oth"?item:`${item}`;
                }
                out[m]=list;
            }else out[m]=`${v}`;
        }
        return out;
    }
    // The same for a key that was wrapped. It never was the page's, so none of the page's code may
    // see it: what is not of the right type is refused instead of converted.
    function unwrapped(data){
        const out={__proto__:null};
        for(let i=0;i<MEMBERS.length;i++){
            const m=MEMBERS[i],v=data[m];
            if(v===undefined)continue;
            if(m==="ext")out[m]=!!v;
            else if(m==="key_ops"||m==="oth"){
                if(!P.isArray(v)||v.length>64)invalid();
                bare(v,null);
                if(m==="key_ops")for(let j=0;j<v.length;j++)if(typeof v[j]!=="string")invalid();
                out[m]=v;
            }else{
                if(typeof v!=="string")invalid();
                out[m]=v;
            }
        }
        return out;
    }
    // What a JSON Web Key says of its use has to allow what it is imported for.
    function permits(k,extractable,usages,use){
        if(usages.length&&k.use!==undefined&&k.use!==use)invalid();
        if(k.key_ops!==undefined){
            const ops=k.key_ops;
            for(let i=0;i<ops.length;i++)for(let j=0;j<i;j++)if(ops[i]===ops[j])invalid();
            for(let i=0;i<usages.length;i++)if(!includes(ops,usages[i]))invalid();
        }
        if(k.ext===false&&extractable)invalid();
    }
    // `alg` of a key: the family of names and the hash or the length.
    function algOf(r,bits){
        const n=digits[r.hash];
        switch(r.name){
            case "HMAC":return "HS"+n;
            case "RSASSA-PKCS1-v1_5":return "RS"+n;
            case "RSA-PSS":return "PS"+n;
            case "RSA-OAEP":return n==="1"?"RSA-OAEP":"RSA-OAEP-"+n;
            case "Ed25519":return "Ed25519";
            case "ECDSA":return undefined;
            case "ECDH":case "X25519":return undefined;
            default:return "A"+bits+P.stringSlice(r.name,4);
        }
    }
    function importSecret(format,data,a,extractable,usages){
        const kind=table[a.name],mac=kind.family==="HMAC";
        if(format!=="raw"&&format!=="jwk")unsupported();
        only(usages,kind.all);
        let handle;
        if(format==="raw")handle=op("raw",data,extractable);
        else{
            if(data.kty!=="oct"||data.k===undefined)invalid();
            handle=op("text",data.k,extractable);
        }
        let bits=op("size",handle);
        if(!mac&&!aesLength(bits))invalid();
        const r={__proto__:null,name:a.name,hash:a.hash,length:bits};
        if(format==="jwk"){
            if(data.alg!==undefined&&data.alg!==algOf(r,bits))invalid();
            permits(data,extractable,usages,mac?"sig":"enc");
        }
        if(mac){
            if(!bits)invalid();
            if(a.length!==undefined){
                if(a.length>bits||a.length<=bits-8)invalid();
                if(a.length!==bits)handle=op("cut",handle,a.length);
                r.length=a.length;
            }
        }
        return wrap("secret",r,extractable,common(usages,kind.all),handle);
    }
    function importPair(format,data,a,extractable,usages){
        const kind=table[a.name],family=kind.family;
        if(family==="EC"&&!known(a.curve))unsupported();
        if(format==="raw"&&family==="RSA")unsupported();
        const secret=format==="pkcs8"||(format==="jwk"&&data.d!==undefined),allowed=secret?kind.priv:kind.pub;
        only(usages,allowed);
        const r={__proto__:null,name:a.name,hash:a.hash,curve:a.curve};
        let handle;
        if(format==="jwk"){
            if(data.kty!==family)invalid();
            permits(data,extractable,usages,includes(kind.priv,"sign")?"sig":"enc");
            if(family!=="RSA"&&data.crv!==(a.curve??a.name))invalid();
            if(data.alg!==undefined){
                if(a.name==="ECDSA"&&data.alg!==curveAlg[a.curve])invalid();
                if(a.name==="Ed25519"&&data.alg!=="Ed25519"&&data.alg!=="EdDSA")invalid();
                if(family==="RSA"&&data.alg!==algOf(r))invalid();
            }
            if(data.oth!==undefined)unsupported();
            handle=op("parts",pairKind(a),extractable,data.n,data.e,data.d,data.p,data.q,data.dp,data.dq,data.qi,data.x,data.y);
        }else handle=op(format,data,extractable,pairKind(a));
        return wrap(secret?"private":"public",r,extractable,common(usages,allowed),handle);
    }
    function importKey(format,data,a,extractable,usages){
        const kind=table[a.name];
        let key;
        if(kind.family==="KDF"){
            if(format!=="raw")unsupported();
            only(usages,DERIVE);
            if(extractable)syntax();
            key=wrap("secret",{__proto__:null,name:a.name},false,common(usages,DERIVE),op("raw",data,false));
        }else key=(kind.all?importSecret:importPair)(format,data,a,extractable,usages);
        if(get(slots,key).type!=="public"&&!usages.length)syntax();
        return key;
    }
    // A sequence of a page can be a key too: whether `data` is bytes decides the type of the argument.
    function keyData(format,data){
        const buffer=op("buffer",data);
        if(format==="jwk"){
            if(buffer)throw new T("The key is not a JsonWebKey");
            return webKey(data);
        }
        if(!buffer)throw new T("The key is not a BufferSource");
        return data;
    }

    function exportKey(format,k,plain){
        const a=k.algorithm,kind=table[a.name],family=kind.family;
        if(family==="KDF")unsupported();
        if(!k.extractable)denied();
        if(format==="raw"){
            if(family==="RSA")unsupported();
            if(k.type==="private")denied();
            return op("bytes",k.handle);
        }
        if(format!=="jwk"){
            if(kind.all)unsupported();
            if(k.type!==(format==="spki"?"public":"private"))denied();
            return op("der",k.handle);
        }
        const own=op("members",k.handle),values={__proto__:null,ext:true,key_ops:copy(k.usages)};
        values.alg=algOf(a,a.length);
        values.kty=kind.all?"oct":family;
        if(kind.all)values.k=own[0];
        else{
            const at=["n","e","d","p","q","dp","dq","qi","x","y"];
            for(let i=0;i<at.length;i++)values[at[i]]=own[i];
            if(family!=="RSA")values.crv=a.curve??a.name;
        }
        const out=plain?{__proto__:null}:{};
        for(let i=0;i<MEMBERS.length;i++)if(values[MEMBERS[i]]!==undefined)put(out,MEMBERS[i],values[MEMBERS[i]]);
        if(plain)bare(out.key_ops,null);
        return out;
    }

    function cipher(use,a,k,data){
        if(a.name==="AES-KW")return op(use==="encrypt"?"wrap":"unwrap",k.handle,data);
        return op(use,k.handle,data,a.name,a.iv,a.data,a.length,k.algorithm.hash);
    }
    // The secret of `bits` bits, as a handle; all there is when `bits` is null.
    function derive(a,k,bits,extractable){
        const name=a.name;
        if(name==="HKDF"||name==="PBKDF2"){
            if(bits===null||bits%8)bad();
            if(name==="PBKDF2"&&!a.info)bad();
            return op(name,k.handle,a.hash,a.salt,a.info,bits,extractable);
        }
        if(k.type!=="private"||a.public.type!=="public")denied();
        if(a.public.algorithm.name!==name||a.public.algorithm.curve!==k.algorithm.curve)denied();
        return op("agree",k.handle,a.public.handle,bits??-1,extractable);
    }
    function check(receiver){if(receiver!==subtle)throw new T("Expected SubtleCrypto")}
    const flag=v=>!!v,bufferSource=v=>{if(!op("buffer",v))throw new T("The data is not a BufferSource");return v};
    class SubtleCrypto{
        constructor(t){if(t!==token)throw new T("Illegal constructor")}
        async encrypt(algorithm,key,data){
            check(this);need(arguments.length,3);
            const k=keyOf(key,"The key");bufferSource(data);
            const a=normalize("cipher",algorithm),copied=op("copy",data);
            return cipher("encrypt",a,usable(k,a.name,"encrypt"),copied);
        }
        async decrypt(algorithm,key,data){
            check(this);need(arguments.length,3);
            const k=keyOf(key,"The key");bufferSource(data);
            const a=normalize("cipher",algorithm),copied=op("copy",data);
            return cipher("decrypt",a,usable(k,a.name,"decrypt"),copied);
        }
        async sign(algorithm,key,data){
            check(this);need(arguments.length,3);
            const k=keyOf(key,"The key");bufferSource(data);
            const a=normalize("sign",algorithm),copied=op("copy",data);
            usable(k,a.name,"sign");
            return op("sign",k.handle,copied,a.name,a.hash??k.algorithm.hash,a.salt);
        }
        async verify(algorithm,key,signature,data){
            check(this);need(arguments.length,4);
            const k=keyOf(key,"The key");bufferSource(signature);bufferSource(data);
            const a=normalize("sign",algorithm),given=op("copy",signature),copied=op("copy",data);
            usable(k,a.name,"verify");
            return op("verify",k.handle,copied,a.name,a.hash??k.algorithm.hash,a.salt,given);
        }
        async digest(algorithm,data){
            check(this);need(arguments.length,2);bufferSource(data);
            const a=normalize("digest",algorithm);
            return op("digest",a.name,data);
        }
        async generateKey(algorithm,extractable,keyUsages){
            check(this);need(arguments.length,3);
            const ext=flag(extractable),usages=usagesOf(keyUsages);
            return generate(normalize("generate",algorithm),ext,usages);
        }
        async deriveKey(algorithm,baseKey,derivedKeyType,extractable,keyUsages){
            check(this);need(arguments.length,5);
            const k=keyOf(baseKey,"The base key"),ext=flag(extractable),usages=usagesOf(keyUsages);
            const a=normalize("derive",algorithm),r=normalize("import",derivedKeyType),l=normalize("length",derivedKeyType);
            usable(k,a.name,"deriveKey");
            let bits=null;
            const kind=table[r.name];
            if(kind.family==="AES"){bits=l.length;if(!aesLength(bits))bad()}
            if(kind.family==="HMAC"){
                bits=l.length??(l.hash==="SHA-1"||l.hash==="SHA-256"?512:1024);
                if(!bits)throw new T("The length is zero");
            }
            const handle=derive(a,k,bits,ext),name=r.name;
            only(usages,kind.all);
            if(!usages.length||(kind.family==="KDF"&&ext))syntax();
            const made=kind.family==="KDF"?{__proto__:null,name}:{__proto__:null,name,hash:r.hash,length:bits};
            return wrap("secret",made,ext,common(usages,kind.all),handle);
        }
        async deriveBits(algorithm,baseKey,length=null){
            check(this);need(arguments.length,2);
            const k=keyOf(baseKey,"The base key"),bits=length===null?null:long(length,"The length");
            const a=normalize("derive",algorithm);
            usable(k,a.name,"deriveBits");
            return op("bytes",derive(a,k,bits,true));
        }
        async importKey(format,keyData_,algorithm,extractable,keyUsages){
            check(this);need(arguments.length,5);
            const f=choice(format,FORMATS,"key format"),data=keyData(f,keyData_);
            const ext=flag(extractable),usages=usagesOf(keyUsages),a=normalize("import",algorithm);
            return importKey(f,data,a,ext,usages);
        }
        async exportKey(format,key){
            check(this);need(arguments.length,2);
            const f=choice(format,FORMATS,"key format");
            return exportKey(f,keyOf(key,"The key"),false);
        }
        async wrapKey(format,key,wrappingKey,wrapAlgorithm){
            check(this);need(arguments.length,4);
            const f=choice(format,FORMATS,"key format"),k=keyOf(key,"The key"),w=keyOf(wrappingKey,"The wrapping key");
            const a=normalize("wrap",wrapAlgorithm);
            usable(w,a.name,"wrapKey");
            let data=exportKey(f,k,true);
            if(f==="jwk")data=op("encode",P.stringify(data));
            return cipher("encrypt",a,w,data);
        }
        async unwrapKey(format,wrappedKey,unwrappingKey,unwrapAlgorithm,unwrappedKeyAlgorithm,extractable,keyUsages){
            check(this);need(arguments.length,7);
            const f=choice(format,FORMATS,"key format");bufferSource(wrappedKey);
            const w=keyOf(unwrappingKey,"The unwrapping key"),ext=flag(extractable),usages=usagesOf(keyUsages);
            const a=normalize("wrap",unwrapAlgorithm),r=normalize("import",unwrappedKeyAlgorithm);
            const copied=op("copy",wrappedKey);
            usable(w,a.name,"unwrapKey");
            let data=cipher("decrypt",a,w,copied);
            if(f==="jwk"){
                try{data=P.parse(op("decode",data))}catch{invalid()}
                if(typeof data!=="object"||data===null)invalid();
                data=unwrapped(bare(data,null));
                if(data.kty===undefined)invalid();
            }
            return importKey(f,data,r,ext,usages);
        }
    }
    P.defineProperty(SubtleCrypto,"length",{__proto__:null,value:0,configurable:true});
    const subtle=new SubtleCrypto(token);
    // For structured clones (navigation/clone.js): a key as its handle and what describes it.
    P.clones.keyOf=o=>{
        const k=get(slots,o);
        if(!k)return k;
        const a=k.algorithm;
        let usages="";
        for(let i=0;i<k.usages.length;i++)usages+=(i?",":"")+k.usages[i];
        return ["CryptoKey",k.handle,k.type,k.extractable,usages,a.name,a.hash,a.curve,a.length];
    };
    P.clones.keyFrom=(handle,type,extractable,given,name,hash,curve,length)=>{
        const usages=bare([],null);
        for(let i=0;i<USAGES.length;i++)if(P.indexString(","+given+",",","+USAGES[i]+",")>=0)usages[usages.length]=USAGES[i];
        return wrap(type,{__proto__:null,name,hash,curve,length},extractable,usages,handle);
    };
    expose(G,"CryptoKey",{__proto__:null,value:CryptoKey,writable:true,configurable:true});
    expose(G,"SubtleCrypto",{__proto__:null,value:SubtleCrypto,writable:true,configurable:true});
    return subtle;
})
