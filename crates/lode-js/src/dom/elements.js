// The same pinned live collections and DOM edits as children and appendChild.
(function(list, owner, alias){
    "use strict";
    const define=Object.defineProperty, desc=Object.getOwnPropertyDescriptor, create=Object.create;
    const bind=fn=>Function.call.bind(fn), get=bind(Element.prototype.getAttribute);
    const attr=bind(Element.prototype.setAttribute), toggle=bind(Element.prototype.toggleAttribute);
    const has=bind(Element.prototype.hasAttribute), lower=bind(String.prototype.toLowerCase);
    const read=bind(WeakMap.prototype.get), save=bind(WeakMap.prototype.set), forget=bind(WeakMap.prototype.delete);
    const insert=bind(Node.prototype.insertBefore), remove=bind(Element.prototype.remove);
    const make=Document.prototype.createElement.bind(document), str=String, error=DOMException;
    const proxy=Proxy, lookup=Reflect.get, exists=Reflect.has, write=Reflect.set, proto=Object.setPrototypeOf;
    const numeric=k=>typeof k==="string"&&k!=="4294967295"&&str(k>>>0)===k;
    function prop(p,k,get,set){define(p,k,{__proto__:null,get,set,enumerable:true,configurable:true})}
    function method(p,k,value){define(p,k,{__proto__:null,value,enumerable:true,configurable:true,writable:true})}
    function expose(k,v){define(window,k,{__proto__:null,value:v,configurable:true,writable:true})}
    function reflect(p,k,b=false,name=lower(k)){
        prop(p,k,function(){return b?has(this,name):get(this,name)??""},function(v){if(b)toggle(this,name,!!v);else attr(this,name,v)});
    }
    function live(p,k,kind,convert){
        const cache=new WeakMap();
        prop(p,k,function(){
            let l=read(cache,this);
            if(!l){l=list(this,kind);if(convert)l=convert(l,this);save(cache,this,l)}
            return l;
        });
    }
    const table=HTMLTableElement.prototype, section=HTMLTableSectionElement.prototype;
    const row=HTMLTableRowElement.prototype, cell=HTMLTableCellElement.prototype;
    live(table,"rows",3);live(section,"rows",4);live(table,"tBodies",5);live(row,"cells",6);
    function child(t,name){
        for(let n=t.firstElementChild;n;n=n.nextElementSibling)if(n.localName===name)return n;
        return null;
    }
    function place(t,tag,e){
        let ref=t.firstChild;
        if(tag==="tfoot")ref=null;
        if(tag==="thead")while(ref&&(ref.nodeType!==1||ref.localName==="caption"||ref.localName==="colgroup"))ref=ref.nextSibling;
        if(tag==="tbody"){
            const bodies=t.tBodies;
            ref=bodies.length?bodies[bodies.length-1].nextSibling:null;
        }
        return insert(t,e,ref);
    }
    for(const [k,name,tag] of [["caption","Caption","caption"],["tHead","THead","thead"],["tFoot","TFoot","tfoot"]]){
        prop(table,k,function(){return child(this,tag)},function(e){
            if(e!=null&&e.localName!==tag)throw new error("Wrong table section","HierarchyRequestError");
            const old=child(this,tag);if(old)remove(old);
            if(e!=null)place(this,tag,e);
        });
        method(table,"create"+name,function(){return child(this,tag)??place(this,tag,make(tag))});
        method(table,"delete"+name,function(){const e=child(this,tag);if(e)remove(e)});
    }
    method(table,"createTBody",function(){return place(this,"tbody",make("tbody"))});

    function index(e,kind){
        let p=e.parentElement;
        if(kind==="rowIndex"&&p&&p.localName!=="table")p=p.parentElement;
        const items=kind==="index"?e.closest("select")?.options:kind==="cellIndex"?p?.cells:p?.rows;
        if(items){let i=0;for(const item of items){if(item===e)return i;i++}}return -1;
    }
    for(const k of ["rowIndex","sectionRowIndex","cellIndex"])prop(k==="cellIndex"?cell:row,k,function(){return index(this,k)});
    for(const [p,key,name,tag] of [[table,"rows","Row","tr"],[section,"rows","Row","tr"],[row,"cells","Cell","td"]]){
        method(p,"insert"+name,function(i=-1){
            i|=0;const items=this[key],len=items.length;
            if(i< -1||i>len)throw new error("Invalid index","IndexSizeError");
            const ref=i===-1?null:items[i]??null;
            let parent=this;
            if(p===table)parent=len?(ref??items[len-1]).parentElement:this.tBodies[this.tBodies.length-1]??this.createTBody();
            return insert(parent,make(tag),ref);
        });
        method(p,"delete"+name,function(i){
            i|=0;const items=this[key],len=items.length;
            if(i===-1){if(!len)return;i=len-1}
            if(i<0||i>=len)throw new error("Invalid index","IndexSizeError");
            remove(items[i]);
        });
    }
    for(const [k,max] of [["colSpan",1000],["rowSpan",65534]]){
        const name=lower(k);
        prop(cell,k,function(){
            const n=parseInt(get(this,name),10);
            return n>0?Math.min(n,max):k==="rowSpan"&&n===0?0:1;
        },function(v){attr(this,name,v>>>0)});
    }
    reflect(cell,"headers");reflect(cell,"abbr");
    prop(cell,"scope",function(){const v=lower(get(this,"scope")??"");return includes(["row","col","rowgroup","colgroup"],v)?v:""},function(v){attr(this,"scope",v)});

    const sel=HTMLSelectElement.prototype, opt=HTMLOptionElement.prototype;
    const group=HTMLOptGroupElement.prototype, form=HTMLFormElement.prototype;
    const optionCtor=HTMLOptionElement, groupCtor=HTMLOptGroupElement;
    const owners=new WeakMap(), collections=new WeakMap();
    const lengthOf=bind(desc(HTMLCollection.prototype,"length").get);
    const item=bind(HTMLCollection.prototype.item), named=bind(HTMLCollection.prototype.namedItem);
    const cap=10000;
    function fit(s,n){
        n>>>=0;if(n>cap)throw new error("Option count","QuotaExceededError");
        const opts=s.options;
        let old=opts.length;
        while(old>n)remove(opts[--old]);
        if(old<n){
            const frag=document.createDocumentFragment();
            for(;old<n;old++)insert(frag,make("option"),null);
            insert(s,frag,null);
        }
    }
    function setIndex(s,k,v){
        if(v==null){const old=s.options[k];if(old)remove(old);return true}
        if(!(v instanceof optionCtor))throw new TypeError("Expected option");
        if(k>=cap)throw new error("Option count","QuotaExceededError");
        if(k>s.length)fit(s,k);
        const old=s.options[k];
        if(old)old.replaceWith(v);else insert(s,v,null);
        return true;
    }
    function add(s,e,before){
        if(!(e instanceof optionCtor||e instanceof groupCtor))throw new TypeError("Expected option or optgroup");
        if(e.contains(s))throw new error("Ancestor","HierarchyRequestError");
        if(s.length>=cap&&!s.contains(e))throw new error("Option count","QuotaExceededError");
        const ref=before==null?null:typeof before==="object"?before:item(s.options,before|0);
        if(ref&&!s.contains(ref))throw new error("Missing option","NotFoundError");
        if(ref!==e)insert(ref?.parentNode??s,e,ref);
    }
    class HTMLOptionsCollection extends HTMLCollection{
        get length(){return lengthOf(read(collections,this))}
        set length(n){fit(read(owners,this),n)}
        get selectedIndex(){return read(owners,this).selectedIndex}
        set selectedIndex(n){read(owners,this).selectedIndex=n}
        add(e,before){add(read(owners,this),e,before)}
        remove(i){const e=this[i|0];if(e)remove(e)}
    }
    class RadioNodeList extends NodeList{
        get value(){for(const n of this)if(n.type==="radio"&&n.checked)return n.value;return ""}
        set value(v){v=str(v);for(const n of this)if(n.type==="radio"&&n.value===v){n.checked=true;return}}
    }
    function controls(f,k){
        if(!k)return null;
        const matches=list(f,9,k);
        return matches.length<2?matches.item(0):proto(matches,RadioNodeList.prototype);
    }
    class HTMLFormControlsCollection extends HTMLCollection{
        namedItem(k){return controls(read(owners,this),str(k))}
    }
    function specialized(l,el,options){
        const target=create(options?HTMLOptionsCollection.prototype:HTMLFormControlsCollection.prototype);
        const p=new proxy(target,{__proto__:null,
            get(t,k,r){
                if(numeric(k))return l[k];
                if(exists(t,k))return lookup(t,k,r);
                if(typeof k==="symbol")return lookup(l,k);
                return (options?named(l,k):controls(el,k))??undefined;
            },
            has(t,k){return exists(t,k)||exists(l,k)},
            set(t,k,v,r){return options&&numeric(k)?setIndex(el,k>>>0,v):write(t,k,v,r)}
        });
        save(owners,p,el);save(collections,p,l);alias(p,l);return p;
    }
    live(sel,"options",1,(l,s)=>specialized(l,s,true));
    live(form,"elements",0,(l,f)=>specialized(l,f,false));
    live(sel,"selectedOptions",7);
    live(HTMLDataListElement.prototype,"options",8);
    for(const [name,C] of [["HTMLOptionsCollection",HTMLOptionsCollection],["RadioNodeList",RadioNodeList],["HTMLFormControlsCollection",HTMLFormControlsCollection]])expose(name,C);
    for(const p of [form,sel]){
        const collection=bind(desc(p,p===form?"elements":"options").get);
        const parent=create(HTMLElement.prototype);
        proto(p,new proxy(parent,{__proto__:null,
            get(t,k,r){
                if(typeof k!=="string"||exists(t,k)||r===p)return lookup(t,k,r);
                const l=collection(r);
                return numeric(k)?l[k]:l.namedItem(k)??undefined;
            },
            set(t,k,v,r){return p===sel&&numeric(k)?setIndex(r,k>>>0,v):write(t,k,v,r)}
        }));
    }
    prop(sel,"length",function(){return this.options.length},function(n){fit(this,n)});
    prop(sel,"size",function(){const v=parseInt(get(this,"size"),10);return v>0&&v<=4294967295?v:0},function(v){attr(this,"size",v>>>0)});
    method(sel,"add",function(e,b){add(this,e,b)});
    method(sel,"item",function(i){return item(this.options,i)});
    method(sel,"namedItem",function(k){return named(this.options,k)});
    method(sel,"remove",function(i){if(!arguments.length)remove(this);else this.options.remove(i)});
    reflect(group,"label");reflect(group,"disabled",true);
    prop(opt,"index",function(){return Math.max(0,index(this,"index"))});
    prop(opt,"text",function(){return this.textContent.replace(/[\t\n\f\r ]+/g," ").trim()},function(v){this.textContent=v});
    prop(opt,"label",function(){return get(this,"label")??this.text},function(v){attr(this,"label",v)});
    function Option(text="",value,defaultSelected=false,selected=false){
        const o=make("option");o.text=text;if(value!==undefined)o.value=value;
        o.defaultSelected=defaultSelected;o.selected=selected;return o;
    }
    Option.prototype=opt;expose("Option",Option);
    for(const k of ["anchors","embeds"]){
        const fetch=bind(desc(Document.prototype,k).get), cache=new WeakMap();
        prop(Document.prototype,k,function(){let l=read(cache,this);if(!l){l=fetch(this);save(cache,this,l)}return l});
    }
    prop(Document.prototype,"plugins",function(){return this.embeds});
    reflect(HTMLTimeElement.prototype,"dateTime");
    reflect(HTMLDataElement.prototype,"value");
    const progress=HTMLProgressElement.prototype;
    live(progress,"labels",2);live(HTMLMeterElement.prototype,"labels",2);
    const finite=Number.isFinite;
    function positive(n){const x=+n;if(!finite(x))throw new TypeError("Expected finite number");return x}
    prop(progress,"max",function(){const n=+get(this,"max");return n>0&&finite(n)?n:1},function(v){attr(this,"max",positive(v))});
    prop(progress,"value",function(){
        const n=+get(this,"value");return n>0&&finite(n)?Math.min(n,this.max):0
    },function(v){attr(this,"value",positive(v))});
    prop(progress,"position",function(){return has(this,"value")?this.value/this.max:-1});
    const media=HTMLMediaElement.prototype, video=HTMLVideoElement.prototype;
    const includes=bind(Array.prototype.includes);
    const firstSource=bind(desc(Element.prototype,"firstElementChild").get);
    const nextSource=bind(desc(Element.prototype,"nextElementSibling").get);
    const nodeName=bind(desc(Node.prototype,"nodeName").get);
    const baseURI=bind(desc(Node.prototype,"baseURI").get),urlText=bind(URL.prototype.toString);
    reflect(video,"playsInline",true);
    for(const k of ["type","media","srcset","sizes"])reflect(HTMLSourceElement.prototype,k);
    const track=HTMLTrackElement.prototype;
    for(const k of ["srclang","label"])reflect(track,k);
    prop(track,"kind",function(){
        const k=lower(get(this,"kind")??"subtitles");
        return includes(["subtitles","captions","descriptions","chapters","metadata"],k)?k:"metadata";
    },function(v){attr(this,"kind",v)});
    for(const [name,n] of [["NONE",0],["LOADING",1],["LOADED",2],["ERROR",3]])
        for(const p of [track,HTMLTrackElement])define(p,name,{__proto__:null,value:n});
    reflect(track,"default",true);
    const consts={NETWORK_EMPTY:0,NETWORK_IDLE:1,NETWORK_LOADING:2,NETWORK_NO_SOURCE:3,HAVE_NOTHING:0,HAVE_METADATA:1,HAVE_CURRENT_DATA:2,HAVE_FUTURE_DATA:3,HAVE_ENOUGH_DATA:4};
    for(const k of Object.keys(consts))for(const p of [media,HTMLMediaElement])define(p,k,{__proto__:null,value:consts[k]});
    const URLType=URL,reporting=new WeakSet(),loading=new WeakSet(),active=bind(WeakSet.prototype.has),begin=bind(WeakSet.prototype.add),end=bind(WeakSet.prototype.delete);
    function candidate(el){
        let s=get(el,"src");
        if(s===null)for(let child=firstSource(el);child;child=nextSource(child)){
            if(lower(nodeName(child))!=="source")continue;
            const src=get(child,"src");if(!src)continue;
            try{return urlText(new URLType(src,baseURI(el)))}catch{}
        }
        if(!s)return "";
        try{return urlText(new URLType(s,baseURI(el)))}catch{return ""}
    }
    prop(media,"currentSrc",function(){return candidate(this)});
    const mutate=new WeakMap(),volumes=new WeakMap(),times=new WeakMap(),errors=new WeakMap();
    const reject=Promise.reject.bind(Promise), E=Event, dispatch=bind(EventTarget.prototype.dispatchEvent);
    for(const k of ["controls","autoplay","loop"])reflect(media,k,true);
    reflect(media,"defaultMuted",true,"muted");
    for(const [p,k] of [[media,"src"],[video,"poster"],[track,"src"],[HTMLSourceElement.prototype,"src"]])
        prop(p,k,function(){
            const v=get(this,k);if(v===null)return "";
            try{return urlText(new URLType(v,baseURI(this)))}catch{return v}
        },function(v){attr(this,k,v)});
    for(const p of [media,HTMLImageElement.prototype]){
        prop(p,"crossOrigin",function(){
            const v=get(this,"crossorigin");
            return v===null?null:lower(v)==="use-credentials"?"use-credentials":"anonymous";
        },function(v){if(v==null)this.removeAttribute("crossorigin");else attr(this,"crossorigin",v)});
    }
    prop(media,"preload",function(){const v=lower(get(this,"preload")??"metadata");return v===""?"auto":includes(["metadata","none","auto"],v)?v:"metadata"},function(v){attr(this,"preload",v)});
    prop(media,"muted",function(){return read(mutate,this)??has(this,"muted")},function(v){save(mutate,this,!!v)});
    prop(media,"volume",function(){return read(volumes,this)??1},function(v){
        v=+v;if(!(v>=0&&v<=1))throw new error("Invalid volume","IndexSizeError");save(volumes,this,v)
    });
    prop(media,"currentTime",function(){return read(times,this)??0},function(v){v=+v;if(!finite(v))throw new TypeError("Invalid time");save(times,this,v)});
    for(const k of ["videoWidth","videoHeight"])prop(video,k,()=>0);
    for(const [k,v] of [["paused",true],["ended",false],["readyState",0]])prop(media,k,()=>v);
    prop(media,"networkState",function(){return active(loading,this)?2:read(errors,this)?3:0});
    class MediaError{get code(){return 4}get message(){return "Playback is not supported"}}
    for(const p of [MediaError,MediaError.prototype])define(p,"MEDIA_ERR_SRC_NOT_SUPPORTED",{__proto__:null,value:4});
    expose("MediaError",MediaError);
    prop(media,"error",function(){return read(errors,this)??null});
    method(media,"load",function(){
        if(active(loading,this)||active(reporting,this))return;
        begin(loading,this);
        try{
            if(read(errors,this)){forget(errors,this);dispatch(this,new E("emptied"))}
            if(candidate(this))dispatch(this,new E("loadstart"));
            save(errors,this,new MediaError());
            end(loading,this);begin(reporting,this);
            dispatch(this,new E("error"));
        }finally{end(loading,this);end(reporting,this)}
    });
    method(media,"pause",function(){});
    method(media,"play",function(){return reject(new error("Playback unavailable","NotSupportedError"))});
    method(media,"canPlayType",()=>"");
    function Audio(src){const a=make("audio");a.preload="auto";if(src!==undefined)a.src=src;return a}
    Audio.prototype=HTMLAudioElement.prototype;expose("Audio",Audio);
})
