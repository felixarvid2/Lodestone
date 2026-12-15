// Typed OM subset. Property grammar and computed text stay in lode-css.
(function(valid){
    "use strict";
    // Private collections are used only through methods taken before any page script.
    const mapGet=Function.call.bind(Map.prototype.get),mapSet=Function.call.bind(Map.prototype.set),mapHas=Function.call.bind(Map.prototype.has),mapDelete=Function.call.bind(Map.prototype.delete);
    const weakGet=Function.call.bind(WeakMap.prototype.get),weakSet=Function.call.bind(WeakMap.prototype.set),weakHas=Function.call.bind(WeakMap.prototype.has);
    const mapValues=Function.call.bind(Map.prototype.values),mapNext=Function.call.bind(Object.getPrototypeOf(new Map().values()).next);
    const exec=Function.call.bind(RegExp.prototype.exec);
    const getProto=Object.getPrototypeOf,setProto=Object.setPrototypeOf;
    // The unit whose factor is 1 for `type` (the canonical one), if any.
    function canonical(type){
        const it=mapValues(units);
        for(let r=mapNext(it);!r.done;r=mapNext(it))if(r.value.type===type&&r.value.factor===1)return r.value.unit;
    }
    // Derived classes construct without the key: `super(...)` calls whatever the page made the
    // parent, so nothing secret is passed up. The base accepts them by their class chain.
    function ours(target){
        for(let c=target;c!==null&&c!==undefined;c=getProto(c))if(c===CSSKeywordValue||c===CSSNumericValue)return true;
        return false;
    }
    const def=Object.defineProperty,str=String,css=globalThis.CSS??{},token={},slots=new WeakMap(),units=new Map();
    // Keep unit magnitudes separate from the immutable expression cost.
    // Page code can move a value between prototypes or borrow a setter.
    const magnitudes=new WeakMap(), costs=new WeakMap(), freeze=Object.freeze;
    const integer=Number.isSafeInteger, isFiniteNumber=Number.isFinite, numeric=Number, MakeMap=Map;
    const fail=()=>{throw new TypeError("Invalid or incompatible CSS value")};
    const limit=()=>{throw new DOMException("Typed OM limit","QuotaExceededError")};
    const finite=v=>{v=numeric(v);if(!isFiniteNumber(v))fail();return v};
    for(const [type,table] of Object.entries({
        length:{px:1,in:96,cm:96/2.54,mm:96/25.4,Q:96/101.6,pt:96/72,pc:16},
        angle:{deg:1,grad:.9,turn:360,rad:180/Math.PI},
        time:{s:1,ms:.001},frequency:{Hz:1,kHz:1000},resolution:{dppx:1,dpi:1/96,dpcm:2.54/96}
    }))for(const [unit,factor] of Object.entries(table))mapSet(units,unit.toLowerCase(),{type,unit,factor});
    for(const unit of ("number percent em rem ex rex ch rch cap rcap ic ric lh rlh fr vw vh vi vb vmin vmax "+
        "svw svh svi svb svmin svmax lvw lvh lvi lvb lvmin lvmax dvw dvh dvi dvb dvmin dvmax cqw cqh cqi cqb cqmin cqmax").split(" "))
        mapSet(units,unit,{type:unit,unit,factor:1});
    const spec=u=>mapGet(units,str(u).toLowerCase())??fail();
    const num=x=>weakHas(magnitudes,x)||weakHas(costs,x)?x:new CSSUnitValue(x,"number");
    class CSSStyleValue{
        constructor(t,text){if(t!==token&&!ours(new.target))fail();weakSet(slots,this,t===token?text:undefined)}
        static parse(k,v){
            k=str(k);v=str(v);
            if(!valid(k,v))throw new DOMException("Invalid declaration","SyntaxError");
            return typed(k,v);
        }
        static parseAll(k,v){const typed=this.parse(k,v);return many(str(k),str(typed))}
        toString(){return weakGet(slots,this)}
    }
    class CSSKeywordValue extends CSSStyleValue{
        constructor(value){super();this.value=value}
        get value(){return weakGet(slots,this)}
        set value(v){v=str(v);if(!v)fail();if(v.length>4096)limit();weakSet(slots,this,v)}
    }
    class CSSNumericValue extends CSSStyleValue{
        to(unit){
            const want=spec(unit),[type,value]=evaluate(this);
            if(type!==want.type)fail();
            return new CSSUnitValue(value/want.factor,want.unit);
        }
        toSum(...wanted){
            if(wanted.length>32)limit();
            const groups=new MakeMap();
            for(const u of wanted){const v=spec(u);if(mapHas(groups,v.type))fail();mapSet(groups,v.type,new CSSUnitValue(0,u))}
            const parts=this instanceof CSSMathSum?this.values:[this];
            for(const p of parts){
                const [type,x]=evaluate(p);
                if(!mapHas(groups,type)){
                    if(wanted.length)fail();
                    const unit=canonical(type);
                    mapSet(groups,type,new CSSUnitValue(0,unit??fail()));
                }
                const target=mapGet(groups,type);
                target.value+=x/spec(target.unit).factor;
            }
            const result=[];
            for(const it=mapValues(groups);;){const entry=mapNext(it);if(entry.done)break;result.push(entry.value)}
            return new CSSMathSum(...result);
        }
        add(...v){return new CSSMathSum(this,...v)}
        sub(...v){return new CSSMathSum(this,...v.map(x=>new CSSMathNegate(x)))}
        mul(...v){return new CSSMathProduct(this,...v)}
        div(...v){return new CSSMathProduct(this,...v.map(x=>new CSSMathInvert(x)))}
        min(...v){return new CSSMathMin(this,...v)}
        max(...v){return new CSSMathMax(this,...v)}
    }
    class CSSUnitValue extends CSSNumericValue{
        constructor(value,unit){super();def(this,"unit",{__proto__:null,value:spec(unit).unit});weakSet(magnitudes,this,finite(value))}
        get value(){if(!weakHas(magnitudes,this))fail();return weakGet(magnitudes,this)}
        set value(v){if(!weakHas(magnitudes,this))fail();weakSet(magnitudes,this,finite(v))}
        toString(){return str(this.value)+(this.unit==="percent"?"%":this.unit==="number"?"":this.unit)}
    }
    function evaluate(t){
        if(weakHas(magnitudes,t)){const u=spec(t.unit);return [u.type,weakGet(magnitudes,t)*u.factor]}
        if(!weakHas(costs,t))fail();
        const a=t.values.map(evaluate);
        if(t.operator==="product"){
            let type="number",out=1;
            for(const [u,v] of a){if(u!=="number"){if(type!=="number")fail();type=u}out*=v}
            return [type,finite(out)];
        }
        const type=a[0][0],v=a.map(([u,x])=>u===type?x:fail());
        switch(t.operator){
            case "sum":return [type,v.reduce((a,b)=>a+b)];
            case "negate":return [type,-v[0]];
            case "invert":return type==="number"?[type,finite(1/v[0])]:fail();
            case "min":return [type,Math.min(...v)];
            case "max":return [type,Math.max(...v)];
            case "clamp":return [type,Math.max(v[0],Math.min(v[1],v[2]))];
            default:fail();
        }
    }
    class CSSMathValue extends CSSNumericValue{
        constructor(op,values){
            super();
            const n=values.length;
            if(!integer(n)||n<1)fail();
            if(n>32)limit();
            const a=[];
            let size=1;
            for(let i=0;i<n;i++){
                const v=num(values[i]);
                size+=weakGet(costs,v)??1;
                if(size>128)limit();
                def(a,i,{__proto__:null,value:v,enumerable:true});
            }
            weakSet(costs,this,size);
            def(this,"operator",{__proto__:null,value:op});def(this,"values",{__proto__:null,value:freeze(a)});
        }
        toString(){
            const a=this.values,op=this.operator;
            if(op==="sum"||op==="product")return "calc("+a.join(op==="sum"?" + ":" * ")+")";
            if(op==="negate"||op==="invert")return "calc("+(op==="negate"?"-1 * ":"1 / ")+a[0]+")";
            return op+"("+a.join(", ")+")";
        }
    }
    class CSSMathSum extends CSSMathValue{constructor(...a){super("sum",a)}}
    class CSSMathProduct extends CSSMathValue{constructor(...a){super("product",a)}}
    class CSSMathMin extends CSSMathValue{constructor(...a){super("min",a)}}
    class CSSMathMax extends CSSMathValue{constructor(...a){super("max",a)}}
    class CSSMathNegate extends CSSMathValue{constructor(v){super("negate",[v])}get value(){return this.values[0]}}
    class CSSMathInvert extends CSSMathValue{constructor(v){super("invert",[v])}get value(){return this.values[0]}}
    class CSSMathClamp extends CSSMathValue{
        constructor(a,b,c){super("clamp",[a,b,c])}
        get lower(){return this.values[0]}get value(){return this.values[1]}get upper(){return this.values[2]}
    }
    function parse(v){
        const s=v.trim(), m=exec(/^([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)([a-zA-Z]*|%)$/,s);
        if(m){
            const unit=m[2]==="%"?"percent":m[2]||"number";
            if(mapHas(units,unit.toLowerCase()))return new CSSUnitValue(+m[1],unit);
        }
        if(exec(/^[-a-zA-Z_][\w-]*$/,s)&&s.length<=4096)return new CSSKeywordValue(s);
        return new CSSStyleValue(token,s);
    }
    function typed(k,v){
        if(k.startsWith("--")||exec(/var\(/i,v))return new CSSUnparsedValue([v]);
        if(k==="transform"&&v.trim()!=="none"){
            try{
                const parts=v.match(/[a-z][\w-]*\([^()]*\)/gi);
                if(parts&&parts.join("").replace(/\s/g,"")===v.replace(/\s/g,"")){
                    if(parts.length>256)limit();
                    return new CSSTransformValue(parts.map(t=>new CSSMatrixComponent(new DOMMatrix(t))));
                }
            }catch(e){if(e.name==="QuotaExceededError")throw e}
        }
        if(exec(/^\s*(url|(?:repeating-)?(?:linear|radial|conic)-gradient|image-set)\(/i,v))return new CSSImageValue(v);
        return parse(v);
    }
    function many(k,v){
        if(!v)return [];
        if(!v.includes(",")||exec(/["'()]/,v)||k.startsWith("--"))return [typed(k,v)];
        const parts=v.split(",",257);if(parts.length>256)limit();return parts.map(parse);
    }
    const decl=new WeakMap(),inline=new WeakMap(),computed=new WeakMap(),getComputed=getComputedStyle;
    class StylePropertyMapReadOnly{
        constructor(t,d){if(t!==token)fail();weakSet(decl,this,d)}
        get size(){return weakGet(decl,this).length}
        get(k){return this.getAll(k)[0]}
        getAll(k){return many(str(k),weakGet(decl,this).getPropertyValue(str(k)))}
        has(k){return !!weakGet(decl,this).getPropertyValue(str(k))}
        *keys(){const d=weakGet(decl,this);for(let i=0,n=d.length;i<n;i++)yield d.item(i)}
        *values(){for(const k of this.keys())yield this.getAll(k)}
        *entries(){for(const k of this.keys())yield [k,this.getAll(k)]}
        [Symbol.iterator](){return this.entries()}
        forEach(fn,thisArg){for(const [k,v] of this)fn.call(thisArg,v,k,this)}
    }
    class StylePropertyMap extends StylePropertyMapReadOnly{
        set(k,...values){
            if(!values.length)fail();if(values.length>256)limit();
            k=str(k);let text="";
            for(const v of values){
                const part=str(v);if(text.length+part.length>65536)limit();
                text+=(text?", ":"")+part;
            }
            if(!valid(k,text))fail();
            weakGet(decl,this).setProperty(k,text);
        }
        append(k,...v){
            k=str(k);const old=weakGet(decl,this).getPropertyValue(k);
            if(old)v.unshift(old);this.set(k,...v);
        }
        delete(k){weakGet(decl,this).removeProperty(k)}
        clear(){weakGet(decl,this).cssText=""}
    }
    def(Element.prototype,"attributeStyleMap",{__proto__:null,configurable:true,get(){
        // Made without a constructor call: StylePropertyMap's `super` is the page's to change.
        if(!weakHas(inline,this)){const map=setProto({},StylePropertyMap.prototype);weakSet(decl,map,this.style);weakSet(inline,this,map);}
        return weakGet(inline,this);
    }});
    def(Element.prototype,"computedStyleMap",{__proto__:null,configurable:true,writable:true,value:function(){
        if(!weakHas(computed,this))weakSet(computed,this,new StylePropertyMapReadOnly(token,getComputed(this)));
        return weakGet(computed,this);
    }});
    for(const {unit} of units.values())css[unit]=x=>new CSSUnitValue(x,unit);
    if(!globalThis.CSS)def(globalThis,"CSS",{__proto__:null,value:css,configurable:true,writable:true});
    for(const c of [CSSStyleValue,CSSKeywordValue,CSSNumericValue,CSSUnitValue,CSSMathValue,CSSMathSum,CSSMathProduct,
        CSSMathNegate,CSSMathInvert,CSSMathMin,CSSMathMax,CSSMathClamp,StylePropertyMap,StylePropertyMapReadOnly])
        def(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
})
