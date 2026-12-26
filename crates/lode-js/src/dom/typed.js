// CSS Typed OM. Property grammar and token boundaries come from lode-css. All style writes
// still use the inline declaration, including its mutation and policy checks.
// `accepted(name, value)` is the text of a value as a declaration keeps it, `null` for one it
// does not take; `parts` splits a list at its commas; `tokens` gives four entries for each token;
// `longhands` how many properties a name sets; `computed` the computed value of an element.
(function(P,share,accepted,parts,tokens,longhands,computed,numericBinding,extraBinding){
    "use strict";
    const get=P.weakMapGet,set=P.weakMapSet,def=P.defineProperty,str=P.String;
    const fail=()=>{throw new P.TypeError("Invalid or incompatible CSS value")};
    const limit=()=>{throw new P.DOMException("Typed OM limit","QuotaExceededError")};
    const expose=c=>share(P.global,c.name,{__proto__:null,value:c,writable:true,configurable:true});
    function put(o,i,value){def(o,i,{__proto__:null,value,writable:true,enumerable:true,configurable:true})}
    // How each value is written, by its brand.
    const writers=new P.WeakMap(),constructible=new P.WeakMap();
    const brand=(value,writer)=>set(writers,value,writer),branded=v=>get(writers,v);
    const serialize=v=>(get(writers,v)??fail())(v);
    const raw=new P.WeakMap(),keywords=new P.WeakMap();
    const rawText=v=>get(raw,v).text;
    const keywordText=v=>P.escapeIdentifier(get(keywords,v));
    function keyword(target,value){
        value=str(value);
        if(!value)fail();
        if(value.length>4096)limit();
        set(keywords,target,value);
        brand(target,keywordText);
        return target;
    }
    class CSSStyleValue{
        constructor(){
            // No construction key is passed to a changeable superclass.
            let c=new.target;
            while(!get(constructible,c)){
                if(!c||c===CSSStyleValue)fail();
                c=P.getPrototypeOf(c);
            }
        }
        static parse(property,text){return parseList(str(property),str(text))[0]}
        static parseAll(property,text){return parseList(str(property),str(text))}
        toString(){return serialize(this)}
    }
    class CSSKeywordValue extends CSSStyleValue{
        constructor(value){super();if(!arguments.length)fail();keyword(this,value)}
        get value(){return get(keywords,this)??fail()}
        set value(v){if(get(keywords,this)===undefined)fail();keyword(this,v)}
    }
    set(constructible,CSSKeywordValue,true);
    expose(CSSStyleValue);expose(CSSKeywordValue);
    const named=s=>keyword(P.create(CSSKeywordValue.prototype),s);
    const base={__proto__:null,CSSStyleValue,put,expose,fail,limit,brand,branded,serialize,tokens,named,
        keyword:v=>get(keywords,v),
        constructs:C=>set(constructible,C,true),
        // With indexes, and so with the methods of arrays.
        indexed(C){
            const names=P.keys(P.arrayMethods);
            for(let i=0;i<names.length;i++)def(C.prototype,names[i],{__proto__:null,
                value:P.arrayMethods[names[i]],writable:true,enumerable:true,configurable:true});
            base.iterates(C,"values");
        },
        iterates(C,name){
            def(C.prototype,P.iterator,{__proto__:null,writable:true,configurable:true,
                value:P.getOwnPropertyDescriptor(C.prototype,name).value});
        }};
    const numbers=numericBinding(P,share,base);
    const extra=extraBinding(P,share,base,numbers);

    const custom=k=>k[0]==="-"&&k[1]==="-";
    const among=(names,k)=>P.indexString(" "+names+" "," "+k+" ")>=0;
    // The properties whose grammar is a list, with commas.
    const LISTS="animation-name animation-duration animation-timing-function animation-delay animation-iteration-count animation-direction animation-fill-mode animation-play-state animation-composition animation-timeline animation-range-start animation-range-end background-attachment background-blend-mode background-clip background-image background-origin background-position background-position-x background-position-y background-repeat background-size box-shadow font-family mask-clip mask-composite mask-image mask-mode mask-origin mask-position mask-repeat mask-size scroll-timeline-axis scroll-timeline-name text-shadow transition-behavior transition-delay transition-duration transition-property transition-timing-function view-timeline-axis view-timeline-inset view-timeline-name will-change";
    // A name in these is one the page chose, or a colour: only the words given are keywords.
    const NAMES={__proto__:null,"counter-increment":"none","counter-reset":"none","counter-set":"none",
        "font-palette":"normal light dark","transition-property":"none","will-change":"auto",
        "vertical-align":"",
        "font-family":"serif sans-serif monospace cursive fantasy system-ui ui-serif ui-sans-serif ui-monospace ui-rounded math emoji fangsong",
        fill:"none currentcolor context-fill context-stroke",stroke:"none currentcolor context-fill context-stroke"};
    // The computed value of these has more parts than Typed OM has a value for.
    const PARTS="border-top-left-radius border-top-right-radius border-bottom-left-radius border-bottom-right-radius border-image-outset border-image-repeat border-image-slice border-image-width column-rule-style column-rule-width scroll-snap-align";
    const WIDE="initial inherit unset revert revert-layer";
    const wide=s=>among(WIDE,P.lower(s));
    const known=new P.Map();
    // The name as a declaration has it, for a property that there is.
    function property(k){
        k=str(k);
        if(custom(k)){if(k.length<3)fail();return k}
        k=P.lower(k);
        let found=P.mapGet(known,k);
        if(found===undefined){found=accepted(k,"inherit")!==null;P.mapSet(known,k,found)}
        return found?k:fail();
    }
    const references=s=>P.regexpExec(/(?:^|[^-\w])(?:var|env|attr)\(/i,s);
    function plain(k,s){
        const result=P.create(CSSStyleValue.prototype);
        set(raw,result,{__proto__:null,text:s,property:k});
        brand(result,rawText);
        return result;
    }
    // "Reify" one value of a property.
    function typed(k,v){
        if(custom(k)||references(v))return extra.unparsed(tokens(v));
        const s=P.trim(v);
        const word=s.length<=4096&&P.regexpExec(/^-?[a-zA-Z_][-\w]*$/,s);
        if(word&&wide(s))return named(s);
        if(longhands(k)>1)return plain(k,s);
        if(k==="transform"&&P.lower(s)!=="none")return extra.transforms(tokens(s))??plain(k,s);
        const names=NAMES[k]??(P.regexpExec(/color$/,k)?"auto currentcolor":undefined);
        if(word)return names===undefined||among(names,P.lower(s))?named(s):plain(k,s);
        if(names==="")return plain(k,s);
        if(P.regexpExec(/(?:image|source|^shape-outside)$/,k)&&
            P.regexpExec(/^(?:url|(?:-webkit-)?(?:repeating-)?(?:linear|radial|conic)-gradient|(?:-webkit-)?image-set|cross-fade)\(/i,s))
            return extra.image(s);
        // Only what starts as a number or a math function can be one.
        if(P.regexpExec(/^(?:[-+.\d]|calc\(|min\(|max\(|clamp\()/i,s)){
            const number=numbers.reify(s);
            if(number)return number;
        }
        return plain(k,s);
    }
    function many(k,v){
        if(!v)return [];
        if(v.length>65536)limit();
        if(P.indexString(v,",")<0||!among(LISTS,k)||references(v))return [typed(k,v)];
        const items=parts(v,false),result=[];
        if(!items)limit();
        for(let i=0;i<items.length;i++)put(result,i,typed(k,items[i]));
        return result;
    }
    function parseList(k,v){
        k=property(k);
        if(v.length>65536)limit();
        const text=P.trim(v)?accepted(k,v):null;
        return many(k,text||fail());
    }

    // What `write` puts in a declaration for one value given by the page.
    function written(k,v,alone){
        if(branded(v)===undefined){
            const s=str(v);
            if(s.length>65536)limit();
            if(!alone&&(references(s)||wide(P.trim(s))))fail();
            return P.trim(s)&&accepted(k,s)!==null?s:fail();
        }
        const s=serialize(v),of=get(raw,v);
        if(of&&of.property!==k)fail();
        if(!alone&&(extra.isUnparsed(v)||wide(s)))fail();
        if(custom(k))return s;
        const e=numbers.unit(v);
        // One value does not say what every property of a shorthand is.
        if(numbers.entry(v)&&longhands(k)>1)fail();
        // The number 0 is no length.
        if(e&&e.value===0&&e.u.type==="number"&&accepted(k,"calc(0)")===null)fail();
        if(!s)fail();
        if(accepted(k,s)!==null)return s;
        // A number outside the range of the property: `calc()` clamps it.
        const inside=e?"calc("+s+")":"";
        return inside&&accepted(k,inside)!==null?inside:fail();
    }
    const maps=new P.WeakMap(),inline=new P.WeakMap(),shown=new P.WeakMap();
    const entry=self=>get(maps,self)??fail();
    function read(s,k){
        if(!s.element)return s.d.getPropertyValue(k);
        const v=computed(s.element,k);
        // A percentage out of range is clamped when it is computed, not when it is read.
        return P.regexpExec(/^-[\d.]+%$/,v)&&accepted(k,v)===null?"0%":v;
    }
    // The values of the property `k` of a map.
    function all(s,k){
        const v=read(s,k);
        return v&&s.element&&among(PARTS,k)?[plain(k,v)]:many(k,v);
    }
    // The properties a map has, in its order: for computed values by name, `-webkit-` ones last.
    function names(s){
        const out=[];
        if(!s.element){for(let i=0,n=s.d.length;i<n;i++)put(out,i,s.d.item(i));return out}
        for(let i=0,n=P.computedSize(s.d);i<n;i++)put(out,i,P.computedItem(s.d,i));
        return P.sort(out,(a,b)=>(a[0]==="-")===(b[0]==="-")?a<b?-1:a>b?1:0:a[0]==="-"?1:-1);
    }
    function editable(self){
        const s=entry(self);
        return s.element?fail():s.d;
    }
    function write(self,k,values,append){
        const d=editable(self);
        k=property(k);
        const spaced=k==="filter"||k==="backdrop-filter";
        const list=!custom(k)&&(append&&spaced||among(LISTS,k)),n=values.length;
        if(n>256)limit();
        if(append?!list:n<1||n>1&&!list)fail();
        if(!n)return;
        let text=append?d.getPropertyValue(k):"";
        if(text&&(references(text)||wide(text)||spaced&&P.lower(text)==="none"))fail();
        for(let i=0;i<n;i++){
            const part=written(k,values[i],!append&&n===1);
            if(text.length+part.length>65500)limit();
            text+=(text?spaced?" ":", ":"")+part;
        }
        // Repeated append() calls must not commit a value that the reader would then reject.
        if(list&&P.indexString(text,",")>=0&&!parts(text,false))limit();
        if(!custom(k)&&accepted(k,text)===null)fail();
        d.setProperty(k,text);
    }
    class StylePropertyMapReadOnly{
        constructor(){fail()}
        get size(){return names(entry(this)).length}
        get(property_){const s=entry(this),k=property(property_);return all(s,k)[0]}
        getAll(property_){const s=entry(this),k=property(property_);return all(s,k)}
        has(property_){return !!read(entry(this),property(property_))}
        *entries(){const s=entry(this),keys=names(s);for(let i=0;i<keys.length;i++)yield [keys[i],all(s,keys[i])]}
        *keys(){const keys=names(entry(this));for(let i=0;i<keys.length;i++)yield keys[i]}
        *values(){const s=entry(this),keys=names(s);for(let i=0;i<keys.length;i++)yield all(s,keys[i])}
        forEach(callback,receiver=undefined){
            const s=entry(this),keys=names(s);
            if(typeof callback!=="function")fail();
            for(let i=0;i<keys.length;i++)P.reflectApply(callback,receiver,[all(s,keys[i]),keys[i],this]);
        }
    }
    base.iterates(StylePropertyMapReadOnly,"entries");
    class StylePropertyMap extends StylePropertyMapReadOnly{
        set(property,...values){write(this,property,values,false)}
        append(property,...values){write(this,property,values,true)}
        delete(property_){const d=editable(this);d.removeProperty(property(property_))}
        clear(){editable(this).cssText=""}
    }
    // The one map of an element's style attribute or of a style rule (`key`), or of the computed
    // values of an element.
    function map(cache,key,C,make){
        let result=get(cache,key);
        if(!result){
            const s=make();
            result=P.create(C.prototype);
            set(maps,result,s);
            set(cache,key,result);
        }
        return result;
    }
    const declared=(key,style)=>map(inline,key,StylePropertyMap,()=>({__proto__:null,d:typeof style==="function"?style(key):style}));
    expose(StylePropertyMap);expose(StylePropertyMapReadOnly);
    share(P.ElementPrototype,"attributeStyleMap",{__proto__:null,configurable:true,enumerable:true,
        get:P.getOwnPropertyDescriptor({get attributeStyleMap(){return declared(this,P.styleOf)}},"attributeStyleMap").get});
    share(P.ElementPrototype,"computedStyleMap",{__proto__:null,configurable:true,writable:true,enumerable:true,
        value:({computedStyleMap(){
            const d=P.computedStyle(this);
            return map(shown,this,StylePropertyMapReadOnly,()=>({__proto__:null,d,element:this}));
        }}).computedStyleMap});
    return {__proto__:null,declared};
})
