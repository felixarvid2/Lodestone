(function(){
    const bind=f=>Function.call.bind(f);
    const S=Set.prototype;
    return Object.freeze({__proto__:null,Set,Promise,construct:Reflect.construct,max:Math.max,
        setHas:bind(S.has),setAdd:bind(S.add),setDelete:bind(S.delete),
        setSize:bind(Object.getOwnPropertyDescriptor(S,"size").get),
        setValues:bind(S.values),setEntries:bind(S.entries),
        setNext:bind(Object.getPrototypeOf(new Set().values()).next),
        isView:ArrayBuffer.isView,hex:bind(Number.prototype.toString),
        point:bind(String.prototype.codePointAt)
    });
})()
