(function(pointer){
    "use strict";
    const def=Object.defineProperty,doc=document,proto=Element.prototype,E=Event,Exception=DOMException;
    const dispatch=Function.call.bind(EventTarget.prototype.dispatchEvent);
    const method=(o,k,value)=>def(o,k,{__proto__:null,value,configurable:true,writable:true});
    const signal=type=>dispatch(doc,new E(type,{__proto__:null,bubbles:true}));
    method(proto,"setPointerCapture",function(id){pointer(0,this,id|0)});
    method(proto,"releasePointerCapture",function(id){pointer(1,this,id|0)});
    method(proto,"hasPointerCapture",function(id){return pointer(2,this,id|0)});
    def(doc,"pointerLockElement",{__proto__:null,configurable:true,get(){return pointer(3)}});
    method(doc,"exitPointerLock",function(){if(pointer(4))signal("pointerlockchange")});
    method(proto,"requestPointerLock",async function(){
        if(!pointer(5,this)){
            signal("pointerlockerror");throw new Exception("Pointer lock refused","NotAllowedError");
        }
        signal("pointerlockchange");
    });
})
