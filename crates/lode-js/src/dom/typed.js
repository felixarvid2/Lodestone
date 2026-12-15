// Typed OM subset. Property grammar and computed text stay in lode-css.
(function(valid){
    "use strict";
    const def=Object.defineProperty,str=String,css=globalThis.CSS??{},token={},slots=new WeakMap(),units=new Map();
    const fail=()=>{throw new TypeError("Invalid or incompatible CSS value")};
    const limit=()=>{throw new DOMException("Typed OM limit","QuotaExceededError")};
    const finite=v=>{v=Number(v);if(!Number.isFinite(v))fail();return v};
    for(const [type,table] of Object.entries({
        length:{px:1,in:96,cm:96/2.54,mm:96/25.4,Q:96/101.6,pt:96/72,pc:16},
        angle:{deg:1,grad:.9,turn:360,rad:180/Math.PI},
        time:{s:1,ms:.001},frequency:{Hz:1,kHz:1000},resolution:{dppx:1,dpi:1/96,dpcm:2.54/96}
    }))for(const [unit,factor] of Object.entries(table))units.set(unit.toLowerCase(),{type,unit,factor});
    for(const unit of ("number percent em rem ex rex ch rch cap rcap ic ric lh rlh fr vw vh vi vb vmin vmax "+
        "svw svh svi svb svmin svmax lvw lvh lvi lvb lvmin lvmax dvw dvh dvi dvb dvmin dvmax cqw cqh cqi cqb cqmin cqmax").split(" "))
        units.set(unit,{type:unit,unit,factor:1});
    const spec=u=>units.get(str(u).toLowerCase())??fail();
    const num=x=>x instanceof CSSNumericValue?x:new CSSUnitValue(x,"number");
    class CSSStyleValue{
        constructor(t,text){if(t!==token)fail();slots.set(this,text)}
        static parse(k,v){
            k=str(k);v=str(v);
            if(!valid(k,v))throw new DOMException("Invalid declaration","SyntaxError");
            return parse(v);
        }
        static parseAll(k,v){const typed=this.parse(k,v);return many(str(k),str(typed))}
        toString(){return slots.get(this)}
    }
    class CSSKeywordValue extends CSSStyleValue{
        constructor(value){super(token);this.value=value}
        get value(){return slots.get(this)}
        set value(v){v=str(v);if(!v)fail();if(v.length>4096)limit();slots.set(this,v)}
    }
    class CSSNumericValue extends CSSStyleValue{
        to(unit){
            const want=spec(unit),[type,value]=evaluate(this);
            if(type!==want.type)fail();
            return new CSSUnitValue(value/want.factor,want.unit);
        }
        toSum(...wanted){
            if(wanted.length>32)limit();
            const groups=new Map();
            for(const u of wanted){const v=spec(u);if(groups.has(v.type))fail();groups.set(v.type,new CSSUnitValue(0,u))}
            const parts=this instanceof CSSMathSum?this.values:[this];
            for(const p of parts){
                const [type,x]=evaluate(p);
                if(!groups.has(type)){
                    if(wanted.length)fail();
                    const unit=[...units.values()].find(u=>u.type===type&&u.factor===1)?.unit;
                    groups.set(type,new CSSUnitValue(0,unit??fail()));
                }
                const target=groups.get(type);
                target.value+=x/spec(target.unit).factor;
            }
            return new CSSMathSum(...groups.values());
        }
        add(...v){return new CSSMathSum(this,...v)}
        sub(...v){return new CSSMathSum(this,...v.map(x=>new CSSMathNegate(x)))}
        mul(...v){return new CSSMathProduct(this,...v)}
        div(...v){return new CSSMathProduct(this,...v.map(x=>new CSSMathInvert(x)))}
        min(...v){return new CSSMathMin(this,...v)}
        max(...v){return new CSSMathMax(this,...v)}
    }
    class CSSUnitValue extends CSSNumericValue{
        constructor(value,unit){super(token);def(this,"unit",{__proto__:null,value:spec(unit).unit});this.value=value}
        get value(){return slots.get(this)}
        set value(v){slots.set(this,finite(v))}
        toString(){return str(this.value)+(this.unit==="percent"?"%":this.unit==="number"?"":this.unit)}
    }
    function evaluate(t){
        if(t instanceof CSSUnitValue){const u=spec(t.unit);return [u.type,t.value*u.factor]}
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
            super(token);
            if(!values.length)fail();
            if(values.length>32)limit();
            const a=values.map(num);
            const size=1+a.reduce((n,x)=>n+(x instanceof CSSMathValue?slots.get(x):1),0);
            if(!Number.isFinite(size)||size>128)limit();
            slots.set(this,size);
            def(this,"operator",{__proto__:null,value:op});def(this,"values",{__proto__:null,value:Object.freeze(a)});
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
        const s=v.trim(), m=/^([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)([a-zA-Z]*|%)$/.exec(s);
        if(m){
            const unit=m[2]==="%"?"percent":m[2]||"number";
            if(units.has(unit.toLowerCase()))return new CSSUnitValue(+m[1],unit);
        }
        if(/^[-a-zA-Z_][\w-]*$/.test(s)&&s.length<=4096)return new CSSKeywordValue(s);
        return new CSSStyleValue(token,s);
    }
    function many(k,v){
        if(!v)return [];
        if(!v.includes(",")||/["'()]/.test(v)||k.startsWith("--"))return [parse(v)];
        const parts=v.split(",",257);if(parts.length>256)limit();return parts.map(parse);
    }
    const decl=new WeakMap(),inline=new WeakMap(),computed=new WeakMap(),getComputed=getComputedStyle;
    class StylePropertyMapReadOnly{
        constructor(t,d){if(t!==token)fail();decl.set(this,d)}
        get size(){return decl.get(this).length}
        get(k){return this.getAll(k)[0]}
        getAll(k){return many(str(k),decl.get(this).getPropertyValue(str(k)))}
        has(k){return !!decl.get(this).getPropertyValue(str(k))}
        *keys(){const d=decl.get(this);for(let i=0,n=d.length;i<n;i++)yield d.item(i)}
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
            decl.get(this).setProperty(k,text);
        }
        append(k,...v){
            k=str(k);const old=decl.get(this).getPropertyValue(k);
            if(old)v.unshift(old);this.set(k,...v);
        }
        delete(k){decl.get(this).removeProperty(k)}
        clear(){decl.get(this).cssText=""}
    }
    def(Element.prototype,"attributeStyleMap",{__proto__:null,configurable:true,get(){
        if(!inline.has(this))inline.set(this,new StylePropertyMap(token,this.style));
        return inline.get(this);
    }});
    def(Element.prototype,"computedStyleMap",{__proto__:null,configurable:true,writable:true,value:function(){
        if(!computed.has(this))computed.set(this,new StylePropertyMapReadOnly(token,getComputed(this)));
        return computed.get(this);
    }});
    for(const {unit} of units.values())css[unit]=x=>new CSSUnitValue(x,unit);
    if(!globalThis.CSS)def(globalThis,"CSS",{__proto__:null,value:css,configurable:true,writable:true});
    for(const c of [CSSStyleValue,CSSKeywordValue,CSSNumericValue,CSSUnitValue,CSSMathValue,CSSMathSum,CSSMathProduct,
        CSSMathNegate,CSSMathInvert,CSSMathMin,CSSMathMax,CSSMathClamp,StylePropertyMap,StylePropertyMapReadOnly])
        def(globalThis,c.name,{__proto__:null,value:c,writable:true,configurable:true});
})
