// Run on a fresh page. Log only stable values in request order.
(async () => {
    const handle = r => new Promise((ok,fail) => {
        r.onsuccess = () => ok(r.result);
        r.onerror = () => fail(r.error);
    });
    const q=indexedDB.open("batch-reads");
    q.onupgradeneeded=()=>{
        const s=q.result.createObjectStore("items");
        s.createIndex("type","type");
        for (const [k,v] of [[4,1],[1,1],[2,1],[3,2],[5,2]]) s.put({type:v},k);
    };
    const db=await handle(q);
    const store=()=>db.transaction("items").objectStore("items");
    const index=()=>store().index("type");
    const opts={direction:"prev",count:2,query:IDBKeyRange.bound(1,2)};
    const batch=await handle(index().getAllRecords(opts));
    const a=batch[0];
    console.log("bulk",a instanceof IDBRecord,a.value===a.value,
        batch.map(x=>[x.key,x.primaryKey,x.value.type].join(":")).join());
    a.value.type=99;
    console.log("snapshot",(await handle(store().get(5))).type,
        (await handle(store().getAllRecords({count:1})))[0].key);
    console.log("unique",(await handle(index().getAllKeys({direction:"prevunique"}))).join(),
        (await handle(index().getAll({direction:"nextunique"}))).map(r=>r.type).join());
    console.log("counts",(await handle(index().getAllKeys(1,0))).join(),
        (await handle(index().getAllKeys({query:1,direction:"prev",count:2}))).join(),
        (await handle(index().getAllKeys(2,"1"))).join());
    function scan(dir,positions,keys){
        return new Promise((ok,fail)=>{
            const src=index(),r=keys?src.openKeyCursor(null,dir):src.openCursor(null,dir);
            const out=[];
            r.onsuccess=()=>{
                const c=r.result;
                if(!c){ok(out.join());return}
                out.push(c.key+":"+c.primaryKey);
                const pair=positions.shift();
                if(pair)c.continuePrimaryKey(...pair);
                else c.continue();
            };
            r.onerror=()=>fail(r.error);
        });
    }
    console.log("next",await scan("next",[[1,3],[2,4]],true));
    console.log("prev",await scan("prev",[[2,4],[1,3]],false));
    console.log("dedup",await scan("prevunique",[],false));
    db.close();
})()
