// Typed OM numeric operations. The operand list and its cost are immutable.
// A CSSUnitValue's magnitude can change, so conversions always read it afresh.
(function(P,share,base){
    "use strict";
    const {CSSStyleValue,put,fail,limit}=base;
    const get=P.weakMapGet,set=P.weakMapSet,def=P.defineProperty;
    const magnitudes=new P.WeakMap(),costs=new P.WeakMap();
    const units={__proto__:null},canonical={__proto__:null};
    function register(type,unit,factor){
        units[P.lower(unit)]={__proto__:null,type,unit,factor};
        if(factor===1)canonical[type]=unit;
        share(P.css,unit,{__proto__:null,configurable:true,writable:true,enumerable:true,
            value:x=>makeUnit(x,unit)});
    }
    register("length","px",1);
    register("length","in",96);
    register("length","cm",96/2.54);
    register("length","mm",96/25.4);
    register("length","Q",96/101.6);
    register("length","pt",96/72);
    register("length","pc",16);
    register("angle","deg",1);
    register("angle","grad",.9);
    register("angle","turn",360);
    register("angle","rad",180/P.PI);
    register("time","s",1);
    register("time","ms",.001);
    register("frequency","Hz",1);
    register("frequency","kHz",1000);
    register("resolution","dppx",1);
    register("resolution","dpi",1/96);
    register("resolution","dpcm",2.54/96);
    const relative=["number","percent","em","rem","ex","rex","ch","rch","cap","rcap","ic","ric","lh","rlh","fr","vw","vh","vi","vb","vmin","vmax","svw","svh","svi","svb","svmin","svmax","lvw","lvh","lvi","lvb","lvmin","lvmax","dvw","dvh","dvi","dvb","dvmin","dvmax","cqw","cqh","cqi","cqb","cqmin","cqmax"];
    for(let i=0;i<relative.length;i++)register(relative[i],relative[i],1);

    const finite=v=>{v=+v;if(!P.isFinite(v))fail();return v};
    const spec=u=>units[P.lower(P.String(u))]??fail();
    const cost=v=>get(costs,v)??(get(magnitudes,v)===undefined?0:1);
    const numeric=x=>cost(x)?x:makeUnit(x,"number");
    function initUnit(target,value,unit){
        const u=spec(unit);
        def(target,"unit",{__proto__:null,value:u.unit});
        set(magnitudes,target,finite(value));
        return target;
    }
    // Internal construction must not call a superclass replaced by the page.
    const makeUnit=(value,unit)=>initUnit(P.create(CSSUnitValue.prototype),value,unit);
    function initMath(target,operator,values){
        const n=values.length;
        if(!P.isSafeInteger(n)||n<1)fail();
        if(n>32)limit();
        const operands=[];
        let size=1;
        for(let i=0;i<n;i++){
            const v=numeric(values[i]);
            size+=cost(v);
            if(size>128)limit();
            put(operands,i,v);
        }
        set(costs,target,size);
        def(target,"operator",{__proto__:null,value:operator});
        def(target,"values",{__proto__:null,value:P.freeze(operands)});
        return target;
    }
    function math(C,op,values){return initMath(P.create(C.prototype),op,values)}
    function combine(self,C,op,values,inverse){
        if(!cost(self))fail();
        if(values.length>=32)limit();
        const a=[self];
        for(let i=0;i<values.length;i++){
            const v=numeric(values[i]);
            put(a,i+1,inverse?math(inverse,inverse===CSSMathNegate?"negate":"invert",[v]):v);
        }
        return math(C,op,a);
    }
    function magnitude(type,value){return {__proto__:null,type,value:finite(value)}}
    // A product can cancel matching dimensions (including converted units),
    // but a compound result is not convertible to one CSSUnitValue.
    function product(list){
        let value=1;
        const powers={__proto__:null};
        function factor(t,inverse){
            if(get(costs,t)){
                if(t.operator==="invert"){factor(t.values[0],!inverse);return}
                if(t.operator==="product"){
                    for(let i=0;i<t.values.length;i++)factor(t.values[i],inverse);
                    return;
                }
            }
            const v=evaluate(t);
            value=finite(inverse?value/v.value:value*v.value);
            if(v.type!=="number")powers[v.type]=(powers[v.type]??0)+(inverse?-1:1);
        }
        for(let i=0;i<list.length;i++)factor(list[i],false);
        const keys=P.keys(powers);
        let type="number";
        for(let i=0;i<keys.length;i++){
            const name=keys[i],n=powers[name];
            if(!n)continue;
            if(n!==1||type!=="number")fail();
            type=name;
        }
        return magnitude(type,value);
    }
    function evaluate(t){
        const raw=get(magnitudes,t);
        if(raw!==undefined){const u=spec(t.unit);return magnitude(u.type,raw*u.factor)}
        if(!get(costs,t))fail();
        const a=t.values,op=t.operator;
        if(op==="product")return product(a);
        const first=evaluate(a[0]),type=first.type;
        let value=first.value;
        if(op==="negate")return magnitude(type,-value);
        if(op==="invert")return type==="number"?magnitude(type,1/value):fail();
        if(op!=="sum"&&op!=="min"&&op!=="max"&&op!=="clamp")fail();
        for(let i=1;i<a.length;i++){
            const item=evaluate(a[i]),x=item.value;
            if(item.type!==type)fail();
            if(op==="sum")value=finite(value+x);
            else if(op==="min")value=x<value?x:value;
            else if(op==="max")value=x>value?x:value;
            else if(i===1)value=x;
            else {if(x<value)value=x;if(value<first.value)value=first.value}
        }
        return magnitude(type,value);
    }
    function sum(self,wanted){
        if(wanted.length>32)limit();
        const groups={__proto__:null},order=[];
        function addGroup(u){
            if(order.length>=32)limit();
            if(groups[u.type])fail();
            put(order,order.length,u);
            groups[u.type]={__proto__:null,value:0};
        }
        for(let i=0;i<wanted.length;i++)addGroup(spec(wanted[i]));
        function collect(t,sign){
            if(get(costs,t)){
                if(t.operator==="sum"){
                    for(let i=0;i<t.values.length;i++)collect(t.values[i],sign);
                    return;
                }
                if(t.operator==="negate"){collect(t.values[0],-sign);return}
            }
            const {type,value}=evaluate(t);
            if(!groups[type]){
                if(wanted.length)fail();
                addGroup(spec(canonical[type]));
            }
            groups[type].value=finite(groups[type].value+sign*value);
        }
        collect(self,1);
        const result=[];
        for(let i=0;i<order.length;i++){
            const u=order[i];
            put(result,i,makeUnit(groups[u.type].value/u.factor,u.unit));
        }
        return math(CSSMathSum,"sum",result);
    }
    // Compare the expression tree itself. Equivalent conversions can still
    // have different units, operators or operand order.
    function equal(a,b){
        if(a===b)return true;
        const x=get(magnitudes,a),y=get(magnitudes,b);
        if(x!==undefined||y!==undefined)return x===y&&a.unit===b.unit;
        if(a.operator!==b.operator||a.values.length!==b.values.length)return false;
        for(let i=0;i<a.values.length;i++)if(!equal(a.values[i],b.values[i]))return false;
        return true;
    }
    function dimensions(t){
        const out={__proto__:null};
        if(get(magnitudes,t)!==undefined){
            const type=spec(t.unit).type;
            if(type!=="number"){
                const key=type==="fr"?"flex":type==="percent"||type==="angle"||type==="time"||
                    type==="frequency"||type==="resolution"?type:"length";
                out[key]=1;
            }
            return out;
        }
        if(!get(costs,t))fail();
        const op=t.operator,values=t.values;
        for(let i=0;i<values.length;i++){
            const item=dimensions(values[i]),keys=P.keys(item);
            const additive=i>0&&op!=="product";
            if(additive&&keys.length!==P.keys(out).length)fail();
            for(let j=0;j<keys.length;j++){
                const k=keys[j];
                if(additive){if(out[k]!==item[k])fail();continue}
                const power=(out[k]??0)+(op==="invert"?-item[k]:item[k]);
                if(power)out[k]=power;else delete out[k];
            }
        }
        return out;
    }
    class CSSNumericValue extends CSSStyleValue{
        type(){return {...dimensions(this)}}
        equals(...values){
            if(!cost(this))fail();
            let same=true;
            for(let i=0;i<values.length;i++)if(!equal(this,numeric(values[i])))same=false;
            return same;
        }
        to(unit){
            const want=spec(unit),v=evaluate(this);
            if(v.type!==want.type)fail();
            return makeUnit(v.value/want.factor,want.unit);
        }
        toSum(...wanted){return sum(this,wanted)}
        add(...v){return combine(this,CSSMathSum,"sum",v)}
        sub(...v){return combine(this,CSSMathSum,"sum",v,CSSMathNegate)}
        mul(...v){return combine(this,CSSMathProduct,"product",v)}
        div(...v){return combine(this,CSSMathProduct,"product",v,CSSMathInvert)}
        min(...v){return combine(this,CSSMathMin,"min",v)}
        max(...v){return combine(this,CSSMathMax,"max",v)}
    }
    class CSSUnitValue extends CSSNumericValue{
        constructor(value,unit){super();initUnit(this,value,unit)}
        get value(){return get(magnitudes,this)??fail()}
        set value(v){if(get(magnitudes,this)===undefined)fail();set(magnitudes,this,finite(v))}
        toString(){
            const v=get(magnitudes,this)??fail();
            return P.String(v)+(this.unit==="percent"?"%":this.unit==="number"?"":this.unit);
        }
    }
    class CSSMathValue extends CSSNumericValue{
        constructor(op,values){
            super();
            if(new.target===CSSMathValue)fail();
            initMath(this,op,values);
        }
        toString(){
            if(!get(costs,this))fail();
            const a=this.values,op=this.operator;
            if(op==="negate"||op==="invert"){
                const part=P.String(a[0]),prefix=op==="negate"?"calc(-1 * ":"calc(1 / ";
                if(part.length+prefix.length+1>65536)limit();
                return prefix+part+")";
            }
            const sep=op==="sum"?" + ":op==="product"?" * ":", ";
            let s=(op==="sum"||op==="product"?"calc":op)+"(";
            for(let i=0;i<a.length;i++){
                const part=P.String(a[i]);
                if(s.length+part.length+(i?sep.length:0)+1>65536)limit();
                s+=(i?sep:"")+part;
            }
            return s+")";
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
    const classes=[CSSNumericValue,CSSUnitValue,CSSMathValue,CSSMathSum,CSSMathProduct,
        CSSMathNegate,CSSMathInvert,CSSMathMin,CSSMathMax,CSSMathClamp];
    for(let i=0;i<classes.length;i++)base.expose(classes[i]);
    return {__proto__:null,CSSNumericValue,
        parse(value,unit){if(units[P.lower(unit)])return makeUnit(value,unit)}};
})
