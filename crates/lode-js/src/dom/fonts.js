// CSS Font Loading. A face has stable identity even while detached from
// the document set. Only the host signals completion, after the layout pass.
(function(P,expose,C,create,action,snapshot) {
    "use strict";
    const setHas=C.setHas,setAdd=C.setAdd,setDelete=C.setDelete,setSize=C.setSize;
    const setValues=C.setValues,setEntries=C.setEntries,setNext=C.setNext,bare=P.setPrototypeOf;
    const key={__proto__:null},slots=new P.WeakMap(),faces=bare([],null),members=new C.Set();
    const get=P.weakMapGet,put=P.weakMapSet,exec=P.regexpExec;
    const dispatch=P.dispatchEvent,listen=P.addEventListener,remove=P.removeEventListener;
    const E=P.DOMException,def=P.defineProperty,parse=P.parse,str=P.String;
    const append=(a,f)=>def(a,a.length,{__proto__:null,value:f,writable:true,configurable:true,enumerable:true});
    function memberList(){
        const a=bare([],null),it=setValues(members);
        for(let r=setNext(it);!r.done;r=setNext(it))a[a.length]=r.value;
        return a;
    }
    // Await a fresh promise before publishing it. Pin its constructor only
    // while installing the rejection observer. No page then or species lookup.
    async function observe(promise){
        try{await promise}catch{}
    }
    function deferred(internal=false){
        const d={__proto__:null};
        d.promise=new C.Promise((a,b)=>{d.resolve=a;d.reject=b});
        def(d.promise,"constructor",{__proto__:null,value:C.Promise,configurable:true});
        if(!internal){
            observe(d.promise);
            delete d.promise.constructor;
        }
        return d;
    }
    const code=n=>P.toUpper(C.hex(n,16));
    function slot(f){
        const s=get(slots,f);
        if(!s)throw new P.TypeError("Expected a FontFace");
        return s;
    }
    function init(face,id,css,family,weight,style,stretch,unicodeRange,display,binary){
        put(slots,face,{__proto__:null,id,css,family,weight,style,stretch,unicodeRange,display,binary,
            status:binary?"loading":"unloaded",loaded:deferred(),waiting:null,error:null,ranges:[]});
        faces[id]=face;
    }
    function unquote(s){
        const m=exec(/^(['"])(.*)\1$/,s);
        return m?m[2]:s;
    }
    function request(face,s){
        if(s.status!=="unloaded")return;
        action(s.id);
        s.status="loading";
        if(setHas(members,face))start();
    }
    class FontFace {
        constructor(family,source,desc={__proto__:null}) {
            if(family===key)return;
            family=P.trim(str(family));
            const weight=str(desc.weight??"normal"),style=str(desc.style??"normal"),stretch=str(desc.stretch??"normal");
            const range=str(desc.unicodeRange??"U+0-10FFFF"),display=str(desc.display??"auto");
            let offset=0,length=0,binary=true;
            if(C.isView(source)){
                let buffer;
                try{buffer=P.typedBuffer(source)}catch{}
                if(buffer){
                    offset=P.typedOffset(source);length=P.typedLength(source);
                }else{
                    buffer=P.dataViewBuffer(source);
                    offset=P.dataViewOffset(source);length=P.dataViewLength(source);
                }
                source=buffer;
            }else{
                try{length=P.byteLength(source)}catch{binary=false;source=str(source)}
            }
            const id=create(family,source,weight,style,stretch,range,display,offset,length);
            init(this,id,false,unquote(family),weight,style,stretch,range,display,binary);
        }
        get status(){return slot(this).status}
        get loaded(){return slot(this).loaded.promise}
        load(){
            const s=slot(this);
            request(this,s);
            return s.loaded.promise;
        }
    }
    const descriptors=["family","weight","style","stretch","unicodeRange","display"];
    for(let i=0;i<descriptors.length;i++){
        const name=descriptors[i];
        def(FontFace.prototype,name,{__proto__:null,get(){return slot(this)[name]},configurable:true});
    }
    class FontFaceSetLoadEvent extends P.Event {
        constructor(type,init={__proto__:null}){
            super(type,init);
            const input=init?.fontfaces,faces=[];
            if(input!==undefined){
                for(const face of input){
                    slot(face);
                    append(faces,face);
                }
            }
            loads(this,{__proto__:null,fontfaces:P.freeze(faces)});
        }
    }
    const loads=P.fields(FontFaceSetLoadEvent.prototype,["fontfaces"]);
    let ready=deferred(),loading=false,settled=false;
    // Faces that finished loading, for the next loadingdone and loadingerror events; without
    // prototype, like every array handed to fire, so that the event's conversion reads them by index.
    let done=bare([],null),failed=bare([],null);
    // Made by the original Event constructor, so that a parent the page swaps never runs, with a
    // new public array copied by index.
    const construct=C.construct,EventCtor=P.Event,freezeList=P.freeze;
    function fire(type,fontfaces){
        const list=[];
        for(let i=0;i<fontfaces.length;i++)
            def(list,i,{__proto__:null,value:fontfaces[i],writable:true,enumerable:true,configurable:true});
        const event=construct(EventCtor,[type],FontFaceSetLoadEvent);
        dispatch(set,loads(event,{__proto__:null,fontfaces:freezeList(list)}));
    }
    function start(){
        if(loading)return;
        loading=true;
        if(settled){ready=deferred();settled=false}
        fire("loading",bare([],null));
    }
    function sync(delivery=false){
        const source=snapshot(delivery);
        if(!source)return;
        // Index reads only: destructuring would hand the host's rows to the page's array iterator.
        const parsed=parse(source),committed=parsed[0],rows=parsed[1];
        let pending=false;
        for(let i=0;i<rows.length;i++){
            const row=rows[i],css=row[0],member=row[1],status=row[2],family=row[3],weight=row[4],style=row[5];
            const ranges=row[6];
            if(!faces[i]){
                if(!css)continue;
                let range="";
                for(let j=0;j<ranges.length;j++)
                    range+=(j?", ":"")+"U+"+code(ranges[j][0])+
                        (ranges[j][0]===ranges[j][1]?"":"-"+code(ranges[j][1]));
                init(new FontFace(key),i,true,family,weight,style,"normal",range||"U+0-10FFFF","auto",false);
            }
            const f=faces[i],s=slot(f);
            s.ranges=ranges;
            if(member)setAdd(members,f);else setDelete(members,f);
            if(status==="loading")s.status=status;
            if(s.status!==status && (status==="loaded" || status==="error")){
                if(delivery){
                    s.status=status;
                    if(status==="loaded")s.loaded.resolve(f);
                    else {
                        s.error=new E("Font load failed",s.binary?"SyntaxError":"NetworkError");
                        s.loaded.reject(s.error);
                    }
                    if(s.waiting){
                        if(s.error)s.waiting.reject(s.error);else s.waiting.resolve();
                        s.waiting=null;
                    }
                    if(member){const q=status==="loaded"?done:failed;q[q.length]=f;}
                }else if(s.status==="unloaded"){
                    // A synchronous load may have finished before the first
                    // access to document.fonts. No completion callback runs here.
                    s.status="loading";
                }
            }
            if(member && s.status==="loading")pending=true;
        }
        if(pending || done.length || failed.length)start();
        if(!committed || pending || (!delivery && loading))return;
        if(!settled){settled=true;ready.resolve(set)}
        if(loading){
            loading=false;
            const ok=done,bad=failed;
            done=bare([],null);failed=bare([],null);
            fire("loadingdone",ok);
            if(bad.length)fire("loadingerror",bad);
        }
    }
    function match(font,text){
        const m=exec(/^(.*?)\b(?:\d*\.)?\d+(?:px|em|rem|pt|pc|%|cm|mm|in)(?:\s*\/\s*[^\s]+)?\s+(.+)$/i,P.trim(str(font)));
        if(!m)throw new E("Expected a font shorthand","SyntaxError");
        const italic=!!exec(/\b(italic|oblique)\b/i,m[1]),bold=!!exec(/\bbold\b/i,m[1]);
        const weight=bold?700:+(exec(/\b(\d{1,4})\b/,m[1])?.[1]??400);
        text=str(text);
        if(text.length>16384)throw new E("Font test length","QuotaExceededError");
        sync();
        const found=new C.Set(),all=memberList(),names=m[2];
        for(let from=0;from<names.length;){
            const comma=P.indexString(names,",",from);
            const name=P.lower(unquote(P.trim(P.cut(names,from,comma<0?names.length:comma))));
            from=comma<0?names.length:comma+1;
            let best=Infinity,candidates=bare([],null);
            for(let i=0;i<all.length;i++){
                const f=all[i],s=slot(f);
                if(P.lower(s.family)!==name)continue;
                if(s.ranges.length && !covers(s.ranges,text))continue;
                const pair=exec(/^(\S+)(?:\s+(\S+))?$/,P.trim(s.weight));
                if(!pair)continue;
                const lo=weightOf(pair[1]),hi=pair[2]?weightOf(pair[2]):lo;
                const score=(italic===(s.style!=="normal")?0:2000)+C.max(0,lo-weight,weight-hi);
                if(score<best){best=score;candidates=bare([],null)}
                if(score===best)candidates[candidates.length]=f;
            }
            for(let j=0;j<candidates.length;j++)setAdd(found,candidates[j]);
        }
        const out=bare([],null),it=setValues(found);
        for(let r=setNext(it);!r.done;r=setNext(it))out[out.length]=r.value;
        return out;
    }
    function weightOf(w){return w==="normal"?400:w==="bold"?700:+w}
    // Whether a code point of `text` is in one of `ranges` (pairs of numbers, a face's own).
    function covers(ranges,text){
        for(let i=0;i<text.length;i++){
            const c=C.point(text,i);
            if(c>0xffff)i++;
            for(let j=0;j<ranges.length;j++)if(c>=ranges[j][0]&&c<=ranges[j][1])return true;
        }
        return false;
    }
    function checkSet(receiver){
        if(receiver!==set)throw new P.TypeError("Expected a FontFaceSet");
    }
    function removeMember(f){
        const s=slot(f);
        if(s.css||!setHas(members,f))return false;
        action(s.id,false);
        return setDelete(members,f);
    }
    // A public face or promise may have acquired new methods or a constructor
    // getter. Wait for the host's own completion instead, shared by concurrent
    // loads, and send only the result array to the caller.
    async function wait(s,done,fail){
        if(s.status==="error"){fail(s.error);return}
        if(s.status!=="loaded"){
            if(!s.waiting)s.waiting=deferred(true);
            try{await s.waiting.promise}catch(e){fail(e);return}
        }
        done();
    }
    class FontFaceSet extends P.EventTarget {
        constructor(k){if(k!==key)throw new P.TypeError("Illegal constructor");super()}
        get status(){checkSet(this);sync();return loading?"loading":"loaded"}
        get ready(){checkSet(this);sync();return ready.promise}
        get size(){checkSet(this);sync();return setSize(members)}
        add(f){
            checkSet(this);
            const s=slot(f);
            if(!setHas(members,f)){
                action(s.id,true);setAdd(members,f);
                if(s.status==="loading")start();
            }
            return this;
        }
        delete(f){checkSet(this);return removeMember(f)}
        clear(){checkSet(this);const all=memberList();for(let i=0;i<all.length;i++)removeMember(all[i])}
        has(f){checkSet(this);sync();return setHas(members,f)}
        values(){checkSet(this);sync();return setValues(members)}
        keys(){checkSet(this);sync();return setValues(members)}
        entries(){checkSet(this);sync();return setEntries(members)}
        [P.iterator](){checkSet(this);sync();return setValues(members)}
        forEach(fn,self){
            checkSet(this);
            if(typeof fn!=="function")throw new P.TypeError("Expected a callback");
            sync();
            // A setlike forEach has the same live order as values(). Never
            // expose the backing set as the third callback argument.
            const it=setValues(members);
            for(let r=setNext(it);!r.done;r=setNext(it)){
                const face=r.value;
                P.reflectApply(fn,self,[face,face,this]);
            }
        }
        check(font,text=" "){
            checkSet(this);
            const faces=match(font,text);
            for(let i=0;i<faces.length;i++)if(slot(faces[i]).status!=="loaded")return false;
            return true;
        }
        load(font,text=" "){
            return new C.Promise((resolve,reject)=>{
                checkSet(this);
                const matched=match(font,text),out=[];
                let left=matched.length;
                if(!left){resolve(out);return}
                const done=()=>{if(!--left)resolve(out)};
                for(let i=0;i<matched.length;i++){
                    const face=matched[i],s=slot(face);
                    append(out,face);
                    request(face,s);
                    wait(s,done,reject);
                }
            });
        }
    }
    const set=new FontFaceSet(key);
    const types=["loading","loadingdone","loadingerror"];
    for(let i=0;i<types.length;i++){
        const type=types[i];
        let handler=null;
        def(FontFaceSet.prototype,"on"+type,{__proto__:null,configurable:true,get(){checkSet(this);return handler},set(value){
            checkSet(this);
            if(handler)remove(this,type,handler);
            handler=typeof value==="function"?value:null;
            if(handler)listen(this,type,handler);
        }});
    }
    expose(P.DocumentPrototype,"fonts",P.accessor("fonts",o=>{P.ownerDocument(o);sync();return set}));
    const api=[FontFace,FontFaceSet,FontFaceSetLoadEvent];
    for(let i=0;i<api.length;i++)
        expose(P.global,api[i].name,{__proto__:null,value:api[i],writable:true,configurable:true});
    return ()=>sync(true);
})
