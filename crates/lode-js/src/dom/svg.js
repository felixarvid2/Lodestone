(function(bounds){
    "use strict";
    const p=SVGElement.prototype, names=new WeakMap(), owner=new WeakMap();
    class SVGAnimatedString {
        get baseVal(){return owner.get(this).getAttribute("class")||""}
        set baseVal(v){owner.get(this).setAttribute("class",String(v))}
        get animVal(){return this.baseVal}
    }
    Object.defineProperty(globalThis,"SVGAnimatedString",{__proto__:null,value:SVGAnimatedString,configurable:true,writable:true});
    Object.defineProperties(p,{
        dataset:Object.getOwnPropertyDescriptor(HTMLElement.prototype,"dataset"),
        className:{__proto__:null,configurable:true,enumerable:true,get(){
            if(!names.has(this)){
                const value=new SVGAnimatedString();
                names.set(this,value);owner.set(value,this);
            }
            return names.get(this);
        }},
        getBBox:{__proto__:null,configurable:true,writable:true,value:function getBBox(){
            return new DOMRect(...bounds(this));
        }}
    });
})
