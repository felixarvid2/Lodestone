// Trusted realm bootstrap. Only genuine signals can reach the cancellation
// hook. A synthetic abort event never cancels a network request.
(function (cancel) {
    "use strict";
    const Target = EventTarget;
    const signals = new WeakMap();
    const controllers = new WeakMap();
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get);
    const set = bind(WeakMap.prototype.set);
    const dispatch = bind(EventTarget.prototype.dispatchEvent);
    const listen = bind(EventTarget.prototype.addEventListener);
    const remove = bind(EventTarget.prototype.removeEventListener);
    const Exception = DOMException, EventCtor = Event, timer = globalThis.setTimeout;
    const typeError = TypeError, rangeError = RangeError, finite = Number.isFinite;
    const bare = Object.setPrototypeOf;
    const push = bind(Array.prototype.push), pop = bind(Array.prototype.pop);
    function state(signal) {
        const s = get(signals, signal);
        if (!s) throw new typeError("Expected an AbortSignal");
        return s;
    }
    function abort(signal, reason) {
        const s = state(signal);
        if (s.reason !== undefined) return;
        s.reason = reason === undefined ? new Exception("Aborted", "AbortError") : reason;
        cancel(signal, s.reason);
        // A JS listener cannot interrupt propagation to requests. Set the
        // reasons before notifying the source's listeners, then dispatch in order.
        const dependents=s.dependents;
        s.dependents=null;
        if(dependents)for(let i=0;i<dependents.length;i++){
            const d=state(dependents[i]);d.reason=s.reason;d.source=null;
            cancel(dependents[i],s.reason);
        }
        // Pipe interruption is an internal abort step. Neither a synthetic
        // event nor a page listener can start or suppress it.
        const pipes=s.pipes;
        s.pipes=null;
        if(pipes)for(let i=0;i<pipes.length;i++)pipes[i](s.reason);
        dispatch(signal, new EventCtor("abort",{__proto__:null}));
        if(dependents)for(let i=0;i<dependents.length;i++)dispatch(dependents[i],new EventCtor("abort",{__proto__:null}));
    }
    // Allocate through the captured parent: a page can replace the class's [[Prototype]].
    function makeSignal() {
        const signal = bare(new Target(), AbortSignal.prototype);
        set(signals, signal, {__proto__: null, reason: undefined, handler: null});
        return signal;
    }
    class AbortSignal extends Target {
        constructor() { throw new typeError("Illegal constructor"); }
        get aborted() { return state(this).reason !== undefined; }
        get reason() { return state(this).reason; }
        throwIfAborted() {
            const reason = state(this).reason;
            if (reason !== undefined) throw reason;
        }
        get onabort() { return state(this).handler; }
        set onabort(value) {
            const s = state(this);
            if (s.handler) remove(this, "abort", s.handler);
            s.handler = typeof value === "function" ? value : null;
            if (s.handler) listen(this, "abort", s.handler);
        }
        static any(iterable) {
            // The sources are internal: prototype-less, so that no index setter sees them.
            const signal=makeSignal(), sources=bare([],null);
            for(const source of iterable){
                if(sources.length>=128)throw new Exception("Signal limit","QuotaExceededError");
                const reason=state(source).reason;
                if(reason!==undefined){abort(signal,reason);return signal}
                sources[sources.length]=source;
            }
            const relay=()=>{
                for(let i=0;i<sources.length;i++){
                    const reason=state(sources[i]).reason;
                    if(reason===undefined)continue;
                    for(let j=0;j<sources.length;j++)remove(sources[j],"abort",relay);
                    abort(signal,reason);
                    break;
                }
            };
            for(let i=0;i<sources.length;i++)listen(sources[i],"abort",relay);
            return signal;
        }
        static abort(reason) {
            const signal = makeSignal();
            abort(signal, reason);
            return signal;
        }
        static timeout(ms) {
            const delay = +ms;
            if (!finite(delay) || delay < 0 || delay > 2147483647) {
                throw new rangeError("Invalid signal timeout");
            }
            const signal = makeSignal();
            timer(() => abort(signal, new Exception("Timed out", "TimeoutError")), delay);
            return signal;
        }
    }
    function signalOf(controller) {
        const signal = get(controllers, controller);
        if (!signal) throw new typeError("Expected an AbortController");
        return signal;
    }
    class AbortController {
        constructor() { set(controllers, this, makeSignal()); }
        get signal() { return signalOf(this); }
        abort(reason) { abort(signalOf(this), reason); }
    }
    function follow(source){
        const target=makeSignal();
        if(source===undefined)return target;
        const from=state(source),root=from.source??source,r=state(root);
        if(r.reason!==undefined){abort(target,r.reason);return target}
        state(target).source=root;
        const dependents=r.dependents??=bare([],null);
        if(dependents.length>=256)throw new Exception("Dependent signal limit","QuotaExceededError");
        dependents[dependents.length]=target;
        return target;
    }
    // Followers are aborted by their root. Charge all of them to that same
    // list, and release a slot as soon as pipeTo settles without aborting.
    function watchPipe(signal,stop){
        const s=state(signal),root=s.source?state(s.source):s;
        if(root.reason!==undefined){stop(root.reason);return null}
        const pipes=root.pipes??=bare([],null);
        if(pipes.length>=256)throw new Exception("Signal pipe limit","QuotaExceededError");
        push(pipes,stop);
        return ()=>{
            if(root.pipes!==pipes)return;
            for(let i=0;i<pipes.length;i++)if(pipes[i]===stop){
                for(let j=i+1;j<pipes.length;j++)pipes[j-1]=pipes[j];
                pop(pipes);
                break;
            }
        };
    }
    return [AbortController, AbortSignal, signal => state(signal).reason, follow, watchPipe];
})
