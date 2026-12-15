// CSS Font Loading. A face has stable identity even while detached from
// the document set. Only the host signals completion, after the layout pass.
(function(create,action,snapshot) {
    "use strict";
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
                if(members.has(this))start();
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
    const done=[],failed=[];
    function fire(type,fontfaces){
        dispatch(set,new FontFaceSetLoadEvent(type,{fontfaces}));
    }
    function start(){
        if(loading)return;
        loading=true;
        if(settled){ready=deferred();settled=false}
        fire("loading",[]);
    }
    function sync(delivery=false){
        const source=snapshot(delivery);
        if(!source)return;
        const [committed,rows]=parse(source);
        let pending=false;
        for(let i=0;i<rows.length;i++){
            const [css,member,status,family,weight,style,ranges]=rows[i];
            if(!faces[i]){
                if(!css)continue;
                const range=ranges.map(([a,b])=>"U+"+a.toString(16)+"-"+b.toString(16)).join(", ");
                init(new FontFace(key),i,true,family,weight,style,"normal",range||"U+0-10FFFF","auto",false);
            }
            const f=faces[i],s=slot(f);
            s.ranges=ranges;
            if(member)members.add(f);else members.delete(f);
            if(status==="loading")s.status=status;
            if(s.status!==status && (status==="loaded" || status==="error")){
                if(delivery){
                    s.status=status;
                    if(status==="loaded")s.loaded.resolve(f);
                    else s.loaded.reject(new E("Font load failed",s.binary?"SyntaxError":"NetworkError"));
                    if(member)(status==="loaded"?done:failed).push(f);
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
            const ok=done.splice(0),bad=failed.splice(0);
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
        for(let name of m[2].split(",")){
            name=name.trim().replace(/^(['"])(.*)\1$/,"$2").toLowerCase();
            let best=Infinity,candidates=[];
            for(const f of members){
                const s=slot(f);
                if(s.family.toLowerCase()!==name)continue;
                if(s.ranges.length && !Array.from(text).some(c=>s.ranges.some(([a,b])=>c.codePointAt(0)>=a&&c.codePointAt(0)<=b)))continue;
                let [lo,hi]=s.weight.split(/\s+/).map(w=>w==="normal"?400:w==="bold"?700:+w);
                const score=(italic===(s.style!=="normal")?0:2000)+Math.max(0,lo-weight,weight-(hi??lo));
                if(score<best){best=score;candidates=[]}
                if(score===best)candidates.push(f);
            }
            for(const f of candidates)found.add(f);
        }
        return [...found];
    }
    class FontFaceSet extends EventTarget {
        constructor(k){if(k!==key)throw new TypeError("Illegal constructor");super()}
        get status(){sync();return loading?"loading":"loaded"}
        get ready(){sync();return ready.promise}
        get size(){sync();return members.size}
        add(f){
            const s=slot(f);
            if(!members.has(f)){
                action(s.id,true);members.add(f);
                if(s.status==="loading")start();
            }
            return this;
        }
        delete(f){
            const s=slot(f);
            if(s.css || !members.has(f))return false;
            action(s.id,false);return members.delete(f);
        }
        clear(){for(const f of members)this.delete(f)}
        has(f){sync();return members.has(f)}
        values(){sync();return members.values()}
        keys(){return this.values()}
        entries(){sync();return members.entries()}
        [Symbol.iterator](){return this.values()}
        forEach(fn,self){sync();for(const f of members)fn.call(self,f,f,this)}
        check(font,text=" "){return match(font,text).every(f=>slot(f).status==="loaded")}
        async load(font,text=" "){return P.all(match(font,text).map(f=>f.load()))}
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
