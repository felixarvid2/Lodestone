// A stream stays rooted until close() or a terminal error. Neither a forged
// receiver nor a stale task can close another source or restart a closed one.
(function (P, expose, open, close, take, handler, port, restart) {
    "use strict";
    const active = new P.Map(), sources = new P.WeakMap(), messages = new P.WeakMap();
    const define = P.defineProperty, str = P.String, set = P.weakMapSet;
    const dispatch = P.dispatchEvent;
    function slot(map, receiver) {
        const value = P.weakMapGet(map, receiver);
        if (!value) throw new P.TypeError("Illegal invocation");
        return value;
    }
    function state(source) { return slot(sources, source) }

    function eventString(value) {
        if (value === undefined) return "";
        if (typeof value === "symbol") throw new P.TypeError("Expected string");
        return str(value);
    }
    class MessageEvent extends P.Event {
        constructor(type, init = null) {
            if (!arguments.length) throw new P.TypeError("Expected event type");
            super(type, init);
            const data = init?.data, lastEventId = eventString(init?.lastEventId);
            const origin = P.wellFormed(eventString(init?.origin));
            set(messages, this, {__proto__:null, data: data === undefined ? null : data,
                origin, lastEventId,
                source: init?.source ?? null, ports: P.freeze([])});
        }
        get data() { return slot(messages, this).data }
        get origin() { return slot(messages, this).origin }
        get lastEventId() { return slot(messages, this).lastEventId }
        get source() { return slot(messages, this).source }
        get ports() { return slot(messages, this).ports }
        initMessageEvent() {
            if (P.weakMapGet(messages, this) === undefined) throw new P.TypeError("Illegal invocation");
            if (!arguments.length) throw new P.TypeError("Failed to execute 'initMessageEvent' on 'MessageEvent': 1 argument required, but only 0 present.");
            const type = arguments[0], bubbles = arguments[1], cancelable = arguments[2];
            const data = arguments[3], origin = arguments[4], lastEventId = arguments[5];
            const source = arguments[6], ports = arguments[7];
            const d = data === undefined ? null : data;
            const o = origin === undefined ? "" : P.wellFormed(eventString(origin));
            const l = lastEventId === undefined ? "" : eventString(lastEventId);
            const src = source === undefined ? null : source;
            let ps = P.freeze([]);
            if (ports !== undefined) {
                if (ports === null || (typeof ports !== "object" && typeof ports !== "function"))
                    throw new P.TypeError("MessageEvent ports is not a sequence");
                const list = [];
                for (const p of ports) {
                    if (list.length >= 65536) throw new P.TypeError("Too many message ports");
                    if (!port(p)) throw new P.TypeError("The provided value is not of type 'MessagePort'.");
                    P.arrayPush(list, p);
                }
                ps = P.freeze(list);
            }
            if (P.reflectApply(restart, this, [type, bubbles, cancelable]))
                P.weakMapSet(messages, this, {__proto__:null, data:d, origin:o, lastEventId:l, source:src, ports:ps});
        }
    }
    const messageProto = MessageEvent.prototype;
    class EventSource extends P.EventTarget {
        constructor(url, options = null) {
            super();
            if (!arguments.length) throw new P.TypeError("Expected EventSource URL");
            const raw = str(url), credentials = !!options?.withCredentials;
            const opened = open(raw, credentials);
            const s = {__proto__:null, id:opened[0], url:opened[1], credentials,
                ready:0, origin:""};
            set(sources, this, s);
            P.mapSet(active, s.id, this);
        }
        get url() { return state(this).url }
        get withCredentials() { return state(this).credentials }
        get readyState() { return state(this).ready }
        close() {
            const s = state(this);
            if (s.ready === 2) return;
            s.ready = 2;
            P.mapDelete(active, s.id);
            close(s.id);
        }
    }

    const names = ["CONNECTING", "OPEN", "CLOSED"];
    const types = ["open", "message", "error"];
    for (let i = 0; i < names.length; ++i) {
        const d = {__proto__:null, value:i, enumerable:true};
        define(EventSource, names[i], d);
        define(EventSource.prototype, names[i], d);
        const type = types[i];
        define(EventSource.prototype, "on" + type, {__proto__:null,
            enumerable:true, configurable:true,
            get() { state(this); return handler(this, type) },
            set(fn) { state(this); handler(this, type, fn) },
        });
    }

    // Shared privately with the worker binding. Use the same branded
    // MessageEvent even if a page replaces the public constructor.
    function deliver(data, origin = "", ports = P.freeze([])) {
        if (arguments.length) {
            const event = P.setPrototypeOf(new P.Event("message"), messageProto);
            set(messages, event, {__proto__:null, data, origin,
                lastEventId:"", source:null, ports});
            return event;
        }
        const task = take();
        if (!task) return;
        const source = P.mapGet(active, task[0]);
        if (!source) return;
        const s = state(source);
        if (task[1] === "open") {
            s.origin = task[2];
            s.ready = 1;
            dispatch(source, new P.Event("open"));
        } else if (task[1] === "message") {
            if (s.ready !== 1) return;
            // Do not call a page-replaced MessageEvent or a changed superclass.
            const event = P.setPrototypeOf(new P.Event(task[2]), messageProto);
            set(messages, event, {__proto__:null, data:task[3], origin:s.origin,
                lastEventId:task[4], source:null, ports:P.freeze([])});
            dispatch(source, event);
        } else {
            s.ready = task[1] === "retry" ? 0 : 2;
            if (s.ready === 2) P.mapDelete(active, s.id);
            dispatch(source, new P.Event("error"));
        }
    }
    expose(P.global, "EventSource", {__proto__:null, value:EventSource, configurable:true, writable:true});
    expose(P.global, "MessageEvent", {__proto__:null, value:MessageEvent, configurable:true, writable:true});
    return deliver;
})
