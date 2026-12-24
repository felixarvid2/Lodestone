// Text tracks have no playback clock. Only inline WebVTT is parsed.
// Node access, event targets and the arrays behind both lists stay private.
(function(P,share,K){
    "use strict";
    const slots=new P.WeakMap(),get=P.weakMapGet,set=P.weakMapSet;
    const str=P.String,cut=P.cut,index=P.indexString,def=P.defineProperty;
    const arr=()=>P.setPrototypeOf([],null);
    const illegal=()=>{throw new P.TypeError("Illegal invocation")};
    const limit=()=>{throw new P.DOMException("Text track limit","QuotaExceededError")};
    function state(o,type){
        const s=get(slots,o);
        if(!s||s.type!==type)illegal();
        return s;
    }
    function save(o,s){set(slots,o,s);return o}
    function target(C){return P.setPrototypeOf(new P.EventTarget(),C.prototype)}
    function finite(n){n=+n;if(!P.isFinite(n))illegal();return n}
    function bounded(s){s=str(s);if(s.length>65536)limit();return s}
    function cue(o){return state(o,VTTCue)}
    function resetCue(o,start,end,text,id){
        if(id.length+text.length>65536)limit();
        return save(o,{__proto__:null,type:VTTCue,id,start,end,text,track:null,size:100,vertical:"",align:"center",
            line:"auto",lineAlign:"start",snapToLines:true,position:"auto",positionAlign:"auto"});
    }
    function order(a,b){
        const x=cue(a),y=cue(b);
        return x.start-y.start||y.end-x.end;
    }
    function ownerOf(c){
        if(c.track)track(c.track);
        return c.track;
    }
    function setTime(o,k,n){
        const s=cue(o);n=finite(n);s[k]=n;
        if(ownerOf(s))P.sort(state(s.track,TextTrack).items,order);
    }
    function setString(o,k,text){
        const s=cue(o);text=bounded(text);
        const delta=text.length-s[k].length;
        if(s.id.length+s.text.length+delta>65536)limit();
        if(ownerOf(s)){
            const t=state(s.track,TextTrack);
            if(t.units+delta>65536)limit();
            t.units+=delta;
        }
        s[k]=text;
    }
    function valid(k,v){
        if(k==="lineAlign")return v==="start"||v==="center"||v==="end";
        if(k==="positionAlign")return v==="auto"||v==="line-left"||v==="center"||v==="line-right";
        return k==="vertical"?v===""||v==="rl"||v==="lr":
            v==="start"||v==="center"||v==="end"||v==="left"||v==="right";
    }
    function keyword(o,k,v){
        const s=cue(o);v=str(v);
        if(!valid(k,v))illegal();
        s[k]=v;
    }
    function placement(s,key,v){
        const p=index(v,","),value=p<0?v:cut(v,0,p),align=p<0?null:cut(v,p+1);
        const field=key+"Align";
        if(align!==null&&!valid(field,align))return;
        const percent=!!P.regexpExec(/^\d+(?:\.\d+)?%$/,value);
        if(!percent&&(key!=="line"||!P.regexpExec(/^-?\d+$/,value)))return;
        const n=percent?+cut(value,0,-1):+value;
        if(!P.isFinite(n)||(percent&&n>100))return;
        s[key]=n;
        if(key==="line")s.snapToLines=!percent;
        if(align!==null)s[field]=align;
    }
    function settings(c,line,i){
        const s=cue(c);
        while(i<line.length){
            while(line[i]===" "||line[i]==="\t")i++;
            const start=i;
            while(i<line.length&&line[i]!==" "&&line[i]!=="\t")i++;
            const token=cut(line,start,i),p=index(token,":");
            if(p<0)continue;
            const key=cut(token,0,p),v=cut(token,p+1);
            if(key==="line"||key==="position")placement(s,key,v);
            else if(key==="size"&&P.regexpExec(/^\d+(?:\.\d+)?%$/,v)){
                const n=+cut(v,0,-1);
                if(n<=100)s.size=n;
            }else if((key==="align"||key==="vertical")&&v&&valid(key,v))s[key]=v;
        }
        return c;
    }
    const only={__proto__:null};
    class TextTrackCue extends P.EventTarget{
        constructor(k){if(k!==only)illegal();super()}
        get track(){return ownerOf(cue(this))}
        get id(){return cue(this).id}
        set id(v){setString(this,"id",v)}
        get startTime(){return cue(this).start}
        set startTime(v){setTime(this,"start",v)}
        get endTime(){return cue(this).end}
        set endTime(v){setTime(this,"end",v)}
    }
    class VTTCue extends TextTrackCue{
        constructor(start,end,text){
            super(only);
            if(arguments.length<3)illegal();
            resetCue(this,finite(start),finite(end),bounded(text),"");
        }
        get align(){return cue(this).align}
        set align(v){keyword(this,"align",v)}
        get vertical(){return cue(this).vertical}
        set vertical(v){keyword(this,"vertical",v)}
        get line(){return cue(this).line}
        set line(v){cue(this).line=v==="auto"?v:finite(v)}
        get snapToLines(){return cue(this).snapToLines}
        set snapToLines(v){cue(this).snapToLines=!!v}
        get lineAlign(){return cue(this).lineAlign}
        set lineAlign(v){keyword(this,"lineAlign",v)}
        get position(){return cue(this).position}
        set position(v){
            const s=cue(this);
            if(v!=="auto"){
                v=finite(v);
                if(v<0||v>100)throw new P.DOMException("Invalid cue position","IndexSizeError");
            }
            s.position=v;
        }
        get positionAlign(){return cue(this).positionAlign}
        set positionAlign(v){keyword(this,"positionAlign",v)}
        get size(){return cue(this).size}
        set size(v){
            const s=cue(this);v=finite(v);
            if(v<0||v>100)throw new P.DOMException("Invalid cue size","IndexSizeError");
            s.size=v;
        }
        get text(){return cue(this).text}
        set text(v){setString(this,"text",v)}
    }
    // A saved cue list remains live even when the owner switches its source.
    const empty=arr();
    function cueItems(o){
        const s=state(o,TextTrackCueList);
        return s.active?empty:track(s.owner).items;
    }
    class TextTrackCueList{
        constructor(){illegal()}
        get length(){return cueItems(this).length}
        getCueById(id){
            id=str(id);const a=cueItems(this);
            for(let i=0;i<a.length;i++)if(cue(a[i]).id===id)return a[i];
            return null;
        }
        [P.iterator](){return P.arrayValues(this)}
    }
    const numeric=k=>typeof k==="string"&&str(k>>>0)===k&&k!=="4294967295";
    function cues(owner,active){
        const proxy=new P.Proxy(P.create(TextTrackCueList.prototype),{__proto__:null,
            get(t,k,r){return numeric(k)?cueItems(proxy)[k]:P.reflectGet(t,k,r)},
            has(t,k){return numeric(k)?+k<cueItems(proxy).length:k in t},
            ownKeys(){
                const list=cueItems(proxy),keys=arr();
                for(let i=0;i<list.length;i++)keys[i]=str(i);
                return keys;
            },
            getOwnPropertyDescriptor(t,k){
                if(numeric(k)){
                    const value=cueItems(proxy)[k];
                    if(value)return {__proto__:null,value,enumerable:true,configurable:true,writable:false};
                }
            },
            set(){return false},defineProperty(){return false},deleteProperty(){return false},preventExtensions(){return false}
        });
        return save(proxy,{__proto__:null,type:TextTrackCueList,owner,active});
    }
    function time(s){
        const m=P.regexpExec(/^(?:(\d{2,8}):)?([0-5]\d):([0-5]\d)\.(\d{3})$/,s);
        return m?+(m[1]||0)*3600+(+m[2])*60+(+m[3])+m[4]/1000:NaN;
    }
    function parse(s){
        if(s.length>65536)limit();
        let p=0;
        function line(){
            const a=p;while(p<s.length&&s[p]!=="\n"&&s[p]!=="\r")p++;
            const t=cut(s,a,p);if(s[p++]==="\r"&&s[p]==="\n")p++;return t;
        }
        const header=line();
        if(!P.regexpExec(/^\uFEFF?WEBVTT(?:[ \t]|$)/,header)||index(header,"-->")>=0)return null;
        const out=arr();
        while(p<s.length&&line()){}
        while(p<s.length){
            let h=line();if(!h)continue;
            if(P.regexpExec(/^(?:NOTE(?:[ \t]|$)|STYLE[ \t]*$|REGION[ \t]*$)/,h)){
                while(p<s.length&&line()){}
                continue;
            }
            let id="";
            if(index(h,"-->")<0){
                id=h;h=line();
                if(!h)continue;
            }
            const m=P.regexpExec(/^(\S+)[ \t]+-->[ \t]+(\S+)/,h);
            let text="",l;while(p<s.length&&(l=line()))text+=(text?"\n":"")+l;
            if(!m)continue;
            const a=time(m[1]),b=time(m[2]);if(!(a<b))continue;
            if(out.length>=512)limit();
            out[out.length]=settings(resetCue(target(VTTCue),a,b,text,id),h,m[0].length);
        }
        return P.sort(out,order);
    }
    function refresh(s){
        if(!s.node)return s;
        const src=P.attr(s.node,"src")??"",v=src?"":K.text(s.node);
        if(s.src===src&&s.v===v)return s;
        if(src.length>196608)limit();
        let data=v;
        const match=P.regexpExec(/^data:text\/vtt(?:;charset=utf-8)?,/i,src);
        if(match)try{data=P.decodeURIText(cut(src,match[0].length))}catch{}
        // Parse into a temporary list before detaching any old cues.
        const parsed=data?parse(data):null;
        for(let i=0;i<s.items.length;i++)cue(s.items[i]).track=null;
        s.items=parsed??arr();s.units=0;
        for(let i=0;i<s.items.length;i++){
            const c=cue(s.items[i]);c.track=s.track;s.units+=c.id.length+c.text.length;
        }
        s.status=parsed?2:src||v?3:0;s.src=src;s.v=v;
        return s;
    }
    function track(o){return refresh(state(o,TextTrack))}
    function trackState(node,kind,label,language){
        const t=target(TextTrack);
        const s={__proto__:null,type:TextTrack,node,kind,label,language,track:t,
            mode:node?"disabled":"hidden",items:arr(),units:0,
            cues:cues(t,false),active:cues(t,true)};
        save(t,s);
        def(t,"oncuechange",{__proto__:null,value:null,writable:true,configurable:true,enumerable:true});
        return s;
    }
    function record(n){
        if(K.local(n)!=="track")illegal();
        let s=get(slots,n);
        if(!s){s=trackState(n);save(n,{__proto__:null,type:P.track,state:s})}
        else s=state(n,P.track).state;
        return refresh(s);
    }
    function detach(s,o){
        for(let i=0;i<s.items.length;i++)if(s.items[i]===o){
            for(let j=i+1;j<s.items.length;j++)s.items[j-1]=s.items[j];
            s.items.length--;
            const c=cue(o);c.track=null;s.units-=c.id.length+c.text.length;
            return;
        }
        throw new P.DOMException("Cue not in track","NotFoundError");
    }
    class TextTrack extends P.EventTarget{
        constructor(){super();illegal()}
        get id(){const s=track(this);return s.node?P.attr(s.node,"id")??"":""}
        get kind(){const s=track(this);return s.node?K.kind(s.node):s.kind}
        get label(){const s=track(this);return s.node?P.attr(s.node,"label")??"":s.label}
        get language(){const s=track(this);return s.node?P.attr(s.node,"srclang")??"":s.language}
        get mode(){return track(this).mode}
        set mode(v){
            v=str(v);
            if(v==="showing"||v==="hidden"||v==="disabled")track(this).mode=v;
        }
        get cues(){return track(this).cues}
        get activeCues(){return track(this).active}
        addCue(o){
            const s=track(this),c=cue(o);
            if(ownerOf(c)===this)return;
            const size=c.id.length+c.text.length;
            if(s.items.length>=512||s.units+size>65536)limit();
            if(c.track)detach(state(c.track,TextTrack),o);
            c.track=this;s.units+=size;s.items[s.items.length]=o;
            P.sort(s.items,order);
        }
        removeCue(o){cue(o);detach(track(this),o)}
    }
    function media(el){
        const k=K.local(el);
        if(k!=="video"&&k!=="audio")illegal();
        let s=get(slots,el)?.media;
        if(!s){
            const list=target(TextTrackList);
            s={__proto__:null,type:TextTrackList,added:arr(),list,el};
            save(list,s);save(el,{__proto__:null,media:s});
        }
        return s;
    }
    function tracks(o){
        const s=state(o,TextTrackList),out=arr();
        for(let n=K.first(s.el);n;n=K.next(n)){
            if(K.local(n)!=="track")continue;
            if(out.length+s.added.length>=32)limit();
            out[out.length]=record(n).track;
        }
        for(let j=0;j<s.added.length;j++)out[out.length]=s.added[j];
        return out;
    }
    class TextTrackList extends P.EventTarget{
        constructor(){super();illegal()}
        get length(){return tracks(this).length}
        getTrackById(id){
            id=str(id);const a=tracks(this);
            for(let i=0;i<a.length;i++){
                const n=track(a[i]).node;
                if((n?P.attr(n,"id")??"":"")===id)return a[i];
            }
            return null;
        }
        [P.iterator](){return P.arrayValues(this)}
    }
    // Keep the list a genuine EventTarget while providing live indexed access.
    for(let i=0;i<32;i++)def(TextTrackList.prototype,i,{__proto__:null,configurable:true,
        get(){return tracks(this)[i]}});
    function addTextTrack(kind,label="",language=""){
        kind=str(kind);
        if(!P.regexpExec(/^(subtitles|captions|descriptions|chapters|metadata)$/,kind))illegal();
        label=bounded(label);language=bounded(language);
        const s=media(this);
        if(tracks(s.list).length>=32)limit();
        const t=trackState(null,kind,label,language).track;
        s.added[s.added.length]=t;
        const event=new P.Event("addtrack");
        def(event,"track",{__proto__:null,value:t,enumerable:true});
        P.dispatchEvent(s.list,event);return t;
    }
    const expose=(o,k,v)=>share(o,k,{__proto__:null,value:v,writable:true,configurable:true});
    const prop=(o,k,get)=>share(o,k,{__proto__:null,get,enumerable:true,configurable:true});
    expose(P.global,"TextTrack",TextTrack);expose(P.global,"TextTrackList",TextTrackList);
    expose(P.global,"TextTrackCue",TextTrackCue);expose(P.global,"VTTCue",VTTCue);expose(P.global,"TextTrackCueList",TextTrackCueList);
    prop(P.track,"track",function(){return record(this).track});
    prop(P.track,"readyState",function(){return record(this).status});
    prop(P.media,"textTracks",function(){const s=media(this);tracks(s.list);return s.list});
    expose(P.media,"addTextTrack",addTextTrack);
})
