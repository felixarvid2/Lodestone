// Column-major matrices. The last slot records whether a 3D operation has
// occurred, even if its numerical result happens to be planar.
(function(P,share,C,parse){
    "use strict";
    const def=P.defineProperty,F32=C.F32,F64=C.F64,finite=P.isFinite;
    const T=P.TypeError,E=P.DOMException,Rect=C.Rect,str=P.String,rad=P.PI/180;
    const sin=C.sin,cos=C.cos,tan=C.tan,hypot=C.hypot,atan2=C.atan2,abs=P.abs,min=C.min,max=C.max;
    const matrices=new P.WeakMap(),points=new P.WeakMap(),quads=new P.WeakMap();
    const lookup=P.weakMapGet,store=P.weakMapSet;
    function fields(map,receiver){
        const data=lookup(map,receiver);
        if(!data)throw new T("Illegal invocation");
        return data;
    }
    const get=o=>fields(matrices,o),set=(o,data)=>store(matrices,o,data);
    const empty={__proto__:null};
    const keys=["m11","m12","m13","m14","m21","m22","m23","m24","m31","m32","m33","m34","m41","m42","m43","m44"];
    const aliases=[0,1,4,5,12,13],letters="abcdef";
    function unit(){const a=new F64(17);a[0]=a[5]=a[10]=a[15]=1;return a}
    function copy(a,C=F64,n=17){const b=new C(n);for(let i=0;i<n;i++)b[i]=a[i];return b}
    function sequence(o){
        const a=unit();let i=0;
        for(const v of o){if(i===16)throw new T("Too many entries");a[i++]=+v}
        if(i===16){a[16]=1;return a}
        if(i!==6)throw new T("Expected 6 or 16 entries");
        const b=unit();for(i=0;i<6;i++)b[aliases[i]]=a[i];return b;
    }
    function init(o){
        if(o!=null&&typeof o!=="object"&&typeof o!=="function")throw new T("Expected a matrix dictionary");
        const a=unit(),values={__proto__:null};
        const read=k=>{const v=o?.[k];if(v!==undefined)values[k]=+v};
        // Convert DOMMatrix2DInit before the derived dictionary. Getters can
        // change subsequent fields, even when aliases eventually conflict.
        for(let i=0;i<6;i++)read(letters[i]);
        for(let i=0;i<6;i++)read(keys[aliases[i]]);
        const planar=o?.is2D;
        for(let i=0,j=0;i<16;i++){
            if(j<6&&aliases[j]===i){j++;continue}
            read(keys[i]);
            const v=values[keys[i]];
            if(v!==undefined&&v!==a[i]){a[i]=v;a[16]=1}
        }
        for(let j=0;j<6;j++){
            const i=aliases[j],x=values[letters[j]],v=values[keys[i]];
            if(v!==undefined&&x!==undefined&&x!==v&&!(v!==v&&x!==x))throw new T("Conflicting aliases");
            if(v!==undefined||x!==undefined)a[i]=v===undefined?x:v;
        }
        if(planar!==undefined&&!planar)a[16]=1;else if(planar&&a[16])throw new T("Expected a 2D matrix");
        return a;
    }
    function mul(a,b){
        const c=new F64(17);c[16]=a[16]||b[16];
        for(let i=0;i<16;i++)for(let k=0;k<4;k++)c[i]+=a[(i%4)+4*k]*b[(i&12)+k];
        return c;
    }
    function inverse(a){
        const b=copy(a),r=unit();r[16]=a[16];
        // Gauss-Jordan with partial pivoting, applied to columns.
        for(let i=0;i<4;i++){
            let p=i;
            for(let j=i+1;j<4;j++)if(abs(b[4*j+i])>abs(b[4*p+i]))p=j;
            const pivot=b[4*p+i];
            if(!pivot||!finite(pivot)){for(let k=0;k<16;k++)r[k]=NaN;r[16]=1;return r}
            for(let k=0;k<4;k++){
                const x=4*i+k,y=4*p+k,u=b[x],v=r[x];
                b[x]=b[y]/pivot;r[x]=r[y]/pivot;
                if(p!==i){b[y]=u;r[y]=v}
            }
            for(let j=0;j<4;j++)if(j!==i){
                const f=b[4*j+i];
                for(let k=0;k<4;k++){b[4*j+k]-=f*b[4*i+k];r[4*j+k]-=f*r[4*i+k]}
            }
        }
        return r;
    }
    function translation(x=0,y=0,z=0){
        const a=unit();a[12]=+x;a[13]=+y;a[14]=+z;a[16]=a[14]!==0;return a;
    }
    function scale(x=1,y,z=1,ox=0,oy=0,oz=0){
        x=+x;y=y===undefined?x:+y;z=+z;ox=+ox;oy=+oy;oz=+oz;
        const a=unit();a[0]=x;a[5]=y;a[10]=z;a[16]=z!==1||oz!==0;
        a[12]=ox*(1-x);a[13]=oy*(1-y);a[14]=oz*(1-z);return a;
    }
    function axis(x=0,y=0,z=0,t=0){
        x=+x;y=+y;z=+z;
        const a=unit(),d=hypot(x,y,z);if(!d)return a;
        x/=d;y/=d;z/=d;
        // Whole quarters of a turn are exact, so that no 6e-17 is left where a zero is.
        const q=t%90===0?((t/90)%4+4)%4:-1;
        const c=q<0?cos(t*rad):[1,0,-1,0][q],s=q<0?sin(t*rad):[0,1,0,-1][q],h=1-c;
        a[0]=x*x*h+c;a[1]=y*x*h+z*s;a[2]=z*x*h-y*s;
        a[4]=x*y*h-z*s;a[5]=y*y*h+c;a[6]=z*y*h+x*s;
        a[8]=x*z*h+y*s;a[9]=y*z*h-x*s;a[10]=z*z*h+c;a[16]=!!(x||y);
        return a;
    }
    function skew(x=0,y=0){const a=unit();a[4]=tan(rad*x);a[1]=tan(rad*y);return a}
    function css(source){
        const list=parse(source);let out=unit();
        for(let i=0;i<list.length;i+=2){
            const name=list[i],v=list[i+1],x=v[0],y=v.length>1?v[1]:undefined;let a;
            switch(name){
            case "matrix":case "matrix3d":
                a=unit();for(let j=0;j<v.length;j++)a[v.length===6?aliases[j]:j]=v[j];break;
            case "translate":case "translatex":a=translation(x,y);break;
            case "translatey":a=translation(0,x);break;
            case "translatez":a=translation(0,0,x);break;
            case "translate3d":a=translation(x,y,v[2]);break;
            case "scale":a=scale(x,y);break;
            case "scalex":a=scale(x,1);break;
            case "scaley":a=scale(1,x);break;
            case "scalez":a=scale(1,1,x);break;
            case "scale3d":a=scale(x,y,v[2]);break;
            case "rotate":case "rotatez":a=axis(0,0,1,x);break;
            case "rotatex":a=axis(1,0,0,x);break;
            case "rotatey":a=axis(0,1,0,x);break;
            case "rotate3d":a=axis(x,y,v[2],v[3]);break;
            case "skew":case "skewx":a=skew(x,y);break;
            case "skewy":a=skew(0,x);break;
            case "perspective":a=unit();a[11]=-1/max(1,x);break;
            }
            if(name==="perspective"||name==="rotatex"||name==="rotatey"||name==="rotatez"||
               name==="translatez"||name==="scalez"||name==="matrix3d"||name==="scale3d"||
               name==="translate3d"||name==="rotate3d")a[16]=1;
            out=mul(out,a);
        }
        return out;
    }
    // Create results without calling a mutable constructor or a swapped superclass.
    // The backing arrays never become properties of a page-visible object.
    function result(a,cls=DOMMatrix){
        const m=C.create(cls===DOMMatrixReadOnly?DOMMatrixReadOnly.prototype:DOMMatrix.prototype);
        set(m,a);
        return m;
    }
    function makePoint(x=0,y=0,z=0,w=1,cls=DOMPoint){
        const p=C.create(cls===DOMPointReadOnly?DOMPointReadOnly.prototype:DOMPoint.prototype);
        store(points,p,[+x,+y,+z,+w]);
        return p;
    }
    function pointInit(p){
        if(p!=null&&typeof p!=="object"&&typeof p!=="function")throw new T("Expected a point dictionary");
        const raw=p?.w,w=raw===undefined?1:+raw;
        return {__proto__:null,w,x:+(p?.x??0),y:+(p?.y??0),z:+(p?.z??0)};
    }
    function fromPoint(p=empty,cls=DOMPoint){
        const {x,y,z,w}=pointInit(p);
        return makePoint(x,y,z,w,cls);
    }
    function typed(cls,input,name){
        if(C.typedName(input)!==name)throw new T("Wrong matrix array type");
        const n=C.typedLength(input);
        if(n!==6&&n!==16)throw new T("Expected 6 or 16 entries");
        const a=unit();
        for(let i=0;i<n;i++)a[n===6?aliases[i]:i]=input[i];
        if(n===16)a[16]=1;
        return result(a,cls);
    }
    function identity(a){
        for(let i=0;i<16;i++)if(a[i]!==+(i%5===0))return false;
        return true;
    }
    function point(a,p){
        const {x,y,z,w}=pointInit(p);
        const row=i=>a[i]*x+a[i+4]*y+a[i+8]*z+a[i+12]*w;
        return makePoint(row(0),row(1),row(2),row(3));
    }
    function text(o){
        const a=get(o);let s=a[16]?"matrix3d(":"matrix(";
        for(let i=0;i<(a[16]?16:6);i++){
            const v=a[a[16]?i:aliases[i]];
            if(!finite(v))throw new E("Non-finite matrix","InvalidStateError");
            s+=(i?", ":"")+v;
        }
        return s+")";
    }
    class DOMMatrixReadOnly{
        constructor(o){set(this,o===undefined?unit():typeof o==="string"?css(o):sequence(o))}
        static fromMatrix(o){return result(init(o),this)}
        static fromFloat32Array(o){return typed(this,o,"Float32Array")}
        static fromFloat64Array(o){return typed(this,o,"Float64Array")}
        get is2D(){return !get(this)[16]}
        get isIdentity(){return identity(get(this))}
        toJSON(){
            const a=get(this);
            return {
                a:a[0],b:a[1],c:a[4],d:a[5],e:a[12],f:a[13],
                m11:a[0],m12:a[1],m13:a[2],m14:a[3],
                m21:a[4],m22:a[5],m23:a[6],m24:a[7],
                m31:a[8],m32:a[9],m33:a[10],m34:a[11],
                m41:a[12],m42:a[13],m43:a[14],m44:a[15],
                is2D:!a[16],isIdentity:identity(a)
            };
        }
        transformPoint(p){return point(get(this),p)}
        toFloat32Array(){return copy(get(this),F32,16)}
        toFloat64Array(){return copy(get(this),F64,16)}
        toString(){return text(this)}
        inverse(){return result(inverse(get(this)))}
        flipX(){return result(mul(get(this),scale(-1,1)))}
        flipY(){return result(mul(get(this),scale(1,-1)))}
    }
    class DOMMatrix extends DOMMatrixReadOnly{
        invertSelf(){set(this,inverse(get(this)));return this}
        preMultiplySelf(o){const a=get(this);set(this,mul(init(o),a));return this}
        setMatrixValue(s){get(this);set(this,css(str(s)));return this}
    }
    const ops={__proto__:null,multiply:init,translate:translation,scale,
        scale3d(s=1,x,y,z){s=+s;return scale(s,s,s,x,y,z)},rotateAxisAngle:axis,
        rotate(x=0,y,z){if(y===undefined&&z===undefined)return axis(0,0,1,x);
            x=+x;y=y===undefined?0:+y;z=z===undefined?0:+z;
            return mul(mul(axis(0,0,1,z),axis(0,1,0,y)),axis(1,0,0,x))},
        rotateFromVector(x=0,y=0){
            x=+x;y=+y;
            return x===0&&y===0?unit():axis(0,0,1,atan2(y,x)/rad);
        },skewX:x=>skew(x),skewY:x=>skew(0,x)};
    const expose=(o,k,value)=>def(o,k,{__proto__:null,value,configurable:true,writable:true});
    const operations=P.keys(ops);
    for(let i=0;i<operations.length;i++){
        const k=operations[i],op=ops[k];
        expose(DOMMatrixReadOnly.prototype,k,function(...v){return result(mul(get(this),P.reflectApply(op,undefined,v)))});
        expose(DOMMatrix.prototype,k+"Self",function(...v){set(this,mul(get(this),P.reflectApply(op,undefined,v)));return this});
    }
    function pointJSON(p){
        const a=fields(points,p);
        return {x:a[0],y:a[1],z:a[2],w:a[3]};
    }
    class DOMPointReadOnly{
        constructor(x=0,y=0,z=0,w=1){store(points,this,[+x,+y,+z,+w])}
        static fromPoint(p){return fromPoint(p,this)}
        matrixTransform(o){return point(init(o),pointJSON(this))}
        toJSON(){return pointJSON(this)}
    }
    class DOMPoint extends DOMPointReadOnly{}
    function field(map,ro,rw,k,i,dim=false){
        const read=function(){return fields(map,this)[i]};
        def(ro.prototype,k,{__proto__:null,get:read,enumerable:true,configurable:true});
        def(rw.prototype,k,{__proto__:null,get:read,set(v){
            const a=fields(map,this),value=+v;
            a[i]=value;
            if(dim&&value!==(i%5===0?1:0))a[16]=1;
        },enumerable:true,configurable:true});
    }
    for(let i=0;i<16;i++){
        const planar=i===0||i===1||i===4||i===5||i===12||i===13;
        field(matrices,DOMMatrixReadOnly,DOMMatrix,keys[i],i,!planar);
    }
    for(let i=0;i<6;i++)field(matrices,DOMMatrixReadOnly,DOMMatrix,letters[i],aliases[i]);
    for(let i=0;i<4;i++)field(points,DOMPointReadOnly,DOMPoint,"xyzw"[i],i);
    class DOMQuad{
        constructor(a,b,c,d){
            const list=[fromPoint(a),fromPoint(b),fromPoint(c),fromPoint(d)];
            store(quads,this,list);
        }
        static fromQuad(q=empty){return new DOMQuad(q.p1,q.p2,q.p3,q.p4)}
        static fromRect(r=empty){
            if(r!=null&&typeof r!=="object"&&typeof r!=="function")throw new T("Expected a rectangle dictionary");
            const height=+(r?.height??0),width=+(r?.width??0);
            const x=+(r?.x??0),y=+(r?.y??0),u=x+width,v=y+height;
            return new DOMQuad({__proto__:null,x,y},{__proto__:null,x:u,y},
                {__proto__:null,x:u,y:v},{__proto__:null,x,y:v});
        }
        getBounds(){
            const list=fields(quads,this);
            let x=Infinity,y=Infinity,right=-Infinity,bottom=-Infinity;
            for(let i=0;i<4;i++){
                const p=fields(points,list[i]);
                x=min(x,p[0]);y=min(y,p[1]);right=max(right,p[0]);bottom=max(bottom,p[1]);
            }
            return new Rect(x,y,right-x,bottom-y);
        }
        toJSON(){
            const a=fields(quads,this);
            return {p1:pointJSON(a[0]),p2:pointJSON(a[1]),p3:pointJSON(a[2]),p4:pointJSON(a[3])};
        }
    }
    for(let i=0;i<4;i++)def(DOMQuad.prototype,"p"+(i+1),P.accessor("p"+(i+1),o=>fields(quads,o)[i]));
    const api=[DOMMatrixReadOnly,DOMMatrix,DOMPointReadOnly,DOMPoint,DOMQuad];
    for(let i=0;i<api.length;i++)
        share(P.global,api[i].name,{__proto__:null,value:api[i],writable:true,configurable:true});
    // The legacy window alias (Geometry Interfaces).
    share(P.global,"WebKitCSSMatrix",{__proto__:null,value:DOMMatrix,writable:true,configurable:true});

    // Canvas and Typed OM use this private factory even if a page replaces
    // the globals or the public conversion and multiplication methods.
    function data(o){return lookup(matrices,o)??init(o)}
    return P.freeze({__proto__:null,
        create:s=>result(s===undefined?unit():css(s)),
        from:o=>result(copy(data(o))),
        is:o=>lookup(matrices,o)!==undefined,
        is2D:o=>!get(o)[16],
        // What is left of it in the plane.
        flat:o=>{const a=get(o),m=unit();for(let i=0;i<6;i++)m[aliases[i]]=a[aliases[i]];return result(m)},
        text,
        multiply:(a,b)=>result(mul(get(a),data(b))),
        // GeometryUtils creates results without running page-replaceable constructors.
        point:(x=0,y=0)=>makePoint(x,y),
        quad:(x1,y1,x2,y2,x3,y3,x4,y4)=>{
            const q=C.create(DOMQuad.prototype);
            store(quads,q,[makePoint(x1,y1),makePoint(x2,y2),
                makePoint(x3,y3),makePoint(x4,y4)]);
            return q;
        }
    });
})
