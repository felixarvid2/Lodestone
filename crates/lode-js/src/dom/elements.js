// The same pinned live collections and DOM edits as children and appendChild.
(function(list, receiver, alias, setIndex, radio){
    "use strict";
    const Invalid=TypeError;
    const define=Object.defineProperty, desc=Object.getOwnPropertyDescriptor, create=Object.create;
    const bind=fn=>Function.call.bind(fn), get=bind(Element.prototype.getAttribute);
    const attr=bind(Element.prototype.setAttribute), toggle=bind(Element.prototype.toggleAttribute);
    const has=bind(Element.prototype.hasAttribute), lower=bind(String.prototype.toLowerCase);
    const read=bind(WeakMap.prototype.get), save=bind(WeakMap.prototype.set);
    const make=Document.prototype.createElement.bind(document), str=String;
    const proxy=Proxy, lookup=Reflect.get, exists=Reflect.has, write=Reflect.set, proto=Object.setPrototypeOf;
    const numeric=k=>typeof k==="string"&&k!=="4294967295"&&str(k>>>0)===k;
    function prop(p,k,get,set){define(p,k,{__proto__:null,get,set,enumerable:true,configurable:true})}
    function method(p,k,value){define(p,k,{__proto__:null,value,enumerable:true,configurable:true,writable:true})}
    function expose(k,v){define(window,k,{__proto__:null,value:v,configurable:true,writable:true})}
    function reflect(p,k,b=false,name=lower(k)){
        const tag=p===group?"optgroup":p===HTMLTimeElement.prototype?"time":"data";
        prop(p,k,function(){receiver(this,tag);return b?has(this,name):get(this,name)??""},
            function(v){receiver(this,tag);if(b)toggle(this,name,!!v);else attr(this,name,v)});
    }
    function live(p,k,kind,tag,convert){
        const cache=new WeakMap();
        prop(p,k,function(){
            receiver(this,tag);
            let l=read(cache,this);
            if(!l){l=list(this,kind);if(convert)l=convert(l,this);save(cache,this,l)}
            return l;
        });
    }
    const sel=HTMLSelectElement.prototype, opt=HTMLOptionElement.prototype;
    const group=HTMLOptGroupElement.prototype, form=HTMLFormElement.prototype;
    const owners=new WeakMap(), collections=new WeakMap();
    const lengthOf=bind(desc(HTMLCollection.prototype,"length").get);
    const item=bind(HTMLCollection.prototype.item), named=bind(HTMLCollection.prototype.namedItem);
    const nodeLength=bind(desc(NodeList.prototype,"length").get), nodeItem=bind(NodeList.prototype.item);
    const selectIndex=bind(desc(sel,"selectedIndex").get), setIndexValue=bind(desc(sel,"selectedIndex").set);
    const setLength=bind(desc(sel,"length").set), add=bind(sel.add), removeAt=bind(sel.remove);
    const setText=bind(desc(opt,"text").set),setValue=bind(desc(opt,"value").set);
    const setSelected=bind(desc(opt,"selected").set);
    class HTMLOptionsCollection extends HTMLCollection{
        constructor(){throw new Invalid("Illegal constructor")}
        get length(){
            receiver(read(owners,this),"select");
            return lengthOf(read(collections,this));
        }
        set length(n){setLength(read(owners,this),n)}
        get selectedIndex(){return selectIndex(read(owners,this))}
        set selectedIndex(n){setIndexValue(read(owners,this),n)}
        add(e,before){add(read(owners,this),e,before)}
        remove(i){
            const s=read(owners,this);
            receiver(s,"select");
            if(!arguments.length)throw new Invalid("Missing index");
            removeAt(s,i);
        }
    }
    class RadioNodeList extends NodeList{
        constructor(){throw new Invalid("Illegal constructor")}
        get value(){return radio(this)}
        set value(v){radio(this,v)}
    }
    function controls(f,k){
        receiver(f,"form");
        if(!k)return null;
        const matches=list(f,9,k);
        return nodeLength(matches)<2?nodeItem(matches,0):proto(matches,RadioNodeList.prototype);
    }
    class HTMLFormControlsCollection extends HTMLCollection{
        constructor(){throw new Invalid("Illegal constructor")}
        namedItem(k){
            const f=read(owners,this);
            receiver(f,"form");
            if(!arguments.length)throw new Invalid("Missing control name");
            return controls(f,str(k));
        }
    }
    function specialized(l,el,options){
        const target=create(options?HTMLOptionsCollection.prototype:HTMLFormControlsCollection.prototype);
        const p=new proxy(target,{__proto__:null,
            get(t,k,r){
                if(numeric(k))return l[k];
                if(typeof k==="symbol"||exists(t,k))return lookup(t,k,r);
                return (options?named(l,k):controls(el,k))??undefined;
            },
            has(t,k){return exists(t,k)||(typeof k==="string"&&exists(l,k))},
            set(t,k,v,r){return options&&numeric(k)?setIndex(el,k>>>0,v):write(t,k,v,r)}
        });
        save(owners,p,el);save(collections,p,l);alias(p,l);return p;
    }
    live(sel,"options",1,"select",(l,s)=>specialized(l,s,true));
    live(form,"elements",0,"form",(l,f)=>specialized(l,f,false));
    live(sel,"selectedOptions",7,"select");
    live(HTMLDataListElement.prototype,"options",8,"datalist");
    for(const [name,C] of [["HTMLOptionsCollection",HTMLOptionsCollection],["RadioNodeList",RadioNodeList],["HTMLFormControlsCollection",HTMLFormControlsCollection]])expose(name,C);
    for(const p of [form,sel]){
        const collection=bind(desc(p,p===form?"elements":"options").get);
        const parent=create(HTMLElement.prototype);
        proto(p,new proxy(parent,{__proto__:null,
            get(t,k,r){
                if(typeof k!=="string"||exists(t,k)||r===p)return lookup(t,k,r);
                const l=collection(r);
                return numeric(k)?l[k]:(p===form?controls(r,k):named(l,k))??undefined;
            },
            set(t,k,v,r){return p===sel&&numeric(k)?setIndex(r,k>>>0,v):write(t,k,v,r)}
        }));
    }
    const options=bind(desc(sel,"options").get);
    method(sel,"item",function(i){
        receiver(this,"select");
        if(!arguments.length)throw new Invalid("Missing index");
        return item(options(this),i);
    });
    method(sel,"namedItem",function(k){
        receiver(this,"select");
        if(!arguments.length)throw new Invalid("Missing name");
        return named(options(this),k);
    });
    reflect(group,"label");reflect(group,"disabled",true);
    function Option(text="",value,defaultSelected=false,selected=false){
        const o=make("option");
        setText(o,text);
        if(value!==undefined)setValue(o,value);
        toggle(o,"selected",!!defaultSelected);
        setSelected(o,selected);
        return o;
    }
    Option.prototype=opt;expose("Option",Option);
    for(const k of ["anchors","embeds"]){
        const fetch=bind(desc(Document.prototype,k).get), cache=new WeakMap();
        prop(Document.prototype,k,function(){let l=read(cache,this);if(!l){l=fetch(this);save(cache,this,l)}return l});
    }
    const embeds=bind(desc(Document.prototype,"embeds").get);
    prop(Document.prototype,"plugins",function(){return embeds(this)});
    reflect(HTMLTimeElement.prototype,"dateTime");
    reflect(HTMLDataElement.prototype,"value");
    const progress=HTMLProgressElement.prototype;
    live(progress,"labels",2,"progress");live(HTMLMeterElement.prototype,"labels",2,"meter");
    const finite=Number.isFinite;
    function positive(n){const x=+n;if(!finite(x))throw new TypeError("Expected finite number");return x}
    prop(progress,"max",function(){const n=+get(this,"max");return n>0&&finite(n)?n:1},function(v){attr(this,"max",positive(v))});
    prop(progress,"value",function(){
        const n=+get(this,"value");return n>0&&finite(n)?Math.min(n,this.max):0
    },function(v){attr(this,"value",positive(v))});
    prop(progress,"position",function(){return has(this,"value")?this.value/this.max:-1});
    // Permanent data properties stay present before either lazy binding.
    const media=HTMLMediaElement.prototype,track=HTMLTrackElement.prototype;
    for(const [name,n] of [["NONE",0],["LOADING",1],["LOADED",2],["ERROR",3]])
        for(const p of [track,HTMLTrackElement])define(p,name,{__proto__:null,value:n});
    const consts={NETWORK_EMPTY:0,NETWORK_IDLE:1,NETWORK_LOADING:2,NETWORK_NO_SOURCE:3,HAVE_NOTHING:0,HAVE_METADATA:1,HAVE_CURRENT_DATA:2,HAVE_FUTURE_DATA:3,HAVE_ENOUGH_DATA:4};
    for(const k of Object.keys(consts))for(const p of [media,HTMLMediaElement])define(p,k,{__proto__:null,value:consts[k]});
})
