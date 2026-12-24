Object.freeze({__proto__:null,
now:globalThis.performance?.now??(()=>0), log:globalThis.console?.error,
size:Function.call.bind(Object.getOwnPropertyDescriptor(Map.prototype,"size").get),
each:Function.call.bind(Map.prototype.forEach)})
