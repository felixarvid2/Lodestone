// Trusted bootstrap of the Cache API (Service Workers, §5). What a page stores is kept by its
// context, so it ends with the document: a user agent may drop caches at any time.
(function(P,expose,ensure){
    "use strict";
    const F=ensure().cacheable,owned=F.owned,Request=F.Request,E=P.DOMException,Type=P.TypeError;
    const MAX_BYTES=33554432,MAX_ENTRIES=4096,MAX_CACHES=256;
    const token={__proto__:null},slots=new P.WeakMap(),get=P.weakMapGet,bare=P.setPrototypeOf;
    // Internal lists have no prototype and are only read and written by index.
    const list=()=>bare([],null),publish=a=>bare(a,P.arrayPrototype);
    let bytes=0,entries=0;
    const caches=list();

    function text(value){
        if(typeof value==="symbol")throw new Type("Cannot convert symbol to string");
        return P.wellFormed(P.String(value));
    }
    function backing(cache){
        const c=get(slots,cache);
        if(!c||cache===storage)throw new Type("Expected a Cache");
        return c;
    }
    function check(receiver){
        if(receiver!==storage)throw new Type("Expected CacheStorage");
    }
    function needs(args,n){
        if(args.length<n)throw new Type("Not enough arguments");
    }
    // The page's request object, or a new one for a URL.
    function request(input){
        return F.request(input)?input:new Request(typeof input==="object"&&input!==null?text(input):input);
    }
    function until(url,mark){
        const at=P.indexString(url,mark);
        return at<0?url:P.stringSlice(url,0,at);
    }
    // The names in a `Vary` header, in lower case.
    function varied(headers){
        const names=list();
        let rest=F.find(headers,"vary");
        while(rest!==null){
            const at=P.indexString(rest,",");
            const name=P.toLower(P.trim(at<0?rest:P.stringSlice(rest,0,at)));
            if(name)names[names.length]=name;
            rest=at<0?null:P.stringSlice(rest,at+1);
        }
        return names;
    }
    function variesByAll(headers){
        const names=varied(headers);
        for(let i=0;i<names.length;i++)if(names[i]==="*")return true;
        return false;
    }
    function read(given){
        if(given===undefined||given===null)return {__proto__:null};
        if(typeof given!=="object"&&typeof given!=="function")throw new Type("Expected options");
        const {cacheName,ignoreMethod,ignoreSearch,ignoreVary}=given;
        return {__proto__:null,ignoreMethod:!!ignoreMethod,ignoreSearch:!!ignoreSearch,ignoreVary:!!ignoreVary,
            cacheName:cacheName===undefined?undefined:text(cacheName)};
    }
    // What decides whether an entry answers a request.
    function query(input,o){
        const own=F.request(input);
        if(own&&own.raw.method!=="GET"&&!o.ignoreMethod)return null;
        const r=F.request(own?input:request(input));
        const url=until(r.raw.url,"#");
        return {__proto__:null,url:o.ignoreSearch?until(url,"?"):url,headers:r.headers,o};
    }
    function answers(entry,q){
        if((q.o.ignoreSearch?until(entry.url,"?"):entry.url)!==q.url)return false;
        if(q.o.ignoreVary)return true;
        const names=varied(entry.response.headers);
        for(let i=0;i<names.length;i++)
            if(names[i]==="*"||F.find(entry.headers,names[i])!==F.find(q.headers,names[i]))return false;
        return true;
    }
    // Takes out the entries that `q` finds and returns how many there were.
    function removed(cache,q){
        const kept=list();
        let gone=0;
        for(let i=0;i<cache.entries.length;i++){
            const entry=cache.entries[i];
            if(answers(entry,q)){release(entry);gone++}
            else kept[kept.length]=entry;
        }
        cache.entries=kept;
        return gone;
    }
    // The page may still hold a cache that is not in the list any more: its entries are free.
    function release(entry){
        if(entry.free)return;
        entry.free=true;
        bytes-=entry.size;
        entries--;
    }
    function room(count,size){
        if(count>MAX_ENTRIES-entries||size>MAX_BYTES-bytes)throw new E("Cache limit","QuotaExceededError");
    }
    const sizeOf=(k,response)=>response.size+k.url.length+512;
    function storable(r){
        const scheme=until(r.raw.url,":");
        if(scheme!=="http"&&scheme!=="https"||r.raw.method!=="GET")
            throw new Type("Only GET requests with an http or https URL can be stored");
    }
    // The request of an entry, which later changes to the page's object do not reach.
    function key(input){
        const own=new Request(input),r=F.request(own);
        return {__proto__:null,request:own,headers:r.headers,url:until(r.raw.url,"#")};
    }
    function store(cache,k,response){
        const size=sizeOf(k,response);
        room(1,size);
        removed(cache,{__proto__:null,url:k.url,headers:k.headers,o:{__proto__:null}});
        bytes+=size;
        entries++;
        cache.entries[cache.entries.length]={__proto__:null,...k,response,size,free:false};
    }
    function found(cache,q,all){
        const out=list();
        for(let i=0;i<cache.entries.length;i++){
            const entry=cache.entries[i];
            if(q===undefined||answers(entry,q)){
                out[out.length]=F.give(entry.response);
                if(!all)break;
            }
        }
        return out;
    }

    class Cache{
        constructor(t){if(t!==token)throw new Type("Illegal constructor")}
        async match(request,options=undefined){
            const c=backing(this);
            needs(arguments,1);
            const q=query(request,read(options));
            return q?found(c,q,false)[0]:undefined;
        }
        async matchAll(request=undefined,options=undefined){
            const c=backing(this),o=read(options);
            const q=request===undefined?undefined:query(request,o);
            return publish(q===null?list():found(c,q,true));
        }
        async add(request){
            const c=backing(this);
            needs(arguments,1);
            const one=list();
            one[0]=request;
            await owned(addAll(c,one));
        }
        async addAll(requests){
            const c=backing(this),all=list();
            needs(arguments,1);
            for(const r of requests){
                if(all.length>=MAX_ENTRIES)throw new E("Cache limit","QuotaExceededError");
                all[all.length]=r;
            }
            await owned(addAll(c,all));
        }
        async put(input,response){
            const c=backing(this);
            needs(arguments,2);
            const from=request(input);
            storable(F.request(from));
            const r=F.response(response);
            if(!r)throw new Type("Expected a Response");
            if(r.status===206||variesByAll(r.headers))throw new Type("This response cannot be stored");
            const k=key(from);
            store(c,k,await owned(F.take(response,MAX_BYTES)));
        }
        async delete(request,options=undefined){
            const c=backing(this);
            needs(arguments,1);
            const q=query(request,read(options));
            return !!q&&removed(c,q)>0;
        }
        async keys(request=undefined,options=undefined){
            const c=backing(this),o=read(options),out=list();
            const q=request===undefined?undefined:query(request,o);
            if(q!==null)for(let i=0;i<c.entries.length;i++)
                if(q===undefined||answers(c.entries[i],q))out[out.length]=new Request(c.entries[i].request);
            return publish(out);
        }
    }
    async function addAll(cache,inputs){
        const keys=list(),answered=list(),none={__proto__:null};
        for(let i=0;i<inputs.length;i++){
            const r=request(inputs[i]);
            storable(F.request(r));
            keys[i]=key(r);
        }
        for(let i=0;i<keys.length;i++)answered[i]=owned(F.fetch(keys[i].request));
        // Each is awaited, so that none that fails later is an unhandled rejection.
        let failed=false,error;
        for(let i=0;i<answered.length;i++){
            try{
                const response=await answered[i],r=F.response(response);
                if(r.status<200||r.status>299||r.status===206||variesByAll(r.headers))
                    throw new Type("A response cannot be stored");
                answered[i]=await owned(F.take(response,MAX_BYTES));
            }catch(e){if(!failed){failed=true;error=e}}
        }
        if(failed)throw error;
        // Two of them that would replace each other.
        for(let i=0;i<keys.length;i++)for(let j=0;j<i;j++)
            if(answers({__proto__:null,...keys[j],response:answered[j]},{__proto__:null,...keys[i],o:none}))
                throw new E("The same request twice","InvalidStateError");
        let size=0;
        for(let i=0;i<keys.length;i++)size+=sizeOf(keys[i],answered[i]);
        room(keys.length,size);
        for(let i=0;i<keys.length;i++)store(cache,keys[i],answered[i]);
    }

    function named(name){
        for(let i=0;i<caches.length;i++)if(caches[i].name===name)return i;
        return -1;
    }
    class CacheStorage{
        constructor(t){if(t!==token)throw new Type("Illegal constructor")}
        async match(request,options=undefined){
            check(this);
            needs(arguments,1);
            const o=read(options),q=query(request,o);
            if(q)for(let i=0;i<caches.length;i++){
                if(o.cacheName!==undefined&&caches[i].name!==o.cacheName)continue;
                const out=found(caches[i],q,false);
                if(out.length)return out[0];
            }
        }
        async has(cacheName){
            check(this);
            needs(arguments,1);
            return named(text(cacheName))>=0;
        }
        async open(cacheName){
            check(this);
            needs(arguments,1);
            const name=text(cacheName);
            let at=named(name);
            if(at<0){
                if(caches.length>=MAX_CACHES||name.length>65536)throw new E("Cache limit","QuotaExceededError");
                at=caches.length;
                caches[at]={__proto__:null,name,entries:list()};
            }
            const cache=new Cache(token);
            P.weakMapSet(slots,cache,caches[at]);
            return cache;
        }
        async delete(cacheName){
            check(this);
            needs(arguments,1);
            const at=named(text(cacheName));
            if(at<0)return false;
            const old=caches[at].entries;
            for(let i=0;i<old.length;i++)release(old[i]);
            for(let i=at;i<caches.length-1;i++)caches[i]=caches[i+1];
            caches.length--;
            return true;
        }
        async keys(){
            check(this);
            const out=list();
            for(let i=0;i<caches.length;i++)out[i]=caches[i].name;
            return publish(out);
        }
    }
    const storage=new CacheStorage(token);
    const classes={Cache,CacheStorage},names=P.keys(classes);
    for(let i=0;i<names.length;i++){
        const C=classes[names[i]];
        P.defineProperty(C.prototype,P.toStringTag,{__proto__:null,value:names[i],configurable:true});
        expose(P.global,names[i],{__proto__:null,value:C,writable:true,configurable:true});
    }
    expose(P.global,"caches",{__proto__:null,value:storage,writable:false,configurable:true});
})
