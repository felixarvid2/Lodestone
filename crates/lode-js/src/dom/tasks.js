// All state belongs to this realm. Neither locks nor task priorities cross a frame.
(function(schedule){
    "use strict";
    const define=Object.defineProperty, proto=Object.setPrototypeOf, bind=f=>Function.call.bind(f);
    const get=bind(WeakMap.prototype.get), set=bind(WeakMap.prototype.set);
    const add=bind(Set.prototype.add), del=bind(Set.prototype.delete), each=bind(Set.prototype.forEach);
    const size=bind(Object.getOwnPropertyDescriptor(Set.prototype,"size").get);
    const listen=bind(EventTarget.prototype.addEventListener),remove=bind(EventTarget.prototype.removeEventListener);
    const reason=bind(Object.getOwnPropertyDescriptor(AbortSignal.prototype,"reason").get);
    const dispatch=bind(EventTarget.prototype.dispatchEvent), EventCtor=Event, Exception=DOMException;
    const P=Promise, resolve=P.resolve.bind(P), then=bind(P.prototype.then);
    const stop=()=>new Exception("Request aborted","AbortError"), quota=()=>new Exception("Queue full","QuotaExceededError");
    const expose=(o,k,value)=>define(o,k,{__proto__:null,value,configurable:true,writable:true});
    const assign=String, Type=TypeError, numbers=Number.isFinite, push=bind(Array.prototype.push);
    const priorityNames={__proto__:null,"user-blocking":0,"user-visible":1,"background":2};
    const priorities=new WeakMap(),handlers=new WeakMap(),jobs=new Set();
    function priority(v){
        const p=assign(v);
        if(priorityNames[p]===undefined)throw new Type("Invalid priority");
        return p;
    }
    class TaskSignal extends AbortSignal{
        get priority(){return get(priorities,this)}
        get onprioritychange(){return get(handlers,this)??null}
        set onprioritychange(v){
            const old=get(handlers,this);if(old)remove(this,"prioritychange",old);
            const fn=typeof v==="function"?v:null;
            if(fn)listen(this,"prioritychange",fn);set(handlers,this,fn);
        }
    }
    const originalSignal=bind(Object.getOwnPropertyDescriptor(AbortController.prototype,"signal").get);
    class TaskController extends AbortController{
        constructor(o={}){super();const s=originalSignal(this);proto(s,TaskSignal.prototype);set(priorities,s,priority(o.priority??"user-visible"))}
        setPriority(p){
            const s=originalSignal(this),before=get(priorities,s);
            p=priority(p);if(p===before)return;
            set(priorities,s,p);
            each(jobs,j=>{if(j.dynamic===s)schedule(j.id,priorityNames[p])});
            const e=new EventCtor("prioritychange");expose(e,"previousPriority",before);dispatch(s,e);
        }
    }
    function postTask(callback,options={}){
        return new P((ok,fail)=>{
            if(typeof callback!=="function")throw new Type("Callback required");
            const signal=options.signal, delay=+(options.delay??0), fixed=options.priority;
            if(!numbers(delay)||delay<0||delay>2147483647)throw new Type("Invalid delay");
            if(signal!=null&&reason(signal)!==undefined)throw reason(signal);
            const dynamic=fixed===undefined&&get(priorities,signal)?signal:null;
            const p=priority(fixed??get(priorities,signal)??"user-visible");
            if(size(jobs)>=256)throw quota();
            const j={__proto__:null,dynamic,id:0};
            function finish(){del(jobs,j);if(signal)remove(signal,"abort",cancel)}
            function cancel(){
                if(reason(signal)===undefined)return;
                schedule(j.id,-1);finish();fail(reason(signal));
            }
            j.id=schedule(()=>{finish();try{ok(callback())}catch(e){fail(e)}},priorityNames[p],delay);
            add(jobs,j);
            if(signal)listen(signal,"abort",cancel);
        });
    }
    if(typeof setTimeout==="function"){
        expose(window,"TaskController",TaskController);expose(window,"TaskSignal",TaskSignal);
        expose(window,"scheduler",{postTask,yield(){return postTask(()=>undefined)}});
    }
    const pending=new Set(), held=new Set(), data=new WeakMap(), token={__proto__:null};
    class Lock{
        constructor(k,name,mode){if(k!==token)throw new Type("Illegal constructor");set(data,this,{__proto__:null,name,mode})}
        get name(){return get(data,this).name}
        get mode(){return get(data,this).mode}
    }
    function conflicts(a,b){return a.name===b.name&&(a.mode==="exclusive"||b.mode==="exclusive")}
    function release(j,ok,v){
        if(!del(held,j))return;
        if(ok)j.resolve(v);else j.reject(v);
        drain();
    }
    function grant(j){
        del(pending,j);add(held,j);if(j.signal)remove(j.signal,"abort",j.cancel);
        const lock=new Lock(token,j.name,j.mode);
        then(resolve(),()=>{
            if(!j.active)return;
            try{
                const fn=j.callback;
                then(resolve(fn(lock)),v=>release(j,true,v),e=>release(j,false,e));
            }catch(e){release(j,false,e)}
        });
    }
    function drain(){
        each(pending,j=>{
            let busy=false;
            each(held,h=>{if(conflicts(h,j))busy=true});
            if(!busy){
                let earlier=true;
                each(pending,other=>{if(other===j)earlier=false;else if(earlier&&conflicts(other,j))busy=true});
            }
            if(!busy&&size(held)<128)grant(j);
        });
    }
    class LockManager{
        constructor(k){if(k!==token)throw new Type("Illegal constructor")}
        request(name,o,callback){
            return new P((accept,reject)=>{
                if(typeof o==="function"){callback=o;o={__proto__:null}}
                if(typeof callback!=="function")throw new Type("Callback required");
                name=assign(name);
                const mode=assign(o?.mode??"exclusive"), signal=o?.signal, steal=!!o?.steal, check=!!o?.ifAvailable;
                if(mode!=="exclusive"&&mode!=="shared")throw new Type("Invalid mode");
                if(name.length>1024)throw quota();
                if(name[0]==="-"||steal&&(check||mode!=="exclusive")||signal&&(steal||check))
                    throw new Exception("Invalid lock options","NotSupportedError");
                if(signal!=null&&reason(signal)!==undefined)throw stop();
                if(size(pending)>=128)throw quota();
                const j={__proto__:null,name,mode,signal,callback,resolve:accept,reject,active:true,cancel:null};
                if(steal){
                    each(held,h=>{if(h.name===name){del(held,h);h.active=false;h.reject(stop())}});
                    if(size(held)>=128)throw quota();
                    grant(j);return;
                }
                if(signal){
                    j.cancel=()=>{
                        if(reason(signal)!==undefined&&del(pending,j)){
                            remove(signal,"abort",j.cancel);reject(stop());drain();
                        }
                    };
                    listen(signal,"abort",j.cancel);
                }
                add(pending,j);drain();
                if(check&&del(pending,j))then(then(resolve(),()=>callback(null)),accept,reject);
            });
        }
        query(){
            function entries(list){
                const result=[];
                each(list,j=>push(result,{name:j.name,mode:j.mode,clientId:"page"}));
                return result;
            }
            return resolve({held:entries(held),pending:entries(pending)});
        }
    }
    expose(window,"Lock",Lock);expose(window,"LockManager",LockManager);
    const locks=new LockManager(token);
    define(navigator,"locks",{__proto__:null,get:()=>locks,configurable:true});
})
