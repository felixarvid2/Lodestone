// A document-local projection of session history. Only commits and state
// changes from the native history model can put entries in this list.
(function(B,share,C,info){
    "use strict";
    const def=B.defineProperty,freeze=B.freeze,proto=B.setPrototypeOf;
    const get=B.weakMapGet,set=B.weakMapSet,slots=new B.WeakMap(),events=new B.WeakMap();
    const dispatch=B.dispatchEvent,listen=B.addEventListener,remove=B.removeEventListener,apply=B.reflectApply;
    const P=C.Promise,str=B.String,E=B.Event,Exception=B.DOMException,Type=B.TypeError;
    const AC=C.Controller,abort=C.abort,doc=B.page,empty={__proto__:null};
    const go=C.go,pushState=C.push,replaceState=C.replaceState,assign=C.assign,replace=C.replace,reload=C.reload;
    const byID=C.byID,blur=C.blur,reveal=C.reveal,scrollTo=C.scrollTo,decode=B.decodeURIText;
    function required(map,receiver){
        const value=get(map,receiver);
        if(!value)throw new Type("Illegal invocation");
        return value;
    }
    const expose=(o,k,value)=>def(o,k,{__proto__:null,value,enumerable:true,configurable:true});
    const fail=name=>new Exception(name,name);
    const copy=v=>info(null,v);
    function deferred(){
        let ok,no;const promise=new P((a,b)=>{ok=a;no=b});
        // Either promise may be observed independently.
        // Suppress unobserved halves before publication. An undefined
        // constructor selects the intrinsic Promise in SpeciesConstructor.
        def(promise,"constructor",{__proto__:null,value:undefined,configurable:true});
        C.then(promise,undefined,()=>{});
        delete promise.constructor;
        return {__proto__:null,promise,ok,no};
    }
    const items={__proto__:null};
    let count=0,current=null,number=1,revision=-1,pending=null;
    class NavigationHistoryEntry extends B.EventTarget{
        constructor(){throw new Type("Illegal constructor")}
        get key(){return required(slots,this).key}
        get id(){return required(slots,this).id}
        get url(){return required(slots,this).url}
        get index(){return required(slots,this).index}
        get sameDocument(){required(slots,this);return true}
        getState(){return copy(required(slots,this).data)}
    }
    function entry(index,position,url,data,key){
        const id=str(number++),item=proto(new B.EventTarget(),NavigationHistoryEntry.prototype);
        set(slots,item,{__proto__:null,id,key:key??id,index,position,url,data});
        return item;
    }
    function resetScroll(url){
        const i=B.indexString(url,"#");
        let el=null;
        if(i!==-1)try{el=byID(decode(B.stringSlice(url,i+1)))}catch{}
        if(el&&reveal)reveal(el);
        else if(scrollTo)scrollTo(0,0);
    }
    function eventFor(op){
        const event=proto(new E("navigate",{__proto__:null,cancelable:op.can}),NavigateEvent.prototype);
        set(events,event,op);
        const target=op.target&&get(slots,op.target);
        return navigates(event,{__proto__:null,navigationType:op.kind,canIntercept:op.can,hashChange:op.fragment,
            signal:C.signal(op.controller),info:op.info,destination:freeze({url:op.url,key:target?.key??"",id:target?.id??"",
            index:target?.index??-1,sameDocument:op.same,getState:()=>copy(op.state)})});
    }
    function checkIntercept(op){
        if(!op.can)throw fail("SecurityError");
        if(!op.dispatching||op!==pending)throw fail("InvalidStateError");
        if(op.n>=32)throw fail("QuotaExceededError");
    }
    function option(v){
        if(v!==undefined&&v!=="manual"&&v!=="after-transition")throw new Type("Invalid navigation option");
        return v;
    }
    class NavigateEvent extends E{
        constructor(){throw new Type("Illegal constructor")}
        intercept(options=empty){
            const op=required(events,this);
            checkIntercept(op);
            const fn=options.handler;
            if(fn!==undefined&&typeof fn!=="function")throw new Type("Expected a handler");
            const scroll=option(options.scroll),focus=option(options.focusReset);
            // Option getters can call intercept again or start another
            // navigation. Do not mutate the operation until all have run.
            checkIntercept(op);
            if(scroll!==undefined)op.scroll=scroll;
            if(focus!==undefined)op.focusReset=focus;
            op.handlers[op.n++]=fn;
        }
        scroll(){
            const op=required(events,this);
            if(!op.n||!op.committed||op.scrolled||pending!==op)throw fail("InvalidStateError");
            op.scrolled=true;resetScroll(op.url);
        }
    }
    const navigates=B.fields(NavigateEvent.prototype,["navigationType","canIntercept","hashChange","signal","info","destination"]);
    function reject(op,error){
        if(op.done)return;
        op.done=true;
        if(pending===op)pending=null;
        abort(op.controller,error);
        op.c.no(error);op.f.no(error);
        const e=new E("navigateerror");expose(e,"error",error);dispatch(api,e);
    }
    async function finish(op,item){
        op.committed=true;op.c.ok(item);
        // Keep private jobs off Promise.prototype.then and species hooks.
        // Each page handler may itself return a promise or thenable.
        try{
            await undefined;
            for(let i=0;i<op.n&&!op.done;i++){
                const fn=op.handlers[i];
                if(fn)await apply(fn,undefined,[]);
            }
            if(op.done)return;
            if(op.n&&op.focusReset!=="manual"){
                const active=C.active(doc);
                if(active&&active!==C.body(doc))blur(active);
            }
            if(op.n&&!op.done&&!op.scrolled&&op.scroll!=="manual")resetScroll(op.url);
        }catch(e){reject(op,e);return}
        if(op.done)return;
        op.done=true;if(pending===op)pending=null;
        dispatch(api,new E("navigatesuccess"));op.f.ok(item);
    }
    function change(from,kind){
        const e=new E("currententrychange");expose(e,"from",from);expose(e,"navigationType",kind);
        dispatch(api,e);
    }
    function sync(reason){
        if(reason==="denied"){if(pending)reject(pending,fail("SecurityError"));return}
        const a=reason==="initial"?C.initial:info();
        if(a[3]===revision)return;
        revision=a[3];
        const from=current,old=from&&get(slots,from);
        let kind=reason==="fragment"?(old.position===a[0]?"replace":"push"):reason;
        const op=pending&&!pending.committed&&!pending.dispatching&&pending.url===a[1]?pending:null;
        const data=op&&op.kind!=="traverse"?op.state:a[2];
        if(kind==="traverse"){
            current=null;
            for(let i=0;i<count;i++)if(get(slots,items[i]).position===a[0]){current=items[i];break}
        }
        if(!current){
            for(let i=0;i<count;i++)get(slots,items[i]).index=-1;
            current=items[0]=entry(0,a[0],a[1],data);count=1;
        }else if(kind==="push"){
            const index=old.index+1;
            for(let i=index;i<count;i++){get(slots,items[i]).index=-1;delete items[i]}
            if(index>=256){
                get(slots,items[0]).index=-1;
                for(let i=1;i<256;i++){items[i-1]=items[i];get(slots,items[i-1]).index=i-1}
            }
            count=index>=256?256:index+1;
            current=items[count-1]=entry(count-1,a[0],a[1],data);
        }else if(kind==="replace"){
            current=items[old.index]=entry(old.index,a[0],a[1],data,old.key);
            old.index=-1;
        }
        if(!from)return;
        const item=current;
        C.forms(from,item,kind);
        change(from,kind);
        if(op&&!op.done)finish(op,item);
    }
    function start(kind,url,options=empty,target=null){
        const c=deferred(),f=deferred(),result={committed:c.promise,finished:f.promise};
        const op={__proto__:null,kind,c,f,target,controller:new AC(),handlers:{__proto__:null},n:0,done:false};
        try{
            if(kind==="traverse"&&!target)throw fail("InvalidStateError");
            const to=target&&get(slots,target);
            const dest=to?[to.url,false,true]:info(str(url));
            op.url=dest[0];op.fragment=dest[1]&&!to&&kind!=="reload";op.same=!!to||op.fragment;op.can=dest[2];
            const state=to?undefined:options?.state;
            op.state=to?to.data:kind==="reload"&&state===undefined?get(slots,current).data:copy(state);
            op.info=options?.info;
            if(pending)reject(pending,fail("AbortError"));
            pending=op;
            const event=eventFor(op);
            op.dispatching=true;
            const allowed=dispatch(api,event);
            op.dispatching=false;
            if(!allowed)throw fail("AbortError");
            if(op!==pending)return result;
            if(to){
                if(target===current)finish(op,current);
                else go(to.position-get(slots,current).position);
            }else if(kind==="reload"&&!op.n)reload();
            else if(op.n){
                // Only a URL accepted by the core history rewrite check
                // can be handled in this document without a document load.
                (kind==="push"?pushState:replaceState)(op.state,"",op.url);
            }else (kind==="replace"?replace:assign)(op.url);
        }catch(e){reject(op,e)}
        return result;
    }
    function check(receiver){if(receiver!==api)throw new Type("Illegal invocation")}
    class Navigation extends B.EventTarget{
        constructor(){throw new Type("Illegal constructor")}
        get currentEntry(){check(this);return current}
        entries(){
            check(this);
            const rows=[];
            for(let i=0;i<count;i++)def(rows,i,{__proto__:null,value:items[i],writable:true,configurable:true,enumerable:true});
            return rows;
        }
        get canGoBack(){check(this);return get(slots,current).index>0}
        get canGoForward(){check(this);return get(slots,current).index+1<count}
        navigate(url,options=empty){check(this);return start(options?.history==="replace"?"replace":"push",url,options)}
        reload(options=empty){check(this);return start("reload",get(slots,current).url,options)}
        back(options){check(this);return start("traverse",null,options,items[get(slots,current).index-1])}
        forward(options){check(this);return start("traverse",null,options,items[get(slots,current).index+1])}
        traverseTo(key,options){
            check(this);key=str(key);
            for(let i=0;i<count;i++)if(get(slots,items[i]).key===key)return start("traverse",null,options,items[i]);
            return start("traverse",null,options);
        }
        updateCurrentEntry(options){
            check(this);
            const value=copy(options.state);
            get(slots,current).data=value;
            change(current,null);
        }
    }
    const api=proto(new B.EventTarget(),Navigation.prototype);
    const names=["navigate","navigatesuccess","navigateerror","currententrychange"];
    for(let i=0;i<names.length;i++){
        const k=names[i];
        let handler=null;
        def(Navigation.prototype,"on"+k,B.accessor("on"+k,o=>{check(o);return handler},(o,v)=>{
            check(o);
            if(handler)remove(api,k,handler);
            handler=typeof v==="function"?v:null;
            if(handler)listen(api,k,handler);
        }));
    }
    sync("initial");
    const classes=[Navigation,NavigationHistoryEntry,NavigateEvent];
    for(let i=0;i<classes.length;i++){
        const ctor=classes[i];
        share(B.global,ctor.name,{__proto__:null,value:ctor,writable:true,configurable:true});
    }
    share(B.global,"navigation",{__proto__:null,value:api,enumerable:true,configurable:true});
    return sync;
})
