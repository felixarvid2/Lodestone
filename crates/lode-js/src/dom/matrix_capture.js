(function(){
    const typed=Object.getPrototypeOf(Uint8Array.prototype);
    const getter=k=>Function.call.bind(Object.getOwnPropertyDescriptor(typed,k).get);
    return Object.freeze({__proto__:null, F32:Float32Array,F64:Float64Array,Rect:DOMRect,
        create:Object.create,typedName:getter(Symbol.toStringTag),typedLength:getter("length"),
        sin:Math.sin,cos:Math.cos,tan:Math.tan,hypot:Math.hypot,atan2:Math.atan2,
        min:Math.min,max:Math.max});
})()
