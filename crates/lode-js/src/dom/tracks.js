// Text tracks have no clock. Only inline WebVTT is parsed, never a network source.
(function(P,share){
    "use strict";
    const records=new P.WeakMap(),key={__proto__:null},read=o=>P.weakMapGet(records,o);
    function save(o,v){P.weakMapSet(records,o,v);return v}
    const arr=()=>P.setPrototypeOf([],null),str=P.String,cut=P.cut,index=P.indexString;
    const limit=()=>{throw new P.DOMException("Text track limit","QuotaExceededError")};
    class VTTCue extends P.EventTarget{
        constructor(start,end,text){super();this.id="";this.startTime=+start;this.endTime=+end;this.text=str(text)}
    }
    class TextTrackCueList{
        getCueById(id){for(let i=0;i<this.length;i++)if(this[i].id===str(id))return this[i];return null}
        [P.iterator](){return P.arrayValues(this)}
    }
    function cues(){const a=new TextTrackCueList();a.length=0;return a}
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
        if(!P.regexpExec(/^\uFEFF?WEBVTT(?:[ \t]|$)/,line()))return null;
        const out=cues();
        while(p<s.length&&line()){}
        while(p<s.length){
            let h=line();if(!h)continue;
            let id="";if(index(h,"-->")<0){id=h;h=line()}
            const m=P.regexpExec(/^(\S+)[ \t]+-->[ \t]+(\S+)/,h);
            let text="",l;while(p<s.length&&(l=line()))text+=(text?"\n":"")+l;
            if(!m||P.regexpExec(/^NOTE(?:[ \t]|$)/,id))continue;
            const a=time(m[1]),b=time(m[2]);if(!(a<b))continue;
            if(out.length>=512)limit();
            const c=new VTTCue(a,b,text);c.id=id;out[out.length++]=c;
        }
        return out;
    }
    class TextTrack extends P.EventTarget{
        constructor(k,kind,label,language){
            super();if(k!==key)throw new P.TypeError();
            this.id="";this.kind=kind;this.label=label;this.language=language;this.mode="disabled";
            this.cues=cues();this.activeCues=cues();this.oncuechange=null;
        }
    }
    function record(n){
        const src=P.attr(n,"src")??"",v=src?"":n.textContent;
        let r=read(n);
        if(!r)r=save(n,{__proto__:null,t:new TextTrack(key)});
        const t=r.t;t.kind=n.kind;t.label=n.label;t.language=n.srclang;t.id=n.id;
        if(r.src!==src||r.v!==v){
            let data=v;
            if(src.length>196608)limit();
            const match=P.regexpExec(/^data:text\/vtt(?:;charset=utf-8)?,/i,src);
            if(match)try{data=P.decodeURIText(cut(src,match[0].length))}catch{}
            const parsed=data?parse(data):null;
            t.cues=parsed??cues();r.status=parsed?2:src||v?3:0;r.src=src;r.v=v;
        }
        return r;
    }
    class TextTrackList extends P.EventTarget{
        getTrackById(id){for(let i=0;i<this.length;i++)if(this[i].id===str(id))return this[i];return null}
        [P.iterator](){return P.arrayValues(this)}
    }
    function tracks(el){
        let s=read(el);
        if(!s)s=save(el,{__proto__:null,added:arr(),list:new TextTrackList(),length:0});
        const list=s.list;let i=0;
        for(let n=el.firstElementChild;n;n=n.nextElementSibling){
            if(n.localName!=="track")continue;
            if(i+s.added.length>=32)limit();
            list[i++]=record(n).t;
        }
        for(let j=0;j<s.added.length;j++)list[i++]=s.added[j];
        while(s.length>i)delete list[--s.length];
        list.length=s.length=i;return s;
    }
    function addTextTrack(kind,label="",language=""){
        kind=str(kind);
        if(!P.regexpExec(/^(subtitles|captions|descriptions|chapters|metadata)$/,kind))throw new P.TypeError();
        const t=new TextTrack(key,kind,str(label),str(language)),s=tracks(this);
        if(s.length>=32)limit();t.mode="hidden";s.added[s.added.length]=t;
        tracks(this);P.dispatchEvent(s.list,new P.Event("addtrack"));return t;
    }
    const expose=(o,k,v)=>share(o,k,{__proto__:null,value:v,writable:true,configurable:true});
    const prop=(o,k,get)=>share(o,k,{__proto__:null,get,enumerable:true,configurable:true});
    expose(P.global,"TextTrack",TextTrack);expose(P.global,"TextTrackList",TextTrackList);
    expose(P.global,"VTTCue",VTTCue);expose(P.global,"TextTrackCueList",TextTrackCueList);
    prop(P.track,"track",function(){return record(this).t});
    prop(P.track,"readyState",function(){return record(this).status});
    prop(P.media,"textTracks",function(){return tracks(this).list});
    expose(P.media,"addTextTrack",addTextTrack);
})
