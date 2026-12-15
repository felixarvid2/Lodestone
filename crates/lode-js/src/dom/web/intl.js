// Deterministic en-US/root data, independent of OS locale and timezone.
(function(P,share,segments){
    "use strict";
    const str=P.String,cut=P.stringSlice,def=P.defineProperty,abs=P.abs;
    const two=i=>i<10?"0"+i:str(i);
    const invalid=()=>{throw new P.RangeError("Invalid Intl option")};
    const slot=new P.WeakMap(),get=o=>{const s=P.weakMapGet(slot,o);if(!s)throw new P.TypeError();return s};
    const put=(o,s)=>P.weakMapSet(slot,o,s);
    function locales(arg){
        const src=typeof arg==="string"?[arg]:arg??[],out=[];
        if(src.length>64)invalid();
        for(let i=0;i<src.length;i++){
            const l=str(src[i]);if(l.length>128||!P.regexpExec(/^[a-zA-Z]{2,8}(-[a-zA-Z0-9]{1,8})*$/,l))invalid();
            const k=P.toLower(l);
            const canonical=k==="en-us"?"en-US":k;
            let seen=false;for(let j=0;j<out.length;j++)if(out[j]===canonical)seen=true;
            if(!seen)def(out,out.length,{__proto__:null,value:canonical,writable:true,configurable:true,enumerable:true});
        }
        return out;
    }
    function locale(arg){const v=locales(arg);return v[0]==="en"?"en":"en-US"}
    class Format{
        static supportedLocalesOf(arg){
            const list=locales(arg),out=[];
            for(let i=0;i<list.length;i++)if(P.regexpExec(/^en(-|$)/,list[i]))
                def(out,out.length,{__proto__:null,value:list[i],writable:true,enumerable:true,configurable:true});
            return out;
        }
        resolvedOptions(){return {...get(this)}}
    }
    class NumberFormat extends Format{
        constructor(l,o={__proto__:null}){
            super();
            const style=o.style??"decimal",currency=o.currency,places=style==="currency"?2:0,
                a=+(o.minimumFractionDigits??places),b=+(o.maximumFractionDigits??(style==="decimal"?(a>3?a:3):a));
            if(a<0||b<a||b>20||a%1!==0||b%1!==0)invalid();
            if(style==="currency"&&(!currency||!P.regexpExec(/^[a-zA-Z]{3}$/,str(currency))))invalid();
            put(this,{__proto__:null,locale:locale(l),style,currency,useGrouping:o.useGrouping!==false,
                minimumFractionDigits:a,maximumFractionDigits:b,numberingSystem:"latn"});
        }
        get format(){
            const s=get(this);
            return x=>{
                const n=+x*(s.style==="percent"?100:1);
                if(!P.isFinite(n))return n!==n?"NaN":n<0?"-∞":"∞";
                let v=P.fixed(abs(n),s.maximumFractionDigits);
                if(abs(n)>=1e21)return str(n);
                let places=s.maximumFractionDigits;
                while(places>s.minimumFractionDigits&&v[v.length-1]==="0"){places--;v=cut(v,0,-1)}
                if(v[v.length-1]===".")v=cut(v,0,-1);
                const len=v.length-(places?places+1:0);
                let r=n<0?"-":"";
                if(s.style==="currency")r+=s.currency==="USD"?"$":s.currency==="EUR"?"€":s.currency==="GBP"?"£":s.currency+" ";
                for(let i=0;i<v.length;i++){if(s.useGrouping&&i>0&&i<len&&(len-i)%3===0)r+=",";r+=v[i]}
                return r+(s.style==="percent"?"%":"");
            };
        }
    }
    const months=["January","February","March","April","May","June","July","August","September","October","November","December"];
    class DateTimeFormat extends Format{
        constructor(l,o={__proto__:null}){
            super();
            if(o.timeZone&&P.toLower(str(o.timeZone))!=="utc")invalid();
            const date=!o.hour&&!o.minute&&!o.second&&!o.timeStyle&&!o.year&&!o.month&&!o.day||o.dateStyle;
            put(this,{__proto__:null,locale:locale(l),calendar:"gregory",timeZone:"UTC",hour12:o.hour12!==false,
                year:o.year??(date?"numeric":undefined),month:o.month??(date?"numeric":undefined),day:o.day??(date?"numeric":undefined),
                hour:o.hour??o.timeStyle,minute:o.minute??o.timeStyle,second:o.second??(o.timeStyle&&o.timeStyle!=="short")});
        }
        get format(){
            const s=get(this);return x=>{
                const d=x===undefined?new P.Date():new P.Date(+x);if(!P.isFinite(P.dateTime(d)))invalid();
                const m=P.month(d),day=P.day(d),year=P.year(d),named=s.month==="long"||s.month==="short";
                let r="";
                if(s.month)r=named?(s.month==="long"?months[m]:cut(months[m],0,3)):s.month==="2-digit"?two(m+1):str(m+1);
                if(s.day)r+=(r?named?" ":"/":"")+(s.day==="2-digit"?two(day):str(day));
                if(s.year)r+=(r?named?s.day?", ":" ":"/":"")+(s.year==="2-digit"?two(year%100):str(year));
                let t="",h=P.hours(d);
                if(s.hour)t=s.hour12?str(h%12||12):two(h);
                if(s.minute)t+=(t?":":"")+two(P.minutes(d));
                if(s.second)t+=(t?":":"")+two(P.seconds(d));
                if(s.hour&&s.hour12)t+=h<12?" AM":" PM";
                return r+(r&&t?", ":"")+t;
            };
        }
    }
    class Collator extends Format{
        constructor(l,o={__proto__:null}){super();put(this,{__proto__:null,locale:locale(l),sensitivity:o.sensitivity??"variant",numeric:!!o.numeric})}
        get compare(){const s=get(this);return (a,b)=>{
            a=str(a);b=str(b);
            if(s.numeric&&P.isFinite(+a)&&P.isFinite(+b))return +a-+b;
            const x=P.toLower(a),y=P.toLower(b);
            return x!==y?x<y?-1:1:a===b||s.sensitivity==="base"?0:a<b?1:-1;
        }}
    }
    class PluralRules extends Format{
        constructor(l,o={__proto__:null}){super();put(this,{__proto__:null,locale:locale(l),type:o.type??"cardinal"})}
        select(n){n=abs(+n);if(get(this).type!=="ordinal")return n===1?"one":"other";
            return n%100>=11&&n%100<=13?"other":n%10===1?"one":n%10===2?"two":n%10===3?"few":"other"}
    }
    class RelativeTimeFormat extends Format{
        constructor(l,o={__proto__:null}){super();put(this,{__proto__:null,locale:locale(l),numeric:o.numeric??"always"})}
        format(n,u){
            n=+n;u=str(u);if(!P.isFinite(n)||!P.regexpExec(/^(second|minute|hour|day|week|month|quarter|year)s?$/,u))invalid();
            if(u[u.length-1]==="s")u=cut(u,0,-1);
            if(get(this).numeric==="auto"&&n%1===0&&abs(n)<=1){
                if(u==="day")return n<0?"yesterday":n>0?"tomorrow":"today";
                if(u==="second"&&!n)return "now";
                if(u!=="second"&&u!=="minute"&&u!=="hour")return (n<0?"last ":n>0?"next ":"this ")+u;
            }
            const v=abs(n)+" "+u+(abs(n)===1?"":"s");return n<0?v+" ago":"in "+v;
        }
    }
    class ListFormat extends Format{
        constructor(l,o={__proto__:null}){super();put(this,{__proto__:null,locale:locale(l),type:o.type??"conjunction",style:o.style??"long"})}
        format(values){
            const s=get(this);let r="",last,count=0;
            for(const v of values){
                if(typeof v!=="string")throw new P.TypeError();
                if(++count>1024||r.length+v.length>65536)invalid();
                if(count>1)r+=(count>2?", ":"")+last;
                last=v;
            }
            const sep=s.type==="unit"?", ":(count>2?",":"")+(s.type==="disjunction"?" or ":s.style==="short"?" & ":" and ");
            if(r.length+(last?.length??0)>65536)invalid();
            return r+(count>1?sep:"")+(last??"");
        }
    }
    class Segmenter extends Format{
        constructor(l,o={__proto__:null}){
            super();const granularity=o.granularity??"grapheme";
            if(granularity!=="word"&&granularity!=="sentence"&&granularity!=="grapheme")invalid();
            put(this,{__proto__:null,locale:locale(l),granularity});
        }
        segment(input){
            input=str(input);const g=get(this).granularity,word=g==="word",a=segments(input,word?1:g==="sentence"?2:0);
            function item(i){
                const index=i?a[i-2]:0,segment=cut(input,index,a[i]);
                return word?{segment,index,input,isWordLike:a[i+1]}:{segment,index,input};
            }
            return {*[P.iterator](){for(let i=0;i<a.length;i+=2)yield item(i)},
                containing(x){x=P.floor(+x);if(x>=0)for(let i=0;i<a.length;i+=2)if(x<a[i])return item(i)}};
        }
    }
    const Intl={NumberFormat,DateTimeFormat,Collator,PluralRules,RelativeTimeFormat,ListFormat,Segmenter,getCanonicalLocales:locales};
    const method=(p,k,value)=>share(p,k,{__proto__:null,value,writable:true,configurable:true});
    method(P.global,"Intl",Intl);
    method(P.numberProto,"toLocaleString",function(l,o){return new NumberFormat(l,o).format(P.numberValue(this))});
    method(P.stringProto,"localeCompare",function(s,l,o){return new Collator(l,o).compare(this,s)});
    method(P.dateProto,"toLocaleString",function(l,o){return new DateTimeFormat(l,o??{__proto__:null,dateStyle:"short",timeStyle:"medium"}).format(P.dateTime(this))});
    method(P.dateProto,"toLocaleDateString",function(l,o){return new DateTimeFormat(l,o).format(P.dateTime(this))});
    method(P.dateProto,"toLocaleTimeString",function(l,o){return new DateTimeFormat(l,o??{__proto__:null,timeStyle:"medium"}).format(P.dateTime(this))});
})
