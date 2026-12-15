// Device and picker requests are private native hooks. Only the single-use
// host input slot can deliver a notification action or a default picker click.
(function(ask){
    "use strict";
    const bind=f=>Function.call.bind(f),def=Object.defineProperty,own=Object.getOwnPropertyDescriptor;
    const get=bind(WeakMap.prototype.get),set=bind(WeakMap.prototype.set);
    const read=bind(Map.prototype.get),write=bind(Map.prototype.set),del=bind(Map.prototype.delete),
          size=bind(own(Map.prototype,"size").get);
    const send=bind(EventTarget.prototype.dispatchEvent),listen=bind(EventTarget.prototype.addEventListener),
          remove=bind(EventTarget.prototype.removeEventListener),attr=bind(Element.prototype.getAttribute),
          toggle=bind(Element.prototype.toggleAttribute),put=bind(Element.prototype.setAttribute);
    const str=String,lower=bind(String.prototype.toLowerCase),E=Event,Exception=DOMException,Type=TypeError;
    const freeze=Object.freeze,FileCtor=File,ip=HTMLInputElement.prototype,token={__proto__:null};
    const expose=(o,k,value)=>def(o,k,{__proto__:null,value,configurable:true,writable:true});
    const prop=(o,k,get,set)=>def(o,k,{__proto__:null,configurable:true,enumerable:true,get,set});
    const fail=name=>{throw new Exception(name,name)};
    const fire=(o,type,bubbles=false)=>send(o,new E(type,{__proto__:null,bubbles}));
    const files=new WeakMap(),lists=new WeakMap(),notices=new Map(),value=own(ip,"value"),readValue=bind(value.get),writeValue=bind(value.set);
    const isFile=el=>lower(attr(el,"type")??"")==="file";
    class FileList{
        constructor(t,list){
            if(t!==token)throw new Type("Illegal constructor");
            let length=0;
            if(list)for(let i=0;i<list.length;i+=4){
                const file=new FileCtor([list[i+3]],list[i],{__proto__:null,type:list[i+1],lastModified:list[i+2]});
                def(this,length++,{__proto__:null,value:file,enumerable:true});
            }
            set(lists,this,true);
            def(this,"length",{__proto__:null,value:length});
        }
        item(i){i>>>=0;return i<this.length?this[i]:null}
        *[Symbol.iterator](){for(let i=0;i<this.length;i++)yield this[i]}
    }
    expose(globalThis,"FileList",FileList);
    const list=el=>{
        if(!isFile(el)){set(files,el,null);return null}
        let current=get(files,el);
        if(!current||current.length&&!ask("selected",el)){current=new FileList(token);set(files,el,current)}
        return current;
    };
    prop(ip,"files",function(){return list(this)},function(v){
        if(!isFile(this)||v===null)return;
        if(!get(lists,v))throw new Type("Expected FileList");
        set(files,this,v);ask("selected",this,v.length>0);
    });
    prop(ip,"value",function(){
        const l=list(this);return l?l.length?"C:\\fakepath\\"+l[0].name:"":readValue(this);
    },function(v){writeValue(this,v);if(isFile(this)){set(files,this,null);ask("selected",this,false)}});
    prop(ip,"accept",function(){return attr(this,"accept")??""},function(v){put(this,"accept",str(v))});
    for(const k of ["multiple","webkitdirectory"])
        prop(ip,k,function(){return attr(this,k)!==null},function(v){toggle(this,k,!!v)});
    function pick(el){
        const result=ask("picker",el);
        if(result===null){fire(el,"cancel",true);return}
        if(isFile(el)){set(files,el,new FileList(token,result));ask("selected",el,true)}
        else writeValue(el,result);
        fire(el,"input",true);fire(el,"change",true);
    }
    expose(ip,"showPicker",function(){pick(this)});
    function deliver(cmd,el,id,type){
        if(cmd==="picker"){try{pick(el)}catch{}return}
        const n=read(notices,id);if(!n)return;
        if(type==="close")del(notices,id);
        fire(n,type);
    }
    if(!isSecureContext)return deliver;
    const now=Date.now,delay=globalThis.setTimeout,clear=globalThis.clearTimeout;
    const ready=Promise.resolve(),then=bind(Promise.prototype.then),later=fn=>then(ready,fn);
    const noticesByObject=new WeakMap(),watches=new Map(),URLCtor=URL;
    let next=1;
    class Notification extends EventTarget{
        static get permission(){return ask("permission")}
        static async requestPermission(callback){
            const result=ask("notify");
            if(typeof callback==="function")later(()=>callback(result));
            return result;
        }
        constructor(title,options=token){
            super();
            const t=str(title),body=str(options.body??""),tag=str(options.tag??"");
            if(t.length+body.length+tag.length>8192||size(notices)>=16)fail("QuotaExceededError");
            const id=next++;
            def(this,"title",{__proto__:null,value:t});
            def(this,"body",{__proto__:null,value:body});
            def(this,"tag",{__proto__:null,value:tag});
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
    for(const name of ["show","click","close","error"]){
        const handlers=new WeakMap();
        prop(Notification.prototype,"on"+name,function(){return get(handlers,this)??null},function(v){
            const prev=get(handlers,this);
            if(prev)remove(this,name,prev);
            const fn=typeof v==="function"?v:null;
            if(fn)listen(this,name,fn);
            set(handlers,this,fn);
        });
    }
    expose(globalThis,"Notification",Notification);
    const min=Math.min,max=Math.max,clamp=x=>min(4294967295,max(0,+x||0));
    let cache=null;
    function clearWatch(id){
        const w=read(watches,id>>>0);
        if(w){del(watches,id>>>0);if(w.timer!==null)clear(w.timer)}
    }
    function position(success,error,options,watch){
        if(typeof success!=="function")throw new Type("A success callback is required");
        const high=!!options?.enableHighAccuracy,timeout=clamp(options?.timeout??4294967295),age=clamp(options?.maximumAge);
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
    expose(navigator,"geolocation",{
        getCurrentPosition(ok,err,options){position(ok,err,options,false)},
        watchPosition(ok,err,options){return position(ok,err,options,true)},
        clearWatch
    });
    function share(op,data){
        const title=str(data?.title??""),text=str(data?.text??""),link=str(data?.url??"");
        if(!(title||text||link)||data?.files?.length)return false;
        let url="";
        if(link)try{url=new URLCtor(link,document.URL).href}catch{return false}
        return ask(op,title,text,url);
    }
    expose(navigator,"canShare",data=>share("canShare",data));
    expose(navigator,"share",async data=>{if(!share("share",data))fail("AbortError")});
    const apply=Reflect.apply,push=bind(Array.prototype.push);
    expose(navigator,"vibrate",pattern=>{
        const args=["vibrate"];
        if(typeof pattern==="number")push(args,clamp(pattern));
        else for(const n of pattern){if(args.length>=100)break;push(args,clamp(n))}
        return apply(ask,undefined,args);
    });
    return deliver;
})
