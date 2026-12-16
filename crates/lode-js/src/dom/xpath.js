// Bounded XPath evaluator. The parser builds closures, never script source.
// Node sets and parser stacks are private arrays without a prototype.
(function(P,share,K,revision){
    "use strict";
    const str=P.String,cut=P.cut,index=P.indexString,def=P.defineProperty,arr=P.isArray;
    const get=P.weakMapGet,set=P.weakMapSet,slots=new P.WeakMap(),key={__proto__:null};
    const fail=n=>{throw new P.DOMException(n,n)},bad=()=>fail("SyntaxError"),limit=()=>fail("QuotaExceededError");
    const list=()=>P.setPrototypeOf([],null),one=x=>{const a=list();if(x)a[0]=x;return a};
    const state=o=>{const v=get(slots,o);if(!v)throw new P.TypeError("Illegal receiver");return v};
    function push(a,n){if(a.length>=4096)limit();a[a.length]=n}
    // The walker operations are captured before any page script. Attributes
    // have private slots rather than native Node handles. Consult those slots
    // directly, without looking up public properties on arbitrary elements.
    const T=K.tree,B=K.base,attr=n=>get(B.attrs,n),baseOf=n=>attr(n)?.el??n;
    const kind=n=>attr(n)?2:T.type(n);
    const parent=n=>{const a=attr(n);return a?B.read(a.el,a.name)===null?null:a.el:T.parent(n)};
    const root=n=>T.root(baseOf(n));
    const doc=n=>{const node=baseOf(n);return T.owner(node)??node};
    const isHTML=n=>K.mime(doc(n))==="text/html";
    const local=n=>attr(n)?K.attributes().local(n):K.local(n);
    // Attribute nodes belong to their owner's element, just after the element
    // and before its children. Use document attribute order to break ties.
    function order(a,b){
        if(a===b)return 0;
        const x=baseOf(a),y=baseOf(b);
        if(x!==y)return T.cmp(x,y)&2?1:-1;
        if(a===x||b===x)return a===x?-1:1;
        const names=B.names(x),left=attr(a).name,right=attr(b).name;
        for(let i=0;i<names.length;i++){
            if(names[i]===left)return -1;
            if(names[i]===right)return 1;
        }
        return 0;
    }
    function unique(a){
        const seen=new P.WeakMap(),out=list();
        for(let i=0;i<a.length;i++)if(!get(seen,a[i])){set(seen,a[i],true);push(out,a[i])}
        return P.sort(out,order);
    }
    function namespace(n){
        const a=attr(n);
        if(!a)return T.type(n)===1?K.uri(n):null;
        const A=K.attributes(),p=A.prefix(n);
        return p===null?A.namespace(n):K.lookup(a.el,p)??A.namespace(n);
    }
    function value(n){
        if(attr(n))return K.attributes().attrValue(n);
        const node=T.type(n)===9?K.element(n):n;
        return node?K.text(node)??"":"";
    }
    function string(x){return arr(x)?x.length?value(x[0]):"":str(x)}
    function bool(x){return arr(x)?!!x.length:!!x}
    function number(x){
        if(typeof x==="boolean"||typeof x==="number")return +x;
        const s=string(x);
        return P.regexpExec(/^[ \t\r\n]*-?(?:\d+(?:\.\d*)?|\.\d+)[ \t\r\n]*$/,s)?+s:NaN;
    }
    function check(x){if(!arr(x))fail("TypeError");return x}
    function test(op,x,y){
        if(arr(x)||arr(y)){
            if(typeof x==="boolean"||typeof y==="boolean")return test(op,bool(x),bool(y));
            const a=arr(x)?x:oneValue(x),b=arr(y)?y:oneValue(y);
            if(a.length*b.length>65536)limit();
            for(let i=0;i<a.length;i++)for(let j=0;j<b.length;j++)
                if(test(op,arr(x)?value(a[i]):x,arr(y)?value(b[j]):y))return true;
            return false;
        }
        if(op==="="||op==="!="){
            const eq=typeof x==="boolean"||typeof y==="boolean"?bool(x)===bool(y):
                typeof x==="number"||typeof y==="number"?number(x)===number(y):x===y;
            return eq===(op==="=");
        }
        const a=number(x),b=number(y);
        return op==="<"?a<b:op===">"?a>b:op==="<="?a<=b:a>=b;
    }
    function oneValue(v){const a=list();a[0]=v;return a}
    function binary(op,x,y){
        if(op==="|"){const a=list();for(let i=0;i<check(x).length;i++)push(a,x[i]);for(let i=0;i<check(y).length;i++)push(a,y[i]);return unique(a)}
        if(op==="+")return number(x)+number(y);
        if(op==="-")return number(x)-number(y);
        if(op==="*")return number(x)*number(y);
        if(op==="div")return number(x)/number(y);
        if(op==="mod")return number(x)%number(y);
        return test(op,x,y);
    }
    const prec={__proto__:null,or:1,and:2,"=":3,"!=":3,"<":4,">":4,"<=":4,">=":4,"+":5,"-":5,"*":6,div:6,mod:6,"|":8};
    const kinds={__proto__:null,node:0,text:3,comment:8,"processing-instruction":7};
    const axes={__proto__:null,child:1,attribute:1,self:1,parent:1,descendant:1,"descendant-or-self":1,
        ancestor:1,"ancestor-or-self":1,following:1,preceding:1,"following-sibling":1,"preceding-sibling":1};
    function visit(c){if(--c.budget<0)limit()}
    function axis(c,n,k,match){
        const a=list(),add=x=>{visit(c);if(kind(x)!==10&&match(x))push(a,x)};
        if(k==="self")add(n);
        else if(k==="parent"){if(parent(n))add(parent(n))}
        else if(k==="attribute"){
            if(kind(n)===1){
                const names=B.names(n);
                for(let i=0;i<names.length;i++){
                    const name=names[i];
                    if(name==="xmlns"||index(name,"xmlns:")===0){visit(c);continue}
                    add(K.attributes().at(n,name));
                }
            }
        }else if(kind(n)===2&&(k==="child"||k==="descendant"||k==="descendant-or-self"||
                k==="following-sibling"||k==="preceding-sibling")){
            if(k==="descendant-or-self")add(n);
        }else if(k==="ancestor"||k==="ancestor-or-self"){
            for(let t=k==="ancestor"?parent(n):n;t;t=parent(t))add(t);
        }else if(k==="child"){for(let t=T.first(n);t;t=T.next(t))add(t)}
        else if(k==="following-sibling"){for(let t=T.next(n);t;t=T.next(t))add(t)}
        else if(k==="preceding-sibling"){for(let t=T.previous(n);t;t=T.previous(t))add(t)}
        else{
            const all=k==="preceding"||k==="following",base=all?root(n):n;
            let t=base;
            while(t){
                if(!all){if(t!==base||k==="descendant-or-self")add(t);else visit(c)}
                else if(k==="preceding"?order(t,n)<0&&!K.contains(t,baseOf(n)):order(t,n)>0&&(attr(n)||!K.contains(n,t)))add(t);
                else visit(c);
                const child=T.first(t);
                if(child){t=child;continue}
                while(t!==base&&!T.next(t))t=T.parent(t);
                t=t===base?null:T.next(t);
            }
            if(k==="preceding")for(let i=0,j=a.length-1;i<j;i++,j--){const t=a[i];a[i]=a[j];a[j]=t}
        }
        return a;
    }
    function filter(c,a,preds){
        for(let i=0;i<preds.length;i++){
            const b=list(),p=preds[i];
            for(let j=0;j<a.length;j++){
                visit(c);const v=p(c,a[j],j+1,a.length);
                if(typeof v==="number"?v===j+1:bool(v))push(b,a[j]);
            }
            a=b;
        }
        return a;
    }
    // Validate function names and arities even on unvisited branches.
    const arity={__proto__:null,position:0,last:0,true:0,false:0,count:1,boolean:1,not:1,sum:1,
        floor:1,ceiling:1,round:1,contains:2,"starts-with":2,"substring-before":2,
        "substring-after":2,translate:3,id:1,lang:1,string:-1,number:-1,"string-length":-1,
        "normalize-space":-1,name:-1,"local-name":-1,"namespace-uri":-1};
    function validateCall(name,n){
        if(name==="concat"?n<2:name==="substring"?n!==2&&n!==3:arity[name]===-1?n>1:arity[name]!==n)bad();
    }
    // XPath counts Unicode scalar values. DOM offsets and JS strings use UTF-16.
    function next(x,i){
        return x[i]>="\ud800"&&x[i]<="\udbff"&&i+1<x.length&&x[i+1]>="\udc00"&&x[i+1]<="\udfff"?i+2:i+1;
    }
    function offset(x,n){
        let i=0;
        while(i<x.length&&n>0){i=next(x,i);n--}
        return i;
    }
    function call(name,args,c,n,pos,last){
        const v=list();
        for(let i=0;i<args.length;i++)v[i]=args[i](c,n,pos,last);
        const first=()=>!v.length?n:check(v[0])[0],s=()=>v.length?string(v[0]):value(n);
        switch(name){
            case "position":return pos;
            case "last":return last;
            case "true":return true;
            case "false":return false;
            case "count":return check(v[0]).length;
            case "string":return s();
            case "number":return number(v.length?v[0]:value(n));
            case "boolean":return bool(v[0]);
            case "not":return !bool(v[0]);
            case "sum":{let sum=0;for(let i=0;i<check(v[0]).length;i++)sum+=number(value(v[0][i]));return sum}
            case "floor":return P.mathFloor(number(v[0]));
            case "ceiling":return P.mathCeil(number(v[0]));
            case "round":return P.mathRound(number(v[0]));
            case "string-length":{
                const x=s();if(x.length>1048576)limit();
                let len=0;for(let i=0;i<x.length;i=next(x,i))len++;
                return len;
            }
            case "contains":return index(s(),string(v[1]))>=0;
            case "starts-with":return index(s(),string(v[1]))===0;
            case "normalize-space":{
                const x=s();if(x.length>1048576)limit();
                let out="",space=false;
                for(let i=0;i<x.length;i++){if(index(" \t\r\n",x[i])>=0)space=!!out;else{out+=(space?" ":"")+x[i];space=false}}
                return out;
            }
            case "concat":{let out="";for(let i=0;i<v.length;i++){out+=string(v[i]);if(out.length>1048576)limit()}return out}
            case "substring-before":case "substring-after":{
                const x=s(),y=string(v[1]),i=index(x,y);return i<0?"":name==="substring-before"?cut(x,0,i):cut(x,i+y.length);
            }
            case "substring":{
                const x=s(),i=P.mathRound(number(v[1]))-1,j=v.length>2?i+P.mathRound(number(v[2])):x.length;
                if(x.length>1048576)limit();
                return j>0&&i===i?cut(x,offset(x,i),offset(x,j)):"";
            }
            case "translate":{
                const x=s(),y=string(v[1]),z=string(v[2]);let out="";
                if(!y.length)return x;
                if(x.length*y.length>1048576)limit();
                for(let i=0;i<x.length;){
                    const end=next(x,i),ch=cut(x,i,end),j=index(y,ch);
                    if(j<0)out+=ch;
                    else{
                        let p=0;
                        for(let k=0;k<j&&p<z.length;k=next(y,k))p=next(z,p);
                        if(p<z.length)out+=cut(z,p,next(z,p));
                    }
                    if(out.length>1048576)limit();
                    i=end;
                }
                return out;
            }
            case "name":case "local-name":{
                const x=first();if(!x)return "";
                if(attr(x))return name==="local-name"?local(x):attr(x).name;
                if(T.type(x)===7)return T.name(x);
                if(T.type(x)!==1)return "";
                return name==="name"&&!isHTML(x)?T.name(x):local(x);
            }
            case "namespace-uri":{const x=first();return x?namespace(x)??"":""}
            case "id":{
                const d=doc(n),out=list(),ids=arr(v[0])?v[0]:oneValue(s());
                for(let i=0;i<ids.length;i++){
                    const text=arr(v[0])?value(ids[i]):ids[i],token=/[^ \t\r\n]+/g;
                    let m;while((m=P.regexpExec(token,text))){
                        visit(c);const el=K.byId(d,m[0]);if(el)push(out,el);
                    }
                }
                return unique(out);
            }
            case "lang":{
                const lang=P.lower(s());
                for(let t=n;t;t=parent(t)){
                    visit(c);
                    if(kind(t)!==1)continue;
                    const k=B.read(t,"xml:lang")??B.read(t,"lang");
                    if(k!==null)return P.lower(k)===lang||index(P.lower(k),lang+"-")===0;
                }
                return false;
            }
            default:bad();
        }
    }
    function compile(source,resolver){
        source=str(source);if(source.length>4096)limit();
        const tokens=list(),re=/\s*(\/\/|::|\.\.|!=|<=|>=|[a-zA-Z_\u0080-\uffff][\w.\-\u0080-\uffff]*(?::(?:[\w.\-]+|\*))?|\d+(?:\.\d*)?|\.\d+|"[^"]*"|'[^']*'|[\/()[\]@.,|+\-*<>=])/y;
        let off=0,i=0;
        while(off<source.length){
            re.lastIndex=off;const m=P.regexpExec(re,source);
            if(!m){if(P.trim(cut(source,off)))bad();break}
            if(tokens.length>=512)limit();push(tokens,m[1]);off=re.lastIndex;
        }
        const eat=s=>tokens[i]===s?(i++,true):false;
        const expect=s=>{if(!eat(s))bad()};
        function preds(depth){const a=list();while(eat("[")){push(a,expression(1,depth+1));expect("]")}return a}
        function step(depth){
            let axisName="child",match;
            if(eat(".")){axisName="self";match=()=>true}
            else if(eat("..")){axisName="parent";match=()=>true}
            else{
                if(eat("@"))axisName="attribute";
                else if(tokens[i+1]==="::"){axisName=tokens[i];i+=2;if(!axes[axisName])bad()}
                const k=tokens[i++];if(!k)bad();
                if(eat("(")){
                    if(kinds[k]===undefined)bad();
                    let target=null;
                    if(k==="processing-instruction"&&tokens[i]!==")"){
                        const literal=tokens[i++];
                        if(!literal||literal[0]!=="'"&&literal[0]!=='"')bad();
                        target=cut(literal,1,-1);
                    }
                    expect(")");match=x=>(!kinds[k]||kind(x)===kinds[k])&&(target===null||T.name(x)===target);
                }else{
                    if(k!=="*"&&!P.regexpExec(/^[a-zA-Z_\u0080-\uffff]/,k))bad();
                    const j=index(k,":"),prefix=j<0?null:cut(k,0,j),name=cut(k,j+1);
                    let uri=null;
                    if(prefix!==null){
                        // A resolver callback only receives a prefix. In particular
                        // its own node properties do not participate in lookup.
                        if(typeof resolver==="function")uri=resolver(prefix);
                        else{
                            const r=resolver?.nodeType===9?K.element(resolver):resolver;
                            uri=r?.lookupNamespaceURI?.(prefix);
                        }
                        if(uri==null)fail("NamespaceError");
                        uri=str(uri);
                    }
                    match=x=>{
                        const attribute=axisName==="attribute";
                        if(kind(x)!==(attribute?2:1))return false;
                        if(name==="*"&&prefix===null)return true;
                        const actual=local(x),ns=namespace(x);
                        const html=isHTML(x);
                        if(uri!==null)return ns===uri&&(name==="*"||actual===name);
                        if(html&&(attribute?ns===null:ns==="http://www.w3.org/1999/xhtml"))return P.lower(actual)===P.lower(name);
                        return ns===null&&actual===name;
                    };
                }
            }
            const filters=preds(depth);
            return (c,n)=>filter(c,axis(c,n,axisName,match),filters);
        }
        function expression(min,depth){
            if(depth>32)limit();
            const t=tokens[i];if(!t)bad();
            let f,more=false;
            if(eat("-")){const sub=expression(7,depth+1);f=(c,n,p,l)=>-number(sub(c,n,p,l))}
            else if(eat("(")){f=expression(1,depth+1);expect(")")}
            else if(t[0]==="'"||t[0]==='"'){i++;const v=cut(t,1,-1);f=()=>v}
            else if(P.regexpExec(/^(?:[0-9]|\.[0-9])/,t)){i++;f=()=>+t}
            else if(tokens[i+1]==="("&&kinds[t]===undefined){
                i+=2;const args=list();
                if(!eat(")")){do{push(args,expression(1,depth+1))}while(eat(","));expect(")")}
                validateCall(t,args.length);
                f=(c,n,p,l)=>call(t,args,c,n,p,l);
            }else if(t==="/"||t==="//"){
                f=(c,n)=>one(root(n));
                if(t==="/"&&(!tokens[i+1]||tokens[i+1]===")"))i++;
            }else{f=(c,n)=>one(n);more=true}
            if(!more&&tokens[i]==="["){
                const sub=f,filters=preds(depth);
                f=(c,n,p,l)=>filter(c,check(sub(c,n,p,l)),filters);
            }
            const steps=list();
            while(more||tokens[i]==="/"||tokens[i]==="//"){
                if(!more){
                    if(eat("//"))push(steps,(c,n)=>axis(c,n,"descendant-or-self",()=>true));
                    else expect("/");
                }
                more=false;push(steps,step(depth));
            }
            if(steps.length){
                const sub=f;
                f=(c,n,p,l)=>{
                    let a=check(sub(c,n,p,l));
                    for(let j=0;j<steps.length;j++){
                        const b=list();
                        for(let h=0;h<a.length;h++){
                            const xs=steps[j](c,a[h]);
                            for(let z=0;z<xs.length;z++)push(b,xs[z]);
                        }
                        a=unique(b);
                    }
                    return a;
                };
            }
            while(prec[tokens[i]]>=min){
                const op=tokens[i++],lhs=f,rhs=expression(prec[op]+1,depth+1);
                f=(c,n,p,l)=>{
                    const x=lhs(c,n,p,l);
                    if(op==="and")return bool(x)&&bool(rhs(c,n,p,l));
                    if(op==="or")return bool(x)||bool(rhs(c,n,p,l));
                    return binary(op,x,rhs(c,n,p,l));
                };
            }
            return f;
        }
        const run=expression(1,0);if(i!==tokens.length)bad();return run;
    }
    function evaluate(run,n,type,result){
        if(n==null)fail("TypeError");
        const origin=baseOf(n),version=revision(origin),c={__proto__:null,budget:65536};
        let v=run(c,n,1,1);
        type=+type||0;
        if(!type)type=arr(v)?4:typeof v==="number"?1:typeof v==="string"?2:3;
        if(type<1||type>9||type%1)throw new P.TypeError();
        v=type===1?number(v):type===2?string(v):type===3?bool(v):check(v);
        const obj=get(slots,result)?.kind==="result"?result:new XPathResult(key);
        set(slots,obj,{__proto__:null,kind:"result",type,v,n:origin,version,i:0});return obj;
    }
    function result(o,a,b=a){const s=state(o);if(s.kind!=="result"||s.type<a||s.type>b)fail("TypeError");return s}
    class XPathResult{
        constructor(t){if(t!==key)throw new P.TypeError()}
        get resultType(){return result(this,1,9).type}
        get stringValue(){return result(this,2).v}
        get numberValue(){return result(this,1).v}
        get booleanValue(){return result(this,3).v}
        get singleNodeValue(){return result(this,8,9).v[0]??null}
        get snapshotLength(){return result(this,6,7).v.length}
        get invalidIteratorState(){const s=result(this,1,9);return (s.type===4||s.type===5)&&revision(s.n)!==s.version}
        iterateNext(){const s=result(this,4,5);if(revision(s.n)!==s.version)fail("InvalidStateError");return s.v[s.i++]??null}
        snapshotItem(i){return result(this,6,7).v[i>>>0]??null}
    }
    const names=["ANY_TYPE","NUMBER_TYPE","STRING_TYPE","BOOLEAN_TYPE","UNORDERED_NODE_ITERATOR_TYPE","ORDERED_NODE_ITERATOR_TYPE","UNORDERED_NODE_SNAPSHOT_TYPE","ORDERED_NODE_SNAPSHOT_TYPE","ANY_UNORDERED_NODE_TYPE","FIRST_ORDERED_NODE_TYPE"];
    for(let i=0;i<names.length;i++){
        const d={__proto__:null,value:i,enumerable:true};def(XPathResult,names[i],d);def(XPathResult.prototype,names[i],d);
    }
    class XPathExpression{
        constructor(k,f){if(k!==key)throw new P.TypeError();set(slots,this,{__proto__:null,run:f})}
        evaluate(n,type=0,result=null){return evaluate(state(this).run,n,type,result)}
    }
    class XPathEvaluator{
        evaluate(expr,n,resolver=null,type=0,result=null){return evaluate(compile(expr,resolver),n,type,result)}
        createExpression(expr,resolver=null){return new XPathExpression(key,compile(expr,resolver))}
        createNSResolver(n){return n}
    }
    const expose=(o,k,v)=>share(o,k,{__proto__:null,value:v,writable:true,configurable:true});
    expose(P.global,"XPathResult",XPathResult);expose(P.global,"XPathExpression",XPathExpression);expose(P.global,"XPathEvaluator",XPathEvaluator);
    expose(P.DocumentPrototype,"evaluate",XPathEvaluator.prototype.evaluate);
    expose(P.DocumentPrototype,"createExpression",XPathEvaluator.prototype.createExpression);
    expose(P.DocumentPrototype,"createNSResolver",XPathEvaluator.prototype.createNSResolver);
})
