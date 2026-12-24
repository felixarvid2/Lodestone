// The same pinned live collections and DOM edits as children and appendChild.
(function(P,share,C,list,receiver,alias,setIndex,radio){
    "use strict";
    const Invalid=P.TypeError, read=P.weakMapGet, save=P.weakMapSet;
    const get=P.attr, attr=P.attribute, str=P.String, proto=P.setPrototypeOf;
    const owners=new P.WeakMap(), collections=new P.WeakMap();
    function prop(p,k,get,set){
        share(p,k,{__proto__:null,get,set,enumerable:true,configurable:true});
    }
    function method(p,k,value){
        share(p,k,{__proto__:null,value,enumerable:true,configurable:true,writable:true});
    }
    function expose(k,value){
        share(P.global,k,{__proto__:null,value,configurable:true,writable:true});
    }
    function reflect(p,k,tag,boolean=false){
        const name=P.lower(k);
        prop(p,k,function(){
            receiver(this,tag);
            return boolean?get(this,name)!==null:get(this,name)??"";
        },function(v){
            receiver(this,tag);
            if(boolean)C.toggle(this,name,!!v);else attr(this,name,v);
        });
    }
    function live(p,k,kind,tag,convert){
        const cache=new P.WeakMap();
        function fetch(el){
            receiver(el,tag);
            let l=read(cache,el);
            if(!l){
                l=list(el,kind);
                if(convert)l=convert(l,el);
                save(cache,el,l);
            }
            return l;
        }
        prop(p,k,function(){return fetch(this)});
        return fetch;
    }
    class HTMLOptionsCollection {
        constructor(){throw new Invalid("Illegal constructor")}
        get length(){
            receiver(read(owners,this),"select");
            return C.lengthOf(read(collections,this));
        }
        set length(n){C.setLength(read(owners,this),n)}
        get selectedIndex(){return C.selectIndex(read(owners,this))}
        set selectedIndex(n){C.setIndexValue(read(owners,this),n)}
        add(e,before){C.add(read(owners,this),e,before)}
        remove(i){
            const s=read(owners,this);
            receiver(s,"select");
            if(!arguments.length)throw new Invalid("Missing index");
            C.removeAt(s,i);
        }
    }
    class RadioNodeList {
        constructor(){throw new Invalid("Illegal constructor")}
        get value(){return radio(this)}
        set value(v){radio(this,v)}
    }
    function controls(f,k){
        receiver(f,"form");
        if(!k)return null;
        const matches=list(f,9,k);
        return C.nodeLength(matches)<2?C.nodeItem(matches,0):proto(matches,RadioNodeList.prototype);
    }
    class HTMLFormControlsCollection {
        constructor(){throw new Invalid("Illegal constructor")}
        namedItem(k){
            const f=read(owners,this);
            receiver(f,"form");
            if(!arguments.length)throw new Invalid("Missing control name");
            return controls(f,str(k));
        }
    }
    // Link the private classes to the original prototypes without
    // evaluating a superclass expression against a public constructor.
    function inherit(cls,base,parent){
        proto(cls.prototype,parent);
        proto(cls,base);
    }
    inherit(HTMLOptionsCollection,C.HTMLCollection,C.H);
    inherit(HTMLFormControlsCollection,C.HTMLCollection,C.H);
    inherit(RadioNodeList,C.NodeList,C.L);

    function specialized(l,el,options){
        const target=P.create(options?HTMLOptionsCollection.prototype:HTMLFormControlsCollection.prototype);
        const named=k=>options?C.named(l,k):controls(el,k);
        const visible=(t,k)=>typeof k==="string"&&!C.has(t,k)&&C.has(l,k);
        const p=new P.Proxy(target,{__proto__:null,
            get(t,k,r){
                if(C.numeric(k))return l[k];
                if(typeof k==="symbol"||C.has(t,k))return P.reflectGet(t,k,r);
                return named(k)??undefined;
            },
            has(t,k){
                if(C.numeric(k))return C.has(l,k);
                return C.has(t,k)||(typeof k==="string"&&C.has(l,k));
            },
            set(t,k,v,r){
                if(C.numeric(k))return options&&setIndex(el,k>>>0,v);
                return !visible(t,k)&&P.reflectSet(t,k,v,r);
            },
            ownKeys(t){
                // Only real expandos live on t. Do not fetch a wrapper
                // for every option just to count its indices.
                const out=proto([],null),all=P.reflectOwnKeys(l);
                const skip=P.create(null);
                for(let i=0;i<all.length;++i){
                    const k=all[i];
                    if(C.numeric(k)||!C.has(t,k))out[out.length]=k;
                }
                const extra=P.reflectOwnKeys(t);
                // A prototype lookup can install an expando while keys
                // are being gathered. Return every key exactly once.
                for(let i=0;i<extra.length;++i)skip[extra[i]]=true;
                let at=0;
                for(let i=0;i<out.length;++i)if(!skip[out[i]])out[at++]=out[i];
                out.length=at;
                for(let i=0;i<extra.length;++i)out[out.length]=extra[i];
                return out;
            },
            getOwnPropertyDescriptor(t,k){
                if(!C.numeric(k)){
                    if(visible(t,k)){
                        const value=named(k);
                        if(value!==null)return {__proto__:null,value,enumerable:false,writable:false,configurable:true};
                    }
                    const desc=P.getOwnPropertyDescriptor(t,k);
                    return desc&&proto(desc,null);
                }
                const value=C.item(l,k>>>0);
                if(value!==null)return {__proto__:null,value,writable:options,enumerable:true,configurable:true};
            },
            defineProperty(t,k,desc){
                proto(desc,null);
                if(!C.numeric(k))return !visible(t,k)&&P.reflectDefineProperty(t,k,desc);
                // Reject incompatible descriptors before changing the DOM.
                if(!options||!P.hasOwn(desc,"value")||desc.configurable===false||
                    desc.enumerable===false||desc.writable===false)return false;
                return setIndex(el,k>>>0,desc.value);
            },
            deleteProperty(t,k){
                return C.numeric(k)?!C.has(l,k):!visible(t,k)&&P.reflectDeleteProperty(t,k);
            },
            preventExtensions(){return false}
        });
        save(owners,p,el);save(collections,p,l);alias(p,l);return p;
    }
    const options=live(C.sel,"options",1,"select",(l,s)=>specialized(l,s,true));
    const elements=live(C.form,"elements",0,"form",(l,f)=>specialized(l,f,false));
    live(C.sel,"selectedOptions",7,"select");
    live(C.datalist,"options",8,"datalist");
    expose("HTMLOptionsCollection",HTMLOptionsCollection);
    expose("RadioNodeList",RadioNodeList);
    expose("HTMLFormControlsCollection",HTMLFormControlsCollection);
    method(C.sel,"item",function(i){
        receiver(this,"select");
        if(!arguments.length)throw new Invalid("Missing index");
        return C.item(options(this),i);
    });
    method(C.sel,"namedItem",function(k){
        receiver(this,"select");
        if(!arguments.length)throw new Invalid("Missing name");
        return C.named(options(this),k);
    });
    reflect(C.group,"label","optgroup");
    reflect(C.group,"disabled","optgroup",true);
    function Option(text="",value,defaultSelected=false,selected=false){
        if(!new.target)throw new Invalid("Option requires new");
        if(typeof text==="symbol")throw new Invalid("Expected option text");
        text=str(text);
        if(typeof value==="symbol")throw new Invalid("Expected option value");
        if(value!==undefined)value=str(value);
        const o=P.createElement(P.page,"option");
        C.setText(o,text);
        if(value!==undefined)C.setValue(o,value);
        C.toggle(o,"selected",!!defaultSelected);
        C.setSelected(o,selected);
        return o;
    }
    P.defineProperty(Option,"prototype",{__proto__:null,value:C.opt});
    expose("Option",Option);

    reflect(C.time,"dateTime","time");
    reflect(C.data,"value","data");
    live(C.progress,"labels",2,"progress");
    live(C.meter,"labels",2,"meter");
    function progressNumber(el,key){
        const match=P.regexpExec(/^[\t\n\f\r ]*([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)/,get(el,key)??"");
        return match?+match[1]:NaN;
    }
    function maximum(el){
        const n=progressNumber(el,"max");
        return n>0&&P.isFinite(n)?n:1;
    }
    function value(el,max){
        const n=progressNumber(el,"value");
        return n>0&&P.isFinite(n)?n<max?n:max:0;
    }
    function setter(name){
        return function(v){
            receiver(this,"progress");
            const n=+v;
            if(!P.isFinite(n))throw new Invalid("Expected finite number");
            attr(this,name,n);
        };
    }
    prop(C.progress,"max",function(){
        receiver(this,"progress");
        return maximum(this);
    },setter("max"));
    prop(C.progress,"value",function(){
        receiver(this,"progress");
        return value(this,maximum(this));
    },setter("value"));
    prop(C.progress,"position",function(){
        receiver(this,"progress");
        if(get(this,"value")===null)return -1;
        const max=maximum(this);
        return value(this,max)/max;
    });
    function meterNumber(el,k,fallback){
        const match=P.regexpExec(/^[\t\n\f\r ]*([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)/,get(el,k)??"");
        const n=match?+match[1]:NaN;
        return P.isFinite(n)?n:fallback;
    }
    function meterField(key){
        prop(C.meter,key,function(){
            receiver(this,"meter");
            const min=meterNumber(this,"min",0);
            if(key==="min")return min;
            const upper=meterNumber(this,"max",1),max=upper<min?min:upper;
            if(key==="max")return max;
            const clamp=n=>n<min?min:n>max?max:n;
            if(key==="value")return clamp(meterNumber(this,key,0));
            if(key==="optimum")return clamp(meterNumber(this,key,min/2+max/2));
            const low=clamp(meterNumber(this,"low",min));
            if(key==="low")return low;
            const high=meterNumber(this,"high",max);
            return high<low?low:high>max?max:high;
        },function(value){
            receiver(this,"meter");
            const n=+value;
            if(!P.isFinite(n))throw new Invalid("Expected finite number");
            attr(this,key,n);
        });
    }
    meterField("min");meterField("max");meterField("low");
    meterField("high");meterField("optimum");meterField("value");
    return P.freeze({__proto__:null,setIndex,lookup(el,key,isSelect){
        // The prototype of a prototype, or an object made from one, has no named properties.
        try{receiver(el,isSelect?"select":"form")}catch{return undefined}
        const l=isSelect?options(el):elements(el);
        if(C.numeric(key))return l[key];
        return (isSelect?C.named(l,key):controls(el,key))??undefined;
    }});
})
