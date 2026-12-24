// CSSFontFeatureValuesRule uses the sheet binding's private rule records,
// edit rollback and captured primordials. No map data is handed to script.
(function (P,CSSRule,state,edit,fields,cap,fail) {
    "use strict";
    const records=new P.WeakMap(),str=P.String;
    const array=()=>P.setPrototypeOf([],null);
    const get=o=>{
        const m=P.weakMapGet(records,o);
        if(!m)throw new P.TypeError("Illegal invocation");
        return m;
    };
    function entry(key,escaped,numbers,order){
        let text=escaped+":";
        for(let i=0;i<numbers.length;i++)text+=" "+numbers[i];
        return {__proto__:null,key,numbers,order,text:text+";"};
    }
    function find(m,key){
        for(let i=0;i<m.list.length;i++)if(m.list[i].key===key)return i;
        return -1;
    }
    function copy(e){
        const result=[];
        for(let i=0;i<e.numbers.length;i++)P.defineProperty(result,i,{
            __proto__:null,value:e.numbers[i],configurable:true,enumerable:true,writable:true
        });
        return result;
    }
    function body(s){
        let text="";
        for(let i=0;i<s.maps.length;i++){
            const m=s.maps[i];
            if(!m.list.length)continue;
            if(text)text+=" ";
            text+="@"+m.kind+" {";
            for(let j=0;j<m.list.length;j++)text+=" "+m.list[j].text;
            text+=" }";
        }
        return cap(text);
    }
    function commit(m,list){
        const s=state(m.rule),before=m.list,old=s.body,delta=list.length-before.length;
        m.list=list;
        s.count+=delta;
        const undo=()=>{m.list=before;s.count-=delta;s.body=old;};
        try{s.body=body(s);}catch(e){undo();throw e;}
        edit(m.rule,undo);
    }
    // A replacement keeps its position. A deleted and reinserted key
    // receives a new order and is visited again by a live iterator.
    function step(m,c){
        const list=m.list;
        while(c.i && (c.i>list.length||list[c.i-1].order>c.last))c.i--;
        if(c.i===list.length)return null;
        const e=list[c.i++];
        c.last=e.order;
        return e;
    }
    function* iterate(m,kind){
        const c={__proto__:null,last:0,i:0};
        for(let e;(e=step(m,c));)yield kind===1?e.key:kind===2?copy(e):[e.key,copy(e)];
    }
    function indexes(value,max){
        const numbers=array();
        const method=value!==null && (typeof value==="object"||typeof value==="function")?value[P.iterator]:null;
        if(method==null)numbers[0]=value>>>0;
        else{
            // Invoke the caller's iterator once and close it on overflow.
            const iterable={__proto__:null,[P.iterator](){return P.reflectApply(method,value,[]);}};
            for(const number of iterable){
                if(numbers.length>=max)fail("QuotaExceededError");
                numbers[numbers.length]=number>>>0;
            }
        }
        return numbers;
    }
    function keyOf(args){
        if(!args.length)throw new P.TypeError("Expected a feature name");
        return cap(str(args[0]));
    }
    class CSSFontFeatureValuesMap{
        constructor(){throw new P.TypeError("Illegal constructor");}
        get size(){return get(this).list.length;}
        get(key){
            const m=get(this),i=find(m,keyOf(arguments));
            return i<0?undefined:copy(m.list[i]);
        }
        has(key){return find(get(this),keyOf(arguments))>=0;}
        set(key,value){
            const m=get(this),s=state(m.rule);
            if(arguments.length<2)throw new P.TypeError("Expected a name and a value");
            const k=cap(str(key)),numbers=indexes(value,s.maxIndexes);
            if(!k)fail("SyntaxError");
            const escaped=fields("key",k),at=find(m,k);
            if(at<0 && s.count>=s.maxNames)fail("QuotaExceededError");
            const list=array();
            for(let i=0;i<m.list.length;i++)list[i]=m.list[i];
            const order=at<0?++m.order:list[at].order;
            list[at<0?list.length:at]=entry(k,escaped,numbers,order);
            commit(m,list);
        }
        delete(key){
            const m=get(this),at=find(m,keyOf(arguments));
            if(at<0)return false;
            const list=array();
            for(let i=0;i<m.list.length;i++)if(i!==at)list[list.length]=m.list[i];
            commit(m,list);
            return true;
        }
        clear(){const m=get(this);if(m.list.length)commit(m,array());}
        keys(){return iterate(get(this),1);}
        values(){return iterate(get(this),2);}
        entries(){return iterate(get(this),0);}
        forEach(fn,thisArg=undefined){
            const m=get(this),c={__proto__:null,last:0,i:0};
            if(typeof fn!=="function")throw new P.TypeError("Expected a callback");
            for(let e;(e=step(m,c));)P.reflectApply(fn,thisArg,[copy(e),e.key,this]);
        }
    }
    const proto=CSSFontFeatureValuesMap.prototype;
    P.defineProperty(proto,P.iterator,{__proto__:null,value:proto.entries,writable:true,configurable:true});
    P.defineProperty(proto,P.toStringTag,{__proto__:null,value:"CSSFontFeatureValuesMap",configurable:true});
    class CSSFontFeatureValuesRule extends CSSRule{
        get fontFamily(){return state(this,CSSFontFeatureValuesRule).family;}
        set fontFamily(value){
            const s=state(this,CSSFontFeatureValuesRule),next=fields("family",cap(str(value)));
            if(s.family===next)return;
            const family=s.family,head=s.head;
            s.family=next;s.head="@font-feature-values "+next;
            edit(this,()=>{s.family=family;s.head=head;});
        }
    }
    const names=["annotation","ornaments","stylistic","swash","characterVariant","styleset"];
    for(let i=0;i<names.length;i++)P.defineProperty(CSSFontFeatureValuesRule.prototype,names[i],{
        __proto__:null,enumerable:true,configurable:true,
        get(){return state(this,CSSFontFeatureValuesRule).maps[i].object;}
    });
    function init(rule,s){
        const data=s.body===null?null:fields("parse",s.head,s.body);
        if(!data)return false;
        s.family=data[0];s.maxNames=data[1];s.maxIndexes=data[2];s.maps=array();s.count=0;
        for(let i=3;i<data.length;i+=2){
            const object=P.setPrototypeOf({},proto);
            const m={__proto__:null,object,rule,kind:data[i],list:array(),order:0};
            const entries=data[i+1];
            for(let j=0;j<entries.length;j+=3)
                m.list[m.list.length]=entry(entries[j],entries[j+1],entries[j+2],++m.order);
            s.count+=m.list.length;
            s.maps[s.maps.length]=m;
            P.weakMapSet(records,object,m);
        }
        return true;
    }
    function text(s){
        const block=body(s);
        return cap("@font-feature-values "+s.family+" { "+(block?block+" ":"")+"}");
    }
    return {__proto__:null,CSSFontFeatureValuesRule,init,text};
})
