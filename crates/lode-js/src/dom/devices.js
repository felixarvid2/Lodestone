// Only installed in a secure context. The native hook decides each request.
(function(P,expose,C,ask,later){
    "use strict";
    const get=P.weakMapGet,set=P.weakMapSet,read=P.mapGet,write=P.mapSet,del=P.mapDelete,size=C.size;
    const send=P.dispatchEvent, listen=P.addEventListener, remove=P.removeEventListener;
    const str=P.String, E=P.Event, Exception=P.DOMException, Type=P.TypeError;
    const def=P.defineProperty, freeze=P.freeze, token={__proto__:null};
    const publish=(o,k,value)=>expose(o,k,{__proto__:null,value,configurable:true,writable:true});
    const prop=(o,k,get,set)=>def(o,k,{__proto__:null,configurable:true,enumerable:true,get,set});
    const fail=name=>{throw new Exception(name,name)};
    const fire=(o,type)=>send(o,new E(type));
    const notices=new P.Map(), now=C.now, delay=C.delay, clear=C.clear;
    function deliver(id,type){
        const n=read(notices,id);if(!n)return;
        if(type==="close")del(notices,id);
        fire(n,type);
    }
    const noticesByObject=new P.WeakMap(),watches=new P.Map();
    let next=1;
    class Notification extends P.EventTarget{
        static get permission(){return ask("permission")}
        static async requestPermission(callback){
            const result=ask("notify");
            if(typeof callback==="function")later(()=>callback(result));
            return result;
        }
        constructor(title,options=token){
            super();
            if(!arguments.length||typeof title==="symbol")throw new Type("Expected notification title");
            if(options==null)options=token;
            if(typeof options!=="object"&&typeof options!=="function")throw new Type("Invalid notification options");
            const t=str(title),body=str(options.body??""),raw=options.data,tag=str(options.tag??"");
            if(t.length+body.length+tag.length>8192||size(notices)>=16)fail("QuotaExceededError");
            const data=raw===undefined?null:P.structuredClone(raw);
            const id=next++;
            contents(this,{__proto__:null,data,title:t,body,tag});
            if(ask("permission")!=="granted"||!ask("show",id,t,body,tag)){
                later(()=>fire(this,"error"));return;
            }
            set(noticesByObject,this,id);write(notices,id,this);
            later(()=>{if(read(notices,id))fire(this,"show")});
        }
        close(){
            const id=get(noticesByObject,this);
            if(del(notices,id)){ask("close",id);later(()=>fire(this,"close"))}
        }
    }
    const contents=P.fields(Notification.prototype,["data","title","body","tag"]);
    const names=["show","click","close","error"];
    for(let i=0;i<names.length;i++){
        const name=names[i], handlers=new P.WeakMap();
        prop(Notification.prototype,"on"+name,function(){return get(handlers,this)??null},function(v){
            const prev=get(handlers,this);
            if(prev)remove(this,name,prev);
            const fn=typeof v==="function"?v:null;
            if(fn)listen(this,name,fn);
            set(handlers,this,fn);
        });
    }
    publish(P.global,"Notification",Notification);
    const min=C.min,max=C.max,clamp=x=>min(4294967295,max(0,+x||0));
    let cache=null;
    function clearWatch(id){
        const key=id>>>0, w=read(watches,key);
        if(w){del(watches,key);if(w.timer!==null)clear(w.timer)}
    }
    function duration(value,fallback){
        if(value===undefined)return fallback;
        const n=clamp(value),i=P.floor(n);
        return n-i>0.5||(n-i===0.5&&i%2)?i+1:i;
    }
    function position(success,error,options,watch){
        if(typeof success!=="function")throw new Type("A success callback is required");
        if(error!=null&&typeof error!=="function")throw new Type("Invalid error callback");
        if(options!=null&&typeof options!=="object"&&typeof options!=="function")throw new Type("Invalid options");
        const high=!!options?.enableHighAccuracy,age=duration(options?.maximumAge,0);
        const timeout=duration(options?.timeout,4294967295);
        if(watch&&size(watches)>=16)fail("QuotaExceededError");
        const id=watch?next++:0,w={__proto__:null,timer:null};
        if(watch)write(watches,id,w);
        function poll(){
            if(watch&&!read(watches,id))return;
            const start=now();
            let value=cache&&age>0&&start-cache.timestamp<=age&&(!high||cache.high)?cache.position:null;
            if(!value){
                const data=ask("geo",high,timeout,age);
                const code=typeof data==="number"?data:timeout===0||now()-start>timeout?3:0;
                if(code){
                    if(watch)clearWatch(id);
                    if(typeof error==="function")error(freeze({code,message:code===1?"Permission denied":code===2?"Position unavailable":"Timeout",
                        PERMISSION_DENIED:1,POSITION_UNAVAILABLE:2,TIMEOUT:3}));
                    return;
                }
                const coords=freeze({latitude:data[0],longitude:data[1],accuracy:data[2],altitude:null,altitudeAccuracy:null,heading:null,speed:null});
                const timestamp=now();value=freeze({coords,timestamp});
                cache={__proto__:null,position:value,timestamp,high};
            }
            if(watch&&delay)w.timer=delay(poll,1000);
            success(value);
        }
        later(poll);return id;
    }
    const place={
        getCurrentPosition(ok,err,options){position(ok,err,options,false)},
        watchPosition(ok,err,options){return position(ok,err,options,true)},
        clearWatch
    };
    expose(P.NavigatorPrototype,"geolocation",P.ofNavigator("geolocation",()=>place));
    function share(op,data){
        const title=str(data?.title??""),text=str(data?.text??""),link=str(data?.url??"");
        if(!(title||text||link)||data?.files?.length)return false;
        let url="";
        if(link)try{url=C.href(new C.URL(link,C.base(P.page)))}catch{return false}
        return ask(op,title,text,url);
    }
    publish(P.NavigatorPrototype,"canShare",data=>share("canShare",data));
    publish(P.NavigatorPrototype,"share",async data=>{if(!share("share",data))fail("AbortError")});
    const apply=P.reflectApply,push=P.arrayPush;
    publish(P.NavigatorPrototype,"vibrate",pattern=>{
        const args=P.setPrototypeOf(["vibrate"],null);
        if(typeof pattern==="number")push(args,clamp(pattern));
        else for(const n of pattern){if(args.length>=100)break;push(args,clamp(n))}
        return apply(ask,undefined,args);
    });
    return deliver;
})
