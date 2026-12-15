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

    const round=Math.round, max=Math.max, EventCtor=Event, Exception=DOMException;
    function coarse(i){return max(100,round(size(i)/100)*100)}
    function landscape(){return coarse(0)>coarse(1)}
    let changeHandler=null, last=null;
    class ScreenOrientation extends EventTarget{
        get angle(){return landscape()?90:0}
        get type(){return landscape()?"landscape-primary":"portrait-primary"}
        async lock(){throw new Exception("Unavailable","NotSupportedError")}
        unlock(){}
        get onchange(){return changeHandler}
        set onchange(v){
            if(changeHandler)remove(this,"change",changeHandler);
            changeHandler=typeof v==="function"?v:null;
            if(changeHandler)listen(this,"change",changeHandler);
        }
    }
    const orientation=new ScreenOrientation();
    class Screen{
        get width(){return coarse(0)}
        get height(){return coarse(1)}
        get availWidth(){return coarse(0)}
        get availHeight(){return coarse(1)}
        get colorDepth(){return 24}
        get pixelDepth(){return 24}
        get orientation(){if(last===null)last=landscape();return orientation}
    }
    const screen=new Screen();
    define(globalThis,"screen",{__proto__:null,get:()=>screen,configurable:true});
    define(globalThis,"Screen",{__proto__:null,value:Screen,configurable:true,writable:true});
    define(globalThis,"ScreenOrientation",{__proto__:null,value:ScreenOrientation,configurable:true,writable:true});
    // Only the host can supply a batch. Calling the driver from script is a no-op.
    return function () {
        const batch = changes();
        if (!batch) return;
        if(last!==null&&last!==landscape()){last=landscape();dispatch(orientation,new EventCtor('change'))}
        for (let i = 0; i < batch.length; i += 3) {
            const list = batch[i], event = batch[i+2];
            setPrototype(event, MediaQueryListEvent.prototype);
            set(events, event, {media: state(lists, list).media, matches: batch[i+1]});
            dispatch(list, event);
        }
    };
})
