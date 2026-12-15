// CSS Font Loading. A face has stable identity even while detached from
// the document set. Only the host signals completion, after the layout pass.
(function(create,action,snapshot) {
    "use strict";
    // Private collections are used only through methods taken before any page script.
    const setHas=Function.call.bind(Set.prototype.has),setAdd=Function.call.bind(Set.prototype.add),setDelete=Function.call.bind(Set.prototype.delete),setClear=Function.call.bind(Set.prototype.clear);
    const setValues=Function.call.bind(Set.prototype.values),setEntries=Function.call.bind(Set.prototype.entries);
    const setSize=Function.call.bind(Object.getOwnPropertyDescriptor(Set.prototype,"size").get);
    const setNext=Function.call.bind(Object.getPrototypeOf(new Set().values()).next),bare=Object.setPrototypeOf;
    // The members, in order, in an array without prototype.
    const memberList=()=>{
        const a=bare([],null),it=setValues(members);
        for(let r=setNext(it);!r.done;r=setNext(it))a[a.length]=r.value;
        return a;
    };
    const key={}, slots=new WeakMap(), faces=[], members=new Set();
    const bind=f=>Function.call.bind(f), get=bind(WeakMap.prototype.get), put=bind(WeakMap.prototype.set);
    const dispatch=bind(EventTarget.prototype.dispatchEvent), listen=bind(EventTarget.prototype.addEventListener);
    const remove=bind(EventTarget.prototype.removeEventListener);
    const E=DOMException, def=Object.defineProperty, parse=JSON.parse, P=Promise, str=String;
    function deferred(){
        let resolve,reject;
        const promise=new P((a,b)=>{resolve=a;reject=b});
        promise.catch(()=>{});
        return {promise,resolve,reject};
    }
    function slot(f){
        const s=get(slots,f);
        if(!s)throw new TypeError("Expected a FontFace");
        return s;
    }
    function init(face,id,css,family,weight,style,stretch,unicodeRange,display,binary){
        put(slots,face,{id,css,family,weight,style,stretch,unicodeRange,display,binary,
            status:binary?"loading":"unloaded",loaded:deferred(),ranges:[]});
        faces[id]=face;
    }
    class FontFace {
        constructor(family,source,desc={}) {
            if(family===key)return;
            family=str(family).trim();
            const weight=str(desc.weight??"normal"),style=str(desc.style??"normal"),stretch=str(desc.stretch??"normal");
            const range=str(desc.unicodeRange??"U+0-10FFFF"),display=str(desc.display??"auto");
            if(ArrayBuffer.isView(source))source=source.buffer.slice(source.byteOffset,source.byteOffset+source.byteLength);
            const binary=source instanceof ArrayBuffer;
            if(!binary)source=str(source);
            const id=create(family,source,weight,style,stretch,range,display);
            init(this,id,false,family.replace(/^(['"])(.*)\1$/,"$2"),weight,style,stretch,range,display,binary);
        }
        get status(){return slot(this).status}
        get loaded(){return slot(this).loaded.promise}
        load(){
            const s=slot(this);
            if(s.status==="unloaded"){
                action(s.id);s.status="loading";
                if(setHas(members,this))start();
            }
            return s.loaded.promise;
        }
    }
    for(const name of ["family","weight","style","stretch","unicodeRange","display"])
        def(FontFace.prototype,name,{__proto__:null,get(){return slot(this)[name]},configurable:true});

    class FontFaceSetLoadEvent extends Event {
        constructor(type,init={}){
            super(type,init);
            def(this,"fontfaces",{__proto__:null,value:Object.freeze(Array.from(init.fontfaces??[]))});
        }
    }
    let ready=deferred(),loading=false,settled=false;
    // Faces that finished loading, for the next loadingdone and loadingerror events; without
    // prototype, like every array handed to fire, so that the event's conversion reads them by index.
    let done=bare([],null),failed=bare([],null);
    // Made by the original Event constructor, so that a parent the page swaps never runs, with a
    // new public array copied by index.
    const construct=Reflect.construct,EventCtor=Event,freezeList=Object.freeze;
    function fire(type,fontfaces){
        const list=[];
        for(let i=0;i<fontfaces.length;i++)
            def(list,i,{__proto__:null,value:fontfaces[i],writable:true,enumerable:true,configurable:true});
        const event=construct(EventCtor,[type],FontFaceSetLoadEvent);
        def(event,"fontfaces",{__proto__:null,value:freezeList(list)});
        dispatch(set,event);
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
                    range+=(j?", ":"")+"U+"+ranges[j][0].toString(16)+"-"+ranges[j][1].toString(16);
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
                    else s.loaded.reject(new E("Font load failed",s.binary?"SyntaxError":"NetworkError"));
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
        const m=/^(.*?)\b(?:\d*\.)?\d+(?:px|em|rem|pt|pc|%|cm|mm|in)(?:\s*\/\s*[^\s]+)?\s+(.+)$/i.exec(str(font).trim());
        if(!m)throw new E("Expected a font shorthand","SyntaxError");
        const italic=/\b(italic|oblique)\b/i.test(m[1]),bold=/\bbold\b/i.test(m[1]);
        const weight=bold?700:+(/\b(\d{1,4})\b/.exec(m[1])?.[1]??400);
        text=str(text);
        if(text.length>16384)throw new E("Font test length","QuotaExceededError");
        sync();
        const found=new Set();
        const names=m[2].split(",");
        for(let k=0;k<names.length;k++){
            let name=names[k];
            name=name.trim().replace(/^(['"])(.*)\1$/,"$2").toLowerCase();
            let best=Infinity,candidates=bare([],null);
            const all=memberList();
            for(let i=0;i<all.length;i++){
                const f=all[i],s=slot(f);
                if(s.family.toLowerCase()!==name)continue;
                if(s.ranges.length && !covers(s.ranges,text))continue;
                let [lo,hi]=s.weight.split(/\s+/).map(w=>w==="normal"?400:w==="bold"?700:+w);
                const score=(italic===(s.style!=="normal")?0:2000)+Math.max(0,lo-weight,weight-(hi??lo));
                if(score<best){best=score;candidates=bare([],null)}
                if(score===best)candidates[candidates.length]=f;
            }
            for(let j=0;j<candidates.length;j++)setAdd(found,candidates[j]);
        }
        const out=bare([],null),it=setValues(found);
        for(let r=setNext(it);!r.done;r=setNext(it))out[out.length]=r.value;
        return out;
    }
    // Whether a code point of `text` is in one of `ranges` (pairs of numbers, a face's own).
    function covers(ranges,text){
        for(let i=0;i<text.length;i++){
            const c=text.codePointAt(i);
            if(c>0xffff)i++;
            for(let j=0;j<ranges.length;j++)if(c>=ranges[j][0]&&c<=ranges[j][1])return true;
        }
        return false;
    }
    class FontFaceSet extends EventTarget {
        constructor(k){if(k!==key)throw new TypeError("Illegal constructor");super()}
        get status(){sync();return loading?"loading":"loaded"}
        get ready(){sync();return ready.promise}
        get size(){sync();return setSize(members)}
        add(f){
            const s=slot(f);
            if(!setHas(members,f)){
                action(s.id,true);setAdd(members,f);
                if(s.status==="loading")start();
            }
            return this;
        }
        delete(f){
            const s=slot(f);
            if(s.css || !setHas(members,f))return false;
            action(s.id,false);return setDelete(members,f);
        }
        clear(){const all=memberList();for(let i=0;i<all.length;i++)this.delete(all[i])}
        has(f){sync();return setHas(members,f)}
        values(){sync();return setValues(members)}
        keys(){return this.values()}
        entries(){sync();return setEntries(members)}
        [Symbol.iterator](){return this.values()}
        forEach(fn,self){sync();const all=memberList();for(let i=0;i<all.length;i++)fn.call(self,all[i],all[i],this)}
        check(font,text=" "){
            const faces=match(font,text);
            for(let i=0;i<faces.length;i++)if(slot(faces[i]).status!=="loaded")return false;
            return true;
        }
        async load(font,text=" "){
            const faces=match(font,text),loads=[];
            for(let i=0;i<faces.length;i++)
                def(loads,i,{__proto__:null,value:faces[i].load(),writable:true,enumerable:true,configurable:true});
            return P.all(loads);
        }
    }
    const set=new FontFaceSet(key);
    for(const type of ["loading","loadingdone","loadingerror"]){
        let handler=null;
        def(FontFaceSet.prototype,"on"+type,{__proto__:null,configurable:true,get(){return handler},set(value){
            if(handler)remove(this,type,handler);
            handler=typeof value==="function"?value:null;
            if(handler)listen(this,type,handler);
        }});
    }
    def(document,"fonts",{__proto__:null,get(){sync();return set},configurable:true});
    for(const K of [FontFace,FontFaceSet,FontFaceSetLoadEvent])
        def(globalThis,K.name,{__proto__:null,value:K,writable:true,configurable:true});
    def(globalThis,"__lodeFonts",{__proto__:null,value:()=>sync(true)});
})
