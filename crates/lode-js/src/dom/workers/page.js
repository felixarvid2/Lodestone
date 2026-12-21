(function(P, expose, extra, start, post, stop, take, handler) {
    "use strict";
    const messages = extra[0], ErrorEvent = extra[1];
    const active = new P.Map(), ids = new P.WeakMap(), isArray = Array.isArray;
    function id(target) {
        const key = P.weakMapGet(ids, target);
        if (!key) throw new P.TypeError("Illegal invocation");
        return key;
    }
    class Worker extends P.EventTarget {
        constructor(url, options = null) {
            super();
            if (!arguments.length) throw new P.TypeError("Expected a worker URL");
            if ((options?.type !== undefined && options.type !== "classic") ||
                (options?.credentials !== undefined && options.credentials !== "same-origin") ||
                (options?.name !== undefined && options.name !== "")) {
                throw new P.DOMException("Unsupported worker options", "NotSupportedError");
            }
            const key = start(url);
            P.weakMapSet(ids, this, key);
            P.mapSet(active, key, this);
        }
        terminate() {
            const key = id(this);
            P.mapDelete(active, key);
            stop(key);
        }
        postMessage(value, transfer) {
            if (!arguments.length) throw new P.TypeError("Expected data");
            // An empty transfer list (or options without one) is the same as none.
            const list = typeof transfer === "object" && transfer !== null && !isArray(transfer)
                ? transfer.transfer : transfer;
            if (list != null && !(isArray(list) && list.length === 0))
                throw new P.DOMException("No transfers", "DataCloneError");
            post(id(this), value);
        }
    }
    const names = ["message", "error", "messageerror"];
    for (let i=0; i<names.length; i++) {
        const name = names[i];
        P.defineProperty(Worker.prototype, "on"+name, {__proto__:null,
            enumerable:true, configurable:true,
            get() { id(this); return handler(this,name) },
            set(fn) { id(this); handler(this,name,fn) }
        });
    }
    expose(P.global, "Worker", {__proto__:null, value:Worker, configurable:true, writable:true});
    return function() {
        const task = take();
        if (!task) return;
        const target = P.mapGet(active, task[0]);
        if (!target) return;
        if (task[1]) {
            P.mapDelete(active, task[0]);
            if (task[2]) P.dispatchEvent(target, new ErrorEvent("error",
                {__proto__:null, message:"Script error.", cancelable:true}));
        } else {
            P.dispatchEvent(target, messages()(task[2]));
        }
    };
})
