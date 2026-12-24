// Media element reflection only. Playback remains unavailable and load()
// dispatches the existing bounded error sequence without a request.
(function(P,share,C,htmlName){
    "use strict";
    const media=P.media,track=P.track,video=C.video,source=C.source;
    const get=P.attr,set=P.attribute,lower=P.lower,Invalid=P.TypeError;
    const read=P.weakMapGet,save=P.weakMapSet,dispatch=P.dispatchEvent;
    function require(p,o){
        const tag=htmlName(o);
        const valid=p===media?(tag==="audio"||tag==="video"):
            p===video?tag==="video":p===source?tag==="source":tag==="track";
        if(!valid)throw new Invalid("Illegal invocation");
        return o;
    }
    function prop(p,k,read,write){
        share(p,k,{__proto__:null,configurable:true,enumerable:true,
            get:function(){return read(require(p,this))},
            set:write?function(v){write(require(p,this),v)}:undefined
        });
    }
    function method(k,value){share(media,k,{__proto__:null,value,enumerable:true,writable:true,configurable:true})}
    function expose(k,value){share(P.global,k,{__proto__:null,value,writable:true,configurable:true})}
    function reflect(p,k,bool=false,name=lower(k)){
        prop(p,k,el=>bool?get(el,name)!==null:get(el,name)??"",
            (el,v)=>{if(bool)C.toggle(el,name,!!v);else set(el,name,v)});
    }
    function dimension(p,k){
        prop(p,k,el=>{
            const m=P.regexpExec(/^[\t\n\f\r ]*\+?([0-9]+)/,get(el,k)??"");
            const n=m?+m[1]:0;
            return n<=2147483647?n:0;
        },(el,v)=>{
            const n=v>>>0;
            set(el,k,n<=2147483647?n:0);
        });
    }
    dimension(video,"width");dimension(video,"height");
    dimension(source,"width");dimension(source,"height");
    reflect(video,"playsInline",true);
    reflect(source,"type");reflect(source,"media");reflect(source,"srcset");reflect(source,"sizes");
    reflect(track,"srclang");reflect(track,"label");
    prop(track,"kind",el=>{
        const k=lower(get(el,"kind")??"subtitles");
        return k==="subtitles"||k==="captions"||k==="descriptions"||k==="chapters"?k:"metadata";
    },(el,v)=>set(el,"kind",v));
    reflect(track,"default",true);
    function url(value,el){return C.href(new C.URL(value,C.base(el)))}
    function candidate(el){
        const value=get(el,"src");
        if(value===null)for(let child=C.first(el);child;child=C.next(child)){
            if(htmlName(child)!=="source")continue;
            const src=get(child,"src");
            if(src)try{return url(src,el)}catch{}
        }
        if(!value)return "";
        try{return url(value,el)}catch{return ""}
    }
    prop(media,"currentSrc",candidate);
    reflect(media,"controls",true);reflect(media,"autoplay",true);reflect(media,"loop",true);
    reflect(media,"defaultMuted",true,"muted");
    function address(p,key){
        prop(p,key,el=>{
            const value=get(el,key);
            if(value===null)return "";
            try{return url(value,el)}catch{return value}
        },(el,v)=>set(el,key,v));
    }
    address(media,"src");address(video,"poster");address(track,"src");address(source,"src");
    prop(media,"crossOrigin",el=>{
        const v=get(el,"crossorigin");
        return v===null?null:lower(v)==="use-credentials"?"use-credentials":"anonymous";
    },(el,v)=>{if(v==null)C.remove(el,"crossorigin");else set(el,"crossorigin",v)});
    prop(media,"preload",el=>{
        const v=lower(get(el,"preload")??"metadata");
        return v===""||v==="auto"?"auto":v==="none"?"none":"metadata";
    },(el,v)=>set(el,"preload",v));
    const muted=new P.WeakMap(),volumes=new P.WeakMap(),times=new P.WeakMap();
    prop(media,"muted",el=>read(muted,el)??get(el,"muted")!==null,(el,v)=>save(muted,el,!!v));
    prop(media,"volume",el=>read(volumes,el)??1,(el,v)=>{
        v=+v;
        if(!P.isFinite(v))throw new Invalid("Invalid volume");
        if(v<0||v>1)throw new P.DOMException("Invalid volume","IndexSizeError");
        save(volumes,el,v);
    });
    // Reflect preferences even without a decoder. Defer events to the
    // realm's microtask queue, as for the other asynchronous JS shims.
    const defer=P.queueMicrotask??(async f=>{await 0;f()});
    function rate(name){
        const rates=new P.WeakMap();
        prop(media,name,el=>read(rates,el)??1,(el,v)=>{
            v=+v;
            if(!P.isFinite(v))throw new Invalid("Invalid playback rate");
            if(v===(read(rates,el)??1))return;
            save(rates,el,v);
            defer(()=>dispatch(el,new P.Event("ratechange",{__proto__:null})));
        });
    }
    rate("playbackRate");
    rate("defaultPlaybackRate");
    const pitch=new P.WeakMap();
    prop(media,"preservesPitch",el=>read(pitch,el)??true,(el,v)=>save(pitch,el,!!v));
    prop(media,"currentTime",el=>read(times,el)??0,(el,v)=>{
        v=+v;if(!P.isFinite(v))throw new Invalid("Invalid time");save(times,el,v);
    });
    prop(video,"videoWidth",()=>0);prop(video,"videoHeight",()=>0);
    // A media element without a decoder never acquires any time ranges.
    const ranges=new P.WeakMap();
    function checkRange(o){
        if(!read(ranges,o))throw new Invalid("Illegal invocation");
    }
    function boundary(o,args){
        checkRange(o);
        if(!args.length)throw new Invalid("Missing range index");
        void +args[0];
        throw new P.DOMException("Empty time range","IndexSizeError");
    }
    class TimeRanges{
        constructor(){throw new Invalid("Illegal constructor")}
        get length(){checkRange(this);return 0}
        start(index){boundary(this,arguments)}
        end(index){boundary(this,arguments)}
    }
    function emptyRanges(){
        const r=P.create(TimeRanges.prototype);
        save(ranges,r,true);
        return r;
    }
    expose("TimeRanges",TimeRanges);
    prop(media,"buffered",emptyRanges);
    prop(media,"played",emptyRanges);
    prop(media,"seekable",emptyRanges);
    prop(media,"duration",()=>NaN);
    prop(media,"seeking",()=>false);
    prop(media,"paused",()=>true);prop(media,"ended",()=>false);prop(media,"readyState",()=>0);
    const loading=new P.WeakMap(),errors=new P.WeakMap(),brands=new P.WeakMap(),key={__proto__:null};
    prop(media,"networkState",el=>read(loading,el)===1?2:read(errors,el)?3:0);
    class MediaError{
        constructor(t){if(t!==key)throw new Invalid("Illegal constructor");save(brands,this,true)}
        get code(){if(!read(brands,this))throw new Invalid();return 4}
        get message(){if(!read(brands,this))throw new Invalid();return "Playback is not supported"}
    }
    const names=["MEDIA_ERR_ABORTED","MEDIA_ERR_NETWORK","MEDIA_ERR_DECODE","MEDIA_ERR_SRC_NOT_SUPPORTED"];
    for(let i=0;i<names.length;i++){
        P.defineProperty(MediaError,names[i],{__proto__:null,value:i+1,enumerable:true});
        P.defineProperty(MediaError.prototype,names[i],{__proto__:null,value:i+1,enumerable:true});
    }
    expose("MediaError",MediaError);
    prop(media,"error",el=>read(errors,el)??null);
    method("load",function(){
        const el=require(media,this);
        if(read(loading,el))return;
        save(loading,el,1);
        try{
            if(read(errors,el)){save(errors,el,null);dispatch(el,new P.Event("emptied",{__proto__:null}))}
            if(candidate(el))dispatch(el,new P.Event("loadstart",{__proto__:null}));
            save(errors,el,new MediaError(key));
            save(loading,el,2);
            dispatch(el,new P.Event("error",{__proto__:null}));
        }finally{save(loading,el,0)}
    });
    method("pause",function(){require(media,this)});
    method("play",function(){
        require(media,this);
        return new C.Promise((_,reject)=>reject(new P.DOMException("Playback unavailable","NotSupportedError")));
    });
    method("canPlayType",function(){require(media,this);return ""});
    function Audio(src){
        const el=P.createElement(P.page,"audio");
        set(el,"preload","auto");
        if(src!==undefined)set(el,"src",src);
        return el;
    }
    Audio.prototype=C.audio;
    expose("Audio",Audio);
})
