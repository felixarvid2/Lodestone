// Capture the original network and DOM operations when the host attaches.
// No public Fetch constructor or XHR is required to build this record.
(function(streams,controls){
    "use strict";
    const bind=fn=>Function.call.bind(fn);
    const field=(proto,key)=>bind(Object.getOwnPropertyDescriptor(proto,key).get);
    return Object.freeze({__proto__:null,
        streams,RawRequest:Request,start:fetch,Promise,navigator,
        iteratorPrototype:Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())),
        headerEntries:bind(Headers.prototype.entries),
        viewKind:field(Object.getPrototypeOf(Uint8Array.prototype),Symbol.toStringTag),
        ArrayBuffer,isView:ArrayBuffer.isView,
        encode:TextEncoder.prototype.encode.bind(new TextEncoder()),
        Decoder:TextDecoder,decode:bind(TextDecoder.prototype.decode),
        Params:URLSearchParams,params:bind(URLSearchParams.prototype.toString),
        fileName:field(File.prototype,"name"),blobSize:field(Blob.prototype,"size"),blobType:field(Blob.prototype,"type"),
        customEntries:controls.entries,
        WeakSet,activeForm:bind(WeakSet.prototype.has),beginForm:bind(WeakSet.prototype.add),endForm:bind(WeakSet.prototype.delete),
        checkAbort:bind(AbortSignal.prototype.throwIfAborted),
        Controller:AbortController,cancel:bind(AbortController.prototype.abort),signal:field(AbortController.prototype,"signal"),
        progress:globalThis.__lodeProgressEvent,timer:setTimeout,clear:clearTimeout,now:performance.now,min:Math.min
    });
})
