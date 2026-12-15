// Extended CSS values are lazy. DOMMatrix uses the existing native transform parser.
(function(P,share){
    "use strict";
    const fail=()=>{throw new P.TypeError("Invalid CSS value")};
    const limit=()=>{throw new P.DOMException("Typed value limit","QuotaExceededError")};
    const str=P.String,def=P.defineProperty;
    function put(o,i,v){def(o,i,{__proto__:null,value:v,writable:true,configurable:true,enumerable:true})}
    class List{
        constructor(items){
            let i=0;
            for(const item of items){if(i>=256)limit();put(this,i++,item)}
            def(this,"length",{__proto__:null,value:i});
        }
        [P.iterator](){return P.arrayValues(this)}
        entries(){return this.items().entries()}
        keys(){return this.items().keys()}
        values(){return P.arrayValues(this)}
        items(){return P.arrayFrom(this)}
        serialize(sep){
            let s="";
            for(let i=0;i<this.length;i++){
                const v=str(this[i]);if(s.length+v.length+sep.length>65536)limit();
                s+=(i?sep:"")+v;
            }
            return s;
        }
    }
    P.setPrototypeOf(List.prototype,P.styleValue.prototype);
    class CSSUnparsedValue extends List{toString(){return this.serialize("")}}
    class CSSImageValue{
        constructor(value){const s=str(value);if(s.length>65536)limit();this.value=s}
        toString(){return this.value}
    }
    P.setPrototypeOf(CSSImageValue.prototype,P.styleValue.prototype);
    class CSSTransformValue extends List{
        constructor(values){
            super(values);
            if(!this.length)fail();
            for(let i=0;i<this.length;i++)if(typeof this[i]?.toMatrix!=="function")fail();
        }
        get is2D(){for(let i=0;i<this.length;i++)if(!this[i].is2D)return false;return true}
        toString(){return this.serialize(" ")}
        toMatrix(){let m=new P.DOMMatrix();for(let i=0;i<this.length;i++)m=m.multiply(this[i].toMatrix());return m}
    }
    class CSSMatrixComponent{
        constructor(matrix){this.matrix=P.DOMMatrix.fromMatrix(matrix)}
        get is2D(){return this.matrix.is2D}
        toString(){return str(this.matrix)}
        toMatrix(){return P.DOMMatrix.fromMatrix(this.matrix)}
    }
    class Component{
        toMatrix(){return new P.DOMMatrix(this.toString())}
    }
    class CSSTranslate extends Component{
        constructor(x,y,z){super();this.x=x;this.y=y;this.z=z;this.is2D=z===undefined}
        toString(){return this.is2D?"translate("+this.x+", "+this.y+")":"translate3d("+this.x+", "+this.y+", "+this.z+")"}
    }
    class CSSScale extends Component{
        constructor(x,y,z){super();this.x=x;this.y=y;this.z=z;this.is2D=z===undefined}
        toString(){return this.is2D?"scale("+this.x+", "+this.y+")":"scale3d("+this.x+", "+this.y+", "+this.z+")"}
    }
    class CSSRotate extends Component{
        constructor(a,b,c,d){super();this.is2D=d===undefined;this.x=this.is2D?0:a;this.y=this.is2D?0:b;this.z=this.is2D?1:c;this.angle=this.is2D?a:d}
        toString(){return this.is2D?"rotate("+this.angle+")":"rotate3d("+this.x+", "+this.y+", "+this.z+", "+this.angle+")"}
    }
    const names=["CSSUnparsedValue","CSSImageValue","CSSTransformValue","CSSMatrixComponent","CSSTranslate","CSSScale","CSSRotate"];
    const values=[CSSUnparsedValue,CSSImageValue,CSSTransformValue,CSSMatrixComponent,CSSTranslate,CSSScale,CSSRotate];
    for(let i=0;i<names.length;i++)share(P.global,names[i],{__proto__:null,value:values[i],writable:true,configurable:true});
})
