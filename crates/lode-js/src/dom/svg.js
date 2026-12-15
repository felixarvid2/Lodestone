(function(bounds){
    "use strict";
    // Private collections are used only through methods taken before any page script.
    const weakGet=Function.call.bind(WeakMap.prototype.get),weakSet=Function.call.bind(WeakMap.prototype.set),weakHas=Function.call.bind(WeakMap.prototype.has);
    const p=SVGElement.prototype, names=new WeakMap(), owner=new WeakMap();
    class SVGAnimatedString {
        get baseVal(){return weakGet(owner,this).getAttribute("class")||""}
        set baseVal(v){weakGet(owner,this).setAttribute("class",String(v))}
        get animVal(){return this.baseVal}
    }
    Object.defineProperty(globalThis,"SVGAnimatedString",{__proto__:null,value:SVGAnimatedString,configurable:true,writable:true});
    Object.defineProperties(p,{
        dataset:Object.getOwnPropertyDescriptor(HTMLElement.prototype,"dataset"),
        className:{__proto__:null,configurable:true,enumerable:true,get(){
            if(!weakHas(names,this)){
                const value=new SVGAnimatedString();
                weakSet(names,this,value);weakSet(owner,value,this);
            }
            return weakGet(names,this);
        }},
        getBBox:{__proto__:null,configurable:true,writable:true,value:function getBBox(){
            const b=bounds(this);
            return new DOMRect(b[0],b[1],b[2],b[3]);
        }}
    });
})
