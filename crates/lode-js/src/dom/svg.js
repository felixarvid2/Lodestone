(function(bounds){
    "use strict";
    const p=SVGElement.prototype, names=new WeakMap(), owner=new WeakMap();
    class SVGAnimatedString {
        get baseVal(){return owner.get(this).getAttribute("class")||""}
        set baseVal(v){owner.get(this).setAttribute("class",String(v))}
        get animVal(){return this.baseVal}
    }
    Object.defineProperty(globalThis,"SVGAnimatedString",{value:SVGAnimatedString,configurable:true,writable:true});
    Object.defineProperties(p,{
        dataset:Object.getOwnPropertyDescriptor(HTMLElement.prototype,"dataset"),
        className:{configurable:true,enumerable:true,get(){
            if(!names.has(this)){
                const value=new SVGAnimatedString();
                names.set(this,value);owner.set(value,this);
            }
            return names.get(this);
        }},
        getBBox:{configurable:true,writable:true,value:function getBBox(){
            return new DOMRect(...bounds(this));
        }}
    });
})
