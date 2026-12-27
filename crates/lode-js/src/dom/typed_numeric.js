// Typed OM numeric values. The operands of a CSSMathValue never change, so their type is found
// once; the magnitude of a CSSUnitValue can change and is always read afresh.
(function(P,share,base){
    "use strict";
    const {CSSStyleValue,brand,serialize,put,fail,limit}=base;
    const get=P.weakMapGet,set=P.weakMapSet,def=P.defineProperty,str=P.String;
    const syntax=()=>{throw new P.DOMException("Invalid CSS number or unit","SyntaxError")};
    // `values`: a magnitude and its unit, or an operator with its operands and their type.
    const values=new P.WeakMap(),arrays=new P.WeakMap(),units={__proto__:null};
    function register(type,canonical,unit,factor){
        units[P.lower(unit)]={__proto__:null,type,canonical,unit:P.lower(unit),factor};
        share(P.css,unit,{__proto__:null,configurable:true,writable:true,enumerable:true,
            value:({[unit](value){return makeUnit(value,unit)}})[unit]});
    }
    const known=[
        ["length","px","px",1,"in",96,"cm",96/2.54,"mm",96/25.4,"Q",96/101.6,"pt",96/72,"pc",16],
        ["angle","deg","deg",1,"grad",.9,"turn",360,"rad",180/P.PI],
        ["time","s","s",1,"ms",.001],
        ["frequency","hz","Hz",1,"kHz",1000],
        ["resolution","dppx","dppx",1,"dpi",1/96,"dpcm",2.54/96]
    ];
    for(let i=0;i<known.length;i++)for(let j=2;j<known[i].length;j+=2)
        register(known[i][0],known[i][1],known[i][j],known[i][j+1]);
    const relative=["em","rem","ex","rex","ch","rch","cap","rcap","ic","ric","lh","rlh","vw","vh","vi","vb","vmin","vmax","svw","svh","svi","svb","svmin","svmax","lvw","lvh","lvi","lvb","lvmin","lvmax","dvw","dvh","dvi","dvb","dvmin","dvmax","cqw","cqh","cqi","cqb","cqmin","cqmax"];
    for(let i=0;i<relative.length;i++)register("length",relative[i],relative[i],1);
    register("number","number","number",1);
    register("percent","percent","percent",1);
    register("flex","fr","fr",1);

    const finite=v=>{v=+v;if(!P.isFinite(v))fail();return v};
    const spec=(u,no=fail)=>units[P.lower(str(u))]??no();
    const entry=v=>get(values,v);
    const own=(v,op)=>{const e=entry(v);return e&&(op===undefined||e.op===op)?e:fail()};
    const numeric=x=>entry(x)?x:makeUnit(x,"number");
    function initUnit(target,value,unit){
        const u=spec(unit);
        set(values,target,{__proto__:null,op:"",u,value:finite(value),size:1});
        brand(target,text);
        return target;
    }
    // Internal construction must not call a superclass replaced by the page.
    const makeUnit=(value,unit)=>initUnit(P.create(CSSUnitValue.prototype),value,unit);

    // A numeric type (CSS Typed OM 1 section 4.2): the power of each base type, and `hint`.
    const bases=["length","angle","time","frequency","resolution","flex","percent"];
    function kind(e){
        if(e.op)return e.type;
        const t={__proto__:null,hint:undefined};
        if(e.u.type!=="number")t[e.u.type]=1;
        return t;
    }
    function clone(t){
        const r={__proto__:null,hint:t.hint};
        for(let i=0;i<bases.length;i++)if(t[bases[i]])r[bases[i]]=t[bases[i]];
        return r;
    }
    function hinted(t,hint){
        const r=clone(t);
        if(hint===undefined)return r;
        if(hint!=="percent"&&r.percent){r[hint]=(r[hint]??0)+r.percent;r.percent=0}
        r.hint=hint;
        return r;
    }
    function same(a,b){
        for(let i=0;i<bases.length;i++)if((a[bases[i]]??0)!==(b[bases[i]]??0))return false;
        return true;
    }
    function agree(a,b){
        if(a.hint!==undefined&&b.hint!==undefined&&a.hint!==b.hint)fail();
        const hint=a.hint??b.hint;
        return [hinted(a,hint),hinted(b,hint)];
    }
    function added(a,b){
        const both=agree(a,b),x=both[0],y=both[1];
        if(same(x,y))return x;
        if(x.percent||y.percent)for(let i=0;i<bases.length-1;i++){
            const name=bases[i];
            if(!x[name]&&!y[name])continue;
            const p=hinted(x,name),q=hinted(y,name);
            if(same(p,q))return p;
        }
        return fail();
    }
    function multiplied(a,b){
        const both=agree(a,b),r=both[0];
        for(let i=0;i<bases.length;i++){
            const power=both[1][bases[i]];
            if(power)r[bases[i]]=(r[bases[i]]??0)+power;
        }
        return r;
    }
    function inverted(t){
        const r=clone(t);
        for(let i=0;i<bases.length;i++)if(r[bases[i]])r[bases[i]]=-r[bases[i]];
        return r;
    }
    // Whether the value is one `name`, and nothing else; "number" has no power at all.
    function matches(v,name,percent=false){
        const e=entry(v);
        if(!e)return false;
        const t=kind(e);
        if(t.hint!==undefined&&!percent)return false;
        const want={__proto__:null};
        if(name!=="number")want[name]=1;
        return same(t,want)||percent&&same(t,{__proto__:null,percent:1});
    }

    function initMath(target,op,items){
        const n=items.length;
        if(!P.isSafeInteger(n)||n<1)syntax();
        if(n>32)limit();
        const operands=[];
        let size=1,type;
        for(let i=0;i<n;i++){
            const v=numeric(items[i]),e=entry(v);
            size+=e.size;
            if(size>128)limit();
            put(operands,i,v);
            const t=kind(e);
            type=i===0?(op==="invert"?inverted(t):clone(t)):op==="product"?multiplied(type,t):added(type,t);
        }
        set(values,target,{__proto__:null,op,items:operands,size,type,list:null});
        brand(target,text);
        return target;
    }
    const make=(C,op,items)=>initMath(P.create(C.prototype),op,items);

    // The value as a sum of numbers with powers of units ("create a sum value").
    const power=(u,n)=>{const m={__proto__:null};if(u!=="number")m[u]=n;return m};
    function same_units(a,b){
        const x=P.keys(a),y=P.keys(b);
        if(x.length!==y.length)return false;
        for(let i=0;i<x.length;i++)if(a[x[i]]!==b[x[i]])return false;
        return true;
    }
    function join(sum,value,m){
        for(let i=0;i<sum.length;i++)if(same_units(sum[i].m,m)){sum[i].value+=value;return}
        if(sum.length>=256)limit();
        put(sum,sum.length,{__proto__:null,value,m});
    }
    function terms(v){
        const e=entry(v),out=[];
        if(!e.op){join(out,e.value*e.u.factor,power(e.u.canonical,1));return out}
        const a=e.items;
        if(e.op==="sum"){
            for(let i=0;i<a.length;i++){const t=terms(a[i]);for(let j=0;j<t.length;j++)join(out,t[j].value,t[j].m)}
            return out;
        }
        if(e.op==="product"){
            let left=terms(a[0]);
            for(let i=1;i<a.length;i++){
                const right=terms(a[i]),next=[];
                for(let j=0;j<left.length;j++)for(let k=0;k<right.length;k++){
                    const m={__proto__:null},x=left[j].m,y=right[k].m,p=P.keys(x),q=P.keys(y);
                    for(let n=0;n<p.length;n++)m[p[n]]=x[p[n]];
                    for(let n=0;n<q.length;n++){const sum=(m[q[n]]??0)+y[q[n]];if(sum)m[q[n]]=sum;else delete m[q[n]]}
                    join(next,left[j].value*right[k].value,m);
                }
                left=next;
            }
            return left;
        }
        if(e.op==="negate"){const t=terms(a[0]);for(let i=0;i<t.length;i++)t[i].value=-t[i].value;return t}
        // The rest needs one term, and the same units in every operand.
        const found=[];
        for(let i=0;i<a.length;i++){
            const t=terms(a[i]);
            if(t.length!==1||i&&!same_units(t[0].m,found[0].m))fail();
            put(found,i,t[0]);
        }
        const first=found[0];
        if(e.op==="invert"){
            const m={__proto__:null},k=P.keys(first.m);
            for(let i=0;i<k.length;i++)m[k[i]]=-first.m[k[i]];
            return [{__proto__:null,value:1/first.value,m}];
        }
        let value=first.value;
        if(e.op==="clamp"){
            value=found[1].value;
            if(found[2].value<value)value=found[2].value;
            if(first.value>value)value=first.value;
        }else for(let i=1;i<found.length;i++){
            const x=found[i].value;
            if(e.op==="min"?x<value:x>value)value=x;
        }
        return [{__proto__:null,value,m:first.m}];
    }
    // The unit that a term is in; undefined for a compound one.
    function one(term){
        const k=P.keys(term.m);
        return k.length===0?units.number:k.length===1&&term.m[k[0]]===1?units[k[0]]:undefined;
    }
    function magnitude(v,unit){
        const t=terms(v),u=t.length===1?one(t[0]):undefined;
        if(!u||u.canonical!==unit.canonical)fail();
        return finite(t[0].value/unit.factor);
    }
    function sum(self,wanted){
        if(wanted.length>32)limit();
        const list=[];
        for(let i=0;i<wanted.length;i++)put(list,i,spec(wanted[i],syntax));
        const t=terms(self),out=[],found=[];
        for(let i=0;i<t.length;i++)put(found,i,{__proto__:null,u:one(t[i])??fail(),value:t[i].value});
        if(!list.length){
            // By the names of the units.
            P.sort(found,(a,b)=>a.u.unit<b.u.unit?-1:1);
            for(let i=0;i<found.length;i++)put(out,i,makeUnit(found[i].value,found[i].u.unit));
            return make(CSSMathSum,"sum",out);
        }
        for(let i=0;i<list.length;i++){
            let value=0;
            for(let j=0;j<found.length;j++){
                const f=found[j];
                if(f.u&&f.u.canonical===list[i].canonical){value+=f.value/list[i].factor;f.u=null}
            }
            put(out,i,makeUnit(value,list[i].unit));
        }
        for(let i=0;i<found.length;i++)if(found[i].u)fail();
        return make(CSSMathSum,"sum",out);
    }

    // The operands of `self` when it has the operator itself, and those of the arguments.
    function gather(self,op,args,change){
        const e=own(self),out=[];
        if(e.op===op)for(let i=0;i<e.items.length;i++)put(out,i,e.items[i]);
        else put(out,0,self);
        if(args.length+out.length>32)limit();
        for(let i=0;i<args.length;i++){const v=numeric(args[i]);put(out,out.length,change?change(v):v)}
        return out;
    }
    function negated(v){
        const e=entry(v);
        return e.op==="negate"?e.items[0]:e.op?make(CSSMathNegate,"negate",[v]):makeUnit(-e.value,e.u.unit);
    }
    function reciprocal(v){
        const e=entry(v);
        if(e.op==="invert")return e.items[0];
        if(e.op||e.u.type!=="number")return make(CSSMathInvert,"invert",[v]);
        if(e.value===0)throw new P.RangeError("Division by zero");
        return makeUnit(1/e.value,"number");
    }
    function combine(C,op,list){
        let value,unit;
        for(let i=0;i<list.length;i++){
            const e=entry(list[i]);
            if(e.op){unit=undefined;break}
            if(i===0){value=e.value;unit=e.u;continue}
            if(op==="product"){
                if(e.u.type!=="number"&&unit.type!=="number"){unit=undefined;break}
                if(e.u.type!=="number")unit=e.u;
                value*=e.value;
            }else{
                if(e.u!==unit){unit=undefined;break}
                if(op==="sum")value+=e.value;
                else if(op==="min"?e.value<value:e.value>value)value=e.value;
            }
        }
        return unit?makeUnit(value,unit.unit):make(C,op,list);
    }
    function equal(a,b){
        const x=entry(a),y=entry(b);
        if(x===y)return true;
        if(x.op!==y.op)return false;
        if(!x.op)return x.value===y.value&&x.u===y.u;
        if(x.items.length!==y.items.length)return false;
        for(let i=0;i<x.items.length;i++)if(!equal(x.items[i],y.items[i]))return false;
        return true;
    }

    // "Serialize a CSSMathValue". The parts are capped by the number of nodes.
    function text(v,nested=false,bare=false){
        const e=entry(v);
        if(!e.op)return str(e.value)+(e.u.unit==="percent"?"%":e.u.unit==="number"?"":e.u.unit);
        const a=e.items,op=e.op;
        if(op==="min"||op==="max"||op==="clamp"){
            let s=op+"(";
            for(let i=0;i<a.length;i++)s+=(i?", ":"")+text(a[i],true,true);
            return s+")";
        }
        let s=bare?"":nested?"(":"calc(";
        if(op==="negate")s+="-"+text(a[0],true);
        else if(op==="invert")s+="1 / "+text(a[0],true);
        else for(let i=0;i<a.length;i++){
            const inner=entry(a[i]),turned=i>0&&inner.op===(op==="sum"?"negate":"invert");
            if(i)s+=op==="sum"?turned?" - ":" + ":turned?" / ":" * ";
            s+=text(turned?inner.items[0]:a[i],true);
        }
        return bare?s:s+")";
    }

    class CSSNumericValue extends CSSStyleValue{
        constructor(){super();if(new.target===CSSNumericValue)fail()}
        static parse(source){
            const s=str(source);
            if(s.length>65536)limit();
            return reify(s,true)??syntax();
        }
        type(){
            const t=kind(own(this)),out={};
            for(let i=0;i<bases.length;i++)if(t[bases[i]])out[bases[i]]=t[bases[i]];
            if(t.hint!==undefined)out.percentHint=t.hint;
            return out;
        }
        equals(...others){
            own(this);
            let result=true;
            for(let i=0;i<others.length;i++)if(!equal(this,numeric(others[i])))result=false;
            return result;
        }
        to(unit){
            own(this);
            if(!arguments.length)fail();
            const u=spec(unit,syntax);
            return makeUnit(magnitude(this,u),u.unit);
        }
        toSum(...units){own(this);return sum(this,units)}
        add(...others){return combine(CSSMathSum,"sum",gather(this,"sum",others))}
        sub(...others){return combine(CSSMathSum,"sum",gather(this,"sum",others,negated))}
        mul(...others){return combine(CSSMathProduct,"product",gather(this,"product",others))}
        div(...others){return combine(CSSMathProduct,"product",gather(this,"product",others,reciprocal))}
        min(...others){return combine(CSSMathMin,"min",gather(this,"min",others))}
        max(...others){return combine(CSSMathMax,"max",gather(this,"max",others))}
    }
    base.constructs(CSSNumericValue);
    class CSSUnitValue extends CSSNumericValue{
        constructor(value,unit){super();if(arguments.length<2)fail();initUnit(this,value,unit)}
        get value(){return own(this,"").value}
        set value(v){own(this,"").value=finite(v)}
        get unit(){return own(this,"").u.unit}
    }
    class CSSMathValue extends CSSNumericValue{
        constructor(){super();if(new.target===CSSMathValue)fail()}
        get operator(){return own(this).op||fail()}
    }
    class CSSNumericArray{
        constructor(){fail()}
        get length(){return (get(arrays,this)??fail()).length}
    }
    base.indexed(CSSNumericArray);
    function operands(v,op){
        const e=own(v,op);
        if(!e.list){
            e.list=P.create(CSSNumericArray.prototype);
            for(let i=0;i<e.items.length;i++)
                def(e.list,i,{__proto__:null,value:e.items[i],enumerable:true,configurable:true});
            set(arrays,e.list,e.items);
            P.preventExtensions(e.list);
        }
        return e.list;
    }
    class CSSMathSum extends CSSMathValue{constructor(...args){super();initMath(this,"sum",args)}get values(){return operands(this,"sum")}}
    class CSSMathProduct extends CSSMathValue{constructor(...args){super();initMath(this,"product",args)}get values(){return operands(this,"product")}}
    class CSSMathMin extends CSSMathValue{constructor(...args){super();initMath(this,"min",args)}get values(){return operands(this,"min")}}
    class CSSMathMax extends CSSMathValue{constructor(...args){super();initMath(this,"max",args)}get values(){return operands(this,"max")}}
    class CSSMathNegate extends CSSMathValue{constructor(arg){super();initMath(this,"negate",[arg])}get value(){return own(this,"negate").items[0]}}
    class CSSMathInvert extends CSSMathValue{constructor(arg){super();initMath(this,"invert",[arg])}get value(){return own(this,"invert").items[0]}}
    class CSSMathClamp extends CSSMathValue{
        constructor(lower,value,upper){super();initMath(this,"clamp",[lower,value,upper])}
        get lower(){return own(this,"clamp").items[0]}
        get value(){return own(this,"clamp").items[1]}
        get upper(){return own(this,"clamp").items[2]}
    }
    const classes={__proto__:null,sum:CSSMathSum,product:CSSMathProduct,negate:CSSMathNegate,
        invert:CSSMathInvert,min:CSSMathMin,max:CSSMathMax,clamp:CSSMathClamp};
    const all=[CSSNumericValue,CSSUnitValue,CSSMathValue,CSSMathSum,CSSMathProduct,CSSMathNegate,
        CSSMathInvert,CSSMathMin,CSSMathMax,CSSMathClamp,CSSNumericArray];
    for(let i=0;i<all.length;i++)base.expose(all[i]);

    // What a value in a style sheet says, simplified as it is read (CSS Values 4 section 10.10):
    // `{op:"",value,u}` or `{op,items}`. `null` for a function that Typed OM has no class for.
    const leaf=(value,u)=>({__proto__:null,op:"",value,u});
    const node=(op,items)=>({__proto__:null,op,items});
    // The terms of a sum, or the factors of a product, each with whether it is turned.
    function flat(op,items){
        const turn=op==="sum"?"negate":"invert",out=[];
        function add(n,turned){
            if(n.op===op)for(let i=0;i<n.items.length;i++)add(n.items[i],turned);
            else if(n.op===turn)add(n.items[0],!turned);
            else put(out,out.length,{__proto__:null,n,turned});
        }
        for(let i=0;i<items.length;i++)add(items[i],false);
        return out;
    }
    const plain=(op,list)=>{
        const turn=op==="sum"?"negate":"invert",out=[];
        for(let i=0;i<list.length;i++)put(out,i,list[i].turned?node(turn,[list[i].n]):list[i].n);
        return out.length===1?out[0]:node(op,out);
    };
    function sums(items){
        const list=flat("sum",items),out=[];
        for(let i=0;i<list.length;i++){
            const {n,turned}=list[i];
            let into;
            if(!n.op)for(let j=0;j<out.length&&!into;j++)
                if(!out[j].n.op&&out[j].n.u.canonical===n.u.canonical)into=out[j];
            if(!into){put(out,out.length,{__proto__:null,n,turned});continue}
            const a=into.n,sign=turned?-1:1,first=into.turned?-1:1;
            into.n=a.u===n.u?leaf(first*a.value+sign*n.value,a.u)
                :leaf(first*a.value*a.u.factor+sign*n.value*n.u.factor,units[a.u.canonical]);
            into.turned=false;
        }
        return plain("sum",out);
    }
    function products(items){
        const list=flat("product",items),rest=[];
        let factor=1;
        for(let i=0;i<list.length;i++){
            const {n,turned}=list[i];
            if(n.op||n.u.type!=="number"||turned&&n.value===0)put(rest,rest.length,list[i]);
            else factor=turned?factor/n.value:factor*n.value;
        }
        if(!rest.length)return leaf(factor,units.number);
        if(rest.length===1&&!rest[0].turned){
            const n=rest[0].n;
            if(!n.op)return leaf(n.value*factor,n.u);
            if(n.op==="sum"){
                const scaled=[];
                for(let i=0;i<n.items.length;i++)put(scaled,i,products([leaf(factor,units.number),n.items[i]]));
                return sums(scaled);
            }
        }
        if(factor!==1)P.arraySplice(rest,0,0,{__proto__:null,n:leaf(factor,units.number),turned:false});
        return plain("product",rest);
    }
    // `t` has four entries for each token: what it is, its name or unit, its value, its text.
    function reader(t,from,to){
        let i=from,depth=0;
        const skip=()=>{while(i<to&&t[i]==="space")i+=4};
        const operator=()=>t[i]==="delim"?t[i+1]:"";
        function atom(){
            skip();
            if(i>=to)return null;
            const what=t[i],name=t[i+1],value=t[i+2];
            i+=4;
            if(what==="number")return leaf(value,units.number);
            if(what==="percent")return leaf(value,units.percent);
            if(what==="dimension"){const u=units[P.lower(name)];return u?leaf(value,u):null}
            if(what==="ident")return depth&&name==="pi"?leaf(P.PI,units.number):null;
            if(what==="(" )return depth?group("calc"):null;
            return what==="function"&&(name==="calc"||name==="min"||name==="max"||name==="clamp")?group(name):null;
        }
        function group(name){
            if(++depth>32)return null;
            const items=[];
            for(;;){
                const n=addition();
                if(!n||items.length>=32)return null;
                put(items,items.length,n);
                skip();
                if(i>=to)return null;
                const what=t[i];
                i+=4;
                if(what===")")break;
                if(what!==",")return null;
            }
            depth--;
            if(name==="calc")return items.length===1?items[0]:null;
            return name==="clamp"&&items.length!==3?null:node(name,items);
        }
        function addition(){
            const items=[];
            let n=product();
            for(;;){
                if(!n)return null;
                put(items,items.length,n);
                // A sign has white space on both sides.
                if(t[i]!=="space")break;
                skip();
                const op=operator();
                if(i>=to||op!=="+"&&op!=="-")break;
                i+=4;
                if(t[i]!=="space")return null;
                n=product();
                if(n&&op==="-")n=node("negate",[n]);
            }
            return items.length>32?null:sums(items);
        }
        function product(){
            const items=[];
            let n=atom();
            for(;;){
                if(!n)return null;
                put(items,items.length,n);
                const at=i;
                skip();
                const op=operator();
                if(i>=to||op!=="*"&&op!=="/"){i=at;break}
                i+=4;
                n=atom();
                if(n&&op==="/")n=node("invert",[n]);
            }
            return items.length>32?null:products(items);
        }
        const whole=t[from]==="function"&&t[from+1]==="calc",result=atom();
        return i===to&&result?whole&&!result.op?node("sum",[result]):result:null;
    }
    function build(n){
        if(!n.op)return makeUnit(n.value,n.u.unit);
        const items=[];
        for(let i=0;i<n.items.length;i++)put(items,i,build(n.items[i]));
        return make(classes[n.op],n.op,items);
    }
    // The numeric value of the tokens from `from` to `to`; undefined when they are not one.
    function read(t,from,to){
        while(from<to&&t[from]==="space")from+=4;
        while(from<to&&t[to-4]==="space")to-=4;
        if(from>=to||to-from>16384)return;
        const n=reader(t,from,to);
        // Types that do not go together, a number without an end, or too many parts.
        if(n)try{return build(n)}catch(e){}
    }
    function reify(source){const t=base.tokens(source);return read(t,0,t.length)}
    return {__proto__:null,read,reify,numeric,matches,make:makeUnit,entry,
        value:(v,unit)=>magnitude(v,units[unit]),
        // The magnitude and the unit's name of a CSSUnitValue; undefined for another value.
        unit(v){const e=entry(v);return e&&!e.op?e:undefined}};
})
