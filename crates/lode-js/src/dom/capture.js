(function(P,expose,pointer){
    "use strict";
    const doc=P.page,proto=P.ElementPrototype,E=P.Event,Exception=P.DOMException;
    const dispatch=P.dispatchEvent;
    const method=(o,k,value)=>expose(o,k,{__proto__:null,value,configurable:true,writable:true});
    const signal=type=>dispatch(doc,new E(type,{__proto__:null,bubbles:true}));
    method(proto,"setPointerCapture",function(id){pointer(0,this,id|0)});
    method(proto,"releasePointerCapture",function(id){pointer(1,this,id|0)});
    method(proto,"hasPointerCapture",function(id){return pointer(2,this,id|0)});
    const mine=o=>{P.ownerDocument(o);return o===doc};
    expose(P.DocumentPrototype,"pointerLockElement",P.accessor("pointerLockElement",o=>mine(o)?pointer(3):null));
    method(P.DocumentPrototype,"exitPointerLock",function exitPointerLock(){if(mine(this)&&pointer(4))signal("pointerlockchange")});
    method(proto,"requestPointerLock",async function(){
        if(!pointer(5,this)){
            signal("pointerlockerror");throw new Exception("Pointer lock refused","NotAllowedError");
        }
        signal("pointerlockchange");
    });
})
