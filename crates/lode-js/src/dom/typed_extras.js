// Public lists iterate user input. Parser results are copied by index so a
// replaced Array iterator or superclass never receives a private array.
(function(P,share,base,numbers){
    "use strict";
    const {CSSStyleValue,put,expose,fail,limit}=base;
    const str=P.String,def=P.defineProperty;
    const length=(target,n)=>def(target,"length",{__proto__:null,value:n});
    class List{
        constructor(items){
            let i=0;
            for(const item of items){if(i>=256)limit();put(this,i++,item)}
            length(this,i);
        }
        [P.iterator](){return P.arrayValues(this)}
        entries(){return P.arrayEntries(this)}
        forEach(callback,receiver=undefined){
            if(typeof callback!=="function")fail();
            const count=this.length;
            for(let i=0;i<count;i++)P.reflectApply(callback,receiver,[this[i],i,this]);
        }
        keys(){return P.arrayKeys(this)}
        values(){return P.arrayValues(this)}
        serialize(sep){
            let s="";
            for(let i=0;i<this.length;i++){
                const v=str(this[i]);
                if(s.length+v.length+(i?sep.length:0)>65536)limit();
                s+=(i?sep:"")+v;
            }
            return s;
        }
    }
    P.setPrototypeOf(List.prototype,CSSStyleValue.prototype);
    class CSSUnparsedValue extends List{toString(){return this.serialize("/**/")}}
    class CSSImageValue{
        constructor(value){
            const s=str(value);
            if(s.length>65536)limit();
            put(this,"value",s);
        }
        toString(){return this.value}
    }
    P.setPrototypeOf(CSSImageValue.prototype,CSSStyleValue.prototype);
    class CSSTransformValue extends List{
        constructor(values){
            super(values);
            if(!this.length)fail();
            for(let i=0;i<this.length;i++)if(typeof this[i]?.toMatrix!=="function")fail();
        }
        get is2D(){for(let i=0;i<this.length;i++)if(!this[i].is2D)return false;return true}
        toString(){return this.serialize(" ")}
        toMatrix(){
            let m=P.matrix().create();
            for(let i=0;i<this.length;i++)m=P.matrix().multiply(m,this[i].toMatrix());
            return m;
        }
    }
    class CSSMatrixComponent{
        constructor(matrix){put(this,"matrix",P.matrix().from(matrix))}
        get is2D(){return this.matrix.is2D}
        toString(){return str(this.matrix)}
        toMatrix(){return P.matrix().from(this.matrix)}
    }
    class Component{
        toMatrix(){return P.matrix().create(this.toString())}
    }
    class CSSTranslate extends Component{
        constructor(x,y,z=undefined){
            super();
            this.x=x;this.y=y;this.is2D=z===undefined;
            this.z=this.is2D?numbers.parse(0,"px"):z;
        }
        toString(){return this.is2D?"translate("+this.x+", "+this.y+")":"translate3d("+this.x+", "+this.y+", "+this.z+")"}
    }
    class CSSScale extends Component{
        constructor(x,y,z=undefined){
            super();
            this.x=x;this.y=y;this.is2D=z===undefined;
            this.z=this.is2D?numbers.parse(1,"number"):z;
        }
        toString(){return this.is2D?"scale("+this.x+", "+this.y+")":"scale3d("+this.x+", "+this.y+", "+this.z+")"}
    }
    class CSSRotate extends Component{
        constructor(a,b,c,d){super();this.is2D=d===undefined;this.x=this.is2D?0:a;this.y=this.is2D?0:b;this.z=this.is2D?1:c;this.angle=this.is2D?a:d}
        toString(){return this.is2D?"rotate("+this.angle+")":"rotate3d("+this.x+", "+this.y+", "+this.z+", "+this.angle+")"}
    }
    const values=[CSSUnparsedValue,CSSImageValue,CSSTransformValue,CSSMatrixComponent,CSSTranslate,CSSScale,CSSRotate];
    for(let i=0;i<values.length;i++)expose(values[i]);
    return {__proto__:null,
        image:s=>new CSSImageValue(s),
        unparsed(s){
            const value=P.create(CSSUnparsedValue.prototype);
            put(value,0,s);length(value,1);return value;
        },
        transforms(parts){
            const value=P.create(CSSTransformValue.prototype);
            for(let i=0;i<parts.length;i++){
                const c=P.create(CSSMatrixComponent.prototype);
                try{put(c,"matrix",P.matrix().create(parts[i]))}
                catch(e){if(e.name==="SyntaxError"||e.name==="TypeError")return;throw e}
                put(value,i,c);
            }
            length(value,parts.length);
            return value;
        }
    };
})
