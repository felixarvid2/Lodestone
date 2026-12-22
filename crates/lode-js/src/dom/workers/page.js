(function(P, expose, extra, start, post, stop, take, uncaught, handler) {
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
            const {type, credentials, name} = options ?? {__proto__: null};
            if (type !== undefined && type !== "classic") {
                if (type !== "module") throw new P.TypeError("Invalid worker type");
                throw new P.DOMException("Module workers are not supported", "NotSupportedError");
            }
            // Only modules use the credentials mode.
            if (credentials !== undefined && credentials !== "same-origin" && credentials !== "omit" &&
                credentials !== "include") throw new P.TypeError("Invalid credentials mode");
            const key = start(url, name === undefined ? "" : P.String(name));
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
            const list = typeof transfer === "object" && transfer !== null && !isArray(transfer)
                ? transfer.transfer : transfer;
            post(id(this), value, list);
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
        const kind = task[1];
        if (kind === 0) {
            P.dispatchEvent(target, messages()(task[2], "", P.freeze(task[3])));
        } else if (kind === 1) {
            const event = new ErrorEvent("error",
                {__proto__:null, message:task[2], filename:task[3], cancelable:true});
            if (P.dispatchEvent(target, event)) uncaught(task[4]);
        } else {
            P.mapDelete(active, task[0]);
            if (task[2]) P.dispatchEvent(target, new ErrorEvent("error",
                {__proto__:null, message:"Script error.", cancelable:true}));
        }
    };
})
