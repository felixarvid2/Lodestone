// Runs in a fresh realm before the untrusted source. Only owned clone
// graphs can be consumed, once, at the beginning of a host turn.
(function(g, send, close, take) {
    "use strict";
    const create = Object.create, define = Object.defineProperty, apply = Reflect.apply, Exception = DOMException,
        isArray = Array.isArray;
    const entries = new Map(), get = Function.call.bind(Map.prototype.get);
    const set = Function.call.bind(Map.prototype.set), remove = Function.call.bind(Map.prototype.delete);
    const each = Function.call.bind(Map.prototype.forEach);
    let count = 0;
    for (const k of ["SharedArrayBuffer","Atomics","__post","__take","__close","setTimeout","clearTimeout","setInterval",
                    "clearInterval","requestAnimationFrame","cancelAnimationFrame"]) delete g[k];
    define(g,"self",{value:g, enumerable:true});
    g.onmessage = null;
    g.close = close;
    g.postMessage = function(value, transfer) {
        if (!arguments.length) throw new TypeError("Expected data");
        const list = typeof transfer === "object" && transfer !== null && !isArray(transfer)
            ? transfer.transfer : transfer;
        if (list != null && !(isArray(list) && list.length === 0))
            throw new Exception("No transfers","DataCloneError");
        send(value);
    };
    g.addEventListener = function(type, fn, options) {
        if (type !== "message" || typeof fn !== "function" || get(entries,fn)) return;
        const once = !!options?.once;
        if (get(entries,fn)) return;
        if (count >= 1024) throw new Exception("Too many listeners","QuotaExceededError");
        set(entries,fn,{once});
        count++;
    };
    g.removeEventListener = function(type, fn) {
        if (type === "message" && remove(entries,fn)) count--;
    };
    class MessageEvent {
        constructor(type, init) {
            this.type=type;
            this.data=init?.data;
            this.target=this.currentTarget=g;
            this.origin="";
            this.source=null;
            this.ports=[];
        }
    }
    g.MessageEvent=MessageEvent;
    define(g,"__lodeWorkerTurn",{value:function() {
        const task=take();
        if (!task) return;
        const event=new MessageEvent("message",{data:task[0]});
        const list=create(null);
        let n=0;
        each(entries,(record,fn)=>{list[n++]={record,fn}});
        const listener=g.onmessage;
        if (typeof listener === "function") apply(listener,g,[event]);
        for(let i=0;i<n;i++) {
            const {record,fn}=list[i];
            if (get(entries,fn)!==record) continue;
            if (record.once && remove(entries,fn)) count--;
            apply(fn,g,[event]);
        }
    }});
})(globalThis,__post,__close,__take)
