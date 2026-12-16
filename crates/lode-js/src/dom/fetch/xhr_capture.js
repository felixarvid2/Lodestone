// Captured at network attachment before the first script. The shared body
// reader and the original request/response operations stay private to this realm.
const bind = fn => Function.call.bind(fn);
const field = (C, k) => bind(Object.getOwnPropertyDescriptor(C.prototype,k).get);
return Object.freeze({__proto__:null,
    readXHR,Request,Controller:AbortController,progress:globalThis.__lodeProgressEvent,
    timer:setTimeout,clear:clearTimeout,now:performance.now,min:Math.min,
    append:bind(Headers.prototype.append),header:bind(Headers.prototype.get),
    each:bind(Headers.prototype.forEach),cancel:bind(AbortController.prototype.abort),
    signal:field(AbortController,"signal"),
    requestHeaders:field(Request,"headers"),requestMethod:field(Request,"method"),
    responseHeaders:field(Response,"headers"),responseStatus:field(Response,"status"),
    responseStatusText:field(Response,"statusText"),responseUrl:field(Response,"url")
});
