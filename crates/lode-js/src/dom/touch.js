(function(){
    "use strict";
    const define=Object.defineProperty, freeze=Object.freeze, setProto=Object.setPrototypeOf;
    class Touch {
        constructor(o){
            if(!o || !o.target || o.identifier==null)throw new TypeError("Touch needs a target and identifier");
            this.target=o.target;
            this.identifier=o.identifier|0;
            for(const k of ["clientX","clientY","screenX","screenY","pageX","pageY","radiusX","radiusY","rotationAngle","force"])
                this[k]=Number(o[k]??0);
            freeze(this);
        }
    }
    class TouchList {
        constructor(items=[]){
            let i=0;
            for(const p of items){
                if(i===16)throw new DOMException("Touch limit","QuotaExceededError");
                if(!(p instanceof Touch))throw new TypeError("Touch expected");
                this[i++]=p;
            }
            this.length=i;freeze(this);
        }
        item(n){return this[n>>>0]??null}
        *[Symbol.iterator](){for(let i=0;i<this.length;i++)yield this[i]}
    }
    function lists(e,o){
        for(const k of ["touches","changedTouches","targetTouches"])
            define(e,k,{__proto__:null,value:new TouchList(o[k]),enumerable:true});
        for(const k of ["ctrlKey","shiftKey","altKey","metaKey"])
            define(e,k,{__proto__:null,value:!!o[k],enumerable:true});
    }
    class TouchEvent extends UIEvent{
        constructor(t,o={}){super(t,o);lists(this,o)}
    }
    for(const ctor of [Touch,TouchList,TouchEvent])
        define(globalThis,ctor.name,{__proto__:null,value:ctor,writable:true,configurable:true});
    return function(e,rows,delta){
        function point([identifier,target,x,y,scrollY,force]){
            return new Touch({__proto__:null,identifier,target,clientX:x,clientY:y,screenX:x,screenY:y,
                pageX:x,pageY:y+scrollY,radiusX:1,radiusY:1,force});
        }
        const change=point(delta), touches=[],targetTouches=[];
        for(const row of rows){
            const t=row[0]===change.identifier?change:point(row);
            touches.push(t);
            if(t.target===change.target)targetTouches.push(t);
        }
        setProto(e,TouchEvent.prototype);
        lists(e,{__proto__:null,touches,targetTouches,changedTouches:[change]});
    };
})
