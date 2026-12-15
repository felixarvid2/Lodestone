// Installed lazily (lazy.rs): until the function returns, read built-ins only from the
// primordials record `P`, define on shared objects only through `share`, use descriptors without
// prototype and index own elements instead of iterating.
(function(P,share,match){
    "use strict";
    const URLCtor=P.URL,keys=["protocol","username","password","hostname","port","pathname","search","hash"];
    const slots=new P.WeakMap(),def=P.defineProperty,str=P.String,wget=P.weakMapGet,wset=P.weakMapSet,bare=P.setPrototypeOf;
    const bad=()=>{throw new TypeError("Invalid URLPattern")};
    const limit=v=>{v=str(v);if(v.length>8192)bad();return v};
    const esc=s=>s.replace(/[\\^$.*+?()[\]{}|]/g,"\\$&");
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
                if(!cls&&c==="("||c.charCodeAt(0)>127)bad();
                out+=c;
            }
            bad();
        }
        while(i<s.length){
            let prefix="",suffix="",name,atom;
            const braced=s[i]==="{";
            if(braced){
                i++;
                while(i<s.length&&!":(*}".includes(s[i]))prefix+=s[i++];
            }else if(k==="pathname"&&s[i]==="/"&&i+1<s.length&&":(*".includes(s[i+1]))prefix=s[i++];
            if(s[i]===":"){
                const m=/^:([a-zA-Z_$][a-zA-Z0-9_$]*)/.exec(s.slice(i));
                if(!m)bad();
                name=m[1];i+=m[0].length;
            }
            if(s[i]==="("){atom=group();custom=true}
            else if(name)atom=segment;
            else if(s[i]==="*"){atom=".*";i++}
            else if(!braced){
                let c=s[i++];
                if(c==="\\"){if(i>=s.length)bad();c=s[i++]}
                else if(")?+}".includes(c))bad();
                source+=esc(c);continue;
            }
            if(braced){
                while(i<s.length&&s[i]!=="}")suffix+=s[i++];
                if(s[i++]!=="}")bad();
            }
            const m=i<s.length&&"?+*".includes(s[i])?s[i++]:"";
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
        const u=base===undefined?new URLCtor(limit(s)):new URLCtor(limit(s),limit(base));
        return {protocol:u.protocol.slice(0,-1),username:u.username,password:u.password,hostname:u.hostname,
            port:u.port,pathname:u.pathname,search:u.search.slice(1),hash:u.hash.slice(1)};
    }
    function split(s,baseURL){
        const obj={baseURL};
        let depth=0;
        for(let i=0;i<s.length;i++){
            const c=s[i];
            if(c==="\\"){if(s[i+1]!=="?"||depth){i++;continue}}
            if(c==="("||c==="{")depth++;
            if(c===")"||c==="}")depth--;
            if(depth)continue;
            if(c==="#"){obj.hash=s.slice(i+1);s=s.slice(0,i);break}
            if((c==="\\"||c==="?")&&obj.search===undefined){
                if(c==="?"&&/([*)}]|:[\w$]+)$/.test(s.slice(0,i)))continue;
                const j=s.indexOf("#",i);
                obj.search=s.slice(i+(c==="\\"?2:1),j<0?undefined:j);
                if(j>=0)obj.hash=s.slice(j+1);
                s=s.slice(0,i);break;
            }
        }
        const idx=s.indexOf("://");
        if(idx>=0||s.startsWith("//")){
            if(idx>=0)obj.protocol=s.slice(0,idx);
            s=s.slice(idx>=0?idx+3:2);
            const j=s.indexOf("/");
            let auth=j<0?s:s.slice(0,j);
            s=j<0?"":s.slice(j);
            const at=auth.lastIndexOf("@");
            if(at>=0){
                const user=auth.slice(0,at),c=user.indexOf(":",1);
                obj.username=c<0?user:user.slice(0,c);
                if(c>=0)obj.password=user.slice(c+1);
                auth=auth.slice(at+1);
            }
            let p=auth.search(/:(?=[:*(0-9]|$)/);
            if(auth.startsWith("["))p=auth.indexOf(":",auth.lastIndexOf("]")+1);
            obj.hostname=p<0?auth:auth.slice(0,p);
            obj.port=p<0?"":auth.slice(p+1);
            if(!s&&(obj.hash!==undefined||obj.search!==undefined))s="/";
            if(obj.hash!==undefined)obj.search??="";
        }else if(baseURL===undefined)bad();
        if(s)obj.pathname=s;
        return obj;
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
                obj[k]=inherit&&!(p&&(k==="username"||k==="password"))?b[k]:p?"*":"";
                continue;
            }
            inherit=false;v=limit(v);
            if(k==="protocol")v=v.replace(/:$/,"");
            if(k==="search")v=v.replace(/^\?/,"");
            if(k==="hash")v=v.replace(/^#/,"");
            if(k==="pathname"&&b&&!v.startsWith("/")&&!v.startsWith("{/"))v=b.pathname.slice(0,b.pathname.lastIndexOf("/")+1)+v;
            if(k==="pathname"&&!/[:*{}()\\?+]/.test(v)&&v.startsWith("/"))v=url("https://a.test"+v).pathname;
            if(k==="hostname"&&!/[:*{}()\\?+]/.test(v)&&v)v=url("https://"+v).hostname;
            if(k==="protocol"&&!/[:*{}()\\?+]/.test(v))v=v.toLowerCase();
            if(k==="port"&&v&&/^\d+$/.test(v)&&v==={http:"80",https:"443",ws:"80",wss:"443",ftp:"21"}[obj.protocol])v="";
            obj[k]=v;
        }
        return obj;
    }
    class URLPattern{
        constructor(input={},base,options){
            if(base!==null&&typeof base==="object"){options=base;base=undefined}
            const values=parts(input,base,true),ic=!!options?.ignoreCase;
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
        if(!s||typeof input!=="string"&&base!==undefined)bad();
        let data;
        try{data=parts(input,base,false)}catch{return null}
        const result={inputs:base===undefined?[input]:[input,base]};
        for(let j=0;j<keys.length;j++){
            const k=keys[j],r=s[k],v=match(r.source,s.ic,data[k]);
            if(!v)return null;
            const groups=bare({},null);
            for(let i=0;i<r.groups.length;i++)groups[r.groups[i]]=v[i];
            result[k]={input:data[k],groups};
        }
        return result;
    }
    const field=k=>def(URLPattern.prototype,k,{__proto__:null,get(){return wget(slots,this).values[k]},enumerable:true});
    for(let i=0;i<keys.length;i++)field(keys[i]);
    share(P.global,"URLPattern",{__proto__:null,value:URLPattern,writable:true,configurable:true});
})
