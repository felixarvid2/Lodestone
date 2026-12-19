// Installed on first use. Viewport dimensions keep their original getters
// in media.rs. A host frame calls the driver only after a list has a listener
// or the page has read the orientation.
(function (P, share, init, matches, changes, size, watch) {
    "use strict";
    const lists = new P.WeakMap(), events = new P.WeakMap();
    const get = P.weakMapGet, set = P.weakMapSet, apply = P.reflectApply;
    const listen = P.addEventListener, remove = P.removeEventListener;
    const dispatch = P.dispatchEvent, setPrototype = P.setPrototypeOf;
    const stringify = P.String, ErrorCtor = P.TypeError;
    const Target = P.EventTarget, EventCtor = P.Event;
    function publish(name,value){
        share(P.global,name,{__proto__:null,value,configurable:true,writable:true});
    }
    function state(map, obj) {
        const s = get(map, obj);
        if (!s) throw new ErrorCtor("Illegal invocation");
        return s;
    }

    class MediaQueryList extends Target {
        constructor() { throw new ErrorCtor("Illegal constructor"); }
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
                const f = e => apply(s.handler, this, [e]);
                listen(this, "change", f);
                s.wrapper = f;
            }
            s.handler = value;
        }
    }
    class MediaQueryListEvent extends EventCtor {
        constructor(type, options = {}) {
            super(type, options);
            const media = options?.media;
            set(events, this, {__proto__:null, media: media === undefined ? "" : stringify(media), matches: !!options?.matches});
        }
        get media() { return state(events, this).media; }
        get matches() { return state(events, this).matches; }
    }
    function matchMedia(query) {
        if (!arguments.length) throw new ErrorCtor("Expected a media query");
        const list=setPrototype(new Target(),MediaQueryList.prototype);
        set(lists,list,{__proto__:null,media:init(list,query),handler:null,wrapper:null});
        return list;
    }
    publish("matchMedia",matchMedia);
    publish("MediaQueryList",MediaQueryList);
    publish("MediaQueryListEvent",MediaQueryListEvent);

    const round=P.mathRound, Exception=P.DOMException;
    function coarse(i){const v=round(size(i)/100)*100;return v<100?100:v}
    function landscape(){return coarse(0)>coarse(1)}
    let last=null;
    const handlers=new P.WeakMap();
    function check(value,expected){
        if(value!==expected)throw new ErrorCtor("Illegal invocation");
    }
    class ScreenOrientation extends Target{
        constructor(){throw new ErrorCtor("Illegal constructor")}
        get angle(){check(this,orientation);return landscape()?90:0}
        get type(){check(this,orientation);return landscape()?"landscape-primary":"portrait-primary"}
        async lock(value){
            check(this,orientation);
            const mode=stringify(value);
            if(mode!=="any"&&mode!=="natural"&&mode!=="portrait"&&mode!=="landscape"&&
                mode!=="portrait-primary"&&mode!=="portrait-secondary"&&
                mode!=="landscape-primary"&&mode!=="landscape-secondary")
                throw new ErrorCtor("Invalid orientation");
            throw new Exception("Unavailable","NotSupportedError");
        }
        unlock(){check(this,orientation)}
        get onchange(){check(this,orientation);return get(handlers,this)??null}
        set onchange(v){
            check(this,orientation);
            const previous=get(handlers,this),next=typeof v==="function"?v:null;
            if(previous)remove(this,"change",previous);
            if(next)listen(this,"change",next);
            set(handlers,this,next);
        }
    }
    const orientation=setPrototype(new Target(),ScreenOrientation.prototype);
    class Screen{
        constructor(){throw new ErrorCtor("Illegal constructor")}
        get width(){check(this,screen);return coarse(0)}
        get height(){check(this,screen);return coarse(1)}
        get availWidth(){check(this,screen);return coarse(0)}
        get availHeight(){check(this,screen);return coarse(1)}
        get colorDepth(){check(this,screen);return 24}
        get pixelDepth(){check(this,screen);return 24}
        get orientation(){check(this,screen);if(last===null){last=landscape();watch()}return orientation}
    }
    const screen=P.create(Screen.prototype);
    share(P.global,"screen",{__proto__:null,get:()=>screen,configurable:true});
    publish("Screen",Screen);
    publish("ScreenOrientation",ScreenOrientation);
    // Only the host can supply a batch. Calling the driver from script is a no-op.
    return function () {
        const batch = changes();
        if (!batch) return;
        if(last!==null&&last!==landscape()){last=landscape();dispatch(orientation,new EventCtor("change",{__proto__:null}))}
        for (let i = 0; i < batch.length; i += 3) {
            const list = batch[i], event = batch[i+2];
            setPrototype(event, MediaQueryListEvent.prototype);
            set(events, event, {__proto__:null, media: state(lists, list).media, matches: batch[i+1]});
            dispatch(list, event);
        }
    };
})
