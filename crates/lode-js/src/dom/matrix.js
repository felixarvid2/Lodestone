// Column-major matrices. The last slot records whether a 3D operation has
// occurred, even if its numerical result happens to be planar.
(function(parse,supports){
    "use strict";
    const def=Object.defineProperty,F32=Float32Array,F64=Float64Array,finite=Number.isFinite,
        T=TypeError,E=DOMException,str=String,rad=Math.PI/180,
        {sin,cos,tan,hypot,atan2,abs,min,max}=Math;
    const records=new WeakMap(),get=WeakMap.prototype.get.bind(records),set=WeakMap.prototype.set.bind(records);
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
        const a=unit();
        for(let i=0;i<16;i++){
            const k=keys[i],v=o?.[k];
            let j=0;while(j<6&&aliases[j]!==i)j++;
            if(j<6){
                const x=o?.[letters[j]];
                if(v!==undefined&&x!==undefined&&+x!==+v&&!(+v!==+v&&+x!==+x))throw new T("Conflicting aliases");
                if(v!==undefined||x!==undefined)a[i]=+(v===undefined?x:v);
            }else if(v!==undefined&&+v!==a[i]){a[i]=+v;a[16]=1}
        }
        if(o?.is2D===false)a[16]=1;else if(o?.is2D&&a[16])throw new T("Expected a 2D matrix");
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
        const a=unit();a[12]=+x;a[13]=+y;a[14]=+z;a[16]=+z!==0;return a;
    }
    function scale(x=1,y=x,z=1,ox=0,oy=0,oz=0){
        const a=unit();a[0]=+x;a[5]=+y;a[10]=+z;a[16]=+z!==1||+oz!==0;
        a[12]=ox*(1-x);a[13]=oy*(1-y);a[14]=oz*(1-z);return a;
    }
    function axis(x=0,y=0,z=0,t=0){
        const a=unit(),d=hypot(x,y,z);if(!d)return a;
        x/=d;y/=d;z/=d;
        const c=cos(t*rad),s=sin(t*rad),h=1-c;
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
    function result(a,C=DOMMatrix){const m=new C();set(m,a);return m}
    function point(a,p){
        const x=+(p?.x??0),y=+(p?.y??0),z=+(p?.z??0),w=+(p?.w??1);
        const row=i=>a[i]*x+a[i+4]*y+a[i+8]*z+a[i+12]*w;
        return new DOMPoint(row(0),row(1),row(2),row(3));
    }
    class DOMMatrixReadOnly{
        constructor(o){set(this,o===undefined?unit():typeof o==="string"?css(o):sequence(o))}
        static fromMatrix(o){return result(init(o),this)}
        static fromFloat32Array(o){if(!(o instanceof F32))throw new T();return new this(o)}
        static fromFloat64Array(o){if(!(o instanceof F64))throw new T();return new this(o)}
        get is2D(){return !get(this)[16]}
        get isIdentity(){const a=get(this),b=unit();for(let i=0;i<16;i++)if(a[i]!==b[i])return false;return true}
        transformPoint(p){return point(get(this),p)}
        toFloat32Array(){return copy(get(this),F32,16)}
        toFloat64Array(){return copy(get(this),F64,16)}
        toString(){
            const a=get(this);let s=a[16]?"matrix3d(":"matrix(";
            for(let i=0;i<(a[16]?16:6);i++){
                const v=a[a[16]?i:aliases[i]];
                if(!finite(v))throw new E("Non-finite matrix","InvalidStateError");
                s+=(i?", ":"")+v;
            }
            return s+")";
        }
        inverse(){return result(inverse(get(this)))}
        flipX(){return result(mul(get(this),scale(-1,1)))}
        flipY(){return result(mul(get(this),scale(1,-1)))}
    }
    class DOMMatrix extends DOMMatrixReadOnly{
        invertSelf(){set(this,inverse(get(this)));return this}
        preMultiplySelf(o){set(this,mul(init(o),get(this)));return this}
        setMatrixValue(s){set(this,css(str(s)));return this}
    }
    const ops={__proto__:null,multiply:init,translate:translation,scale,
        scale3d:(s=1,x,y,z)=>scale(s,s,s,x,y,z),rotateAxisAngle:axis,
        rotate(x=0,y,z){if(y===undefined&&z===undefined)return axis(0,0,1,x);
            return mul(mul(axis(0,0,1,z),axis(0,1,0,y)),axis(1,0,0,x))},
        rotateFromVector:(x=0,y=0)=>axis(0,0,1,atan2(y,x)/rad),skewX:skew,skewY:x=>skew(0,x)};
    const expose=(o,k,value)=>def(o,k,{__proto__:null,value,configurable:true,writable:true});
    for(const k of Object.keys(ops)){
        const op=ops[k];
        expose(DOMMatrixReadOnly.prototype,k,function(...v){return result(mul(get(this),op(...v)))});
        expose(DOMMatrix.prototype,k+"Self",function(...v){set(this,mul(get(this),op(...v)));return this});
    }
    class DOMPointReadOnly{
        constructor(x=0,y=0,z=0,w=1){set(this,[+x,+y,+z,+w])}
        static fromPoint(p=empty){return new this(p.x,p.y,p.z,p.w)}
        matrixTransform(o){return point(init(o),this)}
        toJSON(){return {x:this.x,y:this.y,z:this.z,w:this.w}}
    }
    class DOMPoint extends DOMPointReadOnly{}
    function field(ro,rw,k,i,dim=false){
        const read=function(){return get(this)[i]};
        def(ro.prototype,k,{__proto__:null,get:read,enumerable:true,configurable:true});
        def(rw.prototype,k,{__proto__:null,get:read,set(v){const a=get(this);a[i]=+v;if(dim&&+v!==(i%5===0?1:0))a[16]=1},
            enumerable:true,configurable:true});
    }
    for(let i=0;i<16;i++)field(DOMMatrixReadOnly,DOMMatrix,keys[i],i,!aliases.includes(i));
    for(let i=0;i<6;i++)field(DOMMatrixReadOnly,DOMMatrix,letters[i],aliases[i]);
    for(let i=0;i<4;i++)field(DOMPointReadOnly,DOMPoint,"xyzw"[i],i);
    class DOMQuad{
        constructor(a,b,c,d){
            for(const [k,p] of [["p1",a],["p2",b],["p3",c],["p4",d]])
                def(this,k,{__proto__:null,value:DOMPoint.fromPoint(p),enumerable:true});
        }
        static fromQuad(q=empty){return new DOMQuad(q.p1,q.p2,q.p3,q.p4)}
        static fromRect(r=empty){
            const x=+(r.x??0),y=+(r.y??0),u=x+(r.width??0)*1,v=y+(r.height??0)*1;
            return new DOMQuad({x,y},{x:u,y},{x:u,y:v},{x,y:v});
        }
        getBounds(){
            const a=this.p1,b=this.p2,c=this.p3,d=this.p4;
            const x=min(a.x,b.x,c.x,d.x),y=min(a.y,b.y,c.y,d.y),
                right=max(a.x,b.x,c.x,d.x),bottom=max(a.y,b.y,c.y,d.y);
            return {x,y,left:x,top:y,right,bottom,width:right-x,height:bottom-y};
        }
    }
    for(const C of [DOMMatrixReadOnly,DOMMatrix,DOMPointReadOnly,DOMPoint,DOMQuad])expose(globalThis,C.name,C);
    const code=Function.call.bind(String.prototype.charCodeAt),hex=Function.call.bind(Number.prototype.toString);
    const ns=globalThis.CSS??{};
    expose(ns,"supports",function(a,b){return arguments.length>1?supports(str(a),str(b)):supports(str(a))});
    expose(ns,"escape",function(v){
        const s=str(v);let out="";
        if(s.length>16384)throw new E("Identifier too long","QuotaExceededError");
        for(let i=0;i<s.length;i++){
            const n=code(s,i),digit=n>=48&&n<=57;
            if(!n)out+="\ufffd";
            else if(n<32||n===127||digit&&(!i||i===1&&s[0]==="-"))out+="\\"+hex(n,16)+" ";
            else if(n===45&&s.length===1)out+="\\-";
            else if(n>=128||n===45||n===95||digit||n>=65&&n<=90||n>=97&&n<=122)out+=s[i];
            else out+="\\"+s[i];
        }
        return out;
    });
    expose(globalThis,"CSS",ns);
})
