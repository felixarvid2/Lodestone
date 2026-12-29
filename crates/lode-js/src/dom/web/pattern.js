// Installed lazily (lazy.rs): until the function returns, read built-ins only from the
// primordials record `P`, define on shared objects only through `share`, use descriptors without
// prototype and index own elements instead of iterating.
(function(P,share,match,parse,canonical){
    "use strict";
    const keys=["protocol","username","password","hostname","port","pathname","search","hash"];
    const slots=new P.WeakMap(),def=P.defineProperty,str=P.String,wget=P.weakMapGet,wset=P.weakMapSet,bare=P.setPrototypeOf;
    const slice=P.stringSlice, index=P.indexString, last=P.lastIndexString, execRe=P.regexpExec;
    const defaults={__proto__:null,http:"80",https:"443",ws:"80",wss:"443",ftp:"21"};
    const bad=()=>{throw new P.TypeError("Invalid URLPattern")};
    const limit=v=>{v=str(v);if(v.length>8192)bad();return v};
    function esc(s){
        let out="";
        for(let i=0;i<s.length;i++){
            if(index("\\^$.*+?()[]{}|",s[i])>=0)out+="\\";
            out+=s[i];
        }
        return out;
    }
    const nameAt=(s,i)=>execRe(/^:([$\p{ID_Start}_][$\p{ID_Continue}\u200C\u200D]*)/u,slice(s,i));
    const continues=s=>execRe(/^[$\p{ID_Continue}\u200C\u200D]/u,s)!==null;
    const special=["http","https","ws","wss","ftp","file"];
    function hasSpecial(protocol,pattern){
        if(!pattern&&!protocol||protocol==="*")return true;
        for(let i=0;i<special.length;i++){
            if(pattern?match(pattern.source,false,special[i]):protocol===special[i])return true;
        }
        return false;
    }
    // Return the position after a complete expression. Nested non-capturing
    // groups and character classes can both contain component delimiters.
    function expressionEnd(s,i){
        let depth=1,cls=0;
        for(i++;i<s.length;i++){
            const c=s[i];
            if(c==="\\"){i++;continue}
            if(c==="[")cls++;
            else if(c==="]"&&cls)cls--;
            else if(!cls&&c==="("){if(++depth>24||s[i+1]!=="?")bad()}
            else if(!cls&&c===")"&&!--depth)return i+1;
        }
        bad();
    }
    // Nested named captures belong to the custom expression. They do
    // not consume slots in the URLPattern component's public groups.
    function expression(text){
        let cls=0,out="",names=bare({},null),count=0;
        for(let i=0;i<text.length;i++){
            const c=text[i];
            if(c==="\\"){out+=c+text[++i];continue}
            if(c==="[")cls++;
            if(c==="]"&&cls)cls--;
            if(c==="("&&!cls&&slice(text,i,i+3)!=="(?:"){
                const named=execRe(/^\(\?<([a-zA-Z_$][a-zA-Z0-9_$]*)>/,slice(text,i));
                if(!named||names[named[1]]||++count>32)bad();
                names[named[1]]=true;
                i+=named[0].length-1;out+="(?:";continue;
            }
            out+=c;
        }
        return out;
    }
    // Serialize the parsed parts with just enough grouping to prevent
    // adjacent parameters, modifiers and literal suffixes from merging.
    function display(parts,path){
        let out="";
        for(let i=0;i<parts.length;i++){
            const t=parts[i],prev=parts[i-1],next=parts[i+1];
            if(t.fixed!==undefined){
                const fixed=literal(t.fixed);
                out+=t.mod?"{"+fixed+"}"+t.mod:fixed;
                continue;
            }
            const bareName=t.name!==undefined&&t.regex===undefined;
            const slash=path&&t.pre==="/";
            const braces=!!t.post||!!t.pre&&!slash
                ||path&&!t.pre&&prev?.fixed!==undefined&&!prev.mod&&slice(prev.fixed,-1)==="/"
                ||bareName&&!t.mod&&next!==undefined&&(next.fixed!==undefined
                    ?!next.mod&&continues(next.fixed)
                    :next.name===undefined&&!next.pre&&!next.post);
            let atom=t.name===undefined?"":":"+t.name;
            if(t.regex!==undefined){
                const wildcard=t.regex===".*"&&!atom;
                const ambiguous=prev&&prev.fixed===undefined&&!prev.mod&&!t.pre&&!braces;
                atom+=wildcard&&!ambiguous?"*":"("+t.regex+")";
            }
            const suffix=(bareName&&continues(t.post)?"\\":"")+literal(t.post);
            const part=literal(t.pre)+atom+suffix;
            out+=(braces?"{"+part+"}":part)+t.mod;
        }
        return out;
    }
    function compile(s,k,ic){
        const groups=bare([],null),parts=bare([],null),optional=bare([],null);
        const path=k==="pathname",segment=path?"[^/]+?":k==="hostname"?"[^.]+?":".+?";
        if(k==="hostname"&&execRe(/^\{?\\?\[/,s))k="ipv6";
        let i=0,number=0,source="^",custom=false,fixed="";
        function text(){
            if(s[i]==="\\"){if(++i===s.length)bad()}
            return s[i++];
        }
        function addFixed(value,mod){
            if(!value)return;
            let v=canonical(k,value);
            if(!v)return;
            source+=mod?"(?:"+esc(v)+")"+mod:esc(v);
            const prev=parts[parts.length-1];
            if(!mod&&prev?.fixed!==undefined&&!prev.mod)prev.fixed+=v;
            else parts[parts.length]={__proto__:null,fixed:v,mod};
        }
        while(i<s.length){
            let prefix="",suffix="",name,atom,regex;
            const braced=s[i]==="{";
            if(braced){
                i++;
                while(i<s.length&&index(":(*}",s[i])<0){
                    if(index("{)?+",s[i])>=0)bad();
                    prefix+=text();
                }
            }else if(path&&s[i]==="/"&&i+1<s.length&&index(":(*",s[i+1])>=0)prefix=s[i++];
            if(i<s.length&&s[i]===":"){
                const m=nameAt(s,i);
                if(!m)bad();
                name=m[1];i+=m[0].length;
            }
            if(i<s.length&&s[i]==="("){
                const end=expressionEnd(s,i);
                regex=slice(s,i+1,end-1);i=end;
                if(!regex||regex[0]==="?"||execRe(/[^\x00-\x7f]/,regex))bad();
                atom=expression(regex);
                if(regex!==".*"&&regex!==segment)custom=true;
                if(regex===segment&&name!==undefined)regex=undefined;
            }
            else if(name)atom=segment;
            else if(i<s.length&&s[i]==="*"){atom=regex=".*";i++}
            else if(!braced){
                if(index(")?+}",s[i])>=0)bad();
                fixed+=text();continue;
            }
            if(braced){
                while(i<s.length&&s[i]!=="}"){
                    if(index("{:(*)?+",s[i])>=0)bad();
                    suffix+=text();
                }
                if(i>=s.length||s[i++]!=="}")bad();
            }
            const m=i<s.length&&index("?+*",s[i])>=0?s[i++]:"";
            if(atom===undefined&&!m){fixed+=prefix;continue}
            addFixed(fixed,"");fixed="";
            if(atom===undefined){addFixed(prefix,m);continue}
            prefix=prefix?canonical(k,prefix):"";
            suffix=suffix?canonical(k,suffix):"";
            parts[parts.length]={__proto__:null,name,regex,pre:prefix,post:suffix,mod:m};
            const pre=esc(prefix),post=esc(suffix);
            name=name??str(number++);
            if(groups.length>=32)bad();
            for(let j=0;j<groups.length;j++)if(groups[j]===name)bad();
            optional[groups.length]=!pre&&!post&&m==="?";
            groups[groups.length]=name;
            const repeat=m==="+"||m==="*";
            if(repeat&&!pre&&!post){
                source+="((?:"+atom+")"+m+")";
                if(source.length>8190)bad();
                continue;
            }
            const body=repeat?"(?:"+atom+")(?:"+post+pre+"(?:"+atom+"))*":atom;
            source+="(?:"+pre+"("+body+")"+post+")"+(m==="?"||m==="*"?"?":"");
            if(source.length>8190)bad();
        }
        addFixed(fixed,"");source+="$";
        if(source.length>8192||match(source,ic,undefined)!==groups.length)bad();
        return {__proto__:null,source,groups,optional,custom,value:display(parts,path),parts,segment,kind:k};
    }
    function url(s,base){
        const data=parse(limit(s),base===undefined?undefined:limit(base)),obj={__proto__:null};
        for(let i=0;i<keys.length;i++)obj[keys[i]]=data[i];
        return obj;
    }
    // Scan only top-level separators. In a constructor string an escaped
    // colon can separate components even when a parameter name follows it.
    function separator(s,chars,host){
        let bracket=false,modifier=false;
        for(let i=0;i<s.length;i++){
            const c=s[i];
            if(c==="\\"){
                if(i+1===s.length)bad();
                if(!bracket&&index(chars,s[i+1])>=0)return {__proto__:null,at:i,end:i+2,c:s[i+1]};
                modifier=false;i++;continue;
            }
            if(c==="{"){
                for(i++;i<s.length&&s[i]!=="}";i++){
                    if(s[i]==="\\")i++;
                    else if(s[i]==="(")i=expressionEnd(s,i)-1;
                    else if(s[i]==="{")bad();
                }
                if(i===s.length)bad();
                modifier=true;continue;
            }
            if(c==="("){i=expressionEnd(s,i)-1;modifier=true;continue}
            if(c===":"){
                const m=nameAt(s,i);
                if(m){i+=m[0].length-1;modifier=true;continue}
            }
            if(host&&c==="[")bracket=true;
            if(host&&c==="]")bracket=false;
            if(!bracket&&index(chars,c)>=0&&!(modifier&&c==="?"))
                return {__proto__:null,at:i,end:i+1,c};
            modifier=c==="*";
        }
        return null;
    }
    function split(s,baseURL){
        const obj={__proto__:null,baseURL};
        const tail=separator(s,"?#",false);
        if(tail){
            const rest=slice(s,tail.end);
            s=slice(s,0,tail.at);
            if(tail.c==="#")obj.hash=rest;
            else{
                const hash=separator(rest,"#",false);
                obj.search=hash?slice(rest,0,hash.at):rest;
                if(hash)obj.hash=slice(rest,hash.end);
            }
        }
        const scheme=separator(s,":/",false);
        if(scheme?.c===":"){
            obj.protocol=slice(s,0,scheme.at);
            s=slice(s,scheme.end);
        }else if(baseURL===undefined)bad();
        const slashes=slice(s,0,2)==="//";
        const specialScheme=obj.protocol!==undefined&&hasSpecial(obj.protocol,compile(obj.protocol,"protocol",false));
        if(slashes||specialScheme){
            if(slashes)s=slice(s,2);
            const slash=separator(s,"/",false);
            let auth=slash?slice(s,0,slash.at):s;
            s=slash?slice(s,slash.at):"";
            const at=separator(auth,"@",false);
            if(at){
                const user=slice(auth,0,at.at),colon=separator(user,":",false);
                obj.username=colon?slice(user,0,colon.at):user;
                if(colon)obj.password=slice(user,colon.end);
                auth=slice(auth,at.end);
            }
            const port=separator(auth,":",true);
            obj.hostname=port?slice(auth,0,port.at):auth;
            obj.port=port?slice(auth,port.end):"";
            if(!s&&(obj.hash!==undefined||obj.search!==undefined))obj.pathname=specialScheme?"/":"";
            if(obj.hash!==undefined)obj.search??="";
        }else if(obj.protocol!==undefined){
            obj.hostname=obj.port="";obj.pathname=s;
            if(obj.hash!==undefined)obj.search??="";
        }
        if(s)obj.pathname=s;
        return obj;
    }
    function scalar(value){
        if(typeof value==="symbol")bad();
        return P.wellFormed(str(value));
    }
    // Conversion can run page code. Keep it outside the URL parse failure
    // path, and retain only converted members for the public inputs list.
    const members=["baseURL","hash","hostname","password","pathname","port","protocol","search","username"];
    function convert(input){
        if(input!==null&&typeof input!=="object"&&typeof input!=="function")return scalar(input);
        const out={__proto__:null};
        for(let i=0;i<members.length;i++){
            const k=members[i],v=input?.[k];
            if(v!==undefined)out[k]=scalar(v);
        }
        return out;
    }
    function literal(value){
        let out="";
        for(let i=0;i<value.length;i++){
            const c=value[i];
            if(index("\\:*+?{}()",c)>=0)out+="\\";
            out+=c;
        }
        return out;
    }
    function parts(input,base,state){
        if(typeof input==="string"){
            if(!state)return url(input,base);
            input=split(limit(input),base);
        }else if(base!==undefined)bad();
        const obj={__proto__:null},b=input.baseURL===undefined?null:url(input.baseURL);
        let inherit=!!b,n=0;
        for(let j=0;j<keys.length;j++){
            const k=keys[j];
            let v=input[k];
            const credential=k==="username"||k==="password";
            if(v===undefined){
                if(inherit&&!(state&&credential))v=state?literal(b[k]):b[k];
                else v=state?"*":"";
            }else{
                if(!credential)inherit=false;
                v=limit(v);
                if(k==="protocol"&&v.length&&v[v.length-1]===":")v=slice(v,0,-1);
                if(k==="search"&&v.length&&v[0]==="?")v=slice(v,1);
                if(k==="hash"&&v.length&&v[0]==="#")v=slice(v,1);
                if(k==="pathname"&&b&&v[0]!=="/"&&!(state&&(slice(v,0,2)==="{/"||slice(v,0,2)==="\\/"))){
                    const directory=slice(b.pathname,0,last(b.pathname,"/")+1);
                    v=(state?literal(directory):directory)+v;
                }
                if(state&&k==="port"&&v===defaults[obj.protocol])v="";
            }
            const key=k==="pathname"&&!hasSpecial(obj.protocol,state&&state.protocol)?"opaque":k;
            if(state){
                if(v.length>8192)bad();
                const compiled=compile(v,key,state.ic);
                n+=compiled.value.length;if(n>4096)bad();
                obj[k]=compiled.value;
                state[k]=compiled;
                if(compiled.custom)state.hasRegExpGroups=true;
            }else{
                v=canonical(key,v);
                if(k==="port"&&v===defaults[obj.protocol])v="";
                obj[k]=v;
            }
        }
        return obj;
    }
    function component(value){
        const key=scalar(value);
        for(let i=0;i<keys.length;i++)if(key===keys[i])return key;
        bad();
    }
    // Compare parsed parts, ignoring capture names. A list that ends
    // first sorts as if followed by an empty, unmodified literal.
    const end={__proto__:null,fixed:"",mod:""};
    function rank(t,segment){
        if(t.fixed!==undefined)return 3;
        if(t.regex===".*")return 0;
        return t.regex===undefined||t.regex===segment?1:2;
    }
    function compare(a,b){
        return a===b?0:a<b?-1:1;
    }
    function order(a,b){
        for(let i=0;i<a.parts.length||i<b.parts.length;i++){
            const x=a.parts[i]??end,y=b.parts[i]??end;
            const type=rank(x,a.segment);
            const delta=compare(type,rank(y,b.segment))
                ||compare(index("*?+ ",x.mod||" "),index("*?+ ",y.mod||" "));
            if(delta)return delta;
            const cmp=compare(x.pre,y.pre)
                ||(type===3?compare(x.fixed,y.fixed):type===2?compare(x.regex,y.regex):0)
                ||compare(x.post,y.post);
            if(cmp)return cmp;
        }
        return 0;
    }
    // Web IDL record conversion includes unused enumerable entries.
    // Getters may delete or change the enumerability of later entries.
    function groupValues(input){
        if(input===null||typeof input!=="object"&&typeof input!=="function")bad();
        const names=P.reflectOwnKeys(input),values={__proto__:null};
        let size=0;
        for(let i=0;i<names.length;i++){
            const k=names[i];
            if(!P.getOwnPropertyDescriptor(input,k)?.enumerable)continue;
            const name=scalar(k),v=scalar(input[k]);
            size+=name.length+v.length;
            if(size>8192)bad();
            values[name]=v;
        }
        return values;
    }
    function generate(c,values){
        let out="";
        for(let i=0;i<c.parts.length;i++){
            const t=c.parts[i];
            if(t.mod)bad();
            if(t.fixed!==undefined)out+=t.fixed;
            else{
                if(t.name===undefined||rank(t,c.segment)!==1||values[t.name]===undefined)bad();
                let v=values[t.name];
                if(c.kind==="search"&&v[0]==="?")v=slice(v,1);
                // The hostname state stops at the first URL delimiter.
                if(c.kind==="hostname"&&v&&index("/?#",v[0])>=0)v="";
                v=canonical(c.kind==="protocol"?"generated-protocol":c.kind,v);
                if(c.kind==="pathname"&&index(v,"/")>=0||c.kind==="hostname"&&index(v,".")>=0)bad();
                out+=t.pre+v+t.post;
            }
            if(out.length>8192)bad();
        }
        return out;
    }
    class URLPattern{
        constructor(input={},base,options){
            if(base!==null&&typeof base==="object"){options=base;base=undefined}
            const converted=convert(input),baseURL=base===undefined?undefined:scalar(base),ic=!!options?.ignoreCase;
            const state={__proto__:null,ic,hasRegExpGroups:false};
            state.values=parts(converted,baseURL,state);
            wset(slots,this,state);
        }
        get hasRegExpGroups(){return wget(slots,this).hasRegExpGroups}
        static compareComponent(key,left,right){
            if(arguments.length<3)bad();
            key=component(key);
            const a=wget(slots,left),b=wget(slots,right);
            if(!a||!b)bad();
            return order(a[key],b[key]);
        }
        generate(key,groups){
            const s=wget(slots,this);
            if(!s||arguments.length<2)bad();
            return generate(s[component(key)],groupValues(groups));
        }
        test(input={},base){return exec(this,input,base)!==null}
        exec(input={},base){return exec(this,input,base)}
    }
    function exec(self,input,base){
        const s=wget(slots,self);
        if(!s)bad();
        input=convert(input);
        if(base!==undefined){
            base=scalar(base);
            if(typeof input!=="string")bad();
        }
        let data;
        try{data=parts(input,base,false)}catch{return null}
        const snapshot=typeof input==="string"?input:{...input};
        const result={inputs:base===undefined?[snapshot]:[snapshot,base]};
        for(let j=0;j<keys.length;j++){
            const k=keys[j],r=s[k],v=match(r.source,s.ic,data[k]);
            if(!v)return null;
            // Web IDL records have Object.prototype. Define own data
            // properties even for "__proto__" or an inherited setter.
            const groups={};
            for(let i=0;i<r.groups.length;i++){
                const value=r.optional[i]&&v[i]===""?undefined:v[i];
                def(groups,r.groups[i],{__proto__:null,value,enumerable:true,configurable:true,writable:true});
            }
            def(result,k,{__proto__:null,value:{input:data[k],groups},enumerable:true,configurable:true,writable:true});
        }
        return result;
    }
    def(URLPattern,"compareComponent",{__proto__:null,enumerable:true});
    def(URLPattern.prototype,"generate",{__proto__:null,enumerable:true});
    const field=k=>def(URLPattern.prototype,k,{__proto__:null,get(){return wget(slots,this).values[k]},enumerable:true});
    for(let i=0;i<keys.length;i++)field(keys[i]);
    share(P.global,"URLPattern",{__proto__:null,value:URLPattern,writable:true,configurable:true});
})
