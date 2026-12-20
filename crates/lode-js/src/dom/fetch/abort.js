// Trusted realm bootstrap. Only genuine signals can reach the cancellation
// hook. A synthetic abort event never cancels a network request.
(function (cancel, handler, removeListeners) {
    "use strict";
    const Target = EventTarget;
    const signals = new WeakMap();
    const controllers = new WeakMap();
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get);
    const set = bind(WeakMap.prototype.set);
    const dispatch = bind(EventTarget.prototype.dispatchEvent);
    const Exception = DOMException, EventCtor = Event, timer = globalThis.setTimeout;
    const typeError = TypeError, rangeError = RangeError, finite = Number.isFinite;
    const trunc = Math.trunc;
    const bare = Object.setPrototypeOf;
    const Group = Set, add = bind(Set.prototype.add), del = bind(Set.prototype.delete);
    const each = bind(Set.prototype.forEach);
    const size = bind(Object.getOwnPropertyDescriptor(Set.prototype,"size").get);
    function state(signal) {
        const s = get(signals, signal);
        if (!s) throw new typeError("Expected an AbortSignal");
        return s;
    }
    function abort(signal, reason) {
        const s = state(signal);
        if (s.reason !== undefined) return;
        s.reason = reason === undefined ? new Exception("Aborted", "AbortError") : reason;
        // Every follower is registered directly on each unique root. Mark
        // all of them before calling any abort steps or page listeners.
        const dependents = s.dependents;
        s.dependents = null;
        if (dependents) each(dependents, follower => {
            const d = state(follower);
            d.reason = s.reason;
            each(d.roots, root => {
                if (root !== s) del(root.dependents, follower);
            });
            d.roots = null;
        });
        removeListeners(signal);
        cancel(signal, s.reason);
        if (dependents) each(dependents, follower => cancel(follower, s.reason));
        const subscriptions = s.subscriptions;
        if (subscriptions) each(subscriptions, run => run(s.reason));
        dispatch(signal, new EventCtor("abort", {__proto__:null}));
        if (dependents) each(dependents, follower => {
            // Each dependent runs its own abort steps after the source event.
            removeListeners(follower);
            dispatch(follower, new EventCtor("abort", {__proto__:null}));
        });
    }
    // Allocate through the captured parent: a page can replace the class's [[Prototype]].
    function makeSignal() {
        const signal = bare(new Target(), AbortSignal.prototype);
        set(signals, signal, {__proto__: null, reason: undefined});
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
        get onabort() { state(this); return handler(this, "abort"); }
        set onabort(value) { state(this); handler(this, "abort", value); }
        static any(iterable) {
            // The iterator can run script, including aborting a source
            // already yielded. Complete conversion before checking reasons.
            const inputs = bare([], null);
            for (const signal of iterable) {
                if (inputs.length >= 128) throw new Exception("Signal limit","QuotaExceededError");
                inputs[inputs.length] = state(signal);
            }
            return combine(inputs);
        }
        static abort(reason) {
            const signal = makeSignal();
            abort(signal, reason);
            return signal;
        }
        static timeout(ms) {
            const delay = trunc(+ms);
            if (!finite(delay) || delay < 0 || delay > 9007199254740991)
                throw new typeError("Expected unsigned milliseconds");
            if (delay > 2147483647) {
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
    function combine(inputs) {
        const target = makeSignal(), roots = new Group();
        for (let i=0; i<inputs.length; i++) {
            const s = inputs[i];
            if (s.reason !== undefined) {
                abort(target, s.reason);
                return target;
            }
            if (s.roots) each(s.roots, root => add(roots, root));
            else add(roots, s);
            if (size(roots) > 128) throw new Exception("Signal limit","QuotaExceededError");
        }
        // Check all capacities before linking any root.
        each(roots, root => {
            if (root.dependents && size(root.dependents) >= 256)
                throw new Exception("Dependent signal limit","QuotaExceededError");
        });
        state(target).roots = roots;
        each(roots, root => add(root.dependents ??= new Group(), target));
        return target;
    }
    function follow(source) {
        return source === undefined ? makeSignal() : combine([state(source)]);
    }
    // Pipes, uploads, scheduled tasks and pending locks use internal steps.
    // Charge a subscription to every root and release it from all of them
    // on completion or the first abort. A synthetic event cannot invoke it.
    function watch(signal, stop) {
        const s = state(signal);
        if (s.reason !== undefined) { stop(s.reason); return null }
        const roots = s.roots ?? new Group();
        if (!s.roots) add(roots, s);
        each(roots, root => {
            if (root.subscriptions && size(root.subscriptions) >= 256)
                throw new Exception("Signal subscription limit","QuotaExceededError");
        });
        function release() {
            each(roots, root => del(root.subscriptions, run));
        }
        function run(reason) {
            release();
            stop(reason);
        }
        each(roots, root => add(root.subscriptions ??= new Group(), run));
        return release;
    }
    return [AbortController, AbortSignal, signal => state(signal).reason, follow, watch];
})
