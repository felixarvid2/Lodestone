// Every transaction edits a private snapshot. Only the native, revision-checked
// commit writes to the origin and a failed upgrade leaves the old schema intact.
// Installed lazily (lazy.rs): until the function returns, read built-ins only
// from the primordials record `P`, define on shared objects only through
// `share`, use descriptors without prototype and index own elements instead
// of iterating.
(function(P,share,store,handler){
    "use strict";
    const def=P.defineProperty, str=P.String, clone=v=>store("clone",v), queue=P.queueMicrotask??(async f=>{await 0;f()}),
        E=P.DOMException, EventCtor=P.Event, Target=P.EventTarget, Type=P.TypeError,
        state=new P.WeakMap(), ranges=new P.WeakMap();
    const dispatch=P.dispatchEvent, wget=P.weakMapGet, wset=P.weakMapSet, own=P.hasOwn,
        push=P.arrayPush, shift=P.arrayShift, list=()=>P.setPrototypeOf([],null);
    function illegal(){throw new Type("Illegal invocation")}
    // Never pass private records through a derived constructor. Even a class
    // declared here can have its superclass replaced once it is published.
    function make(kind,s,obj={}){
        P.setPrototypeOf(obj,kind.prototype);
        s.kind=kind;wset(state,obj,s);
        return obj;
    }
    function get(o,kind){
        const s=wget(state,o);
        if(!s||s.kind!==kind)illegal();
        return s;
    }
    const dbOf=o=>get(o,IDBDatabase), txOf=o=>get(o,IDBTransaction), storeOf=o=>get(o,IDBObjectStore);
    function sourceOf(o){
        const s=wget(state,o);
        if(s?.kind!==IDBObjectStore&&s?.kind!==IDBIndex)illegal();
        return s;
    }
    function reqOf(o){
        const s=wget(state,o);
        if(s?.kind!==IDBRequest&&s?.kind!==IDBOpenDBRequest)illegal();
        return s;
    }
    function cursorOf(o){
        const s=wget(state,o);
        if(s?.kind!==IDBCursor&&s?.kind!==IDBCursorWithValue)illegal();
        return s;
    }
    function fail(name){throw new E("IndexedDB operation failed",name)}
    const quota=()=>fail("QuotaExceededError"),dataError=()=>fail("DataError");
    function nameOf(v){
        if(typeof v==="symbol")throw new Type("Expected a name");
        const s=str(v);if(s.length>256)quota();return s;
    }
    function find(a,test){
        for(let i=0;i<a.length;i++)if(test(a[i]))return i;
        return -1;
    }
    const named=(a,n)=>find(a,x=>x.name===n);
    function remove(a,i){
        for(;i+1<a.length;i++)a[i]=a[i+1];
        a.length--;
    }
    // Public results have the normal Array prototype, but no inherited
    // setter, iterator or species constructor may see a work list.
    function project(a,fn,n=a.length){
        const out=list();
        for(let i=0;i<n;i++)push(out,fn(a[i]));
        return P.setPrototypeOf(out,P.arrayPrototype);
    }
    function names(a){
        const result=project(a,x=>typeof x==="string"?x:x.name);
        P.sort(result);
        def(result,"contains",{__proto__:null,value:n=>{n=str(n);return find(result,x=>x===n)>=0}});
        def(result,"item",{__proto__:null,value:i=>own(result,i)?result[i]:null});
        return P.freeze(result);
    }
    function timestamp(v){
        try{return P.dateTime(v)}catch{return undefined}
    }
    function binary(v,budget){
        let buf,offset=0,len;
        try{buf=v;len=P.byteLength(v)}
        catch{
            try{buf=P.typedBuffer(v);offset=P.typedOffset(v);len=P.typedLength(v)}
            catch{
                try{buf=P.dataViewBuffer(v);offset=P.dataViewOffset(v);len=P.dataViewLength(v)}
                catch{dataError()}
            }
        }
        if((budget.bytes-=len)<0)quota();
        try{
            const copy=new P.Uint8Array(len);
            P.typedSet(copy,new P.Uint8Array(buf,offset,len));
            return P.typedBuffer(copy);
        }catch{dataError()}
    }
    function key(v,depth=0,budget={__proto__:null,left:256,bytes:8192,path:list()}){
        if(--budget.left<0)quota();
        if(depth>8)dataError();
        if(typeof v==="number"&&v===v)return v;
        if(typeof v==="string"){if((budget.bytes-=v.length*2)<0)quota();return v}
        if(!v||typeof v!=="object")dataError();
        if(P.isArray(v)){
            // Reject cycles before revisiting indexed getters. Siblings may
            // refer to the same subarray, so only check the current path.
            for(let i=0;i<depth;i++)if(budget.path[i]===v)dataError();
            budget.path[depth]=v;
            const n=v.length,a=list();
            if(!P.isInteger(n)||n<0)dataError();
            if(n>32)quota();
            for(let i=0;i<n;i++){
                if(!own(v,i))dataError();
                push(a,key(v[i],depth+1,budget));
            }
            return a;
        }
        const t=timestamp(v);
        if(t===undefined)return binary(v,budget);
        if(!P.isFinite(t))dataError();
        return new P.Date(t);
    }
    function rank(v){
        return typeof v==="number"?0:typeof v==="string"?2:P.isArray(v)?4:timestamp(v)===undefined?3:1;
    }
    const order=(a,b)=>a<b?-1:a>b?1:0;
    function cmp(a,b){
        const x=rank(a),y=rank(b);
        if(x!==y)return order(x,y);
        if(x===1)return order(P.dateTime(a),P.dateTime(b));
        if(x>=3){
            const n=x===3?P.byteLength(a):a.length,m=x===3?P.byteLength(b):b.length;
            if(x===3){a=new P.Uint8Array(a);b=new P.Uint8Array(b)}
            for(let i=0;i<n&&i<m;i++){const d=cmp(a[i],b[i]);if(d)return d}
            return order(n,m);
        }
        return order(a,b);
    }
    function bounds(l,u,lo,uo){
        if(l!==undefined&&u!==undefined&&(cmp(l,u)>0||(!cmp(l,u)&&(lo||uo))))dataError();
        return {__proto__:null,l,u,lo:!!lo,uo:!!uo};
    }
    function keyRange(l,u,lo,uo){
        const o=P.create(IDBKeyRange.prototype);
        wset(ranges,o,bounds(l,u,lo,uo));return o;
    }
    const rangeOf=o=>wget(ranges,o)??illegal();
    class IDBKeyRange{
        constructor(){illegal()}
        get lower(){return clone(rangeOf(this).l)}
        get upper(){return clone(rangeOf(this).u)}
        get lowerOpen(){return rangeOf(this).lo}
        get upperOpen(){return rangeOf(this).uo}
        includes(value){if(!arguments.length)illegal();return contains(rangeOf(this),key(value))}
        static only(v){if(!arguments.length)illegal();const k=key(v);return keyRange(k,k,false,false)}
        static bound(a,b,l=false,u=false){if(arguments.length<2)illegal();return keyRange(key(a),key(b),l,u)}
        static lowerBound(v,o=false){if(!arguments.length)illegal();return keyRange(key(v),undefined,o,true)}
        static upperBound(v,o=false){if(!arguments.length)illegal();return keyRange(undefined,key(v),true,o)}
    }
    function range(q,all){
        if(q==null&&all)return null;
        const s=wget(ranges,q);if(s)return s;
        const k=key(q);return bounds(k,k,false,false);
    }
    const contains=(s,v)=>!s||((s.l===undefined||cmp(v,s.l)>=(s.lo?1:0))&&(s.u===undefined||cmp(v,s.u)<=(s.uo?-1:0)));
    function path(p){
        if(p==null)return null;
        if(P.isArray(p)){
            const n=p.length;
            if(!P.isInteger(n)||n<1||n>16)fail("SyntaxError");
            return project(p,s=>path(str(s)),n);
        }
        p=nameOf(p);
        if(p&&!P.regexpExec(/^[a-zA-Z_$][\w$]*(?:\.[a-zA-Z_$][\w$]*)*$/,p))fail("SyntaxError");
        return p;
    }
    function readPath(obj,p){
        if(P.isArray(p))return project(p,k=>readPath(obj,k));
        if(!p)return obj;
        for(let start=0;;){
            const end=P.indexString(p,".",start),k=P.cut(p,start,end<0?p.length:end);
            if(obj==null||!own(obj,k))return undefined;
            obj=obj[k];
            if(end<0)return obj;
            start=end+1;
        }
    }
    function inject(obj,p,k){
        for(let start=0;;){
            const end=P.indexString(p,".",start),name=P.cut(p,start,end<0?p.length:end);
            if(!obj||typeof obj!=="object")dataError();
            if(end<0||!own(obj,name))
                def(obj,name,{__proto__:null,value:end<0?k:{},configurable:true,enumerable:true,writable:true});
            if(end<0)return;
            obj=obj[name];start=end+1;
        }
    }
    function indexKeys(ix,v){
        const found=readPath(v,ix.keyPath);
        const values=ix.multiEntry&&P.isArray(found)?found:[found];
        if(values.length>128)quota();
        const keys=list();
        for(let i=0;i<values.length;i++){
            if(!own(values,i))continue;
            try{
                const k=key(values[i]);
                if(find(keys,y=>!cmp(k,y))<0)push(keys,k);
            }catch(e){if(e.name!=="DataError")throw e}
        }
        return keys;
    }
    function event(target,name,cancelable=false){return dispatch(target,new EventCtor(name,{__proto__:null,cancelable}))}
    function attributes(kind,checkReceiver,types){
        for(let i=0;i<types.length;i++){
            const type=types[i];
            def(kind.prototype,"on"+type,{__proto__:null,enumerable:true,configurable:true,
                get(){checkReceiver(this);return handler(this,type)},
                set(v){checkReceiver(this);handler(this,type,v)}
            });
        }
    }
    function versions(e,oldVersion,newVersion){
        def(e,"oldVersion",{__proto__:null,value:oldVersion,enumerable:true});
        def(e,"newVersion",{__proto__:null,value:newVersion,enumerable:true});
        return e;
    }
    function versionEvent(type,oldVersion,newVersion=null){
        const e=P.setPrototypeOf(new EventCtor(type,{__proto__:null}),IDBVersionChangeEvent.prototype);
        return versions(e,oldVersion,newVersion);
    }
    function eventVersion(input){
        const n=+input;
        if(!P.isFinite(n)||!n)return 0;
        const whole=n<0?-P.floor(-n):P.floor(n);
        const value=whole%18446744073709551616;
        return value<0?value+18446744073709551616:value||0;
    }
    class IDBVersionChangeEvent extends EventCtor{
        constructor(type,init=undefined){
            super(type,init);
            const next=init?.newVersion;
            const value=next==null?null:eventVersion(next);
            versions(this,eventVersion(init?.oldVersion),value);
        }
    }
    class IDBRequest extends Target{
        constructor(){illegal()}
        get source(){return reqOf(this).source}
        get transaction(){return reqOf(this).tx}
        get readyState(){return reqOf(this).pending?"pending":"done"}
        get result(){const s=reqOf(this);if(s.pending)fail("InvalidStateError");return s.result}
        get error(){const s=reqOf(this);if(s.pending)fail("InvalidStateError");return s.error}
    }
    class IDBOpenDBRequest extends IDBRequest{}
    attributes(IDBRequest,reqOf,["success","error"]);
    attributes(IDBOpenDBRequest,o=>get(o,IDBOpenDBRequest),["upgradeneeded","blocked"]);
    function makeRequest(kind,source,tx){
        return make(kind,{__proto__:null,source,tx,pending:true,error:null},new Target());
    }
    function finish(req,result,error=null){
        const s=reqOf(req);
        s.result=result;s.error=error;s.pending=false;
        return event(req,error?"error":"success",!!error);
    }
    // One finite scheduler per realm. A blocked connection request keeps
    // its place for that name. Transactions on the old connection and
    // requests for other names must still be able to make progress.
    const jobs=list(),connections=list();
    let running=-1;
    const live=name=>find(connections,db=>dbOf(db).name===name)>=0;
    function wake(){
        if(running!==-1)return;
        for(let i=0;i<jobs.length;i++){
            const item=jobs[i];
            if(item.name!==undefined){
                if(item.waiting&&live(item.name))continue;
                if(find(jobs,j=>j.name===item.name)!==i)continue;
            }
            running=i;queue(item.job);return;
        }
    }
    function schedule(job,name){
        if(jobs.length>=64)quota();
        push(jobs,{__proto__:null,job,name,waiting:false});wake();
    }
    function next(){
        remove(jobs,running);running=-1;wake();
    }
    function release(db){
        const s=dbOf(db);
        if(!s.closed||s.active||s.upgrade)return;
        const i=find(connections,c=>c===db);
        if(i>=0)remove(connections,i);
        wake();
    }
    function completed(t){
        if(!t.open)dbOf(t.db).active--;
        release(t.db);
        next();
    }
    function check(tx,write=false){
        const s=txOf(tx);
        if(s.done||s.aborted||s.committing)fail("TransactionInactiveError");
        if(write&&s.mode==="readonly")fail("ReadOnlyError");
        return s;
    }
    function mayFinish(tx){
        const s=txOf(tx);
        if(s.done||s.aborted||s.committing)fail("InvalidStateError");
        return s;
    }
    function request(source,action,write=false,existing=null,origin=source){
        // Recheck identity after conversions that may have deleted the source.
        const handle=liveSource(source),tx=handle.tx,s=check(tx,write);
        if(s.pending.length>=256||++s.count>16384)quota();
        const req=existing??makeRequest(IDBRequest,origin,tx);
        reqOf(req).pending=true;
        // An upgrade can rename or replace the store before the queue runs.
        // Capture those rows now. Ordinary transactions acquire a fresh
        // snapshot only after the preceding transaction commits.
        const target=s.open?bindSource(handle):null;
        push(s.pending,{__proto__:null,req,action,handle,target});
        return req;
    }
    function abort(tx,error){
        const t=txOf(tx);
        t.done=true;t.error=error;
        if(t.open){
            const db=dbOf(t.db);
            db.closed=true;db.upgrade=null;
            if(t.original)restoreSchema(t,db);
        }
        if(t.rows)P.mapClear(t.rows);
        for(let i=0;i<t.pending.length;i++)finish(t.pending[i].req,undefined,new E("Aborted","AbortError"));
        t.pending=list();
        event(tx,"abort");
        if(t.open){reqOf(t.open).tx=null;finish(t.open,undefined,error??new E("Aborted","AbortError"))}
        completed(t);
    }
    function pump(tx){
        const t=txOf(tx);
        if(t.aborted)return abort(tx,null);
        const job=shift(t.pending);
        if(job){
            try{finish(job.req,job.action(job.req,job.target??bindSource(job.handle)))}
            catch(e){
                if(finish(job.req,undefined,e)&&event(tx,"error",true)&&event(t.db,"error",true))return abort(tx,e);
            }
            queue(()=>pump(tx));return;
        }
        const db=dbOf(t.db);
        try{
            if(t.mode!=="readonly"){
                const rows=list();
                for(let i=0;i<t.schema.length;i++){
                    const name=t.schema[i].name,records=P.mapGet(t.rows,name);
                    for(let j=0;j<records.length;j++){
                        const r=records[j];push(rows,[name,r.key,r.value]);
                    }
                }
                store("commit",db.name,t.revision,db.version,t.schema,rows);
                db.schema=t.schema;
            }
        }catch(e){return abort(tx,e)}
        t.done=true;P.mapClear(t.rows);
        if(t.open){t.original=null;db.upgrade=null}
        // As with abort, the open request still exposes this transaction
        // inside its final event, but no longer accepts schema mutations.
        event(tx,"complete");
        if(t.open){reqOf(t.open).tx=null;finish(t.open,t.db)}
        completed(t);
    }
    function snapshot(t,snap){
        const schema=snap[2],rows=snap[3];
        if(!t.open&&snap[1]!==dbOf(t.db).version)fail("InvalidStateError");
        t.revision=snap[0];t.schema=P.setPrototypeOf(schema,null);t.rows=new P.Map();
        for(let i=0;i<schema.length;i++){
            P.setPrototypeOf(schema[i].indexes,null);
            P.mapSet(t.rows,schema[i].name,list());
        }
        for(let i=0;i<rows.length;i++){
            const r=rows[i];
            push(P.mapGet(t.rows,r[0]),{__proto__:null,key:r[1],value:r[2]});
        }
    }
    // Keep only the original definitions, bounded by the existing store and
    // index caps. There is no growing undo log for repeated rename/delete.
    function saveSchema(t,version){
        const stores=list();
        for(let i=0;i<t.schema.length;i++){
            const info=t.schema[i],indexes=list();
            for(let j=0;j<info.indexes.length;j++){
                const index=info.indexes[j];
                push(indexes,{__proto__:null,index,name:index.name});
            }
            push(stores,{__proto__:null,info,name:info.name,counter:info.counter,indexes});
        }
        t.original={__proto__:null,version,stores};
    }
    function restoreSchema(t,db){
        const saved=t.original;
        t.original=null;db.version=saved.version;
        t.schema.length=t.scope.length=0;
        for(let i=0;i<saved.stores.length;i++){
            const old=saved.stores[i],info=old.info;
            info.name=old.name;info.counter=old.counter;info.indexes.length=0;
            for(let j=0;j<old.indexes.length;j++){
                const item=old.indexes[j];
                item.index.name=item.name;push(info.indexes,item.index);
            }
            push(t.schema,info);push(t.scope,info.name);
        }
    }
    function transaction(db,scope,mode,open=null){
        // Handle identity follows the visible definitions, not the snapshot
        // loaded later for record operations. Neither cache nor wrappers are
        // part of the structured clone sent to the native storage host.
        return make(IDBTransaction,{__proto__:null,db,scope,mode,open,view:dbOf(db).schema,
            handles:new P.WeakMap(),pending:list(),count:0,error:null},new Target());
    }
    class IDBTransaction extends Target{
        constructor(){illegal()}
        get db(){return txOf(this).db}
        get mode(){return txOf(this).mode}
        get error(){return txOf(this).error}
        get objectStoreNames(){return names(txOf(this).scope)}
        objectStore(name){
            const s=txOf(this);name=nameOf(name);
            if(s.done||s.aborted)fail("InvalidStateError");
            if(find(s.scope,x=>x===name)<0)fail("NotFoundError");
            return handle(this,s.view[named(s.view,name)]);
        }
        abort(){
            const t=mayFinish(this);
            t.aborted=true;
            // Roll back visible metadata before returning to the caller.
            // Request errors and the abort event still run in the pump.
            if(t.original)restoreSchema(t,dbOf(t.db));
        }
        commit(){mayFinish(this).committing=true}
    }
    attributes(IDBTransaction,txOf,["complete","abort","error"]);
    function storeInfo(handle){return handle.source?storeOf(handle.source).info:handle.info}
    function liveSource(source){
        const handle=sourceOf(source),info=storeInfo(handle),t=txOf(handle.tx);
        if(find(t.view,x=>x===info)<0||
            (handle.source&&find(info.indexes,x=>x===handle.info)<0))fail("InvalidStateError");
        return handle;
    }
    function bindSource(handle){
        const t=txOf(handle.tx),name=storeInfo(handle).name;
        const meta=t.schema[named(t.schema,name)],rows=P.mapGet(t.rows,name);
        if(!meta||!rows)fail("InvalidStateError");
        return {__proto__:null,meta,rows,index:handle.source?handle.info:null};
    }
    const reverse=dir=>dir==="prev"||dir==="prevunique",unique=dir=>dir==="prevunique"||dir==="nextunique";
    function collect(target,filter,dir="next"){
        const ix=target.index,out=list(),rows=target.rows;
        for(let i=0;i<rows.length;i++){
            const row=rows[i],keys=ix?indexKeys(ix,row.value):[row.key];
            for(let j=0;j<keys.length;j++)if(contains(filter,keys[j])){
                if(out.length>=4096)quota();
                push(out,{__proto__:null,key:keys[j],primaryKey:row.key,value:row.value});
            }
        }
        const sign=reverse(dir)?-1:1;
        // Both unique directions select the first primary key in each group.
        // Only a non-unique reverse scan reverses the order within a group.
        const tie=unique(dir)?1:sign;
        P.sort(out,(a,b)=>sign*cmp(a.key,b.key)||tie*cmp(a.primaryKey,b.primaryKey));
        if(!unique(dir))return out;
        const seen=list();
        for(let i=0;i<out.length;i++)if(!i||cmp(out[i].key,out[i-1].key))push(seen,out[i]);
        return seen;
    }
    // A collected row captures the key and value references at read time.
    // Later puts replace the value on the store row. Clone each public field
    // once, on access, to avoid eagerly expanding multi-entry duplicates.
    function recordField(s,field){
        if(!own(s,field))s[field]=clone(s.row[field]);
        return s[field];
    }
    class IDBRecord{
        constructor(){illegal()}
        get key(){return recordField(get(this,IDBRecord),"key")}
        get primaryKey(){return recordField(get(this,IDBRecord),"primaryKey")}
        get value(){return recordField(get(this,IDBRecord),"value")}
    }
    function direction(value){
        const dir=value===undefined?"next":nameOf(value);
        if(!reverse(dir)&&dir!=="next"&&dir!=="nextunique")throw new Type("Direction");
        return dir;
    }
    function countLimit(value){
        if(value===undefined)return 0;
        const x=+value,n=x<0?-P.floor(-x):P.floor(x);
        if(!P.isFinite(n)||n<0||n>4294967295)throw new Type("Invalid count");
        return n;
    }
    // The legacy positional query accepts ranges, arrays, dates and binary
    // keys. Identify them through captured intrinsics before reading options.
    function dictionary(v){
        if(!v||(typeof v!=="object"&&typeof v!=="function"))return false;
        if(wget(ranges,v)||P.isArray(v)||timestamp(v)!==undefined)return false;
        try{P.byteLength(v);return false}catch{}
        try{P.typedBuffer(v);return false}catch{}
        try{P.dataViewBuffer(v);return false}catch{}
        return true;
    }
    function all(source,q,count,field){
        sourceOf(source);
        let limit=countLimit(count),dir="next";
        const records=field==="record";
        if(records&&q!=null&&typeof q!=="object"&&typeof q!=="function")illegal();
        if(records?q!=null:dictionary(q)){
            limit=countLimit(q.count);
            dir=direction(q.direction);
            q=q.query;
        }
        return read(source,q,field,limit,false,dir);
    }
    function read(source,q,field,count,single,dir="next"){
        liveSource(source);
        const filter=range(q,!single);
        return request(source,(_,target)=>{
            const rows=collect(target,filter,dir);
            if(field==="count")return rows.length;
            if(single)return rows.length?clone(rows[0][field]):undefined;
            const size=count&&count<rows.length?count:rows.length;
            if(field==="record")return project(rows,row=>make(IDBRecord,{__proto__:null,row}),size);
            return project(rows,x=>clone(x[field]),size);
        });
    }
    class IDBSource{
        constructor(){illegal()}
        get(q){return read(this,q,"value",1,true)}
        getKey(q){return read(this,q,"primaryKey",1,true)}
        getAll(q,count){return all(this,q,count,"value")}
        getAllKeys(q,count){return all(this,q,count,"primaryKey")}
        getAllRecords(options=undefined){return all(this,options,undefined,"record")}
        count(q){return read(this,q,"count")}
        openCursor(q,dir="next"){return cursor(this,q,dir,false)}
        openKeyCursor(q,dir="next"){return cursor(this,q,dir,true)}
    }
    function handle(tx,info,source=null){
        const handles=txOf(tx).handles;
        let object=wget(handles,info);
        if(!object){
            object=make(source?IDBIndex:IDBObjectStore,{__proto__:null,tx,info,source});
            wset(handles,info,object);
        }
        return object;
    }
    function rename(object,kind,value){
        const s=get(object,kind),name=nameOf(value),t=upgrade(s.tx,object);
        const info=s.info,old=info.name;
        if(name===old)return;
        const defs=s.source?storeInfo(s).indexes:t.schema;
        if(named(defs,name)>=0)fail("ConstraintError");
        if(!s.source){
            const rows=P.mapGet(t.rows,old);
            P.mapDelete(t.rows,old);P.mapSet(t.rows,name,rows);
            t.scope[find(t.scope,x=>x===old)]=name;
        }
        info.name=name;
    }
    class IDBIndex extends IDBSource{
        get objectStore(){return get(this,IDBIndex).source}
        get name(){return get(this,IDBIndex).info.name}
        set name(v){rename(this,IDBIndex,v)}
        get keyPath(){return clone(get(this,IDBIndex).info.keyPath)}
        get unique(){return get(this,IDBIndex).info.unique}
        get multiEntry(){return get(this,IDBIndex).info.multiEntry}
    }
    function validateUnique(index,rows,value,old){
        if(!index.unique)return;
        const keys=indexKeys(index,value);
        for(let i=0;i<rows.length;i++){
            const r=rows[i];
            if(r===old)continue;
            const candidates=indexKeys(index,r.value);
            for(let j=0;j<candidates.length;j++)
                if(find(keys,k=>!cmp(candidates[j],k))>=0)fail("ConstraintError");
        }
    }
    function write(source,data,k,add,update,cursor=null){
        const info=storeOf(source).info,p=info.keyPath;
        check(liveSource(source).tx,true);
        if(p!==null&&k!==undefined)dataError();
        const value=clone(data);
        if(p!==null)k=readPath(value,p);
        if(k===undefined){
            if(!info.autoIncrement||p!==null&&(!value||typeof value!=="object"))dataError();
        }else k=key(k);
        if(update!==undefined&&(k===undefined||cmp(update,k)))dataError();
        return request(cursor?cursorOf(cursor).source:source,(_,target)=>{
            const d=target.meta,rows=target.rows;
            if(k===undefined){
                k=d.counter;if(k>9007199254740991)fail("ConstraintError");
                if(p!==null)inject(value,p,k);
            }
            const i=find(rows,r=>!cmp(r.key,k)),old=i<0?null:rows[i];
            if(old&&add)fail("ConstraintError");
            for(let j=0;j<d.indexes.length;j++)validateUnique(d.indexes[j],rows,value,old);
            if(old)old.value=value;
            else{
                if(rows.length>=4096)quota();
                push(rows,{__proto__:null,key:k,value});
            }
            if(d.autoIncrement&&typeof k==="number"&&k>=d.counter)d.counter=P.floor(k)+1;
            return clone(k);
        },true,null,cursor??source);
    }
    function upgrade(tx,source=null){
        if(txOf(tx).mode!=="versionchange")fail("InvalidStateError");
        if(source)liveSource(source);
        return check(tx);
    }
    function erase(source,r,cursor=null){
        storeOf(source);
        return request(cursor?cursorOf(cursor).source:source,(_,target)=>{
            const rows=target.rows;
            let n=0;
            for(let i=0;i<rows.length;i++)if(!contains(r,rows[i].key))rows[n++]=rows[i];
            rows.length=n;
        },true,null,cursor??source);
    }
    class IDBObjectStore extends IDBSource{
        get name(){return storeOf(this).info.name}
        set name(v){rename(this,IDBObjectStore,v)}
        get transaction(){return storeOf(this).tx}
        get keyPath(){return clone(storeOf(this).info.keyPath)}
        get indexNames(){
            const s=storeOf(this),t=txOf(s.tx);
            // Deleted stores expose no indexes, even if a replacement
            // under the same name already exists.
            if(find(t.view,x=>x===s.info)<0)return names(list());
            return names(s.info.indexes);
        }
        get autoIncrement(){return storeOf(this).info.autoIncrement}
        add(v,k){return write(this,v,k,true)}
        put(v,k){return write(this,v,k,false)}
        clear(){return erase(this,null)}
        delete(q){liveSource(this);return erase(this,range(q,false))}
        index(n){
            const s=storeOf(this),t=txOf(s.tx);n=nameOf(n);
            if(t.done||t.aborted)fail("InvalidStateError");
            const indexes=liveSource(this).info.indexes,i=named(indexes,n);
            if(i<0)fail("NotFoundError");
            return handle(s.tx,indexes[i],this);
        }
        createIndex(name,k,options={}){
            const tx=storeOf(this).tx;
            upgrade(tx,this);name=nameOf(name);
            const keyPath=path(k),ix={__proto__:null,name,keyPath,unique:!!options.unique,multiEntry:!!options.multiEntry};
            if(keyPath===null||P.isArray(keyPath)&&ix.multiEntry)fail("InvalidAccessError");
            upgrade(tx,this);
            const indexes=storeOf(this).info.indexes;
            if(indexes.length>=16)quota();
            if(named(indexes,name)>=0)fail("ConstraintError");
            const seen=list(),rows=bindSource(storeOf(this)).rows;
            for(let i=0;i<rows.length;i++){validateUnique(ix,seen,rows[i].value);push(seen,rows[i])}
            push(indexes,ix);return handle(tx,ix,this);
        }
        deleteIndex(name){
            const tx=storeOf(this).tx;
            name=nameOf(name);upgrade(tx,this);
            const a=storeOf(this).info.indexes;
            const i=named(a,name);if(i<0)fail("NotFoundError");remove(a,i);
        }
    }
    function cursor(source,q,dir,only){
        liveSource(source);
        dir=direction(dir);
        const filter=range(q,true);
        return request(source,(req,target)=>{
            const c=make(only?IDBCursor:IDBCursorWithValue,{__proto__:null,source,tx:sourceOf(source).tx,req,dir,filter,only});
            return advance(c,target,1);
        });
    }
    function comparePosition(item,target,primary){
        const d=cmp(item.key,target);
        return d||(primary===undefined?0:cmp(item.primaryKey,primary));
    }
    function advance(c,binding,n,target,primary){
        const s=cursorOf(c),rev=reverse(s.dir)?-1:1;
        s.moving=false;
        const rows=collect(binding,s.filter,s.dir);
        for(let i=0;i<rows.length;i++){
            const item=rows[i];
            if(s.row){
                const d=cmp(item.key,s.row.key);
                if((d||(unique(s.dir)?0:cmp(item.primaryKey,s.row.primaryKey)))*rev<=0)continue;
            }
            if(target!==undefined&&comparePosition(item,target,primary)*rev<0)continue;
            if(--n===0){
                // Mutations of public keys must not change the seek position.
                // Keep the last exposed fields even after the cursor runs out.
                s.row=item;
                s.fields={__proto__:null,row:item};
                return c;
            }
        }
        s.row=null;return null;
    }
    function ready(c){
        const s=cursorOf(c);check(s.tx);liveSource(s.source);
        if(!s.row||s.moving)fail("InvalidStateError");
        return s;
    }
    function move(c,n,target,pair=false,primary=undefined){
        const s=ready(c);
        if(pair&&(unique(s.dir)||!sourceOf(s.source).source))fail("InvalidAccessError");
        if(pair||target!==undefined){
            target=key(target);
            if(pair)primary=key(primary);
            // Indexed array getters can move this cursor or delete the index.
            ready(c);
            if(comparePosition(s.row,target,primary)*(reverse(s.dir)?-1:1)>=0)dataError();
        }
        request(s.source,(_,binding)=>advance(c,binding,n,target,primary),false,s.req);
        s.moving=true;
    }
    class IDBCursor{
        constructor(){illegal()}
        get source(){return cursorOf(this).source}
        get request(){return cursorOf(this).req}
        get direction(){return cursorOf(this).dir}
        get key(){return recordField(cursorOf(this).fields,"key")}
        get primaryKey(){return recordField(cursorOf(this).fields,"primaryKey")}
        continue(k){move(this,1,k)}
        continuePrimaryKey(k,primary){
            if(arguments.length<2)illegal();
            move(this,1,k,true,primary);
        }
        advance(n){
            const count=countLimit(n);
            if(!count)throw new Type("Invalid count");
            move(this,count);
        }
        update(v){
            const s=ready(this);if(s.only)fail("InvalidStateError");
            const src=sourceOf(s.source).source??s.source;
            return write(src,v,storeOf(src).info.keyPath===null?s.row.primaryKey:undefined,false,s.row.primaryKey,this);
        }
        delete(){
            const s=ready(this);if(s.only)fail("InvalidStateError");
            const k=s.row.primaryKey;
            return erase(sourceOf(s.source).source??s.source,bounds(k,k,false,false),this);
        }
    }
    class IDBCursorWithValue extends IDBCursor{get value(){return recordField(get(this,IDBCursorWithValue).fields,"value")}}
    class IDBDatabase extends Target{
        constructor(){illegal()}
        get name(){return dbOf(this).name}
        get version(){return dbOf(this).version}
        get objectStoreNames(){return names(dbOf(this).schema)}
        close(){dbOf(this).closed=true;release(this)}
        createObjectStore(name,options={}){
            const tx=dbOf(this).upgrade;
            if(!tx)fail("InvalidStateError");
            name=nameOf(name);
            const auto=!!options?.autoIncrement,k=options?.keyPath;
            // An inactive upgrade takes precedence over key path syntax.
            // Converting the path can run page code, so check again after it.
            upgrade(tx);
            const p=path(k),t=upgrade(tx);
            if(named(t.schema,name)>=0)fail("ConstraintError");
            if(auto&&(p===""||P.isArray(p)))fail("InvalidAccessError");
            if(t.schema.length>=16)quota();
            const info={__proto__:null,name,keyPath:p,autoIncrement:auto,counter:1,indexes:list()};
            push(t.schema,info);P.mapSet(t.rows,name,list());push(t.scope,name);
            return handle(tx,info);
        }
        deleteObjectStore(name){
            const tx=dbOf(this).upgrade;
            if(!tx)fail("InvalidStateError");
            name=nameOf(name);const t=upgrade(tx);
            const i=named(t.schema,name);
            if(i<0)fail("NotFoundError");
            remove(t.schema,i);remove(t.scope,find(t.scope,x=>x===name));P.mapDelete(t.rows,name);
        }
        transaction(scope,mode="readonly"){
            const db=dbOf(this);
            if(db.closed||db.upgrade)fail("InvalidStateError");
            if(mode!=="readonly"&&mode!=="readwrite")throw new Type("Mode");
            const stores=list();
            function include(item){
                const name=nameOf(item);
                if(named(db.schema,name)<0)fail("NotFoundError");
                if(find(stores,x=>x===name)<0)push(stores,name);
            }
            // A caller-supplied sequence is the only iterable read here.
            if(typeof scope==="string")include(scope);
            else for(const item of scope)include(item);
            if(!stores.length)fail("InvalidAccessError");
            if(db.closed||db.upgrade)fail("InvalidStateError");
            const tx=transaction(this,stores,mode);
            schedule(()=>{
                try{
                    const snap=store("read",db.name);
                    if(!snap)fail("InvalidStateError");
                    snapshot(txOf(tx),snap);
                    pump(tx);
                }catch(e){abort(tx,e)}
            });
            db.active++;
            return tx;
        }
    }
    attributes(IDBDatabase,dbOf,["abort","close","error","versionchange"]);
    function open(name,version,remove){
        name=nameOf(name);
        store("list");
        if(version!==undefined){
            version=P.floor(+version);
            if(!P.isSafeInteger(version)||version<1)throw new Type("Version");
        }
        const req=makeRequest(IDBOpenDBRequest,null,null),r=reqOf(req);
        let notified=false;
        function attempt(){
            try{
                // Read a fresh revision on resumption. Never keep a snapshot
                // while old transactions are still allowed to commit.
                const snap=store("read",name)??[0,0,[],[]];
                const oldVersion=snap[1],v=remove?null:version??(oldVersion||1);
                if(!remove&&v<oldVersion)fail("VersionError");
                if((remove||v!==oldVersion)&&live(name)){
                    if(!notified){
                        notified=true;
                        const targets=list();
                        for(let i=0;i<connections.length;i++){
                            const db=connections[i];
                            if(dbOf(db).name===name)push(targets,db);
                        }
                        for(let i=0;i<targets.length;i++){
                            if(!dbOf(targets[i]).closed)
                                dispatch(targets[i],versionEvent("versionchange",oldVersion,v));
                        }
                        queue(attempt);return;
                    }
                    jobs[running].waiting=true;
                    dispatch(req,versionEvent("blocked",oldVersion,v));
                    running=-1;wake();return;
                }
                if(remove){
                    const deleted=store("delete",name);
                    r.pending=false;r.result=undefined;
                    dispatch(req,versionEvent("success",deleted));next();return;
                }
                if(connections.length>=64)quota();
                const db=make(IDBDatabase,{__proto__:null,name,version:v,schema:snap[2],active:0,closed:false},new Target());
                if(v===oldVersion){push(connections,db);finish(req,db);next();return}
                const scope=list();
                for(let i=0;i<snap[2].length;i++)push(scope,snap[2][i].name);
                const tx=transaction(db,scope,"versionchange",req);
                snapshot(txOf(tx),snap);
                saveSchema(txOf(tx),oldVersion);
                dbOf(db).upgrade=tx;
                push(connections,db);
                r.pending=false;r.result=db;r.tx=tx;
                dispatch(req,versionEvent("upgradeneeded",oldVersion,v));
                queue(()=>pump(tx));return;
            }catch(e){finish(req,undefined,e);next()}
        }
        schedule(attempt,name);
        return req;
    }
    class IDBFactory{
        constructor(){illegal()}
        open(name,version){get(this,IDBFactory);return open(name,version,false)}
        deleteDatabase(name){get(this,IDBFactory);return open(name,undefined,true)}
        async databases(){
            get(this,IDBFactory);
            return project(store("list"),entry=>({name:entry[0],version:entry[1]}));
        }
        cmp(a,b){get(this,IDBFactory);if(arguments.length<2)illegal();return cmp(key(a),key(b))}
    }
    const classes=[IDBKeyRange,IDBFactory,IDBVersionChangeEvent,IDBDatabase,IDBTransaction,IDBObjectStore,IDBIndex,IDBRequest,
        IDBOpenDBRequest,IDBCursor,IDBCursorWithValue,IDBRecord];
    const keys=["IDBKeyRange","IDBFactory","IDBVersionChangeEvent","IDBDatabase","IDBTransaction","IDBObjectStore","IDBIndex","IDBRequest",
        "IDBOpenDBRequest","IDBCursor","IDBCursorWithValue","IDBRecord"];
    for(let i=0;i<classes.length;i++)share(P.global,keys[i],{__proto__:null,value:classes[i],writable:true,configurable:true});
    share(P.global,"indexedDB",{__proto__:null,value:make(IDBFactory,{__proto__:null}),configurable:true});
})
