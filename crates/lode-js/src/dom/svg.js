(function(bounds,check,ownerSvg){
    "use strict";
    const bind=fn=>Function.call.bind(fn),get=bind(WeakMap.prototype.get),save=bind(WeakMap.prototype.set);
    const attr=bind(Element.prototype.getAttribute),put=bind(Element.prototype.setAttribute);
    const p=SVGElement.prototype,names=new WeakMap(),owners=new WeakMap();
    const Rect=DOMRect,Invalid=TypeError,key={__proto__:null};
    function owner(o){
        const el=get(owners,o);
        if(!el)throw new Invalid("Illegal invocation");
        return el;
    }
    class SVGAnimatedString {
        constructor(t,el){if(t!==key)throw new Invalid("Illegal constructor");save(owners,this,el)}
        get baseVal(){return attr(owner(this),"class")||""}
        set baseVal(v){put(owner(this),"class",v)}
        get animVal(){return attr(owner(this),"class")||""}
    }
    Object.defineProperty(globalThis,"SVGAnimatedString",{__proto__:null,value:SVGAnimatedString,configurable:true,writable:true});
    Object.defineProperties(p,{__proto__:null,
        className:{__proto__:null,configurable:true,enumerable:true,get(){
            check(this,"svg-element");
            let value=get(names,this);
            if(!value){value=new SVGAnimatedString(key,this);save(names,this,value)}
            return value;
        }},
        ownerSVGElement:{__proto__:null,configurable:true,enumerable:true,get(){
            check(this,"svg-element");
            return ownerSvg(this);
        }},
        getBBox:{__proto__:null,configurable:true,writable:true,value:function getBBox(){
            const b=bounds(this);
            return new Rect(b[0],b[1],b[2],b[3]);
        }}
    });
})
