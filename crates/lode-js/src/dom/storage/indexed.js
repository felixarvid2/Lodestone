// Every transaction edits a private snapshot. Only the native, revision-checked
// commit writes to the origin and a failed upgrade leaves the old schema intact.
// Installed lazily (lazy.rs): until the function returns, read built-ins only
// from the primordials record `P`, define on shared objects only through
// `share`, use descriptors without prototype and index own elements instead
// of iterating.
(function(P,share,store,handler){
    "use strict";
    const def=P.defineProperty, str=P.String, clone=P.structuredClone, queue=P.queueMicrotask??(async f=>{await 0;f()}),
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
    function nameOf(v){const s=str(v);if(s.length>256)quota();return s}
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
    const jobs=list();
    function schedule(job){if(jobs.length>=64)quota();push(jobs,job);if(jobs.length===1)queue(job)}
    function next(){shift(jobs);if(jobs.length)queue(jobs[0])}
    function check(tx,write=false){
        const s=txOf(tx);
        if(s.done||s.aborted||s.committing)fail("TransactionInactiveError");
        if(write&&s.mode==="readonly")fail("ReadOnlyError");
        return s;
    }
    function request(source,action,write=false,existing=null){
        const tx=sourceOf(source).tx,s=check(tx,write);
        if(s.pending.length>=256||++s.count>2048)quota();
        const req=existing??makeRequest(IDBRequest,source,tx);
        reqOf(req).pending=true;
        push(s.pending,{__proto__:null,req,action});
        return req;
    }
    function abort(tx,error){
        const t=txOf(tx);
        t.done=true;t.error=error;
        if(t.rows)P.mapClear(t.rows);
        for(let i=0;i<t.pending.length;i++)finish(t.pending[i].req,undefined,new E("Aborted","AbortError"));
        t.pending=list();
        event(tx,"abort");
        if(t.open){reqOf(t.open).tx=null;dbOf(t.db).closed=true;finish(t.open,undefined,error??new E("Aborted","AbortError"))}
        next();
    }
    function pump(tx){
        const t=txOf(tx);
        if(t.aborted)return abort(tx,null);
        const job=shift(t.pending);
        if(job){
            try{finish(job.req,job.action(job.req))}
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
        if(t.open){db.upgrade=null;reqOf(t.open).tx=null}
        event(tx,"complete");
        if(t.open)finish(t.open,t.db);
        next();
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
    function transaction(db,scope,mode,open=null){
        return make(IDBTransaction,{__proto__:null,db,scope,mode,open,schema:dbOf(db).schema,
            pending:list(),count:0,error:null},new Target());
    }
    class IDBTransaction extends Target{
        constructor(){illegal()}
        get db(){return txOf(this).db}
        get mode(){return txOf(this).mode}
        get error(){return txOf(this).error}
        get objectStoreNames(){return names(txOf(this).scope)}
        objectStore(name){
            const s=check(this);name=nameOf(name);
            if(find(s.scope,x=>x===name)<0)fail("NotFoundError");
            return objectStore(this,name);
        }
        abort(){check(this).aborted=true}
        commit(){check(this).committing=true}
    }
    attributes(IDBTransaction,txOf,["complete","abort","error"]);
    function schema(source){
        const s=sourceOf(source),a=txOf(s.tx).schema,i=named(a,s.name);
        if(i<0)fail("InvalidStateError");
        return a[i];
    }
    function rowsOf(source){
        const s=sourceOf(source);
        return P.mapGet(txOf(s.tx).rows,s.name)??fail("InvalidStateError");
    }
    function indexOf(source){
        const ix=sourceOf(source).index;
        if(ix===undefined)return null;
        const a=schema(source).indexes,i=named(a,ix);
        if(i<0)fail("InvalidStateError");
        return a[i];
    }
    const reverse=dir=>dir==="prev"||dir==="prevunique",unique=dir=>dir==="prevunique"||dir==="nextunique";
    function collect(source,filter,dir="next"){
        const ix=indexOf(source),out=list(),rows=rowsOf(source);
        for(let i=0;i<rows.length;i++){
            const row=rows[i],keys=ix?indexKeys(ix,row.value):[row.key];
            for(let j=0;j<keys.length;j++)if(contains(filter,keys[j])){
                if(out.length>=4096)quota();
                push(out,{__proto__:null,key:keys[j],primaryKey:row.key,value:row.value});
            }
        }
        const sign=reverse(dir)?-1:1;
        P.sort(out,(a,b)=>sign*(cmp(a.key,b.key)||cmp(a.primaryKey,b.primaryKey)));
        if(!unique(dir))return out;
        const seen=list();
        for(let i=0;i<out.length;i++)if(!i||cmp(out[i].key,out[i-1].key))push(seen,out[i]);
        return seen;
    }
    function read(source,q,field,count,single){
        const filter=range(q,!single);
        if(count!==undefined&&(!P.isInteger(count)||count<=0))throw new Type("Invalid count");
        return request(source,()=>{
            const rows=collect(source,filter);
            if(field==="count")return rows.length;
            if(single)return rows.length?clone(rows[0][field]):undefined;
            return project(rows,x=>clone(x[field]),count<rows.length?count:rows.length);
        });
    }
    class IDBSource{
        constructor(){illegal()}
        get(q){return read(this,q,"value",1,true)}
        getKey(q){return read(this,q,"primaryKey",1,true)}
        getAll(q,count){return read(this,q,"value",count,false)}
        getAllKeys(q,count){return read(this,q,"primaryKey",count,false)}
        count(q){return read(this,q,"count")}
        openCursor(q,dir="next"){return cursor(this,q,dir,false)}
        openKeyCursor(q,dir="next"){return cursor(this,q,dir,true)}
    }
    function makeIndex(source,index){
        const s=storeOf(source);
        return make(IDBIndex,{__proto__:null,source,index,name:s.name,tx:s.tx});
    }
    class IDBIndex extends IDBSource{
        get objectStore(){return get(this,IDBIndex).source}
        get name(){return get(this,IDBIndex).index}
        get keyPath(){get(this,IDBIndex);return clone(indexOf(this).keyPath)}
        get unique(){get(this,IDBIndex);return indexOf(this).unique}
        get multiEntry(){get(this,IDBIndex);return indexOf(this).multiEntry}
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
    function write(source,data,k,add,update){
        check(storeOf(source).tx,true);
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
                k=d.counter;if(k>9007199254740991)fail("ConstraintError");
                if(p!==null)inject(value,p,k);
            }
            const i=find(rows,r=>!cmp(r.key,k)),old=i<0?null:rows[i];
            if(old&&add)fail("ConstraintError");
            for(let j=0;j<d.indexes.length;j++)validateUnique(d.indexes[j],rows,value,old);
            if(old)old.value=value;
            else{
                if(rows.length>=512)quota();
                push(rows,{__proto__:null,key:k,value});
            }
            if(d.autoIncrement&&typeof k==="number"&&k>=d.counter)d.counter=P.floor(k)+1;
            return clone(k);
        },true);
    }
    function upgrade(tx){
        const s=check(tx);
        if(s.mode!=="versionchange")fail("InvalidStateError");
        return s;
    }
    function objectStore(tx,name){
        return make(IDBObjectStore,{__proto__:null,tx,name});
    }
    function erase(source,r){
        storeOf(source);
        return request(source,()=>{
            const rows=rowsOf(source);
            let n=0;
            for(let i=0;i<rows.length;i++)if(!contains(r,rows[i].key))rows[n++]=rows[i];
            rows.length=n;
        },true);
    }
    class IDBObjectStore extends IDBSource{
        get name(){return storeOf(this).name}
        get transaction(){return storeOf(this).tx}
        get keyPath(){storeOf(this);return clone(schema(this).keyPath)}
        get indexNames(){storeOf(this);return names(schema(this).indexes)}
        get autoIncrement(){storeOf(this);return schema(this).autoIncrement}
        add(v,k){return write(this,v,k,true)}
        put(v,k){return write(this,v,k,false)}
        clear(){return erase(this,null)}
        delete(q){return erase(this,range(q,false))}
        index(n){
            check(storeOf(this).tx);n=nameOf(n);
            if(named(schema(this).indexes,n)<0)fail("NotFoundError");
            return makeIndex(this,n);
        }
        createIndex(name,k,options={}){
            const tx=storeOf(this).tx;
            upgrade(tx);name=nameOf(name);
            const keyPath=path(k),ix={__proto__:null,name,keyPath,unique:!!options.unique,multiEntry:!!options.multiEntry};
            if(keyPath===null||P.isArray(keyPath)&&ix.multiEntry)fail("InvalidAccessError");
            upgrade(tx);
            const indexes=schema(this).indexes;
            if(indexes.length>=16)quota();
            if(named(indexes,name)>=0)fail("ConstraintError");
            const seen=list(),rows=rowsOf(this);
            for(let i=0;i<rows.length;i++){validateUnique(ix,seen,rows[i].value);push(seen,rows[i])}
            push(indexes,ix);return makeIndex(this,name);
        }
        deleteIndex(name){
            name=str(name);upgrade(storeOf(this).tx);
            const a=schema(this).indexes;
            const i=named(a,name);if(i<0)fail("NotFoundError");remove(a,i);
        }
    }
    function cursor(source,q,dir,only){
        if(!reverse(dir)&&dir!=="next"&&dir!=="nextunique")throw new Type("Direction");
        const filter=range(q,true);
        return request(source,req=>{
            const c=make(only?IDBCursor:IDBCursorWithValue,{__proto__:null,source,tx:sourceOf(source).tx,req,dir,filter,only});
            return advance(c,1);
        });
    }
    function advance(c,n,target){
        const s=cursorOf(c),rev=reverse(s.dir)?-1:1;
        s.moving=false;
        const rows=collect(s.source,s.filter,s.dir);
        for(let i=0;i<rows.length;i++){
            const item=rows[i];
            if(s.row){
                const d=cmp(item.key,s.row.key);
                if((d||(unique(s.dir)?0:cmp(item.primaryKey,s.row.primaryKey)))*rev<=0)continue;
            }
            if(target!==undefined&&cmp(item.key,target)*rev<0)continue;
            if(--n===0){s.row=item;return c}
        }
        s.row=null;return null;
    }
    function ready(c){
        const s=cursorOf(c);check(s.tx);
        if(!s.row||s.moving)fail("InvalidStateError");
        return s;
    }
    function move(c,n,target){
        const s=ready(c);
        if(target!==undefined){
            target=key(target);
            if(cmp(target,s.row.key)*(reverse(s.dir)?-1:1)<=0)dataError();
        }
        s.moving=true;
        request(s.source,()=>advance(c,n,target),false,s.req);
    }
    class IDBCursor{
        constructor(){illegal()}
        get source(){return cursorOf(this).source}
        get request(){return cursorOf(this).req}
        get direction(){return cursorOf(this).dir}
        get key(){return clone(cursorOf(this).row?.key)}
        get primaryKey(){return clone(cursorOf(this).row?.primaryKey)}
        continue(k){move(this,1,k)}
        advance(n){if(!P.isInteger(n)||n<=0)throw new Type("Invalid count");move(this,n)}
        update(v){
            const s=ready(this);if(s.only)fail("InvalidStateError");
            const src=sourceOf(s.source).source??s.source;
            return write(src,v,schema(src).keyPath===null?s.row.primaryKey:undefined,false,s.row.primaryKey);
        }
        delete(){
            const s=ready(this);if(s.only)fail("InvalidStateError");
            const k=s.row.primaryKey;
            return erase(sourceOf(s.source).source??s.source,bounds(k,k,false,false));
        }
    }
    class IDBCursorWithValue extends IDBCursor{get value(){return clone(get(this,IDBCursorWithValue).row?.value)}}
    class IDBDatabase extends Target{
        constructor(){illegal()}
        get name(){return dbOf(this).name}
        get version(){return dbOf(this).version}
        get objectStoreNames(){return names(dbOf(this).schema)}
        close(){dbOf(this).closed=true}
        createObjectStore(name,options={}){
            const tx=dbOf(this).upgrade;
            if(!tx)fail("InvalidStateError");
            name=nameOf(name);
            const p=path(options.keyPath),auto=!!options.autoIncrement;
            if(auto&&(p===""||P.isArray(p)))fail("InvalidAccessError");
            const t=upgrade(tx);
            if(named(t.schema,name)>=0)fail("ConstraintError");
            if(t.schema.length>=16)quota();
            push(t.schema,{__proto__:null,name,keyPath:p,autoIncrement:auto,counter:1,indexes:list()});
            P.mapSet(t.rows,name,list());push(t.scope,name);
            return objectStore(tx,name);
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
            const tx=transaction(this,stores,mode);
            schedule(()=>{
                try{
                    const snap=store("read",db.name);
                    if(!snap)fail("InvalidStateError");
                    snapshot(txOf(tx),snap);
                    pump(tx);
                }catch(e){abort(tx,e)}
            });
            return tx;
        }
    }
    attributes(IDBDatabase,dbOf,["abort","close","error","versionchange"]);
    function open(name,version,remove){
        name=nameOf(name);
        store("list");
        if(version!==undefined&&(!P.isSafeInteger(version)||version<1))throw new Type("Version");
        const req=makeRequest(IDBOpenDBRequest,null,null),r=reqOf(req);
        schedule(()=>{
            try{
                if(remove){
                    const oldVersion=store("delete",name);
                    r.pending=false;r.result=undefined;
                    dispatch(req,versionEvent("success",oldVersion));next();return;
                }
                const snap=store("read",name)??[0,0,[],[]];
                const oldVersion=snap[1],v=version??(oldVersion||1);
                if(v<oldVersion)fail("VersionError");
                const db=make(IDBDatabase,{__proto__:null,name,version:v,schema:snap[2]},new Target());
                if(v===oldVersion){finish(req,db);next();return}
                const scope=list();
                for(let i=0;i<snap[2].length;i++)push(scope,snap[2][i].name);
                const tx=transaction(db,scope,"versionchange",req);
                snapshot(txOf(tx),snap);
                dbOf(db).upgrade=tx;
                r.pending=false;r.result=db;r.tx=tx;
                dispatch(req,versionEvent("upgradeneeded",oldVersion,v));
                queue(()=>pump(tx));return;
            }catch(e){finish(req,undefined,e);next()}
        });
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
        IDBOpenDBRequest,IDBCursor,IDBCursorWithValue];
    const keys=["IDBKeyRange","IDBFactory","IDBVersionChangeEvent","IDBDatabase","IDBTransaction","IDBObjectStore","IDBIndex","IDBRequest",
        "IDBOpenDBRequest","IDBCursor","IDBCursorWithValue"];
    for(let i=0;i<classes.length;i++)share(P.global,keys[i],{__proto__:null,value:classes[i],writable:true,configurable:true});
    share(P.global,"indexedDB",{__proto__:null,value:make(IDBFactory,{__proto__:null}),configurable:true});
})
