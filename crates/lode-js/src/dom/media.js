// Trusted bootstrap, sharing the normal event target, listener and dispatch machinery.
(function (init, matches, changes, size) {
    "use strict";
    const key = {}, lists = new WeakMap(), events = new WeakMap();
    const bind = fn => Function.call.bind(fn);
    const get = bind(WeakMap.prototype.get), set = bind(WeakMap.prototype.set);
    const call = bind(Function.prototype.call);
    const listen = bind(EventTarget.prototype.addEventListener);
    const remove = bind(EventTarget.prototype.removeEventListener);
    const dispatch = bind(EventTarget.prototype.dispatchEvent);
    const setPrototype = Object.setPrototypeOf, define = Object.defineProperty;
    const stringify = String, ErrorCtor = TypeError;
    function state(map, obj) {
        const s = get(map, obj);
        if (!s) throw new ErrorCtor("Illegal invocation");
        return s;
    }

    class MediaQueryList extends EventTarget {
        constructor(token, value) {
            if (token !== key) throw new ErrorCtor("Illegal constructor");
            super();
            set(lists, this, {media: init(this, value), handler: null, wrapper: null});
        }
        get media() { return state(lists, this).media; }
        get matches() { return matches(this); }
        addListener(callback) { state(lists, this); listen(this, "change", callback); }
        removeListener(callback) { state(lists, this); remove(this, "change", callback); }
        get onchange() { return state(lists, this).handler; }
        set onchange(value) {
            const s = state(lists, this);
            if (typeof value !== "function") {
                if (s.wrapper) remove(this, "change", s.wrapper);
                s.wrapper = s.handler = null;
                return;
            }
            if (!s.wrapper) {
                const f = e => call(s.handler, this, e);
                listen(this, "change", f);
                s.wrapper = f;
            }
            s.handler = value;
        }
    }
    class MediaQueryListEvent extends Event {
        constructor(type, options = {}) {
            super(type, options);
            const media = options?.media;
            set(events, this, {media: media === undefined ? "" : stringify(media), matches: !!options?.matches});
        }
        get media() { return state(events, this).media; }
        get matches() { return state(events, this).matches; }
    }
    function matchMedia(query) {
        if (!arguments.length) throw new ErrorCtor("Expected a media query");
        return new MediaQueryList(key, query);
    }
    for (const [name, value] of [["matchMedia", matchMedia], ["MediaQueryList", MediaQueryList],
        ["MediaQueryListEvent", MediaQueryListEvent]]) {
        define(globalThis, name, {__proto__:null,value, writable:true, configurable:true});
    }
    for (const [name, index] of [["innerWidth", 0], ["innerHeight", 1], ["devicePixelRatio", 2]]) {
        define(globalThis, name, {__proto__:null,get: () => size(index), enumerable:true, configurable:true});
    }

    // Only the host can supply a batch. Calling the driver from script is a no-op.
    return function () {
        const batch = changes();
        if (!batch) return;
        for (let i = 0; i < batch.length; i += 3) {
            const list = batch[i], event = batch[i+2];
            setPrototype(event, MediaQueryListEvent.prototype);
            set(events, event, {media: state(lists, list).media, matches: batch[i+1]});
            dispatch(list, event);
        }
    };
})
