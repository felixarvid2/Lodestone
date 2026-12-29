use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};
fn check(src: &'static str) {
    std::thread::Builder::new().stack_size(128<<20).spawn(move||{
        let d=lode_html::parse_document("<!doctype html><body><main><p id=a>one</p><p id=b>two</p></main>").document;
        let mut c=JsContext::new(Limits::default());
        c.set_secure_context(true);
        c.attach_document(Rc::new(RefCell::new(d))).unwrap();
        let prelude="const d=document, m=d.querySelector('main'),a=m.firstChild,b=m.lastChild; function ok(v,k){if(!v)throw Error(k)} function throws(name,fn){try{fn()}catch(e){if(e.name===name)return;throw e;}throw Error('missing '+name)}";
        let code=format!("{prelude}\nglobalThis.result='pending'; (async()=>{{{src}}})().then(()=>result='ok',e=>result=e.name+' '+e.message);true");
        assert_eq!(c.eval(&code),Ok(Value::Bool(true)));
        assert_eq!(c.eval("result"),Ok(Value::String("ok".into())));
    }).unwrap().join().unwrap();
}
#[test]
fn compression_roundtrips_and_rejects_truncation_trailing_garbage_and_bombs() {
    check(
        r#"
 const text=new TextEncoder().encode("small payload");
 async function run(t,chunk) {
   const r=new ReadableStream({start(c){c.enqueue(chunk.subarray(0,2));c.enqueue(chunk.subarray(2));c.close()}});
   let out=[];
   for await (const part of r.pipeThrough(t))out.push(...part);
   return new Uint8Array(out);
 }
 for(const fmt of ["gzip","deflate","deflate-raw"]){
   const c=await run(new CompressionStream(fmt),text);
   let v=await run(new DecompressionStream(fmt),c);
   ok(v.join()==text.join(),fmt);
   for(const bad of [c.slice(0,-1),new Uint8Array([...c,1])]){
     let failed=false;
     try {await run(new DecompressionStream(fmt),bad)}catch(e){failed=e instanceof TypeError}
     ok(failed,"bad "+fmt);
   }
 }
 const bomb=await run(new CompressionStream("gzip"),new Uint8Array(100000));
 try {await run(new DecompressionStream("gzip"),bomb);throw Error("bomb accepted")}
 catch(e){ok(e instanceof TypeError,"bomb limit")}
 throws("TypeError",()=>new CompressionStream("br"));
 "#,
    );
}
#[test]
fn compression_takes_a_photo_of_five_mebibytes() {
    check(
        r#"
 // Like a photo, it hardly compresses: the period is longer than the DEFLATE window.
 const block=crypto.getRandomValues(new Uint8Array(65536)),bytes=new Uint8Array(5<<20);
 for(let i=0;i<bytes.length;i+=65536)bytes.set(block,i);
 async function run(data,t) {
   const parts=[];
   for await (const part of new Blob([data]).stream().pipeThrough(t))parts.push(part);
   return new Blob(parts).bytes();
 }
 const small=await run(bytes,new CompressionStream("gzip"));
 const out=await run(small,new DecompressionStream("gzip"));
 ok(out.length===bytes.length,"length "+out.length);
 ok(out[12345]===block[12345]&&out[(5<<20)-1]===block[65535],"content");
 "#,
    );
}
#[test]
fn web_crypto_vectors_and_key_usage() {
    check(
        r#"
 const s=crypto.subtle,enc=t=>new TextEncoder().encode(t);
 const hex=b=>Array.from(new Uint8Array(b),v=>v.toString(16).padStart(2,'0')).join("");
 async function denies(n,p){let error;try{await p}catch(e){error=e.name}ok(error===n,"expected "+n+" got "+error)}
 ok(isSecureContext&&s instanceof SubtleCrypto,"secure");
 ok(hex(await s.digest("SHA-256",enc("abc")))==="ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","sha256");
 for(const [name,n] of [["SHA-1",20],["SHA-384",48],["SHA-512",64]])ok((await s.digest(name,enc("abc"))).byteLength===n,name);
 await denies("NotSupportedError",s.digest("MD5",enc("a")));
 const ha={name:"HMAC",hash:"SHA-256"};
 const k=await s.importKey("raw",new Uint8Array(20).fill(11),ha,true,["sign","verify"]);
 const sig=await s.sign("hmac",k,enc("Hi There"));
 ok(hex(sig)==="b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7","rfc4231");
 const jwk=await s.exportKey("jwk",k);
 const verifier=await s.importKey("jwk",jwk,ha,false,["verify"]);
 ok(await s.verify("HMAC",verifier,sig,enc("Hi There")),"verify");
 ok(!await s.verify("HMAC",verifier,sig,enc("wrong")),"mismatch");
 await denies("InvalidAccessError",s.exportKey("raw",verifier));
 await denies("InvalidAccessError",s.sign("HMAC",verifier,enc("x")));
 const aes={name:"AES-GCM",iv:new Uint8Array(12),tagLength:128};
 const ak=await s.importKey("raw",new Uint8Array(16),aes,false,["encrypt","decrypt"]);
 const ct=await s.encrypt(aes,ak,new Uint8Array(16));
 ok(hex(ct)==="0388dace60b6a392f328c2b971b2fe78ab6e47d42cec13bdf53a67b21257bddf","gcm");
 ok(hex(await s.decrypt(aes,ak,ct))==="0".repeat(32),"decrypt");
 await denies("OperationError",s.decrypt({...aes,additionalData:enc("tag")},ak,ct));
 new Uint8Array(ct)[0]^=1;await denies("OperationError",s.decrypt(aes,ak,ct));
 const base=await s.importKey("raw",enc("password"),"PBKDF2",false,["deriveBits","deriveKey"]);
 const params={name:"PBKDF2",hash:"SHA-1",iterations:2,salt:enc("salt")};
 ok(hex(await s.deriveBits(params,base,160))==="ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957","rfc6070");
 const derived=await s.deriveKey(params,base,{name:"AES-GCM",length:128},false,["encrypt"]);
 ok(derived instanceof CryptoKey&&!derived.extractable&&derived.algorithm.length===128,"derive");
 await denies("InvalidAccessError",s.exportKey("raw",derived));
 await denies("OperationError",s.deriveBits({...params,iterations:2000001},base,128));
 // RFC 5869, test cases 1 and 3.
 const ikm=new Uint8Array(22).fill(11),bytes=(from,n)=>Uint8Array.from({length:n},(_,i)=>from+i);
 const secret=await s.importKey("raw",ikm,"HKDF",false,["deriveBits","deriveKey"]);
 const expand={name:"HKDF",hash:"SHA-256",salt:bytes(0,13),info:bytes(0xf0,10)};
 ok(hex(await s.deriveBits(expand,secret,336))==="3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865","rfc5869 1");
 const empty={name:"HKDF",hash:"SHA-256",salt:new Uint8Array,info:new Uint8Array};
 ok(hex(await s.deriveBits(empty,secret,336))==="8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8","rfc5869 3");
 const sealing=await s.deriveKey(expand,secret,{name:"AES-GCM",length:256},false,["encrypt"]);
 ok(!sealing.extractable&&sealing.algorithm.length===256,"hkdf key");
 await denies("InvalidAccessError",s.deriveBits(params,secret,128));
 await denies("TypeError",s.deriveBits({name:"HKDF",hash:"SHA-256",salt:new Uint8Array},secret,128));
 await denies("SyntaxError",s.importKey("raw",ikm,"HKDF",true,["deriveBits"]));
 await denies("OperationError",s.deriveBits(expand,secret,65288));
 ok((await s.generateKey(ha,true,["sign"])).algorithm.length===512,"generate");
 "#,
    );
}

#[test]
fn web_crypto_key_pairs_sign_agree_and_seal() {
    check(
        r#"
 const s=crypto.subtle,data=new TextEncoder().encode("text"),e=new Uint8Array([1,0,1]);
 const hex=b=>Array.from(new Uint8Array(b),v=>v.toString(16).padStart(2,'0')).join("");
 async function denies(n,p){let error;try{await p}catch(e){error=e.name}ok(error===n,"expected "+n+" got "+error)}
 const rsa={modulusLength:2048,publicExponent:e,hash:"SHA-256"};
 for(const [make,use] of [
  [{name:"ECDSA",namedCurve:"P-256"},{name:"ECDSA",hash:"SHA-256"}],
  [{name:"ECDSA",namedCurve:"P-521"},{name:"ECDSA",hash:"SHA-1"}],
  ["Ed25519","ed25519"],
  [{name:"RSASSA-PKCS1-v1_5",...rsa},"RSASSA-PKCS1-v1_5"],
  [{name:"RSA-PSS",...rsa},{name:"RSA-PSS",saltLength:32}],
 ]){
  const name=make.name??make,pair=await s.generateKey(make,true,["verify","sign","sign"]);
  ok(Object.keys(pair).join()==="privateKey,publicKey",name+" pair");
  ok(pair.privateKey.type==="private"&&pair.privateKey.usages.join()==="sign"&&pair.privateKey.algorithm.name===name,name);
  ok(pair.publicKey.type==="public"&&pair.publicKey.usages.join()==="verify"&&pair.publicKey.extractable,name);
  const sig=await s.sign(use,pair.privateKey,data);
  ok(await s.verify(use,pair.publicKey,sig,data),name+" verify");
  ok(!await s.verify(use,pair.publicKey,sig,data.subarray(1)),name+" mismatch");
  await denies("InvalidAccessError",s.sign(use,pair.publicKey,data));
  await denies("InvalidAccessError",s.exportKey("spki",pair.privateKey));
  for(const format of ["pkcs8","jwk"]){
   const again=await s.importKey(format,await s.exportKey(format,pair.privateKey),make,false,["sign"]);
   ok(await s.verify(use,pair.publicKey,await s.sign(use,again,data),data),name+" "+format);
   await denies("InvalidAccessError",s.exportKey(format,again));
  }
  for(const format of ["spki","jwk"]){
   const again=await s.importKey(format,await s.exportKey(format,pair.publicKey),make,true,["verify"]);
   ok(await s.verify(use,again,sig,data),name+" "+format);
  }
  await denies("SyntaxError",s.generateKey(make,true,["verify"]));
  await denies("SyntaxError",s.generateKey(make,true,["encrypt"]));
 }
 const algorithm=(await s.generateKey({name:"RSA-OAEP",...rsa},false,["encrypt","decrypt"])).publicKey.algorithm;
 ok(algorithm.modulusLength===2048&&algorithm.publicExponent.join()==="1,0,1"&&algorithm.hash.name==="SHA-256","rsa algorithm");
 for(const make of [{name:"ECDH",namedCurve:"P-384"},{name:"X25519"}]){
  const a=await s.generateKey(make,false,["deriveBits","deriveKey"]),b=await s.generateKey(make,false,["deriveBits"]);
  const one=hex(await s.deriveBits({name:make.name,public:b.publicKey},a.privateKey,250));
  const all=hex(await s.deriveBits({name:make.name,public:a.publicKey},b.privateKey));
  ok(one.length===64&&(parseInt(one.slice(62),16)&63)===0&&all.startsWith(one.slice(0,62)),make.name+" agree");
  const key=await s.deriveKey({name:make.name,public:b.publicKey},a.privateKey,{name:"AES-GCM",length:256},true,["encrypt"]);
  ok(hex(await s.exportKey("raw",key))===all.slice(0,64),make.name+" key");
  await denies("InvalidAccessError",s.deriveBits({name:make.name,public:b.privateKey},a.privateKey,8));
  await denies("OperationError",s.deriveBits({name:make.name,public:b.publicKey},a.privateKey,392));
  await denies("TypeError",s.deriveBits({name:make.name,public:data},a.privateKey,8));
 }
 // Every kind of key goes through a wrapping with every kind of cipher.
 const iv=new Uint8Array(16),oaep=await s.generateKey({name:"RSA-OAEP",...rsa},false,["wrapKey","unwrapKey"]);
 const secret=await s.generateKey({name:"AES-CBC",length:192},true,["encrypt","decrypt"]);
 for(const [use,make] of [
  [{name:"AES-KW"},{name:"AES-KW",length:256}],[{name:"AES-CBC",iv},{name:"AES-CBC",length:128}],
  [{name:"AES-CTR",counter:iv,length:64},{name:"AES-CTR",length:192}],
  [{name:"AES-GCM",iv,tagLength:96},{name:"AES-GCM",length:192}],[{name:"RSA-OAEP",label:iv},oaep]]){
  const k=make===oaep?oaep:await s.generateKey(make,false,["wrapKey","unwrapKey"]);
  const sealed=await s.wrapKey("raw",secret,k.publicKey??k,use);
  const open=await s.unwrapKey("raw",sealed,k.privateKey??k,use,"AES-CBC",true,["encrypt"]);
  ok(hex(await s.exportKey("raw",open))===hex(await s.exportKey("raw",secret)),use.name+" wrap");
  if(use.name==="AES-KW")continue;
  const web=await s.unwrapKey("jwk",await s.wrapKey("jwk",secret,k.publicKey??k,use),k.privateKey??k,use,"AES-CBC",true,["decrypt"]);
  ok(web.algorithm.length===192&&web.usages.join()==="decrypt",use.name+" jwk");
  await denies("DataError",s.unwrapKey("jwk",sealed,k.privateKey??k,use,"AES-CBC",true,["decrypt"]));
 }
 "#,
    );
}

#[test]
fn a_crypto_key_is_cloned_with_its_secret_out_of_reach() {
    check(
        r#"
 const s=crypto.subtle,data=new Uint8Array(3);
 const mac=await s.generateKey({name:"HMAC",hash:"SHA-384",length:255},false,["verify","sign"]);
 const copy=structuredClone({mac,again:[mac]});
 ok(copy.mac!==mac&&copy.again[0]===copy.mac&&copy.mac instanceof CryptoKey,"identity");
 ok(copy.mac.type==="secret"&&!copy.mac.extractable&&copy.mac.usages.join()==="sign,verify","state");
 ok(copy.mac.algorithm.hash.name==="SHA-384"&&copy.mac.algorithm.length===255,"algorithm");
 ok(await s.verify("HMAC",copy.mac,await s.sign("HMAC",mac,data),data),"same secret");
 let error;try{await s.exportKey("raw",copy.mac)}catch(e){error=e.name}
 ok(error==="InvalidAccessError","still not extractable");
 const pair=structuredClone(await s.generateKey({name:"ECDSA",namedCurve:"P-384"},true,["sign","verify"]));
 const use={name:"ECDSA",hash:"SHA-512"};
 ok(await s.verify(use,pair.publicKey,await s.sign(use,pair.privateKey,data),data),"pair");
 ok(pair.publicKey.algorithm.namedCurve==="P-384","curve");
 "#,
    );
}

#[test]
fn no_page_code_sees_a_key_that_is_unwrapped() {
    check(
        r#"
 const s=crypto.subtle,iv=new Uint8Array(12),use={name:"AES-GCM",iv},text=new TextEncoder();
 const k=await s.generateKey({name:"AES-GCM",length:128},false,["encrypt","unwrapKey"]);
 const seal=o=>s.encrypt(use,k,text.encode(JSON.stringify(o)));
 const open=async(o,usages)=>{
  try{return (await s.unwrapKey("jwk",await seal(o),k,use,"AES-CBC",false,usages)).usages.join()}catch(e){return e.name}
 };
 const jwk={kty:"oct",k:"AAAAAAAAAAAAAAAAAAAAAA",key_ops:["encrypt"]},seen=[];
 const iterator=Array.prototype[Symbol.iterator];
 Array.prototype[Symbol.iterator]=function(){
  if(this.length===1&&this[0]==="encrypt")seen.push("key_ops");
  return iterator.call(this.length===1&&this[0]==="encrypt"?["encrypt","decrypt"]:this);
 };
 const toString=Array.prototype.toString,join=Array.prototype.join;
 Array.prototype.toString=Array.prototype.join=function(){seen.push("text");return "oct"};
 Object.prototype.toString=function(){seen.push("text");return "oct"};
 Object.defineProperty(Object.prototype,"ext",{get(){seen.push("ext")},configurable:true});
 const refused=await open(jwk,{*[Symbol.iterator](){yield "decrypt"}});
 const list=await open({...jwk,k:["secret"]},{*[Symbol.iterator](){yield "encrypt"}});
 const object=await open({...jwk,kty:{a:"secret"}},{*[Symbol.iterator](){yield "encrypt"}});
 Array.prototype[Symbol.iterator]=iterator;Array.prototype.toString=toString;Array.prototype.join=join;
 delete Object.prototype.ext;
 ok(refused==="DataError"&&list==="DataError"&&object==="DataError",[refused,list,object].join());
 ok(seen.length===0,"page code ran: "+seen.join());
 ok(await open(jwk,["encrypt"])==="encrypt","a good key");
 "#,
    );
}

#[test]
fn copies_of_keys_count_against_the_size_of_a_clone() {
    check(
        r#"
 const keys=[],use={name:"HMAC",hash:"SHA-256"};
 for(let i=0;i<4000;i++)keys.push(crypto.subtle.importKey("raw",new Uint8Array(4096),use,false,["sign"]));
 const all=await Promise.all(keys);
 ok(structuredClone(all.slice(0,50)).length===50,"some");
 let error;try{structuredClone([all,new ArrayBuffer(1<<20)])}catch(e){error=e.name}
 ok(error,"16 MiB of keys");
 "#,
    );
}

#[test]
fn web_crypto_reads_a_dictionary_once_in_order_before_it_copies_the_data() {
    check(
        r#"
 const s=crypto.subtle,log=[],data=new Uint8Array(2);
 const watch=(o)=>new Proxy(o,{get(o,k){log.push(k);return o[k]}});
 const key=await s.generateKey(watch({name:"AES-GCM",length:128}),true,["encrypt"]);
 ok(log.splice(0).join()==="name,length","generate "+log);
 const params={name:"AES-GCM",iv:new Uint8Array(12)};
 const other=s.encrypt({...params,get name(){data[0]=1;return "aes-gcm"}},key,data);
 data[1]=1;
 const plain=await s.encrypt(watch(params),key,new Uint8Array([1,0]));
 ok(log.splice(0).join()==="name,additionalData,iv,tagLength","encrypt");
 ok(new Uint8Array(await other).join()===new Uint8Array(plain).join(),"copied after the algorithm, before the end of the call");
 for(const name of ["ae\u017f-gcm","AES-\u212aW"]){
  let error;try{await s.generateKey({name,length:128},true,["encrypt"])}catch(e){error=e.name}
  ok(error==="NotSupportedError",name);
 }
 let error;try{await s.digest("SHA-256",new Uint8Array(new WebAssembly.Memory({initial:1}).buffer.slice(0,1)));await s.digest("SHA-256",[1])}catch(e){error=e.name}
 ok(error==="TypeError","no buffer");
 for(const name of ["randomUUID","getRandomValues"]){
  let error;try{crypto[name].call(null,data)}catch(e){error=e.name}
  ok(error==="TypeError",name+" of nothing");
 }
 "#,
    );
}

#[test]
fn urlpattern_order_uses_compiled_parts_and_ignores_group_names() {
    check(
        r#"
        const C=URLPattern.compareComponent,p=pathname=>new URLPattern({pathname});
        ok(C.length===3&&Object.keys(URLPattern).includes("compareComponent"),"static");
        const sorted=["**","*?","*+","*",":x*",":x?",":x+",":x(y)", "{a}*","{a}?","{a}+","","a:v","a","aa"].map(p);
        for(let i=0;i<sorted.length;i++)for(let j=0;j<sorted.length;j++)
            ok(C("pathname",sorted[i],sorted[j])===Math.sign(i-j),"ordered "+i+" "+j);
        for(const [x,y] of [["/a/:x","/a/:y"],["foo/:v?","foo{/:w}?"],["/b{ar}","/bar"],["*","(.*)"]])
            ok(Object.is(C("pathname",p(x),p(y)),0),"equivalent "+x);
        const x=p("foo/:v?"),y=p("foo{/:w/}?");
        Object.defineProperty(x,"pathname",{get(){throw Error("public getter")}});
        ok(C("pathname",x,y)===-1,"suffix");
        ok(C("pathname",p("foo/:x?"),p("foo/{:x}?"))===-1,"prefix");
        ok(C("port",new URLPattern({port:"09"}),new URLPattern({port:"100"}))===1,"canonical strings");
        for(const k of ["constructor","ic","values","__proto__","hasRegExpGroups","pathName",Symbol()])
            throws("TypeError",()=>C(k,x,y));
        throws("TypeError",()=>C("hash",x));
        throws("TypeError",()=>C("hash",x,Object.create(URLPattern.prototype)));
        "#,
    );
}

#[test]
fn urlpattern_generate_substitutes_only_unmodified_named_segments() {
    check(
        r###"
        const p=pathname=>new URLPattern({pathname}), gen=URLPattern.prototype.generate;
        ok(gen.length===2&&Object.keys(URLPattern.prototype).includes("generate"),"prototype");
        const u=new URLPattern("https://:sub.example.org/:id/{pre:tag!}");
        ok(u.generate("hostname",{sub:"🍅"})==="xn--fi8h.example.org","hostname");
        ok(u.generate("pathname",{id:" x",tag:"?#"})==="/%20x/pre%3F%23!","parts");
        ok(new URLPattern("custom://x/:id").generate("pathname",{id:" /"})==="/ /","opaque");
        for(const sub of ["a.b","a。b"])throws("TypeError",()=>u.generate("hostname",{sub}));
        for(const id of ["a/b","a\\b"])throws("TypeError",()=>u.generate("pathname",{id,tag:"x"}));
        for(const path of ["/*","/:v?","/:v+","/:v*","/:v(abc)","/{a}?","/(x)"])
            throws("TypeError",()=>p(path).generate("pathname",{v:"abc",0:"x"}));
        for(const [k,v,want] of [["protocol","HTTPS","https"],["protocol","q\nz","qz"],
                ["protocol","https://x","https"],["protocol","data:text/plain,x","data"],["port","009","9"],["username","a@","a%40"],
                ["password","a/b","a%2Fb"],["search","??a#","?a%23"],["hash","##x","##x"]])
            ok(new URLPattern({[k]:":x"}).generate(k,{x:v})===want,"component "+k);
        throws("TypeError",()=>new URLPattern({protocol:":x"}).generate("protocol",{x:"https:"}));
        const z=p("/:__proto__/:constructor");
        const g={["__proto__"]:"one",constructor:"two"};
        ok(z.generate("pathname",g)==="/one/two","own entries");
        throws("TypeError",()=>z.generate("pathname",Object.create(g)));
        throws("TypeError",()=>z.generate("pathname",{...g,[Symbol()]:"x"}));
        throws("TypeError",()=>z.generate("pathname",{...g,other:Symbol()}));
        throws("TypeError",()=>z.generate("pathname",null));
        throws("TypeError",()=>z.generate("values",g));
        throws("TypeError",()=>gen.call({},"pathname",g));
        const once={get x(){delete this.y;return "ok"},y:Symbol()};
        ok(p("/:x").generate("pathname",once)==="/ok","convert in key order");
        throws("TypeError",()=>p("/:x").generate("pathname",{x:"a".repeat(8192)}));
        throws("TypeError",()=>p("/:x").generate("pathname",{x:" ".repeat(3000)}));
        "###,
    );
}

#[test]
fn urlpattern_groups_are_web_idl_records_and_capture_names_are_own_data_properties() {
    check(
        r###"
        const p=new URLPattern({pathname:"/:__proto__/:constructor/:capture/:last?"});
        let writes=0,groups;
        Object.defineProperty(Object.prototype,"capture",{configurable:true,set(){writes++}});
        try {
            groups=p.exec({pathname:"/one/two/three"}).pathname.groups;
        } finally {
            delete Object.prototype.capture;
        }
        ok(Object.getPrototypeOf(groups)===Object.prototype,"ordinary record");
        ok(groups.hasOwnProperty("__proto__")&&groups.__proto__==="one","prototype key");
        ok(groups.constructor==="two"&&groups.capture==="three"&&writes===0,"data keys");
        ok(groups.hasOwnProperty("last")&&groups.last===undefined,"unmatched capture");
        for(const key of ["__proto__","constructor","capture","last"]){
            const d=Object.getOwnPropertyDescriptor(groups,key);
            ok(d.enumerable&&d.writable&&d.configurable,key);
        }
        groups.capture="changed";
        const r=p.exec({pathname:"/one/two/three"});
        ok(r.pathname.groups.capture==="three","fresh result");
        ok(r.protocol.groups.hasOwnProperty(0),"unnamed capture");
        "###,
    );
}

#[test]
fn urlpattern_components_modifiers_and_limits() {
    check(
        r###"
 // Adapted from WPT urlpattern/resources/urlpatterntestdata.json.
 const cases=[[0,[{"pathname":"/foo/bar"}],[{"pathname":"/foo/bar"}],{"pathname":{"input":"/foo/bar","groups":{}}}],[1,[{"pathname":"/foo/bar"}],[{"pathname":"/foo/ba"}],null],[32,[{"pathname":"/foo/:bar"}],[{"pathname":"/foo/bar/"}],null],[34,[{"pathname":"/foo/(.*)"}],[{"pathname":"/foo/bar"}],{"pathname":{"input":"/foo/bar","groups":{"0":"bar"}}}],[36,[{"pathname":"/foo/(.*)"}],[{"pathname":"/foo/bar/baz"}],{"pathname":{"input":"/foo/bar/baz","groups":{"0":"bar/baz"}}}],[38,[{"pathname":"/foo/(.*)"}],[{"pathname":"/foo/"}],{"pathname":{"input":"/foo/","groups":{"0":""}}}],[40,[{"pathname":"/foo/(.*)"}],[{"pathname":"/foo"}],null],[42,[{"pathname":"/foo/:bar(.*)"}],[{"pathname":"/foo/bar"}],{"pathname":{"input":"/foo/bar","groups":{"bar":"bar"}}}],[44,[{"pathname":"/foo/:bar(.*)"}],[{"pathname":"/foo/"}],{"pathname":{"input":"/foo/","groups":{"bar":""}}}],[46,[{"pathname":"/foo/:bar?"}],[{"pathname":"/foo/bar"}],{"pathname":{"input":"/foo/bar","groups":{"bar":"bar"}}}],[48,[{"pathname":"/foo/:bar?"}],[{"pathname":"/foo/"}],null],[50,[{"pathname":"/foo/:bar?"}],[{"pathname":"/foo/bar/baz"}],null],[52,[{"pathname":"/foo/:bar+"}],[{"pathname":"/foo/bar/baz"}],{"pathname":{"input":"/foo/bar/baz","groups":{"bar":"bar/baz"}}}],[54,[{"pathname":"/foo/:bar+"}],[{"pathname":"/foo/"}],null],[56,[{"pathname":"/foo/:bar*"}],[{"pathname":"/foo/bar"}],{"pathname":{"input":"/foo/bar","groups":{"bar":"bar"}}}],[58,[{"pathname":"/foo/:bar*"}],[{"pathname":"/foo"}],{"pathname":{"input":"/foo","groups":{"bar":null}}}],[60,[{"pathname":"/foo/:bar*"}],[{"pathname":"/foobar"}],null],[62,[{"pathname":"/foo/*?"}],[{"pathname":"/foo/bar"}],{"pathname":{"input":"/foo/bar","groups":{"0":"bar"}}}],[64,[{"pathname":"/foo/*?"}],[{"pathname":"/foo/bar/baz"}],{"pathname":{"input":"/foo/bar/baz","groups":{"0":"bar/baz"}}}],[66,[{"pathname":"/foo/*?"}],[{"pathname":"/foo"}],{"pathname":{"input":"/foo","groups":{"0":null}}}],[108,[{"pathname":"/foo{/bar}+"}],[{"pathname":"/foo"}],null],[220,["https://example.com#foo"],["https://example.com/#foo"],{"protocol":{"input":"https","groups":{}},"hostname":{"input":"example.com","groups":{}},"pathname":{"input":"/","groups":{}},"hash":{"input":"foo","groups":{}}}],[226,["https://example.com/*\\?foo"],["https://example.com/?foo"],{"protocol":{"input":"https","groups":{}},"hostname":{"input":"example.com","groups":{}},"pathname":{"input":"/","groups":{"0":""}},"search":{"input":"foo","groups":{}}}],[228,["https://example.com/:name\\?foo"],["https://example.com/bar?foo"],{"protocol":{"input":"https","groups":{}},"hostname":{"input":"example.com","groups":{}},"pathname":{"input":"/bar","groups":{"name":"bar"}},"search":{"input":"foo","groups":{}}}],[360,["https://www.example.com/*"],["https://www.example.com/example"],{"protocol":{"input":"https","groups":{}},"hostname":{"input":"www.example.com","groups":{}},"pathname":{"input":"/example","groups":{"0":"example"}}}]];
 for(const [i,args,inputs,want] of cases){
    let p=new URLPattern(...args);
    let r=p.exec(...inputs);ok(!!r===!!want,"case "+i);
    if(want)for(const [k,v] of Object.entries(want)){
        ok(r[k].input===v.input,"input "+i+" "+k);
        for(const [g,t] of Object.entries(v.groups))ok((r[k].groups[g]??null)===t,"group "+i+" "+g);
    }
 }
 let p=new URLPattern("https://:sub.example.com/items/:id(\\d+)/*",{ignoreCase:true});
 let r=p.exec("https://news.example.com/ITEMS/21/a/b");
 ok(p.hasRegExpGroups&&r.hostname.groups.sub==="news"&&r.pathname.groups.id==="21"&&r.pathname.groups[0]==="a/b","all");
 ok(!p.test("https://news.example.com/items/a/a"),"digits");
 ok(new URLPattern("page/:id","https://example.org/a/").test("https://example.org/a/page/x"),"relative");
 throws("TypeError",()=>new URLPattern({pathname:"/:a/:a"}));
 throws("TypeError",()=>new URLPattern({pathname:"x".repeat(4097)}));
 throws("TypeError",()=>new URLPattern({pathname:"(a{99999999})"}));
 "###,
    );
}
#[test]
fn xml_is_inert_and_preserves_qualified_names() {
    check(
        r###"
 const p=new DOMParser(),s=new XMLSerializer();
 const x=p.parseFromString('<p:Catalog xmlns:p="urn:one" xmlns:q="urn:two"><Item q:X="&amp;">a&lt;b</Item></p:Catalog>',"text/xml");
 ok(x instanceof XMLDocument&&x instanceof Document&&x.contentType==="text/xml","doc");
 const root=x.documentElement;
 ok(root.nodeName==="p:Catalog"&&root.prefix==="p"&&root.localName==="Catalog"&&root.namespaceURI==="urn:one","prefix");
 ok(root.firstChild.getAttributeNS("urn:two","X")==="&","attr");
 ok(s.serializeToString(x)==='<p:Catalog xmlns:p="urn:one" xmlns:q="urn:two"><Item q:X="&amp;">a&lt;b</Item></p:Catalog>',s.serializeToString(x));
 for(const type of ["application/xml","application/xhtml+xml","image/svg+xml"]){
    for(const text of ['<a>','<!DOCTYPE r SYSTEM "https://a.test/dtd"><r/>','<!DOCTYPE r [<!ENTITY x SYSTEM "file:///x">]><r>&x;</r>','<r>'.repeat(129)+'</r>'.repeat(129)])
       ok(p.parseFromString(text,type).documentElement.localName==="parsererror","reject "+type);
 }
 const z=d.implementation.createDocument("urn:x","p:Root");
 z.documentElement.append(z.createElement("MyTag"));
 ok(s.serializeToString(z)==='<p:Root xmlns:p="urn:x"><MyTag></MyTag></p:Root>',s.serializeToString(z));
 ok(s.serializeToString(m)==='<main xmlns="http://www.w3.org/1999/xhtml"><p id="a">one</p><p id="b">two</p></main>',"HTML");
 "###,
    );
}
#[test]
fn aria_nullable_idrefs_tree_scope_and_defaults() {
    check(
        r#"
 ok(m.ariaLabel===null&&m.role===null,"null");
 m.ariaLabel="sample";m.ariaHidden=false;m.role="status";m.ariaRowIndexText=3;
 ok(m.getAttribute("aria-label")==="sample"&&m.ariaHidden==="false"&&m.getAttribute("aria-rowindextext")==="3","reflect");
 m.ariaLabel=null;ok(!m.hasAttribute("aria-label"),"clear");
 m.setAttribute("aria-labelledby","b missing a");
 ok(m.ariaLabelledByElements[0]===b&&m.ariaLabelledByElements[1]===a&&Object.isFrozen(m.ariaLabelledByElements),"ids");
 m.ariaControlsElements=[a,b];ok(m.getAttribute("aria-controls")==="","explicit");
 b.remove();ok(m.ariaControlsElements.length===1,"scope");
 m.append(b);m.ariaActiveDescendantElement=b;
 ok(m.ariaActiveDescendantElement===b,"single");
 m.ariaControlsElements=null;ok(m.ariaControlsElements===null,"remove");
 class Status extends HTMLElement{constructor(){super();this.i=this.attachInternals();this.i.role="status";this.i.ariaLabel="default"}}
 customElements.define("x-status",Status);
 const el=d.createElement("x-status");m.append(el);
 ok(el.role===null&&el.i.role==="status"&&el.i.ariaLabel==="default","defaults");
 "#,
    );
}
#[test]
fn typed_om_converts_absolute_units_and_rejects_bad_values() {
    check(
        r#"
 ok(CSS.in(1).to("px").value===96,"length");
 ok(CSS.s(2).sub(CSS.ms(50)).to("ms").value===1950,"time");
 ok(CSS.turn(.5).to("deg").value===180,"angle");
 ok(CSS.px(8).mul(2).div(4).to("px").value===4,"product");
 ok(CSS.px(8).add(CSS.in(1)).toSum("px").values[0].value===104,"sum");
 ok(new CSSMathClamp(CSS.px(1),CSS.px(5),CSS.px(3)).to("px").value===3,"clamp");
 ok(CSSStyleValue.parse("width","55%").unit==="percent","percent");
 throws("TypeError",()=>CSS.em(1).to("px"));
 throws("TypeError",()=>a.attributeStyleMap.set("width","nonexistent"));
 throws("TypeError",()=>CSSStyleValue.parse("color","red; display:none"));
 "#,
    );
}
#[test]
fn indexeddb_keys_ranges_and_origin_gate() {
    check(
        r#"
 const r=IDBKeyRange.bound([1,"a"],[3,"a"],false,true);
 ok(r.includes([1,"a"])&&r.includes([2,"b"])&&!r.includes([3,"a"]),"array keys");
 ok(indexedDB.cmp(1,new Date(1))===-1&&indexedDB.cmp(new Uint8Array([0,5]),new Uint8Array([0,4]))===1,"order");
 throws("DataError",()=>IDBKeyRange.bound(5,2));
 throws("DataError",()=>IDBKeyRange.only(new Array(1)));
 throws("DataError",()=>IDBKeyRange.only(new Date(NaN)));
 throws("TypeError",()=>IDBKeyRange.prototype.includes.call(indexedDB,"fake"));
 throws("TypeError",()=>IDBDatabase.prototype.close.call(r));
 throws("TypeError",()=>IDBFactory.prototype.cmp.call(r,1,2));
 const bytes=new Uint8Array(8194);
 bytes[1]=5;
 const view=new DataView(bytes.buffer,1,8192);
 Object.defineProperty(view,"byteLength",{value:0});
 Object.defineProperty(bytes,"byteLength",{value:0});
 const k=IDBKeyRange.only(view);
 bytes[1]=10;
 ok(k.lower.byteLength===8192&&new Uint8Array(k.lower)[0]===5,"private binary key");
 throws("QuotaExceededError",()=>IDBKeyRange.only(bytes));
 throws("QuotaExceededError",()=>IDBKeyRange.only([view,"a"]));
 throws("QuotaExceededError",()=>IDBKeyRange.only(new Array(33)));
 throws("DataError",()=>IDBKeyRange.only(Object.create(Date.prototype)));
 const date=new Date(10);
 date.valueOf=()=>{throw Error("date conversion")};
 ok(IDBKeyRange.only(date).includes(new Date(10)),"date slots");
 throws("SecurityError",()=>indexedDB.open("blocked"));
 "#,
    );
}

#[test]
fn pattern_parsing_does_not_dispatch_to_page_url_or_regexp_accessors() {
    check(
        r###"
 let calls=0;
 function unexpected(){calls++;throw Error("page hook")}
 for(const k of ["protocol","hostname","username","password","pathname","port","hash","search"]){
     Object.defineProperty(URL.prototype,k,{get:unexpected,configurable:true});
     Object.defineProperty(Object.prototype,k,{set:unexpected,configurable:true});
 }
 RegExp.prototype.exec=unexpected;
 RegExp.prototype[Symbol.replace]=unexpected;
 RegExp.prototype[Symbol.search]=unexpected;
 String.prototype.slice=unexpected;
 String.prototype.indexOf=unexpected;
 const p=new URLPattern("https://:sub.example.org:443/files/:id(\\d+)\\?v=:n#tab");
 const result=p.exec("https://shop.example.org/files/42?v=a#tab");
 ok(result.hostname.groups.sub==="shop"&&result.pathname.groups.id==="42"&&
    result.search.groups.n==="a"&&result.port.input==="","match");
 const nested=new URLPattern({baseURL:"https://shop.example.org/files/",pathname:":id"});
 ok(nested.exec("../files/log","https://shop.example.org/base/").pathname.groups.id==="log","relative");
 ok(!nested.test("https://shop.example.org/files/log?"+"x&".repeat(2049)),"URL pair limit");
 ok(calls===0,"hook");
 "###,
    );
}

#[test]
fn web_crypto_snapshots_metadata_once_and_keeps_usages_off_public_iterators() {
    check(
        r#"
        const fail=()=>{throw new Error("replaced operation")};
        const desc=Object.getOwnPropertyDescriptor, define=Object.defineProperty;
        const original=desc(Array.prototype,Symbol.iterator);
        const input=new Uint8Array([0,2,3,4,0]), view=new DataView(input.buffer,1,3);
        const params={name:"HMAC",hash:"SHA-256"};
        WeakMap.prototype.get=WeakMap.prototype.set=Object.freeze=String.prototype.toUpperCase=fail;
        Array.prototype.includes=Number.isSafeInteger=fail;
        const subtle=crypto.subtle;
        const setter={__proto__:null,configurable:true,set:fail};
        define(Object.prototype,"hash",setter);
        define(Object.prototype,"length",setter);
        let key;
        try {
            key=await subtle.importKey("raw",view,params,true,["sign","verify"]);
        } finally {
            delete Object.prototype.hash;
            delete Object.prototype.length;
        }
        let ops;
        try {
            define(Array.prototype,Symbol.iterator,{__proto__:null,value:fail,configurable:true});
            ops=(await subtle.exportKey("jwk",key)).key_ops;
        } finally {define(Array.prototype,Symbol.iterator,original)}
        ok(ops.join()==="sign,verify","ordered usage copy");
        ops[0]="changed";
        ok(key.usages[0]==="sign"&&Object.isFrozen(key.usages),"no mutation");
        ok(key.algorithm.length===24&&key.algorithm.hash.name==="SHA-256","algorithm snapshot");
        ok(new Uint8Array(await subtle.exportKey("raw",key)).join()==="2,3,4","view range");
        let reads=0, keys=0;
        const k=await subtle.importKey("jwk",{
            kty:"oct",get k(){reads++;return "AgME"},
            get key_ops(){keys++;return ["sign","verify"]}
        },params,true,["verify"]);
        ok(reads===1&&keys===1&&k.algorithm.length===24,"single JWK read");
        const pass=await subtle.importKey("raw",input,"PBKDF2",false,["deriveBits"]);
        let salts=0;
        await subtle.deriveBits({name:"PBKDF2",hash:"SHA-256",iterations:2,get salt(){salts++;return view}},pass,128);
        ok(salts===1,"one salt read");
    "#,
    );
}

#[test]
fn web_crypto_rejects_borrowed_methods_invalid_jwk_usages_and_oversized_inputs() {
    check(
        r#"
        const s=crypto.subtle, data=new Uint8Array(4), mac={name:"HMAC",hash:"SHA-256"};
        async function denied(name,p){try{await p}catch(e){ok(e.name===name,e.name);return}throw Error("accepted "+name)}
        await denied("TypeError",s.digest.call({},"SHA-256",data));
        await denied("TypeError",s.exportKey("raw",Object.create(CryptoKey.prototype)));
        const jwk={kty:"oct",k:"AgME",key_ops:["verify"]};
        await denied("DataError",s.importKey("jwk",jwk,mac,true,["sign"]));
        await denied("DataError",s.importKey("jwk",{...jwk,key_ops:Array(9).fill("verify")},mac,true,["verify"]));
        await denied("DataError",s.importKey("jwk",{...jwk,ext:false},mac,true,["verify"]));
        await denied("OperationError",s.importKey("raw",new Uint8Array(4097),mac,true,["sign"]));
        await denied("OperationError",s.importKey("jwk",{...jwk,k:"A".repeat(5463)},mac,true,["verify"]));
        const locked=await s.importKey("jwk",jwk,mac,false,["verify"]);
        await denied("InvalidAccessError",s.exportKey("jwk",locked));
        await denied("InvalidAccessError",s.sign(mac,locked,data));
    "#,
    );
}

#[test]
fn pattern_normalization_does_not_rewrite_capture_names_or_expand_the_budget() {
    check(
        r###"
const mixed=new URLPattern({hostname:":Name.EXAMPLE.org",pathname:"/å/:Id([a-z]+)"});
const r=mixed.exec({hostname:"SHOP.EXAMPLE.ORG",pathname:"/å/test"});
ok(r.hostname.groups.Name==="shop"&&r.pathname.groups.Id==="test","captures");
ok(mixed.hostname===":Name.example.org"&&mixed.pathname==="/%C3%A5/:Id([a-z]+)","fixed text");
ok(!mixed.test({hostname:"shop.example.org",pathname:"/å/TEST"}),"regexp case");
const escaped=new URLPattern({pathname:"/x/\\:literal/:name"});
ok(escaped.test("https://a.test/x/:literal/name")&&!escaped.test("https://a.test/x/not-literal/name"),"escape");
throws("TypeError",()=>new URLPattern({pathname:"/å".repeat(900)}));
throws("TypeError",()=>new URLPattern({port:"65536"}));
ok(!mixed.test({port:"65536",hostname:"shop.example.org",pathname:"/å/test"}),"invalid input");
"###,
    );
}

#[test]
fn xml_namespaces_stay_with_nodes_through_moves_import_and_adoption() {
    check(
        r###"
const doc=new DOMParser().parseFromString(
 '<r xmlns:p="urn:one" xmlns:q="urn:attrs" xmlns="urn:default"><p:Item q:Key="v"><Inner/></p:Item><dest xmlns:p="urn:two" xmlns:q="urn:other" xmlns="urn:d"/></r>',"text/xml");
const dest=doc.documentElement.lastChild, el=doc.documentElement.firstChild;
const attr=el.getAttributeNode("q:Key"), child=el.firstChild;
const live=doc.getElementsByTagNameNS("urn:one","Item");
function verify(e,owner){
    ok(e.namespaceURI==="urn:one"&&e.prefix==="p"&&e.localName==="Item","element "+e.namespaceURI);
    ok(e.lookupNamespaceURI("p")==="urn:one"&&e.lookupPrefix("urn:one")==="p","intrinsic");
    ok(e.getAttributeNS("urn:attrs","Key")==="v"&&!e.hasAttributeNS("urn:other","Key"),"attr");
    ok(e.firstChild.namespaceURI==="urn:default"&&e.firstChild.isDefaultNamespace("urn:default"),"default");
    ok(e.ownerDocument===owner&&e.firstChild.ownerDocument===owner,"owner");
}
ok(live.length===1,"initial");
dest.append(el);
verify(el,doc);
ok(live.length===1&&live[0]===el&&dest.getElementsByTagNameNS("urn:two","Item").length===0,"live");
ok(el.lookupNamespaceURI("q")==="urn:other"&&attr.namespaceURI==="urn:attrs","attribute and scope");
el.remove();verify(el,doc);
const clone=el.cloneNode(true),copy=d.importNode(el,true);
verify(clone,doc);verify(copy,d);
ok(el.isEqualNode(copy)&&el.isEqualNode(clone),"equal");
m.append(el);
verify(el,d);
ok(el.firstChild===child&&el.getAttributeNode("q:Key")===attr&&attr.namespaceURI==="urn:attrs","wrappers");
"###,
    );
}

#[test]
fn xml_serializer_restores_subtree_bindings_and_limits_scope_to_siblings() {
    check(
        r###"
const p=new DOMParser(),s=new XMLSerializer();
const x=p.parseFromString('<r xmlns:p="urn:one" xmlns:q="urn:a"><p:X q:v="1"/><p:Y/><n xmlns:p="urn:two"><p:Z/></n></r>',"text/xml");
const r=x.documentElement,child=r.firstChild,dest=r.lastChild;
const single=s.serializeToString(child);
const sub=p.parseFromString(single,"text/xml").documentElement;
ok(sub.namespaceURI==="urn:one"&&sub.getAttributeNS("urn:a","v")==="1",single);
dest.prepend(child);
const output=s.serializeToString(x);
const back=p.parseFromString(output,"application/xml").documentElement;
ok(back.firstChild.namespaceURI==="urn:one"&&back.lastChild.firstChild.namespaceURI==="urn:one",output);
ok(back.lastChild.lastChild.namespaceURI==="urn:two","scope leaked");
ok(child.attributes.length===1&&child.parentNode===dest,"serialization has no side effects");
"###,
    );
}

#[test]
fn xml_factory_keeps_namespace_metadata_separate_from_declarations() {
    check(
        r###"
const impl=d.implementation, ns="http://www.w3.org/2000/xmlns/";
const x=impl.createDocument("urn:def","Root"),r=x.documentElement;
const plain=x.createElement("Plain"),named=x.createElementNS("urn:key","p:N");
ok(!r.attributes.length&&!named.attributes.length,"no fabricated attributes");
r.append(plain,named);
ok(plain.namespaceURI===null&&plain.lookupNamespaceURI(null)==="urn:def","default context");
named.setAttributeNS(ns,"xmlns:p","urn:changed");
ok(named.namespaceURI==="urn:key"&&named.lookupNamespaceURI("p")==="urn:key","prefix wins");
named.removeAttributeNS(ns,"p");
ok(named.namespaceURI==="urn:key"&&!named.attributes.length,"remove binding");
const xml=new XMLSerializer().serializeToString(x);
const y=new DOMParser().parseFromString(xml,"text/xml").documentElement;
ok(y.namespaceURI==="urn:def"&&y.firstChild.namespaceURI===null&&y.lastChild.namespaceURI==="urn:key",xml);
"###,
    );
}

#[test]
fn xml_serializer_handles_attribute_prefix_collisions_without_mutating_the_dom() {
    check(
        r###"
const x=d.implementation.createDocument("urn:base","p:r"),r=x.documentElement;
const xml="http://www.w3.org/XML/1998/namespace", xmlns="http://www.w3.org/2000/xmlns/";
r.setAttributeNS(xmlns,"xmlns:ns1","urn:free");
r.setAttributeNS("urn:attr","p:name","a\rb\nc\td");
r.setAttributeNS("urn:two","flag","v");
r.setAttributeNS(xml,"xml:lang","sv");
const observer=new MutationObserver(()=>{});
observer.observe(r,{attributes:true});
const writer=new XMLSerializer(), text=writer.serializeToString(r);
const read=new DOMParser().parseFromString(text,"text/xml").documentElement;
ok(read.namespaceURI==="urn:base"&&read.getAttributeNS("urn:attr","name")==="a\rb\nc\td",text);
ok(read.getAttributeNS("urn:two","flag")==="v"&&read.getAttributeNS(xml,"lang")==="sv",text);
ok(read.lookupNamespaceURI("ns1")==="urn:free"&&read.lookupNamespaceURI("p")==="urn:base",text);
ok(writer.serializeToString(r)===text&&observer.takeRecords().length===0&&r.attributes.length===4,"stable");
"###,
    );
}

#[test]
fn xml_namespace_storage_and_serialization_obey_budgets() {
    check(
        r###"
const p=new DOMParser(),parse=s=>p.parseFromString(s,"text/xml").documentElement;
const uri="u".repeat(4096);
ok(parse('<p:r xmlns:p="'+uri+'"/>').namespaceURI===uri,"URI limit");
ok(parse('<p:r xmlns:p="'+uri+'u"/>').localName==="parsererror","too long");
const input=n=>'<r xmlns:p="'+uri+'">'+'<p:e p:k=""/>'.repeat(n)+'</r>';
ok(parse(input(128)).localName==="r","1 MiB of expanded URIs");
ok(parse(input(129)).localName==="parsererror","URI budget");
const root=d.implementation.createDocument(null,"r").documentElement;
const child=root.ownerDocument.createElementNS(uri,"p:child");
for(let i=0;i<4096;i++)root.appendChild(child.cloneNode(false));
throws("QuotaExceededError",()=>new XMLSerializer().serializeToString(root));
ok(root.childNodes.length===4096,"intact");
"###,
    );
}

#[test]
fn elements_of_the_known_namespaces_are_real_elements() {
    check(
        r###"
 const H="http://www.w3.org/1999/xhtml",S="http://www.w3.org/2000/svg",show=e=>[e.constructor.name,e.nodeName,e.namespaceURI,e.outerHTML].join(" ");
 const is=(e,want)=>ok(show(e)===want,show(e));
 const i=d.createElementNS(H,"input",{placeholder:1});i.placeholder="x";i.setAttribute("autoCorrect","off");
 is(i,`HTMLInputElement INPUT ${H} <input placeholder="x" autocorrect="off">`);
 let made=0;customElements.define("ns-a",class extends HTMLElement{constructor(){super();made++}});
 is(d.createElementNS(H,"ns-a"),`${customElements.get("ns-a").name} NS-A ${H} <ns-a></ns-a>`);ok(made===1,"custom");
 ok(d.createElementNS(H,"template").content instanceof DocumentFragment,"template");
 const p=(t,m)=>new DOMParser().parseFromString(t,m).documentElement;
 const svg=p(`<svg xmlns="${S}" viewBox="0 0 1 1"><rect/></svg>`,"image/svg+xml");
 is(svg,`SVGSVGElement svg ${S} <svg xmlns="${S}" viewBox="0 0 1 1"><rect></rect></svg>`);
 m.append(svg);is(svg.firstChild,`SVGRectElement rect ${S} <rect></rect>`);svg.remove();
 const x=p(`<div xmlns="${H}"><input/><Odd/></div>`,"text/xml");
 is(x,`HTMLDivElement div ${H} <div xmlns="${H}"><input /><Odd></Odd></div>`);
 is(d.importNode(x,true),`HTMLDivElement DIV ${H} <div xmlns="${H}"><input><Odd></Odd></div>`);
 const c=d.implementation.createDocument(H,"html");
 ok(c.contentType==="application/xhtml+xml"&&c.createElement("p").namespaceURI===H,"xhtml document");
 is(c.documentElement,`HTMLHtmlElement html ${H} <html xmlns="${H}"></html>`);
 "###,
    );
}

#[test]
fn known_and_custom_namespaces_survive_a_round_trip_together() {
    check(
        r###"
 const S="http://www.w3.org/2000/svg",H="http://www.w3.org/1999/xhtml",M="http://www.w3.org/1998/Math/MathML";
 const parse=t=>new DOMParser().parseFromString(t,"application/xml").documentElement;
 const x=parse(`<div xmlns="${H}" xmlns:q="urn:q"><svg xmlns="${S}"><rect q:n="1"/></svg><math xmlns="${M}"><q:x/></math></div>`);
 const written=x=>new XMLSerializer().serializeToString(x);
 const copy=d.importNode(x,true);m.append(copy);
 const rect=copy.firstChild.firstChild;
 ok(rect instanceof SVGRectElement&&rect.getAttributeNS("urn:q","n")==="1","import");
 ok(written(rect)===`<rect xmlns="${S}" xmlns:q="urn:q" q:n="1"></rect>`,"attached svg");
 const y=parse(written(copy));
 ok(y.namespaceURI===H&&y.firstChild.namespaceURI===S&&y.lastChild.namespaceURI===M,"native");
 ok(y.lastChild.firstChild.namespaceURI==="urn:q"&&y.firstChild.firstChild.getAttributeNS("urn:q","n")==="1","custom");
 ok(written(a)===`<p xmlns="${H}" id="a">one</p>`,"attached html");
 "###,
    );
}
/// Consent and sandbox scripts take the getters from the prototypes before a page script runs.
#[test]
fn the_attributes_of_a_toggle_event_are_accessors_of_the_prototype() {
    check(
        r#"
 const getter=(C,k)=>{const d=Object.getOwnPropertyDescriptor(C.prototype,k);ok(d&&d.get&&d.enumerable&&d.configurable,C.name+"."+k);return d.get};
 const toggle=new ToggleEvent("toggle",{oldState:"open",source:a});
 ok(getter(ToggleEvent,"oldState").call(toggle)==="open"&&getter(ToggleEvent,"newState").call(toggle)==="","states");
 ok(getter(ToggleEvent,"source").call(toggle)===a,"source");
 ok(!Object.hasOwn(toggle,"oldState"),"own");
 throws("TypeError",()=>ToggleEvent.prototype.oldState);
 for(const [C,k] of [[MessageChannel,"port1"],[MessageChannel,"port2"],[BroadcastChannel,"name"]]){
   getter(C,k);
   throws("TypeError",()=>C.prototype[k]);
 }
 "#,
    );
}
