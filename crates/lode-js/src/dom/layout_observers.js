// Trusted bootstrap. Only observing an element keeps its observer alive.
// The limits are shared across both APIs and count (observer,target) pairs.
// Installed lazily (lazy.rs): until the function returns, read built-ins only from `K`
// (captured by geometry.rs where this used to be installed, before any page script), define on
// shared objects only through `share`, use descriptors without prototype and index own elements
// instead of iterating. Returns the delivery function `__lodeLayoutObservers` calls.
(function (P, share, K, metrics, validate, gate, visible) {
    "use strict";
    const M = K.Map, active = new M(), observers = new K.WeakMap();
    const get = K.weakMapGet, set = K.weakMapSet;
    const each = K.mapForEach, put = K.mapSet;
    const remove = K.mapDelete, clear = K.mapClear;
    const has = K.mapHas, size = K.mapSize;
    const call = K.call, define = K.defineProperty;
    const rect = K.rect;
    const contains = K.contains;
    const Rect = K.DOMRectReadOnly, Exception = K.DOMException, Invalid = K.TypeError, Range = K.RangeError;
    const freeze = K.freeze, array = K.isArray, number = K.Number, finite = K.isFinite;
    const sort = K.sort, join = K.join;
    const min = K.min, max = K.max, round = K.round;
    const trim = K.trim, data = K.rectData;
    const list=()=>P.setPrototypeOf([],null), publish=a=>P.setPrototypeOf(a,P.arrayPrototype);
    const document=P.page;
    const match = P.regexpExec, stringify = K.String;
    const now = K.now;
    const ratio = K.ratio;
    let targets = 0;
    function state(observer,intersection) {
        const s = get(observers, observer);
        if (!s || (intersection!==undefined && s.intersection!==intersection)) throw new Invalid("Illegal invocation");
        return s;
    }
    function quota() { throw new Exception("Layout observer quota exceeded", "QuotaExceededError"); }
    function init(obj, callback, intersection) {
        if (typeof callback !== "function") throw new Invalid("Expected an observer callback");
        const s = {__proto__:null,callback, intersection, nodes: new M(), queue: list()};
        set(observers, obj, s);
        return s;
    }
    function observe(obj, node, box) {
        validate(node);
        const s = state(obj,box===undefined);
        if (has(s.nodes, node)) {
            if (!s.intersection) each(s.nodes, (record, key) => {
                if (key === node && record.box !== box) put(s.nodes, node, {__proto__:null,box, last: null});
            });
            return;
        }
        if (targets >= 4096 || (!size(s.nodes) && size(active) >= 1024)) quota();
        put(s.nodes, node, {__proto__:null,box, last: null});
        put(active, obj, s);
        ++targets;
        gate(true);
    }
    function unobserve(observer, node, intersection) {
        const s = state(observer, intersection);
        validate(node);
        if (remove(s.nodes, node)) --targets;
        if (!size(s.nodes)) remove(active, observer);
        gate(targets !== 0);
    }
    function disconnect(observer, intersection) {
        const s = state(observer, intersection);
        targets -= size(s.nodes);
        clear(s.nodes);
        remove(active, observer);
        gate(targets !== 0);
    }
    function take(s) {
        const queue = s.queue;
        s.queue = list();
        return publish(queue);
    }
    class ResizeObserver {
        constructor(callback) { init(this, callback, false); }
        unobserve(target) { unobserve(this, target, false); }
        disconnect() { disconnect(this, false); }
        observe(target, options = undefined) {
            state(this, false);
            const value = options?.box;
            if (typeof value === "symbol") throw new Invalid("Unknown resize box");
            const box = value === undefined ? "content-box" : stringify(value);
            if (box !== "content-box" && box !== "border-box" && box !== "device-pixel-content-box")
                throw new Invalid("Unknown resize box");
            observe(this, target, box);
        }
    }
    const pixels={__proto__:null,px:1,in:96,cm:96/2.54,mm:96/25.4,q:96/101.6,pt:96/72,pc:16,"%":1};
    function margins(value) {
        const text = trim(stringify(value));
        if (text.length > 256) throw new Exception("Invalid rootMargin", "SyntaxError");
        // A captured String.split would still invoke a replaced RegExp @@split.
        const parts = match(/^(\S+)(?:\s+(\S+))?(?:\s+(\S+))?(?:\s+(\S+))?$/, text);
        if (!parts) throw new Exception("Invalid rootMargin", "SyntaxError");
        const result = list();
        for (let i = 1; i < 5 && parts[i] !== undefined; ++i) {
            const m = match(/^([+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:e[+-]?\d+)?)(px|in|cm|mm|q|pt|pc|%)$/i, parts[i]);
            const n = m ? number(m[1])*pixels[P.lower(m[2])] : NaN;
            if (!finite(n)) throw new Exception("Invalid rootMargin", "SyntaxError");
            P.arrayPush(result,{__proto__:null,n,unit:m[2] === "%" ? "%" : "px"});
        }
        const t=result[0], r=result[1]??t, b=result[2]??t, l=result[3]??r;
        return P.setPrototypeOf([t,r,b,l],null);
    }
    function thresholds(value) {
        const result = list();
        function add(v) {
            if(result.length>=256)quota();
            const x = +v;
            if (!finite(x)) throw new Invalid("Threshold must be finite");
            if (x < 0 || x > 1) throw new Range("Threshold must be between zero and one");
            P.arrayPush(result,x);
        }
        if(array(value)){
            // Keep the protected indexed path for arrays. In particular,
            // never invoke a page replacement of Array.prototype[Symbol.iterator].
            const count=value.length;
            if(!P.isInteger(count)||count<0||count>256)quota();
            for(let i=0;i<count;i++)add(value[i]);
        }else{
            const object=value!==null&&(typeof value==="object"||typeof value==="function");
            const iterator=object?value[P.iterator]:undefined;
            if(iterator==null)add(value);
            else{
                // Read the method once and close on conversion or quota errors.
                const iterable={__proto__:null,[P.iterator](){return P.reflectApply(iterator,value,[])}};
                for(const v of iterable)add(v);
            }
        }
        if(!result.length)P.arrayPush(result,0);
        return freeze(publish(sort(result, (a,b) => a-b)));
    }
    class IntersectionObserver {
        unobserve(target) { unobserve(this, target, true); }
        disconnect() { disconnect(this, true); }
        constructor(callback, options = undefined) {
            const s = init(this, callback, true);
            s.root = options?.root ?? null;
            if (s.root !== null && s.root !== document) validate(s.root);
            const margin=options?.rootMargin;
            s.margin = margins(margin===undefined?"0px":margin);
            const strings = list();
            for (let i = 0; i < 4; ++i) strings[i] = s.margin[i].n + s.margin[i].unit;
            s.rootMargin = join(strings, " ");
            s.thresholds = thresholds(options?.threshold ?? 0);
        }
        get root() { return state(this,true).root; }
        get rootMargin() { return state(this,true).rootMargin; }
        get thresholds() { return state(this,true).thresholds; }
        observe(target) { observe(this, target); }
        takeRecords() { return take(state(this,true)); }
    }
    // The entries' data is private: a page can only make an IntersectionObserverEntry.
    const token = {__proto__:null};
    class IntersectionObserverEntry {
        #d;
        constructor(init, key = undefined) {
            if (key === token) { this.#d = init; return; }
            if (init === null || typeof init !== "object") throw new Invalid("Expected IntersectionObserverEntryInit");
            const root = init.rootBounds;
            this.#d = {__proto__:null, target: init.target, time: +init.time,
                rootBounds: root == null ? null : box(root), boundingClientRect: box(init.boundingClientRect),
                intersectionRect: box(init.intersectionRect), isIntersecting: !!init.isIntersecting,
                intersectionRatio: +init.intersectionRatio};
            validate(this.#d.target);
        }
        get boundingClientRect() { return this.#d.boundingClientRect; }
        get intersectionRatio() { return this.#d.intersectionRatio; }
        get intersectionRect() { return this.#d.intersectionRect; }
        get isIntersecting() { return this.#d.isIntersecting; }
        get rootBounds() { return this.#d.rootBounds; }
        get target() { return this.#d.target; }
        get time() { return this.#d.time; }
    }
    function box(v) {
        if (v === null || typeof v !== "object") throw new Invalid("Expected DOMRectInit");
        return new Rect(v.x ?? 0, v.y ?? 0, v.width ?? 0, v.height ?? 0);
    }
    class ResizeObserverEntry {
        #d;
        constructor(key, d) {
            if (key !== token) throw new Invalid("Illegal constructor");
            this.#d = d;
        }
        get borderBoxSize() { return this.#d.borderBoxSize; }
        get contentBoxSize() { return this.#d.contentBoxSize; }
        get contentRect() { return this.#d.contentRect; }
        get devicePixelContentBoxSize() { return this.#d.devicePixelContentBoxSize; }
        get target() { return this.#d.target; }
    }
    class ResizeObserverSize {
        #i; #b;
        constructor(key, i, b) {
            if (key !== token) throw new Invalid("Illegal constructor");
            this.#i = i; this.#b = b;
        }
        get blockSize() { return this.#b; }
        get inlineSize() { return this.#i; }
    }
    // They take one argument at most by the standard; `length` is what a page can see.
    const zero = {__proto__:null,value:0,configurable:true};
    define(ResizeObserverEntry, "length", zero);
    define(ResizeObserverSize, "length", zero);
    const classes = [ResizeObserver, IntersectionObserver, IntersectionObserverEntry, ResizeObserverEntry, ResizeObserverSize],
        names = ["ResizeObserver", "IntersectionObserver", "IntersectionObserverEntry", "ResizeObserverEntry", "ResizeObserverSize"];
    for (let i = 0; i < classes.length; i++) {
        const C = classes[i];
        define(C.prototype, P.toStringTag, {__proto__:null,value: names[i], configurable: true});
        share(K.global, names[i], {__proto__:null,value: C, configurable: true, writable: true});
    }
    const boxSize = (inlineSize, blockSize) => freeze([new ResizeObserverSize(token, inlineSize, blockSize)]);
    function resize(target, record) {
        const g = metrics(target), w = g[14], h = g[15];
        const pw = round(w * ratio()), ph = round(h * ratio());
        const key = record.box === "border-box" ? g[10]+","+g[11] :
            record.box === "content-box" ? w+","+h : pw+","+ph;
        if (key === record.last) return;
        record.last = key;
        return new ResizeObserverEntry(token, {__proto__:null,target, contentRect: new Rect(g[12],g[13],w,h),
            contentBoxSize: boxSize(w,h), borderBoxSize: boxSize(g[10],g[11]),
            devicePixelContentBoxSize: boxSize(pw,ph)});
    }
    function port(node, g) {
        if (node == null || node === document) return data(new Rect(0,0,g[2],g[3]));
        const r = data(rect(node));
        if (!g[17] && !g[18]) return r;
        const z = g[20];
        return data(new Rect(r.x+g[0]*z,r.y+g[1]*z,g[2]*z,g[3]*z));
    }
    function bounds(s) {
        const p = port(s.root, metrics(s.root === document ? null : s.root));
        const margin = i => s.margin[i].n * (s.margin[i].unit === "%" ? p.width/100 : 1);
        return new Rect(p.x-margin(3),p.y-margin(0),max(0,p.width+margin(1)+margin(3)),
                        max(0,p.height+margin(0)+margin(2)));
    }
    function intersect(s, target, record, rootBounds, b, time) {
        // Left, top, width and height of the target, the edges its scrolling and clipping
        // ancestors below the root leave, and whether it has a box.
        const r = visible(target, s.root === document ? null : s.root ?? null);
        const x = max(b.left,r[0],r[4]), y = max(b.top,r[1],r[5]);
        const right = min(b.right,r[0]+r[2],r[6]), bottom = min(b.bottom,r[1]+r[3],r[7]);
        const hit = r[8] && right >= x && bottom >= y && contains(document,target) &&
            s.root !== target && (!s.root || contains(s.root,target));
        const area = r[2]*r[3];
        const fraction = area ? (hit?(right-x)*(bottom-y)/area:0) : hit ? 1 : 0;
        let index = 0;
        while (index < s.thresholds.length && fraction >= s.thresholds[index]) ++index;
        const key = hit ? index : -1;
        if (key === record.last) return;
        record.last = key;
        const boundingClientRect = new Rect(r[0],r[1],r[2],r[3]);
        const intersectionRect = hit ? new Rect(x,y,right-x,bottom-y) : new Rect();
        return new IntersectionObserverEntry({__proto__:null,target, time, rootBounds, boundingClientRect, intersectionRect,
                isIntersecting: !!hit, intersectionRatio: fraction}, token);
    }
    // Snapshot every target before the first callback. Callback-triggered
    // relayouts are sampled on a later pump, without recursive delivery.
    return function () {
        if (!gate()) return false;
        const time = now(), pending = new M();
        each(active, (s,obj) => {
            const rootBounds = s.intersection ? bounds(s) : null;
            const b = rootBounds ? data(rootBounds) : null;
            each(s.nodes, (record,target) => {
                const entry = b ? intersect(s,target,record,rootBounds,b,time) : resize(target,record);
                if (entry) P.arrayPush(s.queue,entry);
            });
            if (s.queue.length) put(pending,obj,s);
        });
        let error, failed = false;
        each(pending, (s,obj) => {
            const entries = take(s);
            if (!entries.length) return;
            try { call(s.callback, obj, entries, obj); }
            catch (e) { failed = true; error = e; }
        });
        if (failed) throw error;
        return !!size(pending);
    };
})
