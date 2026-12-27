// Reads what a page asks of `Intl`. The formatting and the locale data are native (mod.rs). No
// answer depends on the machine's locale; its time zone is the one that `Date` has.
(function(P,share,segments,zone,available,data,openNumber,formatNumber,openDate,formatDate,openCollator,collate){
    "use strict";
    const str=P.String,cut=P.stringSlice,def=P.defineProperty,abs=P.abs,lower=P.toLower;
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
    const renamed={__proto__:null,iw:"he",in:"id",ji:"yi",mo:"ro",sh:"sr-Latn",tl:"fil",jw:"jv"};
    function canonical(value){
        if(value===null||typeof value!=="string"&&typeof value!=="object"&&typeof value!=="function")illegal();
        return known(text(value)).tag;
    }
    // What a tag means: its canonical form, its parts and the locale with data for it. A page
    // names the same few over and over.
    let memo={__proto__:null},kept=0;
    function known(raw){
        const old=memo["$"+raw];
        if(old)return old;
        const tag=canonicalize(raw),{base,found}=keywords(tag);
        const made={__proto__:null,tag,found,best:available(base)};
        if(++kept>5000){memo={__proto__:null};kept=1}
        return memo["$"+raw]=made;
    }
    function canonicalize(tag){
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
        // Codes that have another one today.
        const at=P.indexString(out,"-"),old=at<0?out:cut(out,0,at),now=renamed[old];
        if(!now)return out;
        const rest=at<0?"":cut(out,at);
        return now==="sr-Latn"&&P.regexpExec(/^-[A-Z][a-z]{3}(?:-|$)/,rest)?"sr"+rest:now+rest;
    }
    function locales(arg){
        if(arg===null)illegal();
        const src=typeof arg==="string"?[arg]:arg??[],out=[];
        // Get length once. Its getter can change both the object and future reads.
        const length=P.floor(+src.length)||0,had={__proto__:null};
        if(length>1024)invalid();
        for(let i=0;i<length;i++){
            if(!(i in src))continue;
            const tag=canonical(src[i]);
            if(!had["$"+tag]){had["$"+tag]=true;push(out,tag)}
        }
        return out;
    }
    // The `-u-` keywords of a canonical tag, and the tag without them.
    function keywords(tag){
        const at=P.indexString(tag,"-u-"),found={__proto__:null};
        if(at<0)return {__proto__:null,base:tag,found};
        let rest=cut(tag,at+3),key="",value="",out="";
        // Another extension or a private part ends the keywords.
        const next=P.regexpExec(/-[a-z0-9](?=-)/,rest);
        if(next){out=cut(rest,next.index);rest=cut(rest,0,next.index)}
        rest+="-";
        for(let i=0,from=0;i<rest.length;i++)if(rest[i]==="-"){
            const s=cut(rest,from,i);from=i+1;
            if(s.length===2){if(key&&found[key]===undefined)found[key]=value;key=s;value=""}
            else if(key)value+=(value?"-":"")+s;
        }
        if(key&&found[key]===undefined)found[key]=value;
        return {__proto__:null,base:cut(tag,0,at)+out,found};
    }
    function supported(arg,options=undefined){
        const list=locales(arg),out=[];
        if(options===null)illegal();
        if(options!==undefined)choice(options.localeMatcher,/^(lookup|best fit)$/,"best fit");
        for(let i=0;i<list.length;i++)if(known(list[i]).best)push(out,list[i]);
        return out;
    }
    const digitsOf=nu=>nu&&data("und","D."+nu)!==undefined;
    // The locale to use, and what its tag asked for.
    function pick(arg){
        const list=locales(arg);
        for(let i=0;i<list.length;i++){
            const {found,best:tag}=known(list[i]);
            if(tag)return {__proto__:null,tag,found};
        }
        return {__proto__:null,tag:"en-US",found:{__proto__:null}};
    }
    const language=tag=>{const i=P.indexString(tag,"-");return i<0?tag:cut(tag,0,i)};
    // The numbering system an option or the tag asks for, or the locale's own.
    function numbering(where,option){
        if(option!==undefined){
            option=lower(text(option));
            if(!P.regexpExec(/^[a-z0-9]{3,8}(?:-[a-z0-9]{3,8})*$/,option))invalid();
        }
        if(digitsOf(option))return option;
        const nu=where.found.nu;
        if(option===undefined&&digitsOf(nu)){where.suffix="-u-nu-"+nu;return nu}
        return data(where.tag,"ns")??"latn";
    }
    function count(x,min,max,fallback){
        if(x===undefined)return fallback;
        x=+x;if(!(x>=min&&x<=max))invalid();
        return P.floor(x);
    }
    const modes=/^(ceil|floor|expand|trunc|halfCeil|halfFloor|halfExpand|halfTrunc|halfEven)$/;
    const steps=/^(1|2|5|10|20|25|50|100|200|250|500|1000|2000|2500|5000)$/;
    // ECMA-402's SetNumberFormatDigitOptions.
    function digitOptions(s,o,least,most,compact){
        s.minimumIntegerDigits=count(o.minimumIntegerDigits,1,21,1);
        let minF=o.minimumFractionDigits,maxF=o.maximumFractionDigits;
        let minS=o.minimumSignificantDigits,maxS=o.maximumSignificantDigits;
        const step=count(o.roundingIncrement,1,5000,1);
        if(!P.regexpExec(steps,str(step)))invalid();
        const mode=choice(o.roundingMode,modes,"halfExpand");
        const priority=choice(o.roundingPriority,/^(auto|morePrecision|lessPrecision)$/,"auto");
        const zeros=choice(o.trailingZeroDisplay,/^(auto|stripIfInteger)$/,"auto");
        const hasS=minS!==undefined||maxS!==undefined,hasF=minF!==undefined||maxF!==undefined;
        const auto=priority==="auto",useS=!auto||hasS,useF=!auto||!hasS&&(hasF||!compact);
        if(step!==1)most=least;
        if(useF){
            if(hasF){
                minF=count(minF,0,100);maxF=count(maxF,0,100);
                if(minF===undefined)minF=least<maxF?least:maxF;
                else if(maxF===undefined)maxF=most>minF?most:minF;
                else if(minF>maxF)invalid();
            }else{minF=least;maxF=most}
            s.minimumFractionDigits=minF;s.maximumFractionDigits=maxF;
        }
        if(useS){
            minS=count(minS,1,21,1);maxS=count(maxS,minS,21,21);
            s.minimumSignificantDigits=minS;s.maximumSignificantDigits=maxS;
        }
        let resolved=priority;
        if(!useF&&!useS){
            s.minimumFractionDigits=0;s.maximumFractionDigits=0;
            s.minimumSignificantDigits=1;s.maximumSignificantDigits=2;
            resolved="morePrecision";
        }
        if(step!==1){
            if(useS)illegal();
            if(s.minimumFractionDigits!==s.maximumFractionDigits)invalid();
        }
        // They come last in `resolvedOptions`.
        return ()=>{
            s.roundingIncrement=step;s.roundingMode=mode;s.roundingPriority=resolved;s.trailingZeroDisplay=zeros;
        };
    }
    const units=/^(acre|bit|byte|celsius|centimeter|day|degree|fahrenheit|fluid-ounce|foot|gallon|gigabit|gigabyte|gram|hectare|hour|inch|kilobit|kilobyte|kilogram|kilometer|liter|megabit|megabyte|meter|microsecond|mile|mile-scandinavian|milliliter|millimeter|millisecond|minute|month|nanosecond|ounce|percent|petabyte|pound|second|stone|terabit|terabyte|week|yard|year)$/;
    function unitOption(value){
        if(value===undefined)return;
        value=text(value);
        const at=P.indexString(value,"-per-");
        if(!(at<0?P.regexpExec(units,value):P.regexpExec(units,cut(value,0,at))&&P.regexpExec(units,cut(value,at+5))))
            throw new P.RangeError("Invalid Intl unit: "+cut(value,0,64));
        return value;
    }
    function numberOptions(l,o={__proto__:null}){
        const where=pick(l);
        const nu=numbering(where,o.numberingSystem);
        const style=choice(o.style,/^(decimal|percent|currency|unit)$/,"decimal");
        const code=o.currency,currency=code===undefined?undefined:P.toUpper(choice(code,/^[a-zA-Z]{3}$/));
        const display=choice(o.currencyDisplay,/^(code|symbol|narrowSymbol|name)$/,"symbol");
        const accounting=choice(o.currencySign,/^(standard|accounting)$/,"standard");
        const unit=unitOption(o.unit),unitDisplay=choice(o.unitDisplay,/^(short|narrow|long)$/,"short");
        if(style==="currency"&&!currency||style==="unit"&&!unit)illegal();
        const s={__proto__:null,locale:where.tag+(where.suffix??""),numberingSystem:nu,style};
        if(style==="currency"){s.currency=currency;s.currencyDisplay=display;s.currencySign=accounting}
        if(style==="unit"){s.unit=unit;s.unitDisplay=unitDisplay}
        const notation=choice(o.notation,/^(standard|scientific|engineering|compact)$/,"standard");
        let least=0,most=style==="percent"?0:3;
        if(style==="currency"&&notation==="standard")least=most=+(data("und","f."+currency)??2);
        else if(style==="currency")most=0;
        const compact=notation==="compact";
        const finish=digitOptions(s,o,least,most,compact);
        const compactDisplay=choice(o.compactDisplay,/^(short|long)$/,"short");
        let grouping=o.useGrouping;
        if(grouping===undefined||grouping==="true"||grouping==="false")grouping=compact?"min2":"auto";
        else if(grouping===true)grouping="always";
        else if(!grouping)grouping=false;
        else grouping=choice(grouping,/^(min2|auto|always)$/);
        s.useGrouping=grouping;s.notation=notation;
        if(compact)s.compactDisplay=compactDisplay;
        s.signDisplay=choice(o.signDisplay,/^(auto|never|always|exceptZero|negative)$/,"auto");
        finish();
        s.tag=where.tag;
        return s;
    }
    // A number, BigInt or decimal string as the text of its exact value.
    function numeral(x){
        if(typeof x==="string"){
            const m=P.regexpExec(/^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)\s*$/,x);
            if(m)return m[1];
        }
        // Negating twice makes a number or BigInt of an object, whichever it holds.
        if(typeof x==="object"||typeof x==="function")x=-(-x);
        if(typeof x==="bigint")return str(x);
        x=+x;
        return x===0&&1/x<0?"-0":str(x);
    }
    const flat=list=>{
        const out=[];
        for(let i=0;i<list.length;i+=2)push(out,{type:list[i],value:list[i+1]});
        return out;
    };
    const flatRange=list=>{
        const out=[];
        for(let i=0;i<list.length;i+=3)push(out,{type:list[i],value:list[i+1],source:list[i+2]});
        return out;
    };
    const method=(p,k,value)=>def(p,k,{__proto__:null,value,writable:true,configurable:true});
    // What `resolvedOptions` does not show.
    function shown(s){
        const out={};
        const keys=P.keys(s);
        for(let i=0;i<keys.length;i++)if(keys[i]!=="tag"&&keys[i]!=="handle"&&keys[i]!=="machine"&&s[keys[i]]!==undefined)
            def(out,keys[i],{__proto__:null,value:s[keys[i]],writable:true,configurable:true,enumerable:true});
        return out;
    }
    function NumberFormat(l=undefined,o){
        if(!new.target)return new NumberFormat(l,o);
        const s=numberOptions(l,o);
        s.handle=openNumber(s.tag,s);
        put(this,NumberFormat,s,x=>formatNumber(s.handle,numeral(x),0));
    }
    method(NumberFormat.prototype,"formatToParts",function formatToParts(value){
        return flat(formatNumber(get(this,NumberFormat).options.handle,numeral(value),1));
    });
    function numberRange(self,a,b,what){
        const {handle}=get(self,NumberFormat).options;
        if(a===undefined||b===undefined)illegal();
        a=numeral(a);b=numeral(b);
        if(a==="NaN"||b==="NaN")invalid();
        return formatNumber(handle,a,what,b);
    }
    method(NumberFormat.prototype,"formatRange",function formatRange(a,b){return numberRange(this,a,b,4)});
    method(NumberFormat.prototype,"formatRangeToParts",function formatRangeToParts(a,b){return flatRange(numberRange(this,a,b,5))});

    const letters={__proto__:null,h11:"K",h12:"h",h23:"H",h24:"k",K:"h11",h:"h12",H:"h23",k:"h24"};
    const repeat=(c,n)=>{let s="";while(n-->0)s+=c;return s};
    const widths={__proto__:null,"numeric":1,"2-digit":2,"short":3,"long":4,"narrow":5};
    const zones={__proto__:null,short:"z",long:"zzzz",shortOffset:"O",longOffset:"OOOO",shortGeneric:"v",longGeneric:"vvvv"};
    const fieldOf={__proto__:null,G:"era",y:"year",M:"month",L:"month",d:"day",E:"weekday",c:"weekday",B:"dayPeriod",
        h:"hour",H:"hour",K:"hour",k:"hour",m:"minute",s:"second",S:"fractionalSecondDigits"};
    function dateOptions(l,o={__proto__:null},usage="format"){
        const where=pick(l);
        const calendar=o.calendar;
        if(calendar!==undefined&&!P.regexpExec(/^[a-zA-Z0-9]{3,8}(?:-[a-zA-Z0-9]{3,8})*$/,text(calendar)))invalid();
        const nu=numbering(where,o.numberingSystem);
        const h12=o.hour12===undefined?undefined:!!o.hour12;
        let cycle=choice(o.hourCycle,/^(h11|h12|h23|h24)$/);
        const {hc}=where.found;
        if(hc&&letters[hc]&&hc.length===3){
            if(cycle===undefined&&h12===undefined)cycle=hc;
            if(cycle===hc&&h12===undefined)where.suffix="-u-hc-"+hc+(where.suffix?cut(where.suffix,2):"");
        }
        const name=o.timeZone,here=machine(),timeZone=name===undefined?here:zone(text(name));
        if(timeZone===undefined)throw new P.RangeError("Invalid time zone: "+cut(text(name),0,64));
        const num=/^(numeric|2-digit)$/,word=/^(long|short|narrow)$/,styles=/^(full|long|medium|short)$/;
        const weekday=choice(o.weekday,word),era=choice(o.era,word),year=choice(o.year,num);
        const month=choice(o.month,/^(numeric|2-digit|long|short|narrow)$/),day=choice(o.day,num);
        const period=choice(o.dayPeriod,word),hour=choice(o.hour,num),minute=choice(o.minute,num),second=choice(o.second,num);
        const fraction=count(o.fractionalSecondDigits,1,3);
        const zoneName=choice(o.timeZoneName,/^(short|long|shortOffset|longOffset|shortGeneric|longGeneric)$/);
        choice(o.formatMatcher,/^(basic|best fit)$/);
        const dateStyle=choice(o.dateStyle,styles),timeStyle=choice(o.timeStyle,styles);
        const date=weekday||year||month||day,time=period||hour||minute||second||fraction;
        if((dateStyle||timeStyle)&&(date||time||era||zoneName))illegal();
        if(usage==="date"&&timeStyle||usage==="time"&&dateStyle)illegal();
        const s={__proto__:null,locale:where.tag+(where.suffix??""),calendar:"gregory",numberingSystem:nu,timeZone,
            hourCycle:undefined,hour12:undefined,tag:where.tag,
            // An offset that a page names is just that, also in summer.
            machine:name===undefined||timeZone===here&&!P.regexpExec(/^[+-]/,here)};
        const ask={__proto__:null,numberingSystem:nu,timeZone,cycle:letters[cycle],hour12:h12,dateStyle,timeStyle};
        if(!dateStyle&&!timeStyle){
            const wantsDate=!(usage==="time"?time:date||(usage!=="date"&&time))&&usage!=="time";
            const wantsTime=!(usage==="date"?date:time||(usage!=="time"&&date))&&(usage==="time"||usage==="both");
            const f=(c,v,fallback)=>{const n=widths[v??fallback];return n?repeat(c,n):""};
            const d=wantsDate?"numeric":undefined,t=wantsTime?"numeric":undefined;
            ask.fields=f("G",era)+f("y",year,d)+f("M",month,d)+f("E",weekday)+f("d",day,d)+f("B",period)+
                f("H",hour,t)+f("m",minute,t)+f("s",second,t)+repeat("S",fraction??0)+(zoneName?zones[zoneName]:"");
        }
        const opened=openDate(where.tag,ask),h=opened[2];
        s.handle=opened[0];
        if(h){s.hourCycle=letters[h];s.hour12=h==="h"||h==="K"}
        if(dateStyle||timeStyle){s.dateStyle=dateStyle;s.timeStyle=timeStyle;return s}
        const found={__proto__:null},fields=opened[1];
        for(let i=0,from=0;i<fields.length;i++)if(fields[i]===" "){
            const c=fields[from],n=i-from,k=fieldOf[c];from=i+1;
            if(k)found[k]=c==="S"?n:n===1&&(c==="E"||c==="c"||c==="G"||c==="B")?"short":
                n===1?"numeric":n===2?(c==="E"||c==="c"?"short":"2-digit"):n===3?"short":n===4?"long":"narrow";
        }
        s.weekday=found.weekday;s.era=found.era;s.year=found.year;s.month=found.month;s.day=found.day;
        s.dayPeriod=period&&found.dayPeriod;s.hour=found.hour;s.minute=found.minute;s.second=found.second;
        s.fractionalSecondDigits=found.fractionalSecondDigits;s.timeZoneName=zoneName;
        return s;
    }
    function moment(x){
        // A copy, so that a date's own members are not read.
        const v=x===undefined?P.dateTime(new P.Date()):P.dateTime(new P.Date(+x));
        if(!P.isFinite(v))invalid();
        return v;
    }
    // How far the machine's clock is from UTC, in seconds.
    const offset=ms=>-60*P.dateOffset(new P.Date(ms));
    const machine=()=>{const now=P.dateTime(new P.Date());return zone(offset(now),now)};
    const write=(s,a,what,b)=>s.machine?
        formatDate(s.handle,a,what,b,offset(a),b===undefined?b:offset(b)):formatDate(s.handle,a,what,b);
    function DateTimeFormat(l=undefined,o){
        if(!new.target)return new DateTimeFormat(l,o);
        const s=dateOptions(l,o);
        put(this,DateTimeFormat,s,x=>write(s,moment(x),0));
    }
    method(DateTimeFormat.prototype,"formatToParts",function formatToParts(value){
        return flat(write(get(this,DateTimeFormat).options,moment(value),1));
    });
    function dateRange(self,a,b,what){
        const s=get(self,DateTimeFormat).options;
        if(a===undefined||b===undefined)illegal();
        return write(s,moment(a),what,moment(b));
    }
    method(DateTimeFormat.prototype,"formatRange",function formatRange(a,b){return dateRange(this,a,b,4)});
    method(DateTimeFormat.prototype,"formatRangeToParts",function formatRangeToParts(a,b){return flatRange(dateRange(this,a,b,5))});
    function dateString(self,l,o,usage){
        const value=P.dateTime(self);
        return P.isFinite(value)?write(dateOptions(l,o,usage),value,0):"Invalid Date";
    }

    function collatorOptions(l,o={__proto__:null}){
        const where=pick(l),lang=language(where.tag);
        const usage=choice(o.usage,/^(sort|search)$/,"sort");
        let numeric=o.numeric;
        numeric=numeric===undefined?where.found.kn!==undefined&&where.found.kn!=="false":!!numeric;
        const first=choice(o.caseFirst,/^(upper|lower|false)$/,where.found.kf??(lang==="da"?"upper":"false"));
        const sensitivity=choice(o.sensitivity,/^(variant|accent|case|base)$/,"variant");
        const ignorePunctuation=o.ignorePunctuation===undefined?lang==="th":!!o.ignorePunctuation;
        return {__proto__:null,locale:where.tag,usage,sensitivity,ignorePunctuation,collation:"default",numeric,caseFirst:first,
            handle:openCollator(P.indexString(where.tag,"sr-Latn")?lang:"hr",sensitivity,numeric,first==="upper",ignorePunctuation)};
    }
    function compare(s,a,b){
        a=text(a);b=text(b);
        if(a.length>65536||b.length>65536)invalid();
        return a===b?0:collate(s.handle,a,b);
    }
    function Collator(l=undefined,o){
        if(!new.target)return new Collator(l,o);
        const s=collatorOptions(l,o);
        put(this,Collator,s,(a,b)=>compare(s,a,b));
    }

    class PluralRules{
        constructor(l=undefined,o={__proto__:null}){
            const where=pick(l),type=choice(o.type,/^(ordinal|cardinal)$/,"cardinal");
            const notation=choice(o.notation,/^(standard|scientific|engineering|compact)$/,"standard"),compact=notation==="compact";
            const width=choice(o.compactDisplay,/^(short|long)$/,"short");
            const s={__proto__:null,locale:where.tag,type,notation,tag:where.tag};
            if(compact)s.compactDisplay=width;
            const finish=digitOptions(s,o,0,compact?0:3,compact);
            s.pluralCategories=categories(s);
            finish();
            s.handle=openNumber(where.tag,s);
            put(this,PluralRules,s);
        }
        select(n){
            const s=get(this,PluralRules).options;
            return formatNumber(s.handle,numeral(+n),s.type==="ordinal"?3:2);
        }
        selectRange(start,end){
            const s=get(this,PluralRules).options;
            if(start===undefined||end===undefined)illegal();
            const a=+start,b=+end;
            if(a!==a||b!==b)invalid();
            const x=this.select(a),y=this.select(b);
            return data(s.tag,"q."+x+"."+y)??"other";
        }
    }
    function categories(s){
        const out=[],p=s.type==="ordinal"?"o.":"p.",names=["zero","one","two","few","many"];
        for(let i=0;i<5;i++)if(data(s.tag,p+names[i])!==undefined)push(out,names[i]);
        push(out,"other");
        return out;
    }

    class RelativeTimeFormat{
        constructor(l=undefined,o={__proto__:null}){
            const where=pick(l),nu=numbering(where,o.numberingSystem);
            const style=choice(o.style,/^(long|short|narrow)$/,"long"),numeric=choice(o.numeric,/^(auto|always)$/,"always");
            const s={__proto__:null,locale:where.tag+(where.suffix??""),style,numeric,numberingSystem:nu,tag:where.tag};
            s.handle=openNumber(where.tag,{__proto__:null,numberingSystem:nu,useGrouping:"auto",maximumFractionDigits:3});
            put(this,RelativeTimeFormat,s);
        }
        format(n,u){return relative(this,n,u,false)}
        formatToParts(n,u){return relative(this,n,u,true)}
    }
    function relative(self,n,u,parts){
        const s=get(self,RelativeTimeFormat).options;
        n=+n;u=text(u);
        if(!P.isFinite(n)||!P.regexpExec(/^(second|minute|hour|day|week|month|quarter|year)s?$/,u))invalid();
        if(u[u.length-1]==="s")u=cut(u,0,-1);
        const key="r."+u+"."+s.style[0]+".";
        if(s.numeric==="auto"){
            const word=data(s.tag,key+str(n));
            if(word!==undefined)return parts?[{type:"literal",value:word}]:word;
        }
        const past=n<0||1/n===-Infinity,size=str(abs(n)),way=key+(past?"p.":"f.");
        const pattern=data(s.tag,way+formatNumber(s.handle,size,2))??data(s.tag,way+"other");
        const at=P.indexString(pattern,"{0}");
        // Some languages have a word for one, without the number.
        const before=at<0?pattern:cut(pattern,0,at),after=at<0?"":cut(pattern,at+3);
        if(!parts)return at<0?pattern:before+formatNumber(s.handle,size,0)+after;
        const out=[];
        if(before)push(out,{type:"literal",value:before});
        if(at>=0){
            const list=formatNumber(s.handle,size,1);
            for(let i=0;i<list.length;i+=2)push(out,{type:list[i],value:list[i+1],unit:u});
        }
        if(after)push(out,{type:"literal",value:after});
        return out;
    }

    class ListFormat{
        constructor(l=undefined,o={__proto__:null}){
            const where=pick(l);
            const type=choice(o.type,/^(conjunction|disjunction|unit)$/,"conjunction");
            const style=choice(o.style,/^(long|short|narrow)$/,"long");
            put(this,ListFormat,{__proto__:null,locale:where.tag,type,style,tag:where.tag});
        }
        format(values=undefined){return formatList(this,values,false)}
        formatToParts(values=undefined){return formatList(this,values,true)}
    }
    // What a list pattern has before, between and after its two places.
    function pieces(all,index){
        let from=0;
        for(;index>0;index--)from=P.indexString(all,"\u001f",from)+1;
        const end=P.indexString(all,"\u001f",from),p=end<0?cut(all,from):cut(all,from,end);
        const a=P.indexString(p,"{0}"),b=P.indexString(p,"{1}");
        return {__proto__:null,before:cut(p,0,a),between:cut(p,a+3,b),after:cut(p,b+3)};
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
        const n=items.length;
        const add=(type,value)=>{
            if(!value)if(type==="literal")return;
            if(parts){
                const last=out[out.length-1];
                if(type==="literal"&&last?.type==="literal")last.value+=value;
                else push(out,{type,value});
            }else result+=value;
        };
        if(!n)return parts?out:"";
        const all=data(s.tag,"l."+(s.type==="unit"?"u":s.type[0])+"."+s.style[0]);
        const lang=language(s.tag),spanish=lang==="es";
        for(let i=0;i<n;i++){
            const p=n<2?null:pieces(all,n===2?3:i===0||i===1?0:i===n-1?2:1);
            if(!i){
                if(p)add("literal",p.before);
                add("element",items[0]);
                continue;
            }
            let {between}=p;
            if(spanish){
                // "y" before the sound of i, "o" before the sound of o.
                if(between===" y "&&P.regexpExec(/^(?:i|hi(?!a|e))/i,items[i]))between=" e ";
                if(between===" o "&&P.regexpExec(/^(?:o|ho|8|11(?:\D|$))/i,items[i]))between=" u ";
            }
            // "ו" is part of the next word, unless that is in another script.
            if(lang==="he"&&between[between.length-1]==="\u05d5"&&!P.regexpExec(/^[\u0590-\u05ff]/,items[i]))between+="-";
            size+=between.length+p.after.length;
            if(size>65536)invalid();
            add("literal",between);add("element",items[i]);add("literal",p.after);
        }
        return parts?out:result;
    }

    class DisplayNames{
        constructor(l,o){
            if(l===undefined&&o===undefined||o===null||typeof o!=="object"&&typeof o!=="function")illegal();
            const where=pick(l),style=choice(o.style,/^(narrow|short|long)$/,"long");
            const type=choice(o.type,/^(language|region|script|currency|calendar|dateTimeField)$/);
            if(type===undefined)illegal();
            const fallback=choice(o.fallback,/^(code|none)$/,"code");
            const languageDisplay=choice(o.languageDisplay,/^(dialect|standard)$/,"dialect");
            const s={__proto__:null,locale:where.tag,style,type,fallback,tag:where.tag};
            if(type==="language")s.languageDisplay=languageDisplay;
            put(this,DisplayNames,s);
        }
        of(code){
            const s=get(this,DisplayNames).options,{type,tag}=s;
            code=text(code);
            let name;
            if(type==="region"){
                if(!P.regexpExec(/^(?:[a-zA-Z]{2}|\d{3})$/,code))invalid();
                code=P.toUpper(code);
                if(s.style!=="long")name=data(tag,"xR."+code);
                name??=data(tag,"xr."+code);
            }else if(type==="script"){
                if(!P.regexpExec(/^[a-zA-Z]{4}$/,code))invalid();
                code=P.toUpper(code[0])+lower(cut(code,1));
                name=data(tag,"xs."+code);
            }else if(type==="currency"){
                if(!P.regexpExec(/^[a-zA-Z]{3}$/,code))invalid();
                code=P.toUpper(code);
                name=data(tag,"cd."+code);
            }else if(type==="calendar"){
                if(!P.regexpExec(/^[a-zA-Z0-9]{3,8}(?:-[a-zA-Z0-9]{3,8})*$/,code))invalid();
                code=lower(code);
                name=data(tag,"xc."+code);
            }else if(type==="dateTimeField"){
                if(!P.regexpExec(/^(era|year|quarter|month|weekOfYear|weekday|day|dayPeriod|hour|minute|second|timeZoneName)$/,code))invalid();
                name=data(tag,"xf."+code+"."+s.style[0])??data(tag,"xf."+code+".l");
            }else if(type==="language"){
                code=canonical(code);
                name=languageName(s,code);
            }
            return name??(s.fallback==="code"?code:undefined);
        }
    }
    function languageName(s,code){
        const m=P.regexpExec(/^([a-z]+)(?:-([A-Z][a-z]{3}))?(?:-([A-Z]{2}|\d{3}))?$/,code);
        if(!m)return data(s.tag,"xl."+code);
        const lang=m[1],script=m[2],region=m[3],find=k=>data(s.tag,"xl."+k);
        const dialect=s.languageDisplay==="dialect";
        let name,left=script,right=region;
        if(dialect){
            if(script&&region&&(name=find(code)))return name;
            if(region&&(name=find(lang+"-"+region)))right=undefined;
            else if(script&&!region&&(name=find(lang+"-"+script)))left=undefined;
        }
        name??=find(lang);
        if(name===undefined)return;
        let more="";
        const add=v=>{more=more?P.replace(P.replace(data(s.tag,"xS"),"{0}",()=>more),"{1}",()=>v):v};
        if(left)add(data(s.tag,"xs."+left)??left);
        if(right)add(data(s.tag,"xr."+right)??right);
        return more?P.replace(P.replace(data(s.tag,"xp"),"{0}",()=>name),"{1}",()=>more):name;
    }

    const likely=k=>data("und","L."+k);
    function split(tag){
        const m=P.regexpExec(/^([a-z]{2,8})(?:-([A-Z][a-z]{3}))?(?:-([A-Z]{2}|\d{3}))?((?:-(?:[a-z0-9]{5,8}|\d[a-z0-9]{3}))*)/,tag);
        return {__proto__:null,language:m[1],script:m[2],region:m[3],variants:m[4],rest:cut(tag,m[0].length)};
    }
    const joinTag=t=>t.language+(t.script?"-"+t.script:"")+(t.region?"-"+t.region:"")+t.variants;
    function maximal(t){
        const {language:l,script:s,region:r}=t;
        if(s&&r&&l!=="und")return t;
        const full=(s&&r?likely(l+"-"+s+"-"+r):undefined)??(r?likely(l+"-"+r):undefined)??(s?likely(l+"-"+s):undefined)??likely(l)??(s?likely("und-"+s):undefined);
        if(full===undefined)return t;
        const f=split(full);
        return {__proto__:null,language:l==="und"?f.language:l,script:s??f.script,region:r??f.region,variants:t.variants,rest:t.rest};
    }
    class Locale{
        constructor(tag,o={__proto__:null}){
            if(typeof tag!=="string"&&(typeof tag!=="object"||tag===null))illegal();
            const inner=typeof tag==="object"?P.weakMapGet(slot,tag):undefined;
            tag=canonical(inner?.kind===Locale?inner.options.tag:tag);
            if(o===null)illegal();
            const {base,found}=keywords(tag),t=split(base);
            const part=(v,pattern)=>v===undefined?undefined:choice(v,pattern);
            const language=part(o.language,/^(?:[a-zA-Z]{2,3}|[a-zA-Z]{5,8})$/);
            const script=part(o.script,/^[a-zA-Z]{4}$/),region=part(o.region,/^(?:[a-zA-Z]{2}|\d{3})$/);
            if(language)t.language=lower(language);
            if(script)t.script=P.toUpper(script[0])+lower(cut(script,1));
            if(region)t.region=P.toUpper(region);
            const type=/^[a-zA-Z0-9]{3,8}(?:-[a-zA-Z0-9]{3,8})*$/;
            const set=(k,v)=>{if(v!==undefined)found[k]=lower(v)};
            set("ca",part(o.calendar,type));set("co",part(o.collation,type));
            set("hc",part(o.hourCycle,/^(h11|h12|h23|h24)$/));set("kf",part(o.caseFirst,/^(upper|lower|false)$/));
            if(o.numeric!==undefined)found.kn=o.numeric?"":"false";
            set("nu",part(o.numberingSystem,type));
            put(this,Locale,localeState(t,found));
        }
        get baseName(){return get(this,Locale).options.base}
        get language(){return get(this,Locale).options.parts.language}
        get script(){return get(this,Locale).options.parts.script}
        get region(){return get(this,Locale).options.parts.region}
        get calendar(){return get(this,Locale).options.found.ca}
        get collation(){return get(this,Locale).options.found.co}
        get hourCycle(){return get(this,Locale).options.found.hc}
        get caseFirst(){return get(this,Locale).options.found.kf}
        get numeric(){const {kn}=get(this,Locale).options.found;return kn!==undefined&&kn!=="false"}
        get numberingSystem(){return get(this,Locale).options.found.nu}
        toString(){return get(this,Locale).options.tag}
        maximize(){const s=get(this,Locale).options;return derived(maximal(s.parts),s.found)}
        minimize(){
            const s=get(this,Locale).options,full=maximal(s.parts),want=joinTag(full);
            const {language,script,region,variants,rest}=full;
            const tries=[[],[undefined,region],[script,undefined]];
            for(let i=0;i<3;i++){
                const t={__proto__:null,language,script:tries[i][0],region:tries[i][1],variants,rest};
                if(joinTag(maximal(t))===want)return derived(t,s.found);
            }
            return derived(full,s.found);
        }
        getTextInfo(){
            const {script}=maximal(get(this,Locale).options.parts);
            return {direction:P.regexpExec(/^(?:Arab|Hebr|Thaa|Syrc|Nkoo|Adlm|Rohg)$/,script??"")?"rtl":"ltr"};
        }
        getWeekInfo(){
            const {region}=maximal(get(this,Locale).options.parts);
            const day=k=>P.indexString("montuewedthufrisatsun",data("und",k+"."+region)??data("und",k+".001"))/3+1;
            const weekend=[],last=day("we");
            for(let i=day("ws");;i=i%7+1){push(weekend,i);if(i===last)break}
            return {firstDay:day("wf"),weekend};
        }
    }
    function localeState(parts,found){
        let tag=joinTag(parts),keys="";
        const base=tag,names=["ca","co","hc","kf","kn","nu"];
        for(let i=0;i<6;i++)if(found[names[i]]!==undefined)keys+="-"+names[i]+(found[names[i]]&&found[names[i]]!=="true"?"-"+found[names[i]]:"");
        if(keys)tag+="-u"+keys;
        return {__proto__:null,parts,found,base,tag:tag+parts.rest};
    }
    function derived(parts,found){
        const out={__proto__:Locale.prototype};
        put(out,Locale,localeState(parts,found));
        return out;
    }

    class Segmenter{
        constructor(l=undefined,o={__proto__:null}){
            put(this,Segmenter,{__proto__:null,locale:pick(l).tag,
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
        if(C!==Locale)method(C,"supportedLocalesOf",{supportedLocalesOf(locales){return supported(locales,arguments.length>1?arguments[1]:undefined)}}.supportedLocalesOf);
        if(C!==Locale)method(C.prototype,"resolvedOptions",function resolvedOptions(){
            const s=get(this,C).options,out=shown(s);
            if(C===PluralRules)out.pluralCategories=categories(s);
            return out;
        });
        if(action)def(C.prototype,action,{__proto__:null,configurable:true,get(){return get(this,C).action}});
        def(C.prototype,P.toStringTag,{__proto__:null,configurable:true,value:"Intl."+C.name});
    }
    setup(NumberFormat,"format");setup(DateTimeFormat,"format");setup(Collator,"compare");
    setup(PluralRules);setup(RelativeTimeFormat);setup(ListFormat);setup(Segmenter);setup(DisplayNames);setup(Locale);
    const Intl={};
    def(Intl,P.toStringTag,{__proto__:null,configurable:true,value:"Intl"});
    const members=[NumberFormat,DateTimeFormat,Collator,PluralRules,RelativeTimeFormat,ListFormat,Segmenter,DisplayNames,Locale];
    for(let i=0;i<members.length;i++)method(Intl,members[i].name,members[i]);
    method(Intl,"getCanonicalLocales",{getCanonicalLocales(l){return locales(l)}}.getCanonicalLocales);
    method(Intl,"supportedValuesOf",{supportedValuesOf(key){
        key=choice(key,/^(calendar|collation|currency|numberingSystem|timeZone|unit)$/,"");
        const all=key==="calendar"?"gregory":key==="collation"?"":key==="timeZone"?zone():data("und","V."+key),out=[];
        if(!key)invalid();
        for(let i=0,from=0;i<=all.length;i++)if(i===all.length||all[i]===" "){
            if(i>from)push(out,cut(all,from,i));
            from=i+1;
        }
        return out;
    }}.supportedValuesOf);
    const publish=(p,k,value)=>share(p,k,{__proto__:null,value,writable:true,configurable:true});
    publish(P.global,"Intl",Intl);
    // Replacing a public formatter or its parent does not affect these built-ins.
    // A page often formats a whole table with the same arguments.
    const plain={__proto__:null};
    publish(P.numberProto,"toLocaleString",function(l,o){
        const n=P.numberValue(this),simple=o===undefined&&(l===undefined||typeof l==="string");
        let handle=simple?plain["$"+l]:undefined;
        if(!handle){
            const s=numberOptions(l,o);
            handle=openNumber(s.tag,s);
            if(simple)plain["$"+l]=handle;
        }
        return formatNumber(handle,numeral(n),0);
    });
    publish(P.bigintProto,"toLocaleString",function(l,o){
        const n=P.bigintValue(this),s=numberOptions(l,o);
        return formatNumber(openNumber(s.tag,s),str(n),0);
    });
    let usual;
    publish(P.stringProto,"localeCompare",function(s,l,o){
        if(this==null)illegal();
        const left=text(this),right=text(s);
        if(l===undefined&&o===undefined)return compare(usual??=collatorOptions(),left,right);
        return compare(collatorOptions(l,o),left,right);
    });
    publish(P.dateProto,"toLocaleString",function(l,o){return dateString(this,l,o,"both")});
    publish(P.dateProto,"toLocaleDateString",function(l,o){return dateString(this,l,o,"date")});
    publish(P.dateProto,"toLocaleTimeString",function(l,o){return dateString(this,l,o,"time")});
})
