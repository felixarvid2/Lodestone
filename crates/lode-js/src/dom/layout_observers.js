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
    const floor = P.floor, EPS = 1e-3;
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
    function margins(value, name) {
        const text = trim(stringify(value));
        if (text.length > 256) throw new Exception("Invalid " + name, "SyntaxError");
        let parts = null;
        if (text.length) {
            // A captured String.split would still invoke a replaced RegExp @@split.
            parts = match(/^(\S+)(?:\s+(\S+))?(?:\s+(\S+))?(?:\s+(\S+))?$/, text);
            if (!parts) throw new Exception("Invalid " + name, "SyntaxError");
        }
        const result = list();
        if (parts) for (let i = 1; i < 5 && parts[i] !== undefined; ++i) {
            const m = match(/^([+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:e[+-]?\d+)?)(px|in|cm|mm|q|pt|pc|%)$/i, parts[i]);
            if (!m) throw new Exception("Invalid " + name, "SyntaxError");
            const percent = m[2] === "%";
            const raw = number(m[1]) * pixels[P.lower(m[2])];
            if (!finite(raw)) throw new Exception("Invalid " + name, "SyntaxError");
            // Absolute lengths become floored CSS pixels (IntersectionObserver §2.2 parse a margin).
            const n = percent ? number(m[1]) : floor(raw);
            if (!finite(n)) throw new Exception("Invalid " + name, "SyntaxError");
            P.arrayPush(result,{__proto__:null,n:n === 0 ? 0 : n,unit:percent ? "%" : "px"});
        }
        if (!result.length) P.arrayPush(result,{__proto__:null,n:0,unit:"px"});
        const t=result[0], r=result[1]??t, b=result[2]??t, l=result[3]??r;
        return P.setPrototypeOf([t,r,b,l],null);
    }
    function serializeMargin(m) {
        const strings = list();
        for (let i = 0; i < 4; ++i) strings[i] = m[i].n + m[i].unit;
        return join(strings, " ");
    }
    function expand(rect, m, zoom) {
        const side = (i, len) => m[i].unit === "%" ? len * m[i].n / 100 : m[i].n * zoom;
        const l = side(3, rect.width), r = side(1, rect.width);
        const t = side(0, rect.height), b = side(2, rect.height);
        return {__proto__:null,x:rect.x - l,y:rect.y - t,
            width:max(0, rect.width + l + r),height:max(0, rect.height + t + b)};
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
            const margin = options?.rootMargin;
            s.margin = margins(margin===undefined?"0px":margin, "rootMargin");
            s.rootMargin = serializeMargin(s.margin);
            const scroll = options?.scrollMargin;
            s.scrollMarginParts = margins(scroll===undefined?"0px":scroll, "scrollMargin");
            s.scrollMargin = serializeMargin(s.scrollMarginParts);
            s.thresholds = thresholds(options?.threshold ?? 0);
            s.trackVisibility = !!options?.trackVisibility;
            let delay = number(options?.delay ?? 0) | 0;
            if (s.trackVisibility && delay < 100) delay = 100;
            s.delay = delay;
        }
        get root() { return state(this,true).root; }
        get rootMargin() { return state(this,true).rootMargin; }
        get scrollMargin() { return state(this,true).scrollMargin; }
        get thresholds() { return state(this,true).thresholds; }
        get delay() { return state(this,true).delay; }
        get trackVisibility() { return state(this,true).trackVisibility; }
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
                isVisible: !!init.isVisible, intersectionRatio: +init.intersectionRatio};
            validate(this.#d.target);
        }
        get boundingClientRect() { return this.#d.boundingClientRect; }
        get intersectionRatio() { return this.#d.intersectionRatio; }
        get intersectionRect() { return this.#d.intersectionRect; }
        get isIntersecting() { return this.#d.isIntersecting; }
        get isVisible() { return this.#d.isVisible; }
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
        if (node == null || node === document)
            return {__proto__:null,x:0,y:0,width:g[2],height:g[3]};
        const r = data(rect(node));
        // A table's overflow applies to its wrapper, so its grid box has no content clip.
        if (g[22] || (!g[17] && !g[18]))
            return {__proto__:null,x:r.x,y:r.y,width:r.width,height:r.height};
        const z = g[20];
        return {__proto__:null,x:r.x+g[0]*z,y:r.y+g[1]*z,width:g[2]*z,height:g[3]*z};
    }
    function bounds(s) {
        const implicit = s.root === null || s.root === document;
        let p, zoom = 1, scrolls = true;
        if (implicit) {
            const g = metrics(null);
            p = port(null, g);
        } else {
            const g = metrics(s.root);
            p = port(s.root, g);
            zoom = g[20];
            scrolls = !g[22] && g[23];
        }
        let out = expand(p, s.margin, zoom);
        // A scrollable root's clip rect takes the scroll margin as well (after the root margin).
        if (scrolls) out = expand(out, s.scrollMarginParts, zoom);
        return new Rect(out.x, out.y, out.width, out.height);
    }
    function intersect(s, target, record, rootBounds, b, time) {
        // Left, top, width and height of the target, the edges its scrolling and clipping
        // ancestors below the root leave, whether it has a box and whether it is in the root's
        // containing block chain.
        const rootNode = s.root === document ? null : s.root ?? null;
        const m = s.scrollMarginParts;
        const r = visible(target, rootNode,
            m[0].n, m[0].unit === "%", m[1].n, m[1].unit === "%",
            m[2].n, m[2].unit === "%", m[3].n, m[3].unit === "%");
        const tr = r[0]+r[2], tb = r[1]+r[3];
        const x = max(b.left,r[0],r[4]), y = max(b.top,r[1],r[5]);
        const right = min(b.right,tr,r[6]), bottom = min(b.bottom,tb,r[7]);
        const geometric = r[8] && r[9] && right >= x && bottom >= y &&
            contains(document,target) && s.root !== target;
        const area = r[2]*r[3];
        let fraction = 0, index = 0, left = x, top = y, width = 0, height = 0;
        if (geometric) {
            // A fully visible target has ratio exactly 1: its edges agree up to the layout
            // precision of the boxes, and the clipped width is not recomputed from them.
            if (x <= r[0]+EPS && y <= r[1]+EPS && right >= tr-EPS && bottom >= tb-EPS) {
                left = r[0]; top = r[1]; width = r[2]; height = r[3];
            } else {
                width = max(0,right-x); height = max(0,bottom-y);
            }
            fraction = area ? min(1, width*height/area) : 1;
            while (index < s.thresholds.length && fraction >= s.thresholds[index]) ++index;
        }
        if (index === record.last) return;
        record.last = index;
        const intersecting = geometric && index > 0;
        const boundingClientRect = new Rect(r[0],r[1],r[2],r[3]);
        const intersectionRect = geometric ? new Rect(left,top,width,height) : new Rect();
        return new IntersectionObserverEntry({__proto__:null,target, time, rootBounds, boundingClientRect, intersectionRect,
                isIntersecting: intersecting, isVisible: false, intersectionRatio: fraction}, token);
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
                let entry;
                if (b) {
                    if (s.delay > 0 && record.at !== undefined && time - record.at < s.delay) return;
                    record.at = time;
                    entry = intersect(s,target,record,rootBounds,b,time);
                } else entry = resize(target,record);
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
