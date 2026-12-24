// All state belongs to this realm. Neither locks nor task priorities cross a frame.
(function(P, expose, C, schedule, watch) {
    "use strict";
    const get = P.weakMapGet, set = P.weakMapSet, proto = P.setPrototypeOf;
    const {add, del, each, size, reason, signal: originalSignal} = C;
    const listen = P.addEventListener, remove = P.removeEventListener;
    const Exception = P.DOMException, Type = P.TypeError;
    const stop = () => new Exception("Request aborted","AbortError");
    const quota = () => new Exception("Queue full","QuotaExceededError");
    const value = (k,v) => expose(P.global,k,{__proto__:null,value:v,configurable:true,writable:true});
    const names = {__proto__:null,"user-blocking":0,"user-visible":1,"background":2};
    const priorities = new P.WeakMap(), handlers = new P.WeakMap(), jobs = new C.Set();
    const changing = new P.WeakMap();
    function priority(v) {
        const p = P.String(v);
        if (names[p] === undefined) throw new Type("Invalid priority");
        return p;
    }
    function current(signal) {
        const p = get(priorities, signal);
        if (p === undefined) throw new Type("Expected TaskSignal");
        return p;
    }
    class TaskSignal extends C.Signal {
        constructor() {throw new Type("Illegal constructor")}
        get priority() {return current(this)}
        get onprioritychange() {current(this);return get(handlers,this)??null}
        set onprioritychange(v) {
            current(this);
            const old = get(handlers,this);
            if (old) remove(this,"prioritychange",old);
            const fn = typeof v === "function" ? v : null;
            if (fn) listen(this,"prioritychange",fn);
            set(handlers,this,fn);
        }
    }
    class TaskController extends C.Controller {
        constructor(options = null) {
            const initial = options?.priority;
            const p = priority(initial === undefined ? "user-visible" : initial);
            const controller = C.construct(C.Controller,[],new.target);
            const signal = originalSignal(controller);
            proto(signal,TaskSignal.prototype);
            set(priorities,signal,p);
            return controller;
        }
        setPriority(input) {
            const signal = originalSignal(this), p = priority(input), before = current(signal);
            if (get(changing,signal)) throw new Exception("Priority change in progress","NotAllowedError");
            if (p === before) return;
            set(priorities,signal,p);
            each(jobs,j => { if (j.dynamic === signal) schedule(j.id,names[p]) });
            const e = new P.Event("prioritychange");
            P.defineProperty(e,"previousPriority",{__proto__:null,value:before,configurable:true});
            set(changing,signal,true);
            try { P.dispatchEvent(signal,e) }
            finally { set(changing,signal,false) }
        }
    }
    function postTask(callback, options = null) {
        return new C.Promise((ok,fail) => {
            if (typeof callback !== "function") throw new Type("Callback required");
            const signal = options?.signal, delay = +(options?.delay ?? 0), fixed = options?.priority;
            if (!P.isFinite(delay) || delay < 0 || delay > 2147483647) throw new Type("Invalid delay");
            const dynamic = fixed === undefined && get(priorities,signal) ? signal : null;
            const p = priority(fixed === undefined ? get(priorities,signal) ?? "user-visible" : fixed);
            if (signal != null && reason(signal) !== undefined) throw reason(signal);
            if (size(jobs) >= 4096) throw quota();
            const j = {__proto__:null,dynamic,id:0};
            const unwatch = signal == null ? null : watch(signal, why => {
                if (del(jobs,j)) { schedule(j.id,-1); fail(why) }
            });
            try {
                j.id = schedule(() => {
                    if (!del(jobs,j)) return;
                    unwatch?.();
                    try { ok(callback()) } catch(e) { fail(e) }
                },names[p],delay);
                add(jobs,j);
            } catch(e) {
                unwatch?.();
                throw e;
            }
        });
    }
    if (C.timed) {
        value("TaskController",TaskController);
        value("TaskSignal",TaskSignal);
        const only = {__proto__:null};
        class Scheduler {
            constructor(k) {if (k !== only) throw new Type("Illegal constructor")}
            postTask(callback, options = null) {return postTask(callback, options)}
            yield() {return postTask(()=>undefined)}
        }
        value("Scheduler",Scheduler);
        value("scheduler",new Scheduler(only));
    }

    const pending = new C.Set(), held = new C.Set(), data = new P.WeakMap(), token = {__proto__:null};
    function record(lock) {
        const d = get(data,lock);
        if (!d) throw new Type("Expected Lock");
        return d;
    }
    class Lock {
        constructor(k,name,mode) {
            if (k !== token) throw new Type("Illegal constructor");
            set(data,this,{__proto__:null,name,mode});
        }
        get name() {return record(this).name}
        get mode() {return record(this).mode}
    }
    function conflicts(a,b) {return a.name === b.name && (a.mode === "exclusive" || b.mode === "exclusive")}
    // Internal jobs never consult a public .then or Promise species hook.
    // The value returned by the page callback is the only external thenable.
    async function invoke(j,lock) {
        await 0;
        if (!j.active) return;
        try {
            const fn = j.callback;
            const result = await fn(lock);
            if (j.active) j.resolve(result);
        } catch(e) {
            if (j.active) j.reject(e);
        } finally {
            if (lock && del(held,j)) drain();
        }
    }
    function grant(j) {
        del(pending,j);
        j.unwatch?.();
        add(held,j);
        invoke(j,new Lock(token,j.name,j.mode));
    }
    function drain() {
        each(pending,j => {
            if (j.signal && reason(j.signal) !== undefined) return;
            let busy = false;
            each(held,h => { if (conflicts(h,j)) busy=true });
            if (!busy) {
                let earlier = true;
                each(pending,other => {
                    if (other === j) earlier=false;
                    else if (earlier && conflicts(other,j)) busy=true;
                });
            }
            if (!busy && size(held) < 128) grant(j);
        });
    }
    class LockManager {
        constructor(k) {if (k !== token) throw new Type("Illegal constructor")}
        request(name,o,callback) {
            if (this !== locks) throw new Type("Expected LockManager");
            return new C.Promise((accept,reject) => {
                if (arguments.length === 2) {callback=o;o=null}
                if (typeof name === "symbol") throw new Type("Invalid lock name");
                name = P.String(name);
                if (o != null && typeof o !== "object" && typeof o !== "function")
                    throw new Type("Invalid lock options");
                const check=!!o?.ifAvailable, raw=o?.mode;
                const mode=raw===undefined?"exclusive":P.String(raw);
                if (mode !== "exclusive" && mode !== "shared") throw new Type("Invalid mode");
                const signal=o?.signal;
                if (signal !== undefined) reason(signal);
                const steal=!!o?.steal;
                if (typeof callback !== "function") throw new Type("Callback required");
                if (name.length > 1024) throw quota();
                if (name[0] === "-" || steal && (check || mode !== "exclusive") || signal && (steal || check))
                    throw new Exception("Invalid lock options","NotSupportedError");
                if (signal != null && reason(signal) !== undefined) throw stop();
                if (size(pending) >= 1024) throw quota();
                const j = {__proto__:null,name,mode,signal,callback,resolve:accept,reject,active:true,unwatch:null};
                if (steal) {
                    each(held,h => {
                        if (h.name === name) {del(held,h);h.active=false;h.reject(stop())}
                    });
                    if (size(held) >= 1024) throw quota();
                    grant(j);
                    return;
                }
                if (signal) j.unwatch = watch(signal,() => {
                    if (del(pending,j)) {reject(stop());drain()}
                });
                add(pending,j);
                drain();
                if (check && del(pending,j)) invoke(j,null);
            });
        }
        async query() {
            if (this !== locks) throw new Type("Expected LockManager");
            function entries(list) {
                const result = proto([],null);
                each(list,j => {result[result.length] = {name:j.name,mode:j.mode,clientId:"page"}});
                return proto(result,P.arrayPrototype);
            }
            return {held:entries(held),pending:entries(pending)};
        }
    }
    const locks = new LockManager(token);
    value("Lock",Lock);
    value("LockManager",LockManager);
    expose(C.navigator,"locks",{__proto__:null,get:()=>locks,configurable:true});
})
