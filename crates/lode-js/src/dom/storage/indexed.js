// Every transaction edits a private snapshot. Only the native, revision-checked
// commit writes to the origin and a failed upgrade leaves the old schema intact.
// Installed lazily (lazy.rs): until the function returns, read built-ins only
// from the primordials record `P`, define on shared objects only through
// `share`, use descriptors without prototype and index own elements instead
// of iterating.
(function(P,share,store){
    "use strict";
    const def=P.defineProperty, str=P.String, clone=P.structuredClone, queue=P.queueMicrotask??(f=>Promise.resolve().then(f)),
        E=P.DOMException, EventCtor=P.Event, Target=P.EventTarget, token={}, state=new P.WeakMap(),handlers=new P.WeakMap();
    const dispatch=P.dispatchEvent, wget=P.weakMapGet, wset=P.weakMapSet;
    const set=(o,s)=>wset(state,o,s), get=o=>wget(state,o)??fail("InvalidStateError");
    function fail(name){throw new E("IndexedDB operation failed",name)}
    const quota=()=>fail("QuotaExceededError"),dataError=()=>fail("DataError");
    function nameOf(v){const s=str(v);if(s.length>256)quota();return s}
    function names(a){
        const list=a.map(x=>typeof x==="string"?x:x.name).sort();
        def(list,"contains",{__proto__:null,value:n=>list.includes(str(n))});
        def(list,"item",{__proto__:null,value:i=>list[i]??null});
        return Object.freeze(list);
    }
    function key(v,depth=0,budget={left:256,bytes:8192}){
        if(--budget.left<0)quota();
        if(depth>8)dataError();
        if(typeof v==="number"&&!Number.isNaN(v))return v;
        if(typeof v==="string"){if((budget.bytes-=v.length*2)<0)quota();return v}
        if(v instanceof Date&&Number.isFinite(+v))return new Date(+v);
        if(Array.isArray(v)){
            if(v.length>32)quota();
            return Array.from(v,x=>key(x,depth+1,budget));
        }
        if(ArrayBuffer.isView(v)||v instanceof ArrayBuffer){
            if((budget.bytes-=v.byteLength)<0)quota();
            return v instanceof ArrayBuffer?v.slice(0):v.buffer.slice(v.byteOffset,v.byteOffset+v.byteLength);
        }
        dataError();
    }
    function rank(v){return typeof v==="number"?0:v instanceof Date?1:typeof v==="string"?2:Array.isArray(v)?4:3}
    function cmp(a,b){
        const x=rank(a),y=rank(b);
        if(x!==y)return Math.sign(x-y);
        if(x===3){a=new Uint8Array(a);b=new Uint8Array(b)}
        if(x>=3){
            for(let i=0;i<Math.min(a.length,b.length);i++){const d=cmp(a[i],b[i]);if(d)return d}
            return Math.sign(a.length-b.length);
        }
        return a<b?-1:a>b?1:0;
    }
    class IDBKeyRange{
        constructor(t,l,u,lo,uo){
            if(t!==token)throw new TypeError("Illegal constructor");
            if(l!==undefined&&u!==undefined&&(cmp(l,u)>0||(!cmp(l,u)&&(lo||uo))))dataError();
            set(this,{l,u,lo:!!lo,uo:!!uo});
        }
        get lower(){return clone(get(this).l)}
        get upper(){return clone(get(this).u)}
        get lowerOpen(){return get(this).lo}
        get upperOpen(){return get(this).uo}
        includes(value){
            const s=get(this),v=key(value);
            return (s.l===undefined||cmp(v,s.l)>=(s.lo?1:0))&&(s.u===undefined||cmp(v,s.u)<=(s.uo?-1:0));
        }
        static only(v){const k=key(v);return new IDBKeyRange(token,k,k,false,false)}
        static bound(a,b,l=false,u=false){return new IDBKeyRange(token,key(a),key(b),l,u)}
        static lowerBound(v,o=false){return new IDBKeyRange(token,key(v),undefined,o,true)}
        static upperBound(v,o=false){return new IDBKeyRange(token,undefined,key(v),true,o)}
    }
    const range=(q,all)=>q==null&&all?null:q instanceof IDBKeyRange?q:IDBKeyRange.only(q);
    const contains=(r,k)=>!r||r.includes(k);
    function path(p){
        if(p==null)return null;
        if(Array.isArray(p)){
            if(!p.length||p.length>16)fail("SyntaxError");
            return p.map(s=>path(str(s)));
        }
        p=nameOf(p);
        if(p&&!/^[a-zA-Z_$][\w$]*(?:\.[a-zA-Z_$][\w$]*)*$/.test(p))fail("SyntaxError");
        return p;
    }
    function readPath(obj,p){
        if(Array.isArray(p))return p.map(k=>readPath(obj,k));
        if(!p)return obj;
        for(const k of p.split(".")){
            if(obj==null||!Object.hasOwn(obj,k))return undefined;
            obj=obj[k];
        }
        return obj;
    }
    function inject(obj,p,k){
        const parts=p.split(".");
        for(let i=0;i<parts.length;i++){
            const name=parts[i];
            if(!obj||typeof obj!=="object")dataError();
            if(i===parts.length-1||!Object.hasOwn(obj,name))
                def(obj,name,{__proto__:null,value:i===parts.length-1?k:{},configurable:true,enumerable:true,writable:true});
            obj=obj[name];
        }
    }
    function indexKeys(ix,v){
        const found=readPath(v,ix.keyPath);
        const values=ix.multiEntry&&Array.isArray(found)?found:[found];
        if(values.length>128)quota();
        const keys=[];
        for(const x of values){
            try{
                const k=key(x);
                if(!keys.some(y=>cmp(k,y)===0))keys.push(k);
            }catch(e){if(e.name!=="DataError")throw e}
        }
        return keys;
    }
    function event(target,name,cancelable=false){return dispatch(target,new EventCtor(name,{cancelable}))}
    function handler(proto,type){
        def(proto,"on"+type,{__proto__:null,enumerable:true,configurable:true,
            get(){return wget(handlers,this)?.[type]??null},
            set(v){
                let h=wget(handlers,this);if(!h){h={__proto__:null};wset(handlers,this,h)}
                if(h[type])this.removeEventListener(type,h[type]);
                h[type]=typeof v==="function"?v:null;
                if(h[type])this.addEventListener(type,h[type]);
            }
        });
    }
    function attributes(proto,types){for(let i=0;i<types.length;i++)handler(proto,types[i])}
    class IDBVersionChangeEvent extends EventCtor{
        constructor(type,init={}){super(type,init);this.oldVersion=init.oldVersion??0;this.newVersion=init.newVersion??null}
    }
    class IDBRequest extends Target{
        constructor(t,source,tx){
            super();if(t!==token)throw new TypeError("Illegal constructor");
            set(this,{source,tx,pending:true,error:null});
        }
        get source(){return get(this).source}
        get transaction(){return get(this).tx}
        get readyState(){return get(this).pending?"pending":"done"}
        get result(){const s=get(this);if(s.pending)fail("InvalidStateError");return s.result}
        get error(){const s=get(this);if(s.pending)fail("InvalidStateError");return s.error}
    }
    class IDBOpenDBRequest extends IDBRequest{}
    attributes(IDBRequest.prototype,["success","error"]);
    attributes(IDBOpenDBRequest.prototype,["upgradeneeded","blocked"]);
    function finish(req,result,error=null){
        Object.assign(get(req),{result,error,pending:false});
        return event(req,error?"error":"success",!!error);
    }
    const jobs=[];
    function schedule(job){if(jobs.length>=64)quota();jobs.push(job);if(jobs.length===1)queue(job)}
    function next(){jobs.shift();if(jobs.length)queue(jobs[0])}
    function check(tx,write=false){
        const s=get(tx);
        if(s.done||s.aborted||s.committing)fail("TransactionInactiveError");
        if(write&&s.mode==="readonly")fail("ReadOnlyError");
        return s;
    }
    function request(source,action,write=false,existing=null){
        const tx=get(source).tx,s=check(tx,write);
        if(s.pending.length>=256||++s.count>2048)quota();
        const req=existing??new IDBRequest(token,source,tx);
        get(req).pending=true;
        s.pending.push({req,action});
        return req;
    }
    function abort(tx,error){
        const t=get(tx);
        t.done=true;t.error=error;t.rows?.clear();
        for(const job of t.pending)finish(job.req,undefined,new E("Aborted","AbortError"));
        t.pending=[];
        event(tx,"abort");
        if(t.open){get(t.open).tx=null;get(t.db).closed=true;finish(t.open,undefined,error??new E("Aborted","AbortError"))}
        next();
    }
    function pump(tx){
        const t=get(tx);
        if(t.aborted)return abort(tx,null);
        const job=t.pending.shift();
        if(job){
            try{finish(job.req,job.action(job.req))}
            catch(e){
                if(finish(job.req,undefined,e)&&event(tx,"error",true)&&event(t.db,"error",true))return abort(tx,e);
            }
            queue(()=>pump(tx));return;
        }
        const db=get(t.db);
        try{
            if(t.mode!=="readonly"){
                const rows=[];
                for(const s of t.schema)for(const r of t.rows.get(s.name)??[])rows.push([s.name,r.key,r.value]);
                store("commit",db.name,t.revision,db.version,t.schema,rows);
                db.schema=t.schema;
            }
        }catch(e){return abort(tx,e)}
        t.done=true;t.rows.clear();
        if(t.open){db.upgrade=null;get(t.open).tx=null}
        event(tx,"complete");
        if(t.open)finish(t.open,t.db);
        next();
    }
    function snapshot(t,snap){
        const [rev,version,schema,rows]=snap;
        if(!t.open&&version!==t.db.version)fail("InvalidStateError");
        t.revision=rev;t.schema=schema;t.rows=new Map();
        for(const s of schema)t.rows.set(s.name,[]);
        for(const [name,k,v] of rows)t.rows.get(name).push({key:k,value:v});
    }
    class IDBTransaction extends Target{
        constructor(t,db,scope,mode,open=null){
            super();if(t!==token)throw new TypeError();
            set(this,{db,scope,mode,open,schema:get(db).schema,pending:[],count:0,error:null});
        }
        get db(){return get(this).db}
        get mode(){return get(this).mode}
        get error(){return get(this).error}
        get objectStoreNames(){return names(get(this).scope)}
        objectStore(name){
            const s=check(this);name=nameOf(name);
            if(!s.scope.includes(name))fail("NotFoundError");
            return new IDBObjectStore(token,this,name);
        }
        abort(){check(this).aborted=true}
        commit(){check(this).committing=true}
    }
    attributes(IDBTransaction.prototype,["complete","abort","error"]);
    function schema(source){
        const s=get(source),d=get(s.tx).schema.find(d=>d.name===s.name);
        return d??fail("InvalidStateError");
    }
    function rowsOf(source){
        const s=get(source);
        return get(s.tx).rows.get(s.name)??fail("InvalidStateError");
    }
    function indexOf(source){
        const ix=get(source).index;
        if(ix===undefined)return null;
        return schema(source).indexes.find(i=>i.name===ix)??fail("InvalidStateError");
    }
    function collect(source,filter,dir="next"){
        const ix=indexOf(source),out=[];
        for(const row of rowsOf(source)){
            const keys=ix?indexKeys(ix,row.value):[row.key];
            for(const k of keys)if(contains(filter,k)){
                if(out.length>=4096)quota();
                out.push({key:k,primaryKey:row.key,value:row.value});
            }
        }
        out.sort((a,b)=>cmp(a.key,b.key)||cmp(a.primaryKey,b.primaryKey));
        if(dir.startsWith("prev"))out.reverse();
        return dir.endsWith("unique")?out.filter((x,i)=>!i||cmp(x.key,out[i-1].key)!==0):out;
    }
    function read(source,q,field,count,single){
        const filter=range(q,!single);
        if(count!==undefined&&(!Number.isInteger(count)||count<=0))throw new TypeError("Invalid count");
        return request(source,()=>{
            const rows=collect(source,filter);
            if(field==="count")return rows.length;
            if(single)return rows.length?clone(rows[0][field]):undefined;
            return rows.slice(0,count??rows.length).map(x=>clone(x[field]));
        });
    }
    class IDBSource{
        get(q){return read(this,q,"value",1,true)}
        getKey(q){return read(this,q,"primaryKey",1,true)}
        getAll(q,count){return read(this,q,"value",count,false)}
        getAllKeys(q,count){return read(this,q,"primaryKey",count,false)}
        count(q){return read(this,q,"count")}
        openCursor(q,dir="next"){return cursor(this,q,dir,false)}
        openKeyCursor(q,dir="next"){return cursor(this,q,dir,true)}
    }
    class IDBIndex extends IDBSource{
        constructor(t,source,index){
            super();if(t!==token)throw new TypeError();
            set(this,{...get(source),source,index});
        }
        get objectStore(){return get(this).source}
        get name(){return get(this).index}
        get keyPath(){return clone(indexOf(this).keyPath)}
        get unique(){return indexOf(this).unique}
        get multiEntry(){return indexOf(this).multiEntry}
    }
    function validateUnique(index,rows,value,old){
        if(!index.unique)return;
        const keys=indexKeys(index,value);
        for(const r of rows){
            if(r===old)continue;
            for(const candidate of indexKeys(index,r.value))
                if(keys.some(k=>!cmp(candidate,k)))fail("ConstraintError");
        }
    }
    function write(source,data,k,add,update){
        check(get(source).tx,true);
        const info=schema(source),p=info.keyPath;
        if(p!==null&&k!==undefined)dataError();
        const value=clone(data);
        if(p!==null)k=readPath(value,p);
        if(k===undefined){
            if(!info.autoIncrement||p!==null&&(!value||typeof value!=="object"))dataError();
        }else k=key(k);
        if(update!==undefined&&(k===undefined||cmp(update,k)))dataError();
        return request(source,()=>{
            const d=schema(source),rows=rowsOf(source);
            if(k===undefined){
                k=d.counter;if(k>Number.MAX_SAFE_INTEGER)fail("ConstraintError");
                if(p!==null)inject(value,p,k);
            }
            const old=rows.find(r=>!cmp(r.key,k));
            if(old&&add)fail("ConstraintError");
            for(const ix of d.indexes)validateUnique(ix,rows,value,old);
            if(old)old.value=value;
            else{
                if(rows.length>=512)quota();
                rows.push({key:k,value});
            }
            if(d.autoIncrement&&typeof k==="number"&&k>=d.counter)d.counter=Math.floor(k)+1;
            return clone(k);
        },true);
    }
    function upgrade(tx){
        const s=check(tx);
        if(s.mode!=="versionchange")fail("InvalidStateError");
        return s;
    }
    class IDBObjectStore extends IDBSource{
        constructor(t,tx,name){super();if(t!==token)throw new TypeError();set(this,{tx,name})}
        get name(){return get(this).name}
        get transaction(){return get(this).tx}
        get keyPath(){return clone(schema(this).keyPath)}
        get indexNames(){return names(schema(this).indexes)}
        get autoIncrement(){return schema(this).autoIncrement}
        add(v,k){return write(this,v,k,true)}
        put(v,k){return write(this,v,k,false)}
        clear(){return request(this,()=>{rowsOf(this).length=0},true)}
        delete(q){
            const r=range(q,false);
            return request(this,()=>{
                const rows=rowsOf(this);
                for(let i=rows.length-1;i>=0;i--)if(contains(r,rows[i].key))rows.splice(i,1);
            },true);
        }
        index(n){
            check(this.transaction);n=nameOf(n);
            if(!this.indexNames.contains(n))fail("NotFoundError");
            return new IDBIndex(token,this,n);
        }
        createIndex(name,k,options={}){
            upgrade(this.transaction);name=nameOf(name);
            const indexes=schema(this).indexes;
            if(indexes.length>=16)quota();
            if(this.indexNames.contains(name))fail("ConstraintError");
            const keyPath=path(k),ix={name,keyPath,unique:!!options.unique,multiEntry:!!options.multiEntry};
            if(keyPath===null||Array.isArray(keyPath)&&ix.multiEntry)fail("InvalidAccessError");
            const seen=[];
            for(const row of rowsOf(this)){validateUnique(ix,seen,row.value);seen.push(row)}
            indexes.push(ix);return this.index(name);
        }
        deleteIndex(name){
            upgrade(this.transaction);const a=schema(this).indexes;
            const i=a.findIndex(v=>v.name===str(name));if(i<0)fail("NotFoundError");a.splice(i,1);
        }
    }
    function cursor(source,q,dir,only){
        if(!["next","nextunique","prev","prevunique"].includes(dir))throw new TypeError("Direction");
        const filter=range(q,true);
        return request(source,req=>{
            const c=only?new IDBCursor(token):new IDBCursorWithValue(token);
            set(c,{source,tx:get(source).tx,req,dir,filter,only});
            return advance(c,1);
        });
    }
    function advance(c,n,target){
        const s=get(c),rev=s.dir.startsWith("prev")?-1:1;
        s.moving=false;
        for(const item of collect(s.source,s.filter,s.dir)){
            if(s.row){
                const d=cmp(item.key,s.row.key);
                if((d||(s.dir.endsWith("unique")?0:cmp(item.primaryKey,s.row.primaryKey)))*rev<=0)continue;
            }
            if(target!==undefined&&cmp(item.key,target)*rev<0)continue;
            if(--n===0){s.row=item;return c}
        }
        s.row=null;return null;
    }
    function ready(c){
        const s=get(c);check(s.tx);
        if(!s.row||s.moving)fail("InvalidStateError");
        return s;
    }
    function move(c,n,target){
        const s=ready(c);
        if(target!==undefined){
            target=key(target);
            if(cmp(target,s.row.key)*(s.dir.startsWith("prev")?-1:1)<=0)dataError();
        }
        s.moving=true;
        request(s.source,()=>advance(c,n,target),false,s.req);
    }
    class IDBCursor{
        constructor(t){if(t!==token)throw new TypeError()}
        get source(){return get(this).source}
        get request(){return get(this).req}
        get direction(){return get(this).dir}
        get key(){return clone(get(this).row?.key)}
        get primaryKey(){return clone(get(this).row?.primaryKey)}
        continue(k){move(this,1,k)}
        advance(n){if(!Number.isInteger(n)||n<=0)throw new TypeError("Invalid count");move(this,n)}
        update(v){
            const s=ready(this);if(s.only)fail("InvalidStateError");
            const src=s.source.objectStore??s.source;
            return write(src,v,src.keyPath===null?s.row.primaryKey:undefined,false,s.row.primaryKey);
        }
        delete(){
            const s=ready(this);if(s.only)fail("InvalidStateError");
            return (s.source.objectStore??s.source).delete(s.row.primaryKey);
        }
    }
    class IDBCursorWithValue extends IDBCursor{get value(){return clone(get(this).row?.value)}}
    class IDBDatabase extends Target{
        constructor(t,name,version,schema){
            super();if(t!==token)throw new TypeError();
            set(this,{name,version,schema});
        }
        get name(){return get(this).name}
        get version(){return get(this).version}
        get objectStoreNames(){return names(get(this).schema)}
        close(){get(this).closed=true}
        createObjectStore(name,options={}){
            const tx=get(this).upgrade;
            if(!tx)fail("InvalidStateError");
            const t=upgrade(tx);
            name=nameOf(name);
            if(this.objectStoreNames.contains(name))fail("ConstraintError");
            if(t.schema.length>=16)quota();
            const p=path(options.keyPath),auto=!!options.autoIncrement;
            if(auto&&(p===""||Array.isArray(p)))fail("InvalidAccessError");
            t.schema.push({name,keyPath:p,autoIncrement:auto,counter:1,indexes:[]});
            t.rows.set(name,[]);t.scope.push(name);
            return tx.objectStore(name);
        }
        deleteObjectStore(name){
            const tx=get(this).upgrade;
            if(!tx)fail("InvalidStateError");
            const t=upgrade(tx);name=nameOf(name);
            const i=t.schema.findIndex(d=>d.name===name);
            if(i<0)fail("NotFoundError");
            t.schema.splice(i,1);t.scope.splice(t.scope.indexOf(name),1);t.rows.delete(name);
        }
        transaction(scope,mode="readonly"){
            const db=get(this);
            if(db.closed||db.upgrade)fail("InvalidStateError");
            if(mode!=="readonly"&&mode!=="readwrite")throw new TypeError("Mode");
            const list=[];
            for(const item of typeof scope==="string"?[scope]:scope){
                const name=nameOf(item);
                if(!this.objectStoreNames.contains(name))fail("NotFoundError");
                if(!list.includes(name))list.push(name);
            }
            if(!list.length)fail("InvalidAccessError");
            const tx=new IDBTransaction(token,this,list,mode);
            schedule(()=>{
                try{
                    const snap=store("read",db.name);
                    if(!snap)fail("InvalidStateError");
                    snapshot(get(tx),snap);
                    pump(tx);
                }catch(e){abort(tx,e)}
            });
            return tx;
        }
    }
    attributes(IDBDatabase.prototype,["abort","close","error","versionchange"]);
    function open(name,version,remove){
        name=nameOf(name);
        store("list");
        if(version!==undefined&&(!Number.isSafeInteger(version)||version<1))throw new TypeError("Version");
        const req=new IDBOpenDBRequest(token,null,null);
        schedule(()=>{
            try{
                if(remove){
                    const oldVersion=store("delete",name);
                    Object.assign(get(req),{pending:false,result:undefined});
                    dispatch(req,new IDBVersionChangeEvent("success",{oldVersion}));next();return;
                }
                const snap=store("read",name)??[0,0,[],[]];
                const oldVersion=snap[1],v=version??(oldVersion||1);
                if(v<oldVersion)fail("VersionError");
                const db=new IDBDatabase(token,name,v,snap[2]);
                if(v===oldVersion){finish(req,db);next();return}
                const tx=new IDBTransaction(token,db,[...db.objectStoreNames],"versionchange",req);
                snapshot(get(tx),snap);
                get(db).upgrade=tx;
                Object.assign(get(req),{pending:false,result:db,tx});
                dispatch(req,new IDBVersionChangeEvent("upgradeneeded",{oldVersion,newVersion:v}));
                queue(()=>pump(tx));return;
            }catch(e){finish(req,undefined,e);next()}
        });
        return req;
    }
    class IDBFactory{
        constructor(t){if(t!==token)throw new TypeError()}
        open(name,version){return open(name,version,false)}
        deleteDatabase(name){return open(name,undefined,true)}
        async databases(){return store("list").map(([name,version])=>({name,version}))}
        cmp(a,b){return cmp(key(a),key(b))}
    }
    const classes=[IDBKeyRange,IDBFactory,IDBVersionChangeEvent,IDBDatabase,IDBTransaction,IDBObjectStore,IDBIndex,IDBRequest,
        IDBOpenDBRequest,IDBCursor,IDBCursorWithValue];
    const keys=["IDBKeyRange","IDBFactory","IDBVersionChangeEvent","IDBDatabase","IDBTransaction","IDBObjectStore","IDBIndex","IDBRequest",
        "IDBOpenDBRequest","IDBCursor","IDBCursorWithValue"];
    for(let i=0;i<classes.length;i++)share(P.global,keys[i],{__proto__:null,value:classes[i],writable:true,configurable:true});
    share(P.global,"indexedDB",{__proto__:null,value:new IDBFactory(token),configurable:true});
})
