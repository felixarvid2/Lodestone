// A document-local projection of session history. Only commits and state
// changes from the native history model can put entries in this list.
(function(info){
    "use strict";
    const def=Object.defineProperty,freeze=Object.freeze,bind=f=>Function.call.bind(f);
    const get=bind(WeakMap.prototype.get),set=bind(WeakMap.prototype.set);
    const dispatch=bind(EventTarget.prototype.dispatchEvent),listen=bind(EventTarget.prototype.addEventListener),
        remove=bind(EventTarget.prototype.removeEventListener),apply=Reflect.apply;
    const P=Promise,then=bind(P.prototype.then),resolve=P.resolve.bind(P),str=String,
        E=Event,Exception=DOMException,Type=TypeError,AC=AbortController,abort=bind(AC.prototype.abort);
    const historyObject=history,loc=location,go=historyObject.go.bind(historyObject),
        pushState=historyObject.pushState.bind(historyObject),replaceState=historyObject.replaceState.bind(historyObject),
        assign=loc.assign.bind(loc),replace=loc.replace.bind(loc),reload=loc.reload.bind(loc);
    const doc=document,byID=doc.getElementById.bind(doc),blur=HTMLElement.prototype.blur&&bind(HTMLElement.prototype.blur),
        reveal=Element.prototype.scrollIntoView&&bind(Element.prototype.scrollIntoView),
        scrollTo=globalThis.scrollTo?.bind(globalThis),decode=decodeURIComponent;
    const slots=new WeakMap(),token={__proto__:null},empty={__proto__:null};
    const expose=(o,k,value)=>def(o,k,{__proto__:null,value,enumerable:true,configurable:true});
    const fail=name=>new Exception(name,name);
    const copy=v=>info(null,v);
    function deferred(){
        let ok,no;const promise=new P((a,b)=>{ok=a;no=b});
        // Either promise may be observed independently.
        then(promise,undefined,()=>{});
        return {__proto__:null,promise,ok,no};
    }
    const items={__proto__:null};
    let count=0,current=null,number=1,revision=-1,pending=null;
    class NavigationHistoryEntry extends EventTarget{
        constructor(t,record){super();if(t!==token)throw new Type("Illegal constructor");set(slots,this,record)}
        get key(){return get(slots,this).key}
        get id(){return get(slots,this).id}
        get url(){return get(slots,this).url}
        get index(){return get(slots,this).index}
        get sameDocument(){return true}
        getState(){return copy(get(slots,this).data)}
    }
    function entry(index,position,url,data,key){
        const id=str(number++);
        return new NavigationHistoryEntry(token,{__proto__:null,id,key:key??id,index,position,url,data});
    }
    function resetScroll(url){
        const i=url.indexOf("#");
        let el=null;
        if(i!==-1)try{el=byID(decode(url.slice(i+1)))}catch{}
        if(el&&reveal)reveal(el);
        else if(scrollTo)scrollTo(0,0);
    }
    class NavigateEvent extends E{
        constructor(t,op){
            if(t!==token)throw new Type("Illegal constructor");
            super("navigate",{__proto__:null,cancelable:op.can});
            set(slots,this,op);
            expose(this,"navigationType",op.kind);
            expose(this,"canIntercept",op.can);
            expose(this,"hashChange",op.fragment);
            expose(this,"signal",op.controller.signal);
            expose(this,"info",op.info);
            const target=op.target&&get(slots,op.target);
            expose(this,"destination",freeze({url:op.url,key:target?.key??"",id:target?.id??"",
                index:target?.index??-1,sameDocument:op.same,getState:()=>copy(op.state)}));
        }
        intercept(options=empty){
            const op=get(slots,this);
            if(!op.can)throw fail("SecurityError");
            if(!op.dispatching||op!==pending)throw fail("InvalidStateError");
            if(op.n>=32)throw fail("QuotaExceededError");
            const fn=options.handler;
            if(fn!==undefined&&typeof fn!=="function")throw new Type("Expected a handler");
            for(let i=0;i<2;i++){
                const k=i===0?"scroll":"focusReset";
                const v=options[k];
                if(v!==undefined&&v!=="manual"&&v!=="after-transition")throw new Type("Invalid navigation option");
                if(v!==undefined)op[k]=v;
            }
            op.handlers[op.n++]=fn;
        }
        scroll(){
            const op=get(slots,this);
            if(!op.n||!op.committed||op.scrolled||pending!==op)throw fail("InvalidStateError");
            op.scrolled=true;resetScroll(op.url);
        }
    }
    function reject(op,error){
        if(op.done)return;
        op.done=true;
        if(pending===op)pending=null;
        abort(op.controller,error);
        op.c.no(error);op.f.no(error);
        const e=new E("navigateerror");expose(e,"error",error);dispatch(api,e);
    }
    function finish(op,item){
        op.committed=true;op.c.ok(item);
        // Call each handler with no private arguments. Promise reactions
        // run only after the history mutation and currententrychange.
        let chain=resolve();
        for(let i=0;i<op.n;i++){
            const fn=op.handlers[i];
            if(fn)chain=then(chain,()=>op.done?undefined:apply(fn,undefined,[]));
        }
        then(chain,()=>{
            if(op.done)return;
            try{
                if(op.n&&op.focusReset!=="manual"&&blur&&doc.activeElement&&doc.activeElement!==doc.body)blur(doc.activeElement);
                if(op.n&&!op.scrolled&&op.scroll!=="manual")resetScroll(op.url);
            }catch(e){reject(op,e);return}
            if(op.done)return;
            op.done=true;if(pending===op)pending=null;
            dispatch(api,new E("navigatesuccess"));op.f.ok(item);
        },e=>reject(op,e));
    }
    function change(from,kind){
        const e=new E("currententrychange");expose(e,"from",from);expose(e,"navigationType",kind);
        dispatch(api,e);
    }
    function sync(reason){
        if(reason==="denied"){if(pending)reject(pending,fail("SecurityError"));return}
        const a=info();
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
        __lodeFormHistory(from,item,kind);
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
            op.state=to?to.data:kind==="reload"&&options?.state===undefined?get(slots,current).data:copy(options?.state);op.info=options?.info;
            if(pending)reject(pending,fail("AbortError"));
            pending=op;
            const event=new NavigateEvent(token,op);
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
    class Navigation extends EventTarget{
        constructor(t){super();if(t!==token)throw new Type("Illegal constructor")}
        get currentEntry(){return current}
        entries(){const rows=[];for(let i=0;i<count;i++)def(rows,i,{__proto__:null,value:items[i],writable:true,configurable:true,enumerable:true});return rows}
        get canGoBack(){return get(slots,current).index>0}
        get canGoForward(){return get(slots,current).index+1<count}
        navigate(url,options=empty){return start(options?.history==="replace"?"replace":"push",url,options)}
        reload(options=empty){return start("reload",get(slots,current).url,options)}
        back(options){return start("traverse",null,options,items[get(slots,current).index-1])}
        forward(options){return start("traverse",null,options,items[get(slots,current).index+1])}
        traverseTo(key,options){
            key=str(key);
            for(let i=0;i<count;i++)if(get(slots,items[i]).key===key)return start("traverse",null,options,items[i]);
            return start("traverse",null,options);
        }
        updateCurrentEntry(options){
            const value=copy(options.state);
            get(slots,current).data=value;
            change(current,null);
        }
    }
    const api=new Navigation(token);
    for(const k of ["navigate","navigatesuccess","navigateerror","currententrychange"]){
        let handler=null;
        def(api,"on"+k,{__proto__:null,configurable:true,enumerable:true,get(){return handler},set(v){
            if(handler)remove(api,k,handler);
            handler=typeof v==="function"?v:null;
            if(handler)listen(api,k,handler);
        }});
    }
    sync("initial");
    for(const C of [Navigation,NavigationHistoryEntry,NavigateEvent])
        def(globalThis,C.name,{__proto__:null,value:C,writable:true,configurable:true});
    def(globalThis,"navigation",{__proto__:null,value:api,enumerable:true,configurable:true});
    return sync;
})
