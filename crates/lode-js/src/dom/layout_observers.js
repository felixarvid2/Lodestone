// Trusted bootstrap. Only observing an element keeps its observer alive.
// The limits are shared across both APIs and count (observer,target) pairs.
(function (metrics, validate, gate) {
    "use strict";
    const bind = fn => Function.call.bind(fn);
    const M = Map, active = new M(), observers = new WeakMap();
    const get = bind(WeakMap.prototype.get), set = bind(WeakMap.prototype.set);
    const each = bind(M.prototype.forEach), put = bind(M.prototype.set);
    const remove = bind(M.prototype.delete), clear = bind(M.prototype.clear);
    const has = bind(M.prototype.has), size = bind(Object.getOwnPropertyDescriptor(M.prototype, "size").get);
    const call = bind(Function.prototype.call), define = Object.defineProperty;
    const rect = bind(Element.prototype.getBoundingClientRect);
    const parent = bind(Object.getOwnPropertyDescriptor(Node.prototype, "parentElement").get);
    const contains = bind(Node.prototype.contains);
    const Rect = DOMRectReadOnly, Exception = DOMException, Invalid = TypeError, Range = RangeError;
    const freeze = Object.freeze, array = Array.isArray, number = Number, finite = Number.isFinite;
    const sort = bind(Array.prototype.sort), join = bind(Array.prototype.join);
    const min = Math.min, max = Math.max, round = Math.round;
    const trim = bind(String.prototype.trim), split = bind(String.prototype.split);
    const match = bind(RegExp.prototype.exec), stringify = String;
    const now = globalThis.performance?.now?.bind(globalThis.performance) ?? (() => 0);
    const ratio = Object.getOwnPropertyDescriptor(globalThis, "devicePixelRatio").get;
    let targets = 0;
    function state(observer) {
        const s = get(observers, observer);
        if (!s) throw new Invalid("Illegal invocation");
        return s;
    }
    function quota() { throw new Exception("Layout observer quota exceeded", "QuotaExceededError"); }
    function init(obj, callback, intersection) {
        if (typeof callback !== "function") throw new Invalid("Expected an observer callback");
        const s = {callback, intersection, nodes: new M(), queue: []};
        set(observers, obj, s);
        return s;
    }
    function observe(obj, node, box) {
        validate(node);
        const s = state(obj);
        if (has(s.nodes, node)) {
            if (!s.intersection) each(s.nodes, (record, key) => {
                if (key === node && record.box !== box) put(s.nodes, node, {box, last: null});
            });
            return;
        }
        if (targets >= 256 || (!size(s.nodes) && size(active) >= 64)) quota();
        put(s.nodes, node, {box, last: null});
        put(active, obj, s);
        ++targets;
        gate(true);
    }
    function unobserve(node) {
        validate(node);
        const s = state(this);
        if (remove(s.nodes, node)) --targets;
        if (!size(s.nodes)) remove(active, this);
        gate(targets !== 0);
    }
    function disconnect() {
        const s = state(this);
        targets -= size(s.nodes);
        clear(s.nodes);
        remove(active, this);
        gate(targets !== 0);
    }
    function take(s) {
        const queue = s.queue;
        s.queue = [];
        return queue;
    }
    class ResizeObserver {
        constructor(callback) { init(this, callback, false); }
        observe(target, options) {
            const box = options?.box ?? "content-box";
            if (box !== "content-box" && box !== "border-box" && box !== "device-pixel-content-box")
                throw new Invalid("Unknown resize box");
            observe(this, target, box);
        }
    }
    function margins(value) {
        const text = trim(stringify(value));
        if (text.length > 256) throw new Exception("Invalid rootMargin", "SyntaxError");
        const parts = split(text, /\s+/), result = [];
        if (parts.length > 4) throw new Exception("Invalid rootMargin", "SyntaxError");
        for (let i = 0; i < parts.length; ++i) {
            const m = match(/^([+-]?(?:\d+(?:\.\d+)?|\.\d+))(px|%)$/i, parts[i]);
            if (!m || !finite(number(m[1]))) throw new Exception("Invalid rootMargin", "SyntaxError");
            result[i] = {n: number(m[1]), unit: m[2] === "%" ? "%" : "px"};
        }
        const [t, r=t, b=t, l=r] = result;
        return [t, r, b, l];
    }
    function thresholds(value) {
        const values = array(value) ? value : [value];
        const count = values.length, list = [];
        if (count > 256) quota();
        if (!count) list[0] = 0;
        for (let i = 0; i < count; ++i) {
            const x = number(values[i]);
            if (!finite(x)) throw new Invalid("Threshold must be finite");
            if (x < 0 || x > 1) throw new Range("Threshold must be between zero and one");
            list[i] = x;
        }
        return freeze(sort(list, (a,b) => a-b));
    }
    class IntersectionObserver {
        constructor(callback, options) {
            const s = init(this, callback, true);
            s.root = options?.root ?? null;
            if (s.root !== null && s.root !== document) validate(s.root);
            s.margin = margins(options?.rootMargin ?? "0px");
            const strings = [];
            for (let i = 0; i < 4; ++i) strings[i] = s.margin[i].n + s.margin[i].unit;
            s.rootMargin = join(strings, " ");
            s.thresholds = thresholds(options?.threshold ?? 0);
        }
        get root() { return state(this).root; }
        get rootMargin() { return state(this).rootMargin; }
        get thresholds() { return state(this).thresholds; }
        observe(target) { observe(this, target); }
        takeRecords() { return take(state(this)); }
    }
    for (const C of [ResizeObserver, IntersectionObserver]) {
        define(C.prototype, "unobserve", {__proto__:null,value: unobserve, configurable: true, writable: true});
        define(C.prototype, "disconnect", {__proto__:null,value: disconnect, configurable: true, writable: true});
        define(globalThis, C.name, {__proto__:null,value: C, configurable: true, writable: true});
    }
    const boxSize = (inlineSize, blockSize) => freeze([freeze({inlineSize, blockSize})]);
    function resize(target, record) {
        const g = metrics(target), w = g[14], h = g[15];
        const pw = round(w * ratio()), ph = round(h * ratio());
        const key = record.box === "border-box" ? g[10]+","+g[11] :
            record.box === "content-box" ? w+","+h : pw+","+ph;
        if (key === record.last) return;
        record.last = key;
        return {target, contentRect: new Rect(g[12],g[13],w,h),
            contentBoxSize: boxSize(w,h), borderBoxSize: boxSize(g[10],g[11]),
            devicePixelContentBoxSize: boxSize(pw,ph)};
    }
    function port(node, g) {
        if (node == null || node === document) return new Rect(0,0,g[2],g[3]);
        const r = rect(node);
        if (!g[17] && !g[18]) return r;
        return new Rect(r.x+g[0],r.y+g[1],g[2],g[3]);
    }
    function bounds(s) {
        const p = port(s.root, metrics(s.root === document ? null : s.root));
        const margin = i => s.margin[i].n * (s.margin[i].unit === "%" ? p.width/100 : 1);
        return new Rect(p.x-margin(3),p.y-margin(0),max(0,p.width+margin(1)+margin(3)),
                        max(0,p.height+margin(0)+margin(2)));
    }
    function intersect(s, target, record, rootBounds, time) {
        const r = rect(target), b = rootBounds;
        let x = max(b.left,r.left), y = max(b.top,r.top);
        let right = min(b.right,r.right), bottom = min(b.bottom,r.bottom);
        const inRoot = contains(document,target) && s.root !== target &&
            (!s.root || contains(s.root,target));
        if (inRoot) {
            for (let p = parent(target); p && p !== s.root; p = parent(p)) {
                const g = metrics(p);
                if (!g[17] && !g[18]) continue;
                const c = port(p,g);
                if (g[17]) { x = max(x,c.left); right = min(right,c.right); }
                if (g[18]) { y = max(y,c.top); bottom = min(bottom,c.bottom); }
            }
        }
        const hit = inRoot && right >= x && bottom >= y && (r.width || r.height || metrics(target)[16] !== null);
        const intersectionRect = hit ? new Rect(x,y,right-x,bottom-y) : new Rect();
        const area = r.width*r.height;
        const fraction = area ? intersectionRect.width*intersectionRect.height/area : hit ? 1 : 0;
        let index = 0;
        while (index < s.thresholds.length && fraction >= s.thresholds[index]) ++index;
        const key = hit ? index : -1;
        if (key === record.last) return;
        record.last = key;
        return {target, time, rootBounds, boundingClientRect: r, intersectionRect,
                isIntersecting: !!hit, intersectionRatio: fraction};
    }
    // Snapshot every target before the first callback. Callback-triggered
    // relayouts are sampled on a later pump, without recursive delivery.
    return function () {
        if (!gate()) return false;
        const time = now(), pending = new M();
        each(active, (s,obj) => {
            const b = s.intersection ? bounds(s) : null;
            each(s.nodes, (record,target) => {
                const entry = b ? intersect(s,target,record,b,time) : resize(target,record);
                if (entry) s.queue[s.queue.length] = entry;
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
