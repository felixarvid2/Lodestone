// Deterministic English/root data, independent of OS locale and time zone.
// The locale helpers share the original algorithms, not public constructors.
(function(P,share,segments,zoneData){
    "use strict";
    const str=P.String,cut=P.stringSlice,def=P.defineProperty,abs=P.abs,lower=P.toLower;
    const two=i=>i<10?"0"+i:str(i);
    const invalid=()=>{throw new P.RangeError("Invalid Intl option")};
    const illegal=()=>{throw new P.TypeError("Invalid Intl receiver or argument")};
    const slot=new P.WeakMap();
    function get(o,kind){
        const s=P.weakMapGet(slot,o);
        if(!s||s.kind!==kind)illegal();
        return s;
    }
    function put(o,kind,options,action){
        P.weakMapSet(slot,o,{__proto__:null,kind,options,action});
    }
    const text=value=>typeof value==="symbol"?illegal():str(value);
    function choice(value,pattern,fallback){
        if(value===undefined)return fallback;
        const s=text(value);
        if(!P.regexpExec(pattern,s))throw new P.RangeError("Invalid Intl option value: "+cut(s,0,64));
        return s;
    }
    const push=(a,v)=>def(a,a.length,{__proto__:null,value:v,writable:true,configurable:true,enumerable:true});
    function canonical(value){
        if(value===null||typeof value!=="string"&&typeof value!=="object"&&typeof value!=="function")illegal();
        const tag=text(value);
        if(tag.length>128||!P.regexpExec(/^(?:[a-zA-Z]{2,3}|[a-zA-Z]{5,8})(?:-[a-zA-Z0-9]{1,8})*$/,tag))invalid();
        let out="",start=0,part=0,script=false,region=false,ext=false,privateUse=false,needs=false;
        const seen={__proto__:null};
        for(let i=0;i<=tag.length;i++)if(i===tag.length||tag[i]==="-"){
            let s=lower(cut(tag,start,i));start=i+1;
            if(part){
                if(!privateUse&&s.length===1){
                    if(needs||seen[s])invalid();
                    seen[s]=true;needs=ext=true;privateUse=s==="x";
                }else if(ext)needs=false;
                else if(!script&&!region&&P.regexpExec(/^[a-z]{4}$/,s)){
                    s=P.toUpper(s[0])+cut(s,1);script=true;
                }else if(!region&&P.regexpExec(/^(?:[a-z]{2}|\d{3})$/,s)){
                    s=P.toUpper(s);region=true;
                }else{
                    if(seen[s]||!P.regexpExec(/^(?:[a-z0-9]{5,8}|\d[a-z0-9]{3})$/,s))invalid();
                    seen[s]=true;script=region=true;
                }
            }
            out+=(part?"-":"")+s;part++;
        }
        if(needs)invalid();
        return out;
    }
    function locales(arg){
        if(arg===null)illegal();
        const src=typeof arg==="string"?[arg]:arg??[],out=[];
        // Get length once. Its getter can change both the object and future reads.
        const length=P.floor(+src.length)||0;
        if(length>64)invalid();
        for(let i=0;i<length;i++){
            if(!(i in src))continue;
            const tag=canonical(src[i]);
            let seen=false;for(let j=0;j<out.length;j++)if(out[j]===tag)seen=true;
            if(!seen)push(out,tag);
        }
        return out;
    }
    function supported(arg,options=undefined){
        const list=locales(arg),out=[];
        if(options===null)illegal();
        if(options!==undefined)choice(options.localeMatcher,/^(lookup|best fit)$/,"best fit");
        for(let i=0;i<list.length;i++)if(P.regexpExec(/^en(-|$)/,list[i]))push(out,list[i]);
        return out;
    }
    function locale(arg){
        const v=supported(arg);
        return v.length&&v[0]==="en"?"en":"en-US";
    }
    function digits(x,fallback){
        if(x===undefined)return fallback;
        x=+x;if(!(x>=0&&x<=20))invalid();
        return P.floor(x);
    }
    const symbols={__proto__:null,USD:"$",EUR:"€",GBP:"£",JPY:"¥",CAD:"CA$",AUD:"A$",CNY:"CN¥",INR:"₹"};
    function numberOptions(l,o={__proto__:null}){
        const lang=locale(l);
        const style=choice(o.style,/^(decimal|percent|currency)$/,"decimal");
        const code=o.currency,currency=code===undefined?undefined:P.toUpper(choice(code,/^[a-zA-Z]{3}$/));
        if(style==="currency"&&!currency)illegal();
        const places=style==="currency"&&currency!=="JPY"?2:0;
        const width=o.minimumIntegerDigits,integer=width===undefined?1:+width;
        if(!(integer>=1&&integer<=21))invalid();
        const min=digits(o.minimumFractionDigits),max=digits(o.maximumFractionDigits);
        const a=min??(max!==undefined&&max<places?max:places),base=style==="decimal"?3:places;
        const b=max??(a>base?a:base);
        if(b<a)invalid();
        const options={__proto__:null,locale:lang,style,useGrouping:o.useGrouping!==false,
            minimumIntegerDigits:P.floor(integer),minimumFractionDigits:a,maximumFractionDigits:b,numberingSystem:"latn"};
        if(style==="currency")options.currency=currency;
        return options;
    }
    function formatNumber(s,x){
        const n=+x*(s.style==="percent"?100:1);
        const sign=n<0||1/n===-Infinity?"-":"";
        const prefix=s.style==="currency"?symbols[s.currency]??s.currency+" ":"";
        const suffix=s.style==="percent"?"%":"";
        if(!P.isFinite(n))return sign+prefix+(n!==n?"NaN":"∞")+suffix;
        let v=P.fixed(abs(n),s.maximumFractionDigits),places=s.maximumFractionDigits;
        if(abs(n)>=1e21){
            // toFixed uses exponential notation for this range.
            const raw=str(abs(n)),e=P.indexString(raw,"e");
            if(e<0)return sign+prefix+raw+suffix;
            v=raw[0]+(e>1?cut(raw,2,e):"");
            const size=1+(+cut(raw,e+1));
            while(v.length<size)v+="0";
            places=s.minimumFractionDigits;
            if(places){v+=".";for(let i=0;i<places;i++)v+="0"}
        }
        while(places>s.minimumFractionDigits&&v[v.length-1]==="0"){places--;v=cut(v,0,-1)}
        if(v[v.length-1]===".")v=cut(v,0,-1);
        let len=v.length-(places?places+1:0);
        while(len<s.minimumIntegerDigits){v="0"+v;len++}
        let r=sign+prefix;
        for(let i=0;i<v.length;i++){if(s.useGrouping&&i>0&&i<len&&(len-i)%3===0)r+=",";r+=v[i]}
        return r+suffix;
    }
    function NumberFormat(l=undefined,o){
        if(!new.target)return new NumberFormat(l,o);
        const s=numberOptions(l,o);
        put(this,NumberFormat,s,x=>formatNumber(s,x));
    }
    def(NumberFormat.prototype,"formatToParts",{__proto__:null,configurable:true,writable:true,
        value:function formatToParts(value){
            const s=get(this,NumberFormat).options,formatted=formatNumber(s,value),result=[];
            let i=0;
            function take(type,n){
                push(result,{type,value:cut(formatted,i,i+n)});
                i+=n;
            }
            if(formatted[i]==="-")take("minusSign",1);
            if(s.style==="currency"){
                take("currency",(symbols[s.currency]??s.currency).length);
                if(formatted[i]===" ")take("literal",1);
            }
            while(i<formatted.length){
                const c=formatted[i];
                if(c==="∞")take("infinity",1);
                else if(c==="N")take("nan",3);
                else if(c===",")take("group",1);
                else if(c==="%")take("percentSign",1);
                else if(c===".")take("decimal",1);
                else{
                    let j=i+1;
                    while(j<formatted.length&&formatted[j]>="0"&&formatted[j]<="9")j++;
                    take(formatted[i-1]==="."?"fraction":"integer",j-i);
                }
            }
            return result;
        }});
    const months=["January","February","March","April","May","June","July","August","September","October","November","December"];
    const days=["Sunday","Monday","Tuesday","Wednesday","Thursday","Friday","Saturday"];
    function dateOptions(l,o={__proto__:null},usage="format"){
        const lang=locale(l),h12=o.hour12;
        const cycle=choice(o.hourCycle,/^(h11|h12|h23|h24)$/,"h12"),zone=o.timeZone;
        const timeZone=zone===undefined?"UTC":zoneData(text(zone));
        if(timeZone===undefined)throw new P.RangeError("Invalid time zone: "+cut(text(zone),0,64));
        const zoneName=choice(o.timeZoneName,/^(short|long|shortOffset|longOffset|shortGeneric|longGeneric)$/);
        const num=/^(numeric|2-digit)$/,styles=/^(full|long|medium|short)$/;
        const year=choice(o.year,num),month=choice(o.month,/^(numeric|2-digit|long|short|narrow)$/);
        const day=choice(o.day,num),weekday=choice(o.weekday,/^(long|short|narrow)$/);
        const hour=choice(o.hour,num),minute=choice(o.minute,num),second=choice(o.second,num);
        const dateStyle=choice(o.dateStyle,styles),timeStyle=choice(o.timeStyle,styles);
        const date=year||month||day||weekday,time=hour||minute||second;
        if((dateStyle||timeStyle)&&(date||time||zoneName))illegal();
        if(usage==="date"&&timeStyle||usage==="time"&&dateStyle)illegal();
        const s={__proto__:null,locale:lang,calendar:"gregory",numberingSystem:"latn",timeZone};
        if(dateStyle||timeStyle){
            if(dateStyle)s.dateStyle=dateStyle;
            if(timeStyle)s.timeStyle=timeStyle;
        }else{
            const defaultDate=!date&&usage!=="time"&&(!time||usage==="date");
            const defaultTime=!time&&usage!=="date"&&(usage==="time"||usage==="both"&&!date);
            if(defaultDate||year)s.year=year??"numeric";
            if(defaultDate||month)s.month=month??"numeric";
            if(defaultDate||day)s.day=day??"numeric";
            if(weekday)s.weekday=weekday;
            if(defaultTime||hour)s.hour=hour??"numeric";
            if(defaultTime||minute)s.minute=minute??"2-digit";
            if(defaultTime||second)s.second=second??"2-digit";
            if(zoneName)s.timeZoneName=zoneName;
        }
        if(s.hour||timeStyle){
            s.hourCycle=h12===undefined?cycle:h12?"h12":"h23";
            s.hour12=s.hourCycle==="h11"||s.hourCycle==="h12";
        }
        return s;
    }
    // English names exist for the zones of the United States only; others show their offset.
    function zoneText(zone,offset,abbreviation,width){
        const plain=width==="short"||width==="long";
        if(plain&&zone==="UTC")return width==="short"?"UTC":"Coordinated Universal Time";
        if(width==="short"&&P.regexpExec(/^(?:[ECMP][SD]T|AK[SD]T|H[SD]T)$/,abbreviation)&&P.regexpExec(/^(?:America|Pacific|US)\//,zone))return abbreviation;
        if(!offset)return "GMT";
        const m=abs(offset)/60,h=P.floor(m/60),wide=P.regexpExec(/^long/,width);
        return "GMT"+(offset<0?"-":"+")+(wide?two(h):str(h))+(wide||m%60?":"+two(m%60):"");
    }
    const short=(name,width)=>width==="long"?name:cut(name,0,width==="short"?3:1);
    function formatDate(s,x,parts=false){
        let d=x===undefined?new P.Date():new P.Date(+x),offset=0,abbreviation="UTC";
        if(!P.isFinite(P.dateTime(d)))invalid();
        if(s.timeZone!=="UTC"){
            const v=zoneData(s.timeZone,P.dateTime(d));
            offset=v[0];abbreviation=v[1];
            d=new P.Date(P.dateTime(d)+offset*1000);
            // The last hours before the largest date have no local form in a zone east of UTC.
            if(!P.isFinite(P.dateTime(d)))invalid();
        }
        const m=P.month(d),day=P.day(d),year=P.year(d),ds=s.dateStyle,ts=s.timeStyle;
        const mo=ds?ds==="short"?"numeric":ds==="medium"?"short":"long":s.month;
        const week=ds==="full"?"long":s.weekday;
        const named=mo==="long"||mo==="short"||mo==="narrow";
        let r="",hasDate=false,hasTime=false;
        const out=parts?[]:null;
        function emit(type,value){
            if(parts)push(out,{type,value});
            else r+=value;
        }
        function date(type,value,sep){
            if(hasDate)emit("literal",sep);
            emit(type,value);
            hasDate=true;
        }
        function time(type,value){
            if(hasTime)emit("literal",":");
            else if(hasDate)emit("literal",ds==="long"||ds==="full"?" at ":", ");
            emit(type,value);
            hasTime=true;
        }
        if(week)date("weekday",short(days[P.weekday(d)],week));
        if(mo)date("month",named?short(months[m],mo):mo==="2-digit"?two(m+1):str(m+1),", ");
        if(s.day||ds)date("day",s.day==="2-digit"?two(day):str(day),!mo?", ":named?" ":"/");
        if(s.year||ds)date("year",s.year==="2-digit"||ds==="short"?two(year%100):str(year),
            named?s.day||ds?", ":" ":mo||s.day?"/":", ");
        const h=P.hours(d);
        if(s.hour||ts){
            const hr=s.hourCycle==="h11"?h%12:s.hour12?h%12||12:s.hourCycle==="h24"?h||24:h;
            time("hour",s.hour==="2-digit"||!s.hour12?two(hr):str(hr));
        }
        if(s.minute||ts)time("minute",two(P.minutes(d)));
        if(s.second||ts&&ts!=="short")time("second",two(P.seconds(d)));
        if(s.hour12){emit("literal"," ");emit("dayPeriod",h<12?"AM":"PM")}
        const zone=ts==="long"?"short":ts==="full"?"long":s.timeZoneName;
        if(zone){emit("literal",hasTime?" ":", ");emit("timeZoneName",zoneText(s.timeZone,offset,abbreviation,zone))}
        return parts?out:r;
    }
    def(DateTimeFormat.prototype,"formatToParts",{__proto__:null,configurable:true,writable:true,
        value:function formatToParts(value){return formatDate(get(this,DateTimeFormat).options,value,true)}});
    function DateTimeFormat(l=undefined,o){
        if(!new.target)return new DateTimeFormat(l,o);
        const s=dateOptions(l,o);
        put(this,DateTimeFormat,s,x=>formatDate(s,x));
    }
    function dateString(self,l,o,usage){
        const value=P.dateTime(self);
        return P.isFinite(value)?formatDate(dateOptions(l,o,usage),value):"Invalid Date";
    }
    function collatorOptions(l,o={__proto__:null}){
        return {__proto__:null,locale:locale(l),sensitivity:choice(o.sensitivity,/^(variant|accent|case|base)$/,"variant"),
            numeric:!!o.numeric,caseFirst:choice(o.caseFirst,/^(upper|lower|false)$/,"false"),
            ignorePunctuation:!!o.ignorePunctuation};
    }
    function unpunctuated(value){
        // English ASCII subset. Keep symbols such as $, + and = significant.
        let result="",start=0;
        for(let i=0;i<value.length;i++){
            if(P.indexString(" !\"#%&'()*,-./:;?@[\\]_{}",value[i])<0)continue;
            result+=cut(value,start,i);
            start=i+1;
        }
        return result+cut(value,start);
    }
    const digit=c=>c>="0"&&c<="9";
    function compare(s,a,b){
        a=text(a);b=text(b);
        if(a.length>65536||b.length>65536)invalid();
        if(s.ignorePunctuation){a=unpunctuated(a);b=unpunctuated(b)}
        if(a===b)return 0;
        const x=lower(a),y=lower(b);
        if(x!==y)return s.numeric?compareDigits(x,y):x<y?-1:1;
        if(s.sensitivity==="base"||s.sensitivity==="accent")return 0;
        return (a<b)===(s.caseFirst==="upper")?-1:1;
    }
    function compareDigits(x,y){
        let i=0,j=0;
        while(i<x.length&&j<y.length){
            if(digit(x[i])&&digit(y[j])){
                while(x[i]==="0")i++;
                while(y[j]==="0")j++;
                const u=i,v=j;
                while(digit(x[i]))i++;
                while(digit(y[j]))j++;
                if(i-u!==j-v)return i-u<j-v?-1:1;
                const left=cut(x,u,i),right=cut(y,v,j);
                if(left!==right)return left<right?-1:1;
            }else{
                if(x[i]!==y[j])return x[i]<y[j]?-1:1;
                i++;j++;
            }
        }
        if(i<x.length||j<y.length)return i<x.length?1:-1;
        return 0;
    }
    function Collator(l=undefined,o){
        if(!new.target)return new Collator(l,o);
        const s=collatorOptions(l,o);
        put(this,Collator,s,(a,b)=>compare(s,a,b));
    }
    class PluralRules{
        constructor(l,o={__proto__:null}){
            const lang=locale(l),type=choice(o.type,/^(ordinal|cardinal)$/,"cardinal");
            const min=digits(o.minimumFractionDigits,0),max=digits(o.maximumFractionDigits,min>3?min:3);
            if(max<min)invalid();
            put(this,PluralRules,{__proto__:null,locale:lang,type,minimumFractionDigits:min,maximumFractionDigits:max});
        }
        select(n){
            const s=get(this,PluralRules).options;
            n=abs(+n);
            if(!P.isFinite(n))return "other";
            n=+P.fixed(n,s.maximumFractionDigits);
            if(s.type!=="ordinal")return !s.minimumFractionDigits&&n===1?"one":"other";
            return n%100>=11&&n%100<=13?"other":n%10===1?"one":n%10===2?"two":n%10===3?"few":"other";
        }
        selectRange(start,end){
            get(this,PluralRules);
            if(start===undefined||end===undefined)illegal();
            const a=+start,b=+end;
            if(a!==a||b!==b)invalid();
            // The English plural range table always selects other.
            return "other";
        }
    }
    class RelativeTimeFormat{
        constructor(l,o={__proto__:null}){
            put(this,RelativeTimeFormat,{__proto__:null,locale:locale(l),numeric:choice(o.numeric,/^(auto|always)$/,"always")});
        }
        format(n,u){return relative(this,n,u,false)}
        formatToParts(n,u){return relative(this,n,u,true)}
    }
    function relative(self,n,u,parts){
        const s=get(self,RelativeTimeFormat).options;
        const literal=value=>parts?[{type:"literal",value}]:value;
        n=+n;u=text(u);if(!P.isFinite(n)||!P.regexpExec(/^(second|minute|hour|day|week|month|quarter|year)s?$/,u))invalid();
        if(u[u.length-1]==="s")u=cut(u,0,-1);
        if(s.numeric==="auto"&&n%1===0&&abs(n)<=1){
            if(u==="day")return literal(n<0?"yesterday":n>0?"tomorrow":"today");
            if(u==="second"&&!n)return literal("now");
            if(!n&&(u==="hour"||u==="minute"))return literal("this "+u);
            if(u!=="second"&&u!=="minute"&&u!=="hour")return literal((n<0?"last ":n>0?"next ":"this ")+u);
        }
        const past=n<0||1/n===-Infinity;
        const digits=formatNumber(numberOptions(s.locale),abs(n));
        const end=" "+u+(digits==="1"?"":"s")+(past?" ago":"");
        if(!parts)return (past?"":"in ")+digits+end;
        const out=[];
        if(!past)push(out,{type:"literal",value:"in "});
        for(let i=0;i<digits.length;){
            const start=i,c=digits[i++];
            let type;
            if(c===",")type="group";
            else if(c===".")type="decimal";
            else{
                type=digits[start-1]==="."?"fraction":"integer";
                while(i<digits.length&&digits[i]!==","&&digits[i]!==".")i++;
            }
            push(out,{type,value:cut(digits,start,i),unit:u});
        }
        push(out,{type:"literal",value:end});
        return out;
    }
    class ListFormat{
        constructor(l,o={__proto__:null}){
            put(this,ListFormat,{__proto__:null,locale:locale(l),
                type:choice(o.type,/^(conjunction|disjunction|unit)$/,"conjunction"),
                style:choice(o.style,/^(long|short|narrow)$/,"long")});
        }
        format(values=undefined){return formatList(this,values,false)}
        formatToParts(values=undefined){return formatList(this,values,true)}
    }
    function formatList(self,values,parts){
        const s=get(self,ListFormat).options,items=[],out=[];
        let size=0,result="";
        if(values!==undefined)for(const v of values){
            if(typeof v!=="string")illegal();
            size+=v.length;
            if(items.length>=1024||size>65536)invalid();
            push(items,v);
        }
        const join=s.style==="narrow"&&s.type==="unit"?" ":", ";
        const last=s.type==="unit"||s.type==="conjunction"&&s.style==="narrow"?join:
            (items.length>2?",":"")+(s.type==="disjunction"?" or ":s.style==="short"?" & ":" and ");
        for(let i=0;i<items.length;i++){
            const sep=!i?"":i===items.length-1?last:join;
            size+=sep.length;
            if(size>65536)invalid();
            if(parts){
                if(i)push(out,{type:"literal",value:sep});
                push(out,{type:"element",value:items[i]});
            }else result+=sep+items[i];
        }
        return parts?out:result;
    }
    class Segmenter{
        constructor(l,o={__proto__:null}){
            put(this,Segmenter,{__proto__:null,locale:locale(l),
                granularity:choice(o.granularity,/^(word|sentence|grapheme)$/,"grapheme")});
        }
        segment(input){
            const g=get(this,Segmenter).options.granularity;
            input=text(input);
            const word=g==="word",a=segments(input,word?1:g==="sentence"?2:0);
            const result={__proto__:segmentPrototype};
            put(result,segmentPrototype,{__proto__:null,input,word,a});
            return result;
        }
    }
    function segmentItem(s,i){
        const {input,word,a}=s,index=i?a[i-2]:0,segment=cut(input,index,a[i]);
        return word?{segment,index,input,isWordLike:a[i+1]}:{segment,index,input};
    }
    function* iterateSegments(s){
        for(let i=0;i<s.a.length;i+=2)yield segmentItem(s,i);
    }
    const segmentPrototype={};
    def(segmentPrototype,"containing",{__proto__:null,writable:true,configurable:true,
        value:function containing(x=undefined){
            const s=get(this,segmentPrototype).options;
            x=+x||0;x=x<0?-P.floor(-x):P.floor(x);
            if(x<0||x>=s.input.length)return;
            let lo=0,hi=s.a.length/2;
            while(lo<hi){
                const mid=(lo+hi)>>>1;
                if(x<s.a[mid*2])hi=mid;else lo=mid+1;
            }
            return segmentItem(s,lo*2);
        }});
    def(segmentPrototype,P.iterator,{__proto__:null,writable:true,configurable:true,
        value:function(){return iterateSegments(get(this,segmentPrototype).options)}});
    function setup(C,action){
        def(C,"supportedLocalesOf",{__proto__:null,configurable:true,writable:true,value:supported});
        def(C.prototype,"resolvedOptions",{__proto__:null,configurable:true,writable:true,
            value:function resolvedOptions(){
                const s=get(this,C).options;
                if(C===PluralRules)return {...s,pluralCategories:s.type==="ordinal"?["few","one","two","other"]:["one","other"]};
                return {...s};
            }});
        if(action)def(C.prototype,action,{__proto__:null,configurable:true,get(){return get(this,C).action}});
    }
    setup(NumberFormat,"format");setup(DateTimeFormat,"format");setup(Collator,"compare");
    setup(PluralRules);setup(RelativeTimeFormat);setup(ListFormat);setup(Segmenter);
    const Intl={NumberFormat,DateTimeFormat,Collator,PluralRules,RelativeTimeFormat,ListFormat,Segmenter,getCanonicalLocales:locales};
    const method=(p,k,value)=>share(p,k,{__proto__:null,value,writable:true,configurable:true});
    method(P.global,"Intl",Intl);
    // Replacing a public formatter or its parent does not affect these built-ins.
    method(P.numberProto,"toLocaleString",function(l,o){
        const n=P.numberValue(this);return formatNumber(numberOptions(l,o),n);
    });
    method(P.stringProto,"localeCompare",function(s,l,o){
        if(this==null)illegal();
        const left=text(this),right=text(s);return compare(collatorOptions(l,o),left,right);
    });
    method(P.dateProto,"toLocaleString",function(l,o){return dateString(this,l,o,"both")});
    method(P.dateProto,"toLocaleDateString",function(l,o){return dateString(this,l,o,"date")});
    method(P.dateProto,"toLocaleTimeString",function(l,o){return dateString(this,l,o,"time")});
})
