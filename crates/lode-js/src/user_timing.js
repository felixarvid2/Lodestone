// User Timing entries share the event loop's coarsened clock and never escape
// through the mutable backing array. Script may clear entries to free space.
(function (performance, phase) {
    "use strict";
    const now = performance.now, StringCtor = String, finite = Number.isFinite;
    const clone = structuredClone, freeze = Object.freeze, define = Object.defineProperties;
    const Exception = DOMException, Invalid = TypeError;
    const push = Function.call.bind(Array.prototype.push), defineOne = Object.defineProperty;
    const sort = Function.call.bind(Array.prototype.sort);
    const entries = Object.create(null);
    entries.length = 0;
    function string(value) {
        if (typeof value === "symbol") throw new Invalid("Cannot convert symbol to string");
        return StringCtor(value);
    }
    function required(value, count) {
        if (!count) throw new Invalid("Missing entry name or type");
        return string(value);
    }
    function store(name, entryType, startTime, duration, detail, record = true) {
        // Options getters may already have filled the final slot. Do not
        // clone arbitrary detail for an entry we cannot retain.
        if ((record && entries.length >= 4096) || name.length > 1024)
            throw new Exception("User Timing limit", "QuotaExceededError");
        const copy = detail === undefined ? null : clone(detail);
        const entry = freeze({ name, entryType, startTime, duration, detail: copy });
        if (record) push(entries, entry);
        return entry;
    }
    function time(value) {
        const n = +value;
        if (!finite(n) || n < 0) throw new Invalid("Invalid time");
        return n;
    }
    // The read-only attributes of PerformanceTiming (see `legacy` below).
    const names = freeze(["navigationStart", "unloadEventStart", "unloadEventEnd",
        "redirectStart", "redirectEnd", "fetchStart", "domainLookupStart", "domainLookupEnd",
        "connectStart", "connectEnd", "secureConnectionStart", "requestStart", "responseStart",
        "responseEnd", "domLoading", "domInteractive", "domContentLoadedEventStart",
        "domContentLoadedEventEnd", "domComplete", "loadEventStart", "loadEventEnd"]);
    const timing = new Set(names);
    const has = Function.call.bind(Set.prototype.has);
    const window = () => typeof document !== "undefined";
    // The members of `performance` are its interface's.
    const prototype = Object.getPrototypeOf(performance);
    const originOf = Object.getOwnPropertyDescriptor(prototype, "timeOrigin").get;
    const create = Object.create;
    const round = Math.round;
    // Navigation Timing Level 1 (`performance.timing`, `performance.navigation`), which sites
    // still read. `phase` gives the time of a phase on the page's clock, and nothing for one that
    // has not happened, whose attribute is 0.
    let legacyTiming, legacyNavigation;
    const starts = Object.create(null);
    // The time of the phase `name` since the epoch, in whole milliseconds.
    function at(name) {
        const since = phase(name);
        return since === undefined ? 0 : starts.value + round(since);
    }
    class PerformanceTiming {
        constructor() { throw new Invalid("Illegal constructor"); }
        toJSON() {
            if (this !== legacyTiming) throw new Invalid("Illegal invocation");
            const all = {};
            for (const name of names) all[name] = at(name);
            return all;
        }
    }
    // A class makes its methods not enumerable; an interface's are (Web IDL).
    defineOne(PerformanceTiming.prototype, "toJSON", { __proto__: null, enumerable: true });
    for (const name of names) defineOne(PerformanceTiming.prototype, name, {
        __proto__: null, configurable: true, enumerable: true,
        get() {
            if (this !== legacyTiming) throw new Invalid("Illegal invocation");
            return at(name);
        },
    });
    const navigation = freeze({ type: 0, redirectCount: 0 });
    class PerformanceNavigation {
        constructor() { throw new Invalid("Illegal constructor"); }
        toJSON() {
            if (this !== legacyNavigation) throw new Invalid("Illegal invocation");
            return { type: navigation.type, redirectCount: navigation.redirectCount };
        }
    }
    defineOne(PerformanceNavigation.prototype, "toJSON", { __proto__: null, enumerable: true });
    for (const name of ["type", "redirectCount"]) defineOne(PerformanceNavigation.prototype, name, {
        __proto__: null, configurable: true, enumerable: true,
        get() {
            if (this !== legacyNavigation) throw new Invalid("Illegal invocation");
            return navigation[name];
        },
    });
    const kinds = ["TYPE_NAVIGATE", 0, "TYPE_RELOAD", 1, "TYPE_BACK_FORWARD", 2, "TYPE_RESERVED", 255];
    for (let i = 0; i < kinds.length; i += 2) {
        const constant = { __proto__: null, value: kinds[i + 1], enumerable: true };
        defineOne(PerformanceNavigation, kinds[i], constant);
        defineOne(PerformanceNavigation.prototype, kinds[i], constant);
    }
    for (const made of [PerformanceTiming, PerformanceNavigation]) {
        defineOne(globalThis, made.name, { __proto__: null, value: made, writable: true,
            configurable: true });
    }
    function legacy() {
        if (!legacyTiming) {
            starts.value = round(originOf.call(performance));
            legacyTiming = freeze(create(PerformanceTiming.prototype));
            legacyNavigation = freeze(create(PerformanceNavigation.prototype));
        }
        return legacyTiming;
    }
    defineOne(prototype, "timing", { __proto__: null, configurable: true, enumerable: true,
        get() { return window() ? legacy() : undefined; } });
    defineOne(prototype, "navigation", { __proto__: null, configurable: true, enumerable: true,
        get() { return window() ? (legacy(), legacyNavigation) : undefined; } });
    defineOne(prototype, "toJSON", { __proto__: null, configurable: true, enumerable: true,
        writable: true, value: function toJSON() {
            const origin = originOf.call(performance);
            if (!window()) return { timeOrigin: origin };
            const all = {};
            for (const name of names) all[name] = (legacy(), at(name));
            return { timeOrigin: origin, timing: all,
                navigation: { type: navigation.type, redirectCount: navigation.redirectCount } };
        } });
    function resolve(value) {
        if (typeof value === "number") return time(value);
        const name = string(value);
        if (has(timing, name)) {
            if (!window()) throw new Invalid("Navigation timing names need a window");
            if (name === "navigationStart") return 0;
            legacy();
            const value = at(name);
            if (value === 0) throw new Exception(`${name} has no value`, "InvalidAccessError");
            return value - at("navigationStart");
        }
        for (let i = entries.length - 1; i >= 0; --i) {
            const e = entries[i];
            if (e.entryType === "mark" && e.name === name) return e.startTime;
        }
        throw new Exception("Unknown mark", "SyntaxError");
    }
    const object = v => v !== null && (typeof v === "object" || typeof v === "function");
    const endpoint = v => v === undefined || typeof v === "number" ? v : string(v);
    function buildMark(name, options, record) {
        if (options != null && !object(options)) throw new Invalid("Expected mark options");
        const detail = options?.detail, start = options?.startTime;
        return store(name, "mark", start === undefined ? now() : time(start), 0, detail, record);
    }
    function mark(name, options = undefined) {
        name = required(name, arguments.length);
        if (window() && has(timing, name))
            throw new Exception(`${name} is a navigation timing name`, "SyntaxError");
        return buildMark(name, options, true);
    }
    function measure(name, from = undefined, to = undefined) {
        name = required(name, arguments.length);
        let duration, detail;
        if (object(from)) {
            // Web IDL converts dictionary members once in lexical order.
            const opts = from;
            detail = opts.detail;
            duration = opts.duration;
            if (duration !== undefined) duration = time(duration);
            const end = endpoint(opts.end);
            from = endpoint(opts.start);
            if (from !== undefined || end !== undefined || duration !== undefined || detail !== undefined) {
                if (to !== undefined || (from === undefined && end === undefined) ||
                    (from !== undefined && end !== undefined && duration !== undefined))
                    throw new Invalid("Invalid measure options");
                to = end;
            } else if (to !== undefined) to = string(to);
        } else {
            // Positional arguments are mark names. Only dictionary endpoints
            // can supply a numeric timestamp directly.
            from = from == null ? undefined : string(from);
            if (to !== undefined) to = string(to);
        }
        let start = from === undefined ? 0 : resolve(from);
        let end = to === undefined ? now() : resolve(to);
        if (duration !== undefined) {
            if (from === undefined) start = end - duration;
            else end = start + duration;
        }
        return store(name, "measure", start, end - start, detail);
    }
    function select(type, name, clear) {
        if (type !== undefined) type = string(type);
        if (name !== undefined) name = string(name);
        const result = [];
        let keep = 0;
        for (let i = 0; i < entries.length; ++i) {
            const e = entries[i];
            if ((name === undefined || name === e.name) && (type === undefined || type === e.entryType)) {
                // Defined, not pushed, so that no index setter on Array.prototype sees the list.
                if (!clear) defineOne(result, result.length, {__proto__: null, value: e, writable: true,
                    enumerable: true, configurable: true});
            } else if (clear) entries[keep++] = e;
        }
        if (clear) {
            while (entries.length > keep) delete entries[--entries.length];
            return;
        }
        return sort(result, (a, b) => a.startTime - b.startTime);
    }
    const methods = {mark, measure,
        getEntries() { return select(); },
        getEntriesByName(name, type = undefined) { return select(type, required(name, arguments.length)); },
        getEntriesByType(type) { return select(required(type, arguments.length)); },
        clearMarks(name) { select("mark", name, true); },
        clearMeasures(name) { select("measure", name, true); }
    };
    for (const key of Object.keys(methods))
        define(prototype, { [key]: {__proto__: null, value: methods[key], configurable: true,
            writable: true, enumerable: true} });
    // The DOM constructor uses the same conversions, limits and clone
    // operation but never records the result in the User Timing buffer.
    return (name, options) => {
        name = string(name);
        if (window() && has(timing, name))
            throw new Exception(`${name} is a navigation timing name`, "SyntaxError");
        return buildMark(name, options, false);
    };
})
