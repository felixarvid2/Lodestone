// Installed lazily (lazy.rs): until the function returns, read built-ins only from the
// primordials record `P`, define on shared objects only through `share`, use descriptors without
// prototype and index own elements instead of iterating.
(function(P,share,match,parse){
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
    function compile(s,k,ic){
        const groups=bare([],null),segment=k==="pathname"?"[^/]+?":k==="hostname"?"[^.]+?":".+?";
        let i=0,number=0,source="^",custom=false;
        function group(){
            let out="",cls=false;
            i++;
            while(i<s.length){
                const c=s[i++];
                if(c==="\\"){if(i>=s.length)bad();out+=c+s[i++];continue}
                if(c==="[")cls=true;
                if(c==="]")cls=false;
                if(!cls&&c===")")return out||bad();
                if(!cls&&c==="("||c>"\x7f")bad();
                out+=c;
            }
            bad();
        }
        while(i<s.length){
            let prefix="",suffix="",name,atom;
            const braced=s[i]==="{";
            if(braced){
                i++;
                while(i<s.length&&index(":(*}",s[i])<0)prefix+=s[i++];
            }else if(k==="pathname"&&s[i]==="/"&&i+1<s.length&&index(":(*",s[i+1])>=0)prefix=s[i++];
            if(i<s.length&&s[i]===":"){
                const m=execRe(/^:([a-zA-Z_$][a-zA-Z0-9_$]*)/,slice(s,i));
                if(!m)bad();
                name=m[1];i+=m[0].length;
            }
            if(i<s.length&&s[i]==="("){atom=group();custom=true}
            else if(name)atom=segment;
            else if(i<s.length&&s[i]==="*"){atom=".*";i++}
            else if(!braced){
                let c=s[i++];
                if(c==="\\"){if(i>=s.length)bad();c=s[i++]}
                else if(index(")?+}",c)>=0)bad();
                source+=esc(c);continue;
            }
            if(braced){
                while(i<s.length&&s[i]!=="}")suffix+=s[i++];
                if(i>=s.length||s[i++]!=="}")bad();
            }
            const m=i<s.length&&index("?+*",s[i])>=0?s[i++]:"";
            const pre=esc(prefix),post=esc(suffix);
            if(atom===undefined){source+="(?:"+pre+post+")"+m;continue}
            name=name??str(number++);
            if(groups.length>=32)bad();
            for(let j=0;j<groups.length;j++)if(groups[j]===name)bad();
            groups[groups.length]=name;
            const repeat=m==="+"||m==="*";
            const body=repeat?"(?:"+atom+")(?:"+post+pre+"(?:"+atom+"))*":atom;
            source+="(?:"+pre+"("+body+")"+post+")"+(m==="?"||m==="*"?"?":"");
            if(source.length>8190)bad();
        }
        source+="$";
        if(match(source,ic,undefined)!==groups.length)bad();
        return {__proto__:null,source,groups,custom};
    }
    function url(s,base){
        const data=parse(limit(s),base===undefined?undefined:limit(base)),obj={__proto__:null};
        for(let i=0;i<keys.length;i++)obj[keys[i]]=data[i];
        return obj;
    }
    function split(s,baseURL){
        const obj={__proto__:null,baseURL};
        let depth=0;
        for(let i=0;i<s.length;i++){
            const c=s[i];
            if(c==="\\"){if(i+1===s.length||s[i+1]!=="?"||depth){i++;continue}}
            if(c==="("||c==="{")depth++;
            if(c===")"||c==="}")depth--;
            if(depth)continue;
            if(c==="#"){obj.hash=slice(s,i+1);s=slice(s,0,i);break}
            if((c==="\\"||c==="?")&&obj.search===undefined){
                if(c==="?"&&execRe(/([*)}]|:[\w$]+)$/,slice(s,0,i)))continue;
                const j=index(s,"#",i);
                obj.search=slice(s,i+(c==="\\"?2:1),j<0?undefined:j);
                if(j>=0)obj.hash=slice(s,j+1);
                s=slice(s,0,i);break;
            }
        }
        const idx=index(s,"://");
        if(idx>=0||slice(s,0,2)==="//"){
            if(idx>=0)obj.protocol=slice(s,0,idx);
            s=slice(s,idx>=0?idx+3:2);
            const j=index(s,"/");
            let auth=j<0?s:slice(s,0,j);
            s=j<0?"":slice(s,j);
            const at=last(auth,"@");
            if(at>=0){
                const user=slice(auth,0,at),c=index(user,":",1);
                obj.username=c<0?user:slice(user,0,c);
                if(c>=0)obj.password=slice(user,c+1);
                auth=slice(auth,at+1);
            }
            const port=execRe(/:(?=[:*(0-9]|$)/,auth);
            let p=port?port.index:-1;
            if(slice(auth,0,1)==="[")p=index(auth,":",last(auth,"]")+1);
            obj.hostname=p<0?auth:slice(auth,0,p);
            obj.port=p<0?"":slice(auth,p+1);
            if(!s&&(obj.hash!==undefined||obj.search!==undefined))s="/";
            if(obj.hash!==undefined)obj.search??="";
        }else if(baseURL===undefined)bad();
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
    function parts(input,base,p){
        if(typeof input==="string"){
            if(!p)return url(input,base);
            input=split(limit(input),base);
        }else if(base!==undefined)bad();
        const obj={__proto__:null},b=input.baseURL===undefined?null:url(input.baseURL);
        let inherit=!!b;
        for(let j=0;j<keys.length;j++){
            const k=keys[j];
            let v=input[k];
            if(v===undefined){
                if(inherit&&!(p&&(k==="username"||k==="password")))obj[k]=p?literal(b[k]):b[k];
                else obj[k]=p?"*":"";
                continue;
            }
            inherit=false;v=limit(v);
            if(k==="protocol"&&v.length&&v[v.length-1]===":")v=slice(v,0,-1);
            if(k==="search"&&v.length&&v[0]==="?")v=slice(v,1);
            if(k==="hash"&&v.length&&v[0]==="#")v=slice(v,1);
            if(k==="pathname"&&b&&slice(v,0,1)!=="/"&&slice(v,0,2)!=="{/"){
                const directory=slice(b.pathname,0,last(b.pathname,"/")+1);
                v=(p?literal(directory):directory)+v;
            }
            if(k==="pathname"&&!execRe(/[:*{}()\\?+]/,v)&&slice(v,0,1)==="/")v=url("https://a.test"+v).pathname;
            if(k==="hostname"&&!execRe(/[:*{}()\\?+]/,v)&&v)v=url("https://"+v).hostname;
            if(k==="protocol"&&!execRe(/[:*{}()\\?+]/,v))v=P.toLower(v);
            if(k==="port"&&v&&v===defaults[obj.protocol])v="";
            obj[k]=v;
        }
        return obj;
    }
    class URLPattern{
        constructor(input={},base,options){
            if(base!==null&&typeof base==="object"){options=base;base=undefined}
            const values=parts(convert(input),base===undefined?undefined:scalar(base),true),ic=!!options?.ignoreCase;
            const state={__proto__:null,ic,values,hasRegExpGroups:false};
            let n=0;
            for(let j=0;j<keys.length;j++){
                const k=keys[j];
                n+=values[k].length;if(n>4096)bad();
                state[k]=compile(values[k],k,ic);
                if(state[k].custom)state.hasRegExpGroups=true;
            }
            wset(slots,this,state);
        }
        get hasRegExpGroups(){return wget(slots,this).hasRegExpGroups}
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
            const groups=bare({},null);
            for(let i=0;i<r.groups.length;i++)groups[r.groups[i]]=v[i];
            def(result,k,{__proto__:null,value:{input:data[k],groups},enumerable:true,configurable:true,writable:true});
        }
        return result;
    }
    const field=k=>def(URLPattern.prototype,k,{__proto__:null,get(){return wget(slots,this).values[k]},enumerable:true});
    for(let i=0;i<keys.length;i++)field(keys[i]);
    share(P.global,"URLPattern",{__proto__:null,value:URLPattern,writable:true,configurable:true});
})
