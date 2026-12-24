(function(){
    const bind = fn => Function.call.bind(fn);
    const getter = (p,k) => bind(Object.getOwnPropertyDescriptor(p,k).get);
    return Object.freeze({__proto__:null, navigator, Promise, Set,
        timed:typeof setTimeout==="function", construct:Reflect.construct,
        Controller:AbortController, Signal:AbortSignal,
        reason:getter(AbortSignal.prototype,"reason"), signal:getter(AbortController.prototype,"signal"),
        add:bind(Set.prototype.add), del:bind(Set.prototype.delete), each:bind(Set.prototype.forEach),
        size:getter(Set.prototype,"size")
    });
})()
