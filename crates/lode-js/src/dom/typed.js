// Property grammar and list boundaries come from lode-css. All style writes
// still use the inline declaration, including its mutation and policy checks.
(function(P,share,valid,parts,numericBinding,extraBinding){
    "use strict";
    const get=P.weakMapGet,set=P.weakMapSet,def=P.defineProperty,str=P.String;
    const fail=()=>{throw new P.TypeError("Invalid or incompatible CSS value")};
    const limit=()=>{throw new P.DOMException("Typed OM limit","QuotaExceededError")};
    const expose=c=>share(P.global,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    function put(o,i,value){def(o,i,{__proto__:null,value,writable:true,enumerable:true,configurable:true})}
    const raw=new P.WeakMap(),keywords=new P.WeakMap();
    function keyword(target,value){
        value=str(value);
        if(!value)fail();
        if(value.length>4096)limit();
        set(keywords,target,value);
        return target;
    }
    class CSSStyleValue{
        constructor(){
            // No construction key is passed to a changeable superclass.
            let c=new.target;
            while(c!==CSSKeywordValue&&c!==numbers.CSSNumericValue){
                if(!c||c===CSSStyleValue)fail();
                c=P.getPrototypeOf(c);
            }
        }
        static parse(k,v){return parseList(str(k),str(v))[0]}
        static parseAll(k,v){return parseList(str(k),str(v))}
        toString(){return get(raw,this)??get(keywords,this)??fail()}
    }
    class CSSKeywordValue extends CSSStyleValue{
        constructor(value){super();keyword(this,value)}
        get value(){return get(keywords,this)??fail()}
        set value(v){if(get(keywords,this)===undefined)fail();keyword(this,v)}
    }
    expose(CSSStyleValue);expose(CSSKeywordValue);
    const base={__proto__:null,CSSStyleValue,put,expose,fail,limit};
    const numbers=numericBinding(P,share,base);
    const extra=extraBinding(P,share,base,numbers);

    const custom=k=>k[0]==="-"&&k[1]==="-";
    function typed(k,v){
        if(custom(k)||P.regexpExec(/var\(/i,v))return extra.unparsed(v);
        const s=P.trim(v);
        if(P.lower(k)==="transform"&&P.lower(s)!=="none"){
            const items=parts(s,true);
            if(!items)limit();
            if(items.length){
                const transform=extra.transforms(items);
                if(transform)return transform;
            }
        }
        if(P.regexpExec(/^(url|(?:repeating-)?(?:linear|radial|conic)-gradient|image-set)\(/i,s))
            return extra.image(s);
        const m=P.regexpExec(/^([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)([a-zA-Z]*|%)$/,s);
        if(m){
            const number=numbers.parse(+m[1],m[2]==="%"?"percent":m[2]||"number");
            if(number)return number;
        }
        if(s.length<=4096&&P.regexpExec(/^[-a-zA-Z_][\w-]*$/,s))
            return keyword(P.create(CSSKeywordValue.prototype),s);
        const result=P.create(CSSStyleValue.prototype);
        set(raw,result,s);
        return result;
    }
    function many(k,v){
        if(!v)return [];
        if(v.length>65536)limit();
        if(custom(k)||P.indexString(v,",")<0||P.regexpExec(/var\(/i,v))return [typed(k,v)];
        const items=parts(v,false),result=[];
        if(!items)limit();
        for(let i=0;i<items.length;i++)put(result,i,typed(k,items[i]));
        return result;
    }
    function parseList(k,v){
        if(v.length>65536)limit();
        if(!valid(k,v))throw new P.DOMException("Invalid declaration","SyntaxError");
        return many(k,v);
    }
    const decl=new P.WeakMap(),inline=new P.WeakMap(),computed=new P.WeakMap();
    const entry=self=>get(decl,self)??fail();
    const size=s=>s.readonly?P.computedSize(s.d):s.d.length;
    const item=(s,i)=>s.readonly?P.computedItem(s.d,i):s.d.item(i);
    const read=(s,k)=>s.readonly?P.computedGet(s.d,k):s.d.getPropertyValue(k);
    function editable(self){
        const s=entry(self);
        if(s.readonly)fail();
        return s.d;
    }
    function write(self,k,values,append){
        const d=editable(self);
        if(!values.length)fail();
        if(values.length>256)limit();
        k=str(k);
        let text=append?d.getPropertyValue(k):"";
        if(text&&values.length===256)limit();
        for(let i=0;i<values.length;i++){
            const part=str(values[i]),sep=text?", ":"";
            if(!part)fail();
            if(text.length+sep.length+part.length>65536)limit();
            text+=sep+part;
        }
        // Count existing list items too. Repeated append() calls must not
        // commit a value that the list reader would then reject.
        if(!custom(k)&&P.indexString(text,",")>=0&&!parts(text,false))limit();
        if(!valid(k,text))fail();
        d.setProperty(k,text);
    }
    class StylePropertyMapReadOnly{
        constructor(){fail()}
        get size(){return size(entry(this))}
        get(k){const s=entry(this);k=str(k);const v=read(s,k);return v?many(k,v)[0]:undefined}
        getAll(k){const s=entry(this);k=str(k);return many(k,read(s,k))}
        has(k){return !!read(entry(this),str(k))}
        *keys(){const s=entry(this);for(let i=0,n=size(s);i<n;i++)yield item(s,i)}
        *values(){
            const s=entry(this);
            for(let i=0,n=size(s);i<n;i++){const k=item(s,i);yield many(k,read(s,k))}
        }
        *entries(){
            const s=entry(this);
            for(let i=0,n=size(s);i<n;i++){const k=item(s,i);yield [k,many(k,read(s,k))]}
        }
        [P.iterator](){return entries(this)}
        forEach(fn,thisArg){
            const s=entry(this);
            if(typeof fn!=="function")fail();
            for(let i=0,n=size(s);i<n;i++){
                const k=item(s,i);
                P.reflectApply(fn,thisArg,[many(k,read(s,k)),k,this]);
            }
        }
    }
    const entries=P.uncurry(StylePropertyMapReadOnly.prototype.entries);
    class StylePropertyMap extends StylePropertyMapReadOnly{
        set(k,...values){write(this,k,values,false)}
        append(k,...values){write(this,k,values,true)}
        delete(k){editable(this).removeProperty(k)}
        clear(){editable(this).cssText=""}
    }
    function map(el,readonly){
        const cache=readonly?computed:inline,previous=get(cache,el);
        if(previous)return previous;
        const d=readonly?P.computedStyle(el):P.styleOf(el);
        const result=P.create(readonly?StylePropertyMapReadOnly.prototype:StylePropertyMap.prototype);
        set(decl,result,{__proto__:null,d,readonly});
        set(cache,el,result);
        return result;
    }
    expose(StylePropertyMap);expose(StylePropertyMapReadOnly);
    share(P.ElementPrototype,"attributeStyleMap",{__proto__:null,configurable:true,get(){return map(this,false)}});
    share(P.ElementPrototype,"computedStyleMap",{__proto__:null,configurable:true,writable:true,value:function(){return map(this,true)}});
})
