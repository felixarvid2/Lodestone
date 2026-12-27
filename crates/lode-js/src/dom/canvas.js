// Canvas state belongs to the JS context. The DOM owns the bitmap, taint
// state and dimension revision. Path coordinates are frozen when added.
// Installed lazily (lazy.rs): until the function returns, read built-ins only
// from the primordials record `P`, define on shared objects only through
// `expose`, use descriptors without prototype and index own elements instead
// of iterating. At call time, internal state (path commands, the drawing state
// and its stack, gradient stops, option lists, the payload handed to `paint`)
// lives in records and arrays without prototype that are changed by index, so
// that no page-replaced Array method, iterator, index accessor or `toJSON` sees
// them (see JS_BINDINGS.md).
(function(P,expose,meta,epochOf,valid,paint,measure,pixels,bitmap,track,step,append,svgPath,clip,fontOf,later){
    "use strict";
    const def=P.defineProperty, stringify=P.stringify;
    const E=P.DOMException,T=P.TypeError, str=P.String, finite=P.isFinite, pi=P.PI;
    const get=P.weakMapGet,set=P.weakMapSet;
    const contexts=new P.WeakMap(),states=new P.WeakMap(),gradients=new P.WeakMap(),key={};
    const Clamped=P.Uint8ClampedArray, CP=P.HTMLCanvasElementPrototype;
    const paths=new P.WeakMap(),patterns=new P.WeakMap(),bitmaps=new P.WeakMap(),BlobCtor=P.Blob;
    const blobBuffer=P.blobArrayBuffer;
    // Call time only: the fallback (a context without an event loop) reads `Promise` then.
    const queue=P.queueMicrotask??(f=>Promise.resolve().then(f));
    const bare=a=>P.setPrototypeOf(a,null), fresh=()=>bare([]), push=(a,v)=>{a[a.length]=v;};
    const allFinite=a=>{for(let i=0;i<a.length;i++)if(!finite(a[i]))return false;return true;};
    const oneOf=(v,a)=>{for(let i=0;i<a.length;i++)if(a[i]===v)return true;return false;};
    const NONE=P.freeze({__proto__:null});
    const few=()=>{throw new T("Not enough arguments")};
    // Web IDL `[EnforceRange] long`.
    function long(v){
        v=P.trunc(+v);
        if(!(v>=-2147483648&&v<=2147483647))throw new T("Integer out of range");
        return v|0;
    }
    // `CanvasFillRule`, whether it is "evenodd".
    function rule(v){
        if(v===undefined)return false;
        v=str(v);
        if(v!=="nonzero"&&v!=="evenodd")throw new T("Invalid fill rule");
        return v==="evenodd";
    }
    function matrix(t=NONE,ignoreNonFinite=false){
        if(t===null)t=NONE;
        if(typeof t!=="object"&&typeof t!=="function")throw new T("Expected a transform dictionary");
        const names=["a","b","c","d","e","f","m11","m12","m21","m22","m41","m42"];
        const fields=fresh(),m=fresh();
        for(let i=0;i<names.length;i++){
            const value=t[names[i]];
            fields[i]=value===undefined?undefined:+value;
        }
        for(let i=0;i<6;i++){
            const a=fields[i],b=fields[i+6];
            if(a!==undefined&&b!==undefined&&a!==b&&(a===a||b===b))throw new T("Conflicting matrix fields");
            m[i]=a??b??(i===0||i===3?1:0);
        }
        if(allFinite(m))return m;
        if(ignoreNonFinite)return null;
        throw new T("Invalid matrix");
    }
    const backing=new P.WeakMap(),owners=new P.WeakMap();
    // The elements of the page whose bitmap an OffscreenCanvas has.
    const placed=new P.WeakMap();
    function source(o){return get(bitmaps,o)?.[0]??get(backing,o)??o}
    class ImageBitmap{
        constructor(t,record){if(t!==key)throw new T("Illegal constructor");set(bitmaps,this,record)}
        get width(){return get(bitmaps,this)[1]}
        get height(){return get(bitmaps,this)[2]}
        close(){
            const r=get(bitmaps,this);bitmap("close",r[0]);r[1]=r[2]=0;
        }
    }
    const bitmapOptions=["colorSpaceConversion",["none","default"],"imageOrientation",["from-image","flipY","none"],
        "premultiplyAlpha",["none","premultiply","default"],"resizeHeight",null,"resizeQuality",["pixelated","low","medium","high"],
        "resizeWidth",null];
    async function createImageBitmap(o,...args){
        if(!arguments.length)few();
        if(args.length>5||args.length===2||args.length===3)throw new T("Invalid crop");
        const crop=args.length>=4,options=(args.length>(crop?4:0)?args[crop?4:0]:undefined)??NONE;
        const box=fresh(),given=fresh();
        for(let i=0;i<4;i++)box[i]=crop?args[i]|0:0;
        if(typeof options!=="object"&&typeof options!=="function")throw new T("Invalid bitmap options");
        for(let i=0;i<bitmapOptions.length;i+=2){
            const name=bitmapOptions[i],values=bitmapOptions[i+1];
            let v=options[name];
            if(v===undefined)continue;
            if(values){
                v=str(v);
                if(!oneOf(v,values))throw new T("Invalid bitmap options");
            }else{
                v=P.trunc(+v);
                if(!(v>=0&&v<=4294967295))throw new T("Invalid bitmap dimension");
            }
            given[i]=v;
        }
        if(crop&&(!box[2]||!box[3]))throw new P.RangeError("Empty crop");
        const h=given[6],w=given[10];
        if(h===0||w===0)fail("InvalidStateError");
        const call=(...head)=>{
            const a=bare(head);
            push(a,crop);
            for(let i=0;i<4;i++)push(a,box[i]);
            push(a,w??0);push(a,h??0);push(a,given[2]==="flipY");push(a,given[2]==="none");
            const r=P.reflectApply(bitmap,undefined,a);
            if(r===null)fail("InvalidStateError");
            return new ImageBitmap(key,r);
        };
        const raw=images(o);
        if(!raw)picture(o);
        let made,error;
        if(raw)made=call("pixels",raw.data,raw.width,raw.height);
        else if(!(o instanceof BlobCtor))made=call("image",source(o),null,null);
        // The promise is resolved in a task, when the source was read long ago.
        if(!made){
            const type=o.type;
            let bytes;
            try{bytes=await blobBuffer(o)}catch{error=true}
            if(!error)try{made=call("blob",bytes,type,null)}catch{error=true}
        }
        await new P.Promise(done=>{if(!later(done,0))done()});
        if(error)fail("InvalidStateError");
        return made;
    }
    class CanvasPattern{
        constructor(t,src,repeat){
            if(t!==key)throw new T("Illegal constructor");
            set(patterns,this,{__proto__:null,src,repeat,matrix:matrix()});
        }
        setTransform(t){const p=get(patterns,this),m=matrix(t,true);if(m)p.matrix=m}
    }
    // `path` is native (canvas/path.rs): adds the commands of `from`, mapped by `m`.
    function addMapped(path,from,m){append(path,from,m[0],m[1],m[2],m[3],m[4],m[5])}
    function geometry(s,path){
        const own=get(paths,path);
        if(!own)return s.path;
        const out=track();
        addMapped(out,own.path,s.d.matrix);
        return out;
    }
    const IDENTITY=P.freeze(bare([1,0,0,1,0,0]));
    class Path2D{
        constructor(input){
            const s={__proto__:null,path:track(),d:defaults()};set(paths,this,s);
            const original=get(paths,input);
            if(original)addMapped(s.path,original.path,IDENTITY);
            else if(input!==undefined){
                if(typeof input==="symbol")throw new T("Invalid path string");
                const value=str(input);
                if(P.trim(value))svgPath(s.path,value);
            }
        }
        addPath(p,t){
            const s=get(paths,this),from=get(paths,p);
            if(!from)throw new T("Expected Path2D");
            addMapped(s.path,from.path,matrix(t));
        }
    }
    function hit(s,op,args){
        // `args` is the caller's rest array: read only its own elements.
        const n=args.length,skip=n&&get(paths,args[0])?1:0, p=skip?args[0]:null;
        if(n<skip+2)few();
        if(!skip&&n>(op===FILL?3:2))throw new T("Expected Path2D");
        const x=+args[skip],y=+args[skip+1],even=op===FILL&&rule(n>skip+2?args[skip+2]:undefined);
        if(!finite(x)||!finite(y))return false;
        return draw(s,op,geometry(s,p),even,{__proto__:null,hit:bare([x,y])});
    }
    function fail(name){throw new E(name,name)}
    const quota=()=>fail("QuotaExceededError");
    function dimensions(w,h){
        if(w===0||h===0)fail("IndexSizeError");
        if(w>16384||h>16384||w*h>33554432)quota();
    }
    class ImageData{
        constructor(a,b,c){
            let width,height,data;
            if(arguments.length<2)throw new T("Expected image dimensions");
            if(typeof a==="object"&&!(a instanceof Clamped))throw new T("Expected Uint8ClampedArray");
            if(a instanceof Clamped){
                width=b>>>0;
                const infer=c===undefined||c!==null&&typeof c==="object";
                if(!infer)height=c>>>0;
                const bytes=P.typedLength(a);
                if(!bytes||bytes%4)fail("InvalidStateError");
                if(!width)fail("IndexSizeError");
                if(infer)height=bytes/4/width;
                if(!P.isInteger(height)||bytes!==width*height*4)fail("IndexSizeError");
                data=a;
            }else {width=a>>>0;height=b>>>0}
            dimensions(width,height);
            images(this,{__proto__:null,colorSpace:"srgb",pixelFormat:"rgba-unorm8",width,height,
                data:data??new Clamped(width*height*4)});
        }
    }
    const images=P.fields(ImageData.prototype,["colorSpace","pixelFormat","width","height","data"]);
    function image(o){const r=images(o);if(!r)throw new T("Expected ImageData");return r}
    function defaults(){
        return {__proto__:null,fillStyle:"#000000",strokeStyle:"#000000",lineWidth:1,lineCap:"butt",lineJoin:"miter",
            miterLimit:10,lineDashOffset:0,dash:fresh(),globalAlpha:1,globalCompositeOperation:"source-over",
            imageSmoothingEnabled:true,imageSmoothingQuality:"low",
            shadowColor:"rgba(0, 0, 0, 0)",shadowBlur:0,shadowOffsetX:0,shadowOffsetY:0,filter:"none",
            letterSpacing:"0px",wordSpacing:"0px",direction:"inherit",fontKerning:"auto",fontStretch:"normal",fontVariantCaps:"normal",textRendering:"auto",
            font:"10px sans-serif",textAlign:"start",textBaseline:"alphabetic",matrix:bare([1,0,0,1,0,0]),clip:null};
    }
    function state(o){
        if(get(paths,o))return get(paths,o);
        const s=get(states,o);if(!s)throw new T("Illegal invocation");
        const epoch=epochOf(s.el);
        if(epoch!==s.epoch){
            s.epoch=epoch;s.d=defaults();s.stack=fresh();s.path=track();
            if(s.opaque)blacken(s);
        }
        return s;
    }
    // A context without an alpha channel starts black, and is cleared to it.
    function blacken(s){
        const size=meta(s.el),d=s.d;
        s.d=defaults();rectangle(s,FILL,0,0,size[0],size[1]);s.d=d;
    }
    class CanvasGradient{
        constructor(k,args){
            if(k!==key)throw new T("Illegal constructor");
            set(gradients,this,{__proto__:null,args,stops:fresh()});
        }
        addColorStop(n,value){
            const gradient=get(gradients,this);
            if(!gradient||arguments.length<2)throw new T("Expected gradient, offset and color");
            n=+n;
            if(!finite(n)||typeof value==="symbol")throw new T("Invalid color stop");
            value=str(value);
            if(n<0||n>1)fail("IndexSizeError");
            if(!valid(value))fail("SyntaxError");
            const stops=gradient.stops;
            if(stops.length>=256)quota();
            // In offset order; a stop goes after those with the same offset.
            let i=stops.length;
            while(i>0&&stops[i-1][0]>n){stops[i]=stops[i-1];i--;}
            stops[i]=bare([n,value]);
        }
    }
    // Command `op` of `step` with its coordinates, mapped by the current matrix.
    function add(s,op,a,b,c,d,e,f){
        const m=s.d.matrix;
        step(s.path,op,m[0],m[1],m[2],m[3],m[4],m[5],a,b,c,d,e,f);
    }
    const LINE=1,QUAD=2,CUBIC=3,CLOSE=4,RECT=5,ARC_TO=7,EMPTY=8;
    function ellipse(s,x,y,rx,ry,angle,start,end,ccw){
        if((rx<0||ry<0)&&finite(x)&&finite(y)&&finite(rx)&&finite(ry)&&finite(angle)&&finite(start)&&finite(end))fail("IndexSizeError");
        const m=s.d.matrix;
        step(s.path,6,m[0],m[1],m[2],m[3],m[4],m[5],x,y,rx,ry,angle,start,end,ccw);
    }
    const FILL=0,STROKE=1,CLEAR=2,IMAGE=3;
    // `more` has no prototype, nor has anything in it: `stringify` reads `toJSON` of each object.
    // A plain command has none: it goes to the painter without text.
    function draw(s,op,path,even,more=null,source=undefined){
        const d=s.d,m=d.matrix;
        let style=op===STROKE?d.strokeStyle:d.fillStyle;
        if(op!==IMAGE&&typeof style!=="string"&&!(more&&more.hit)){
            more??={__proto__:null};
            const pattern=op===CLEAR?null:get(patterns,style);
            if(pattern){
                source=pattern.src;more.pattern=pattern.matrix;more.repeat=pattern.repeat;
                if(!d.imageSmoothingEnabled)more.sharp=true;
            }
            else more.style=get(gradients,style);
            style=undefined;
        }
        if(op!==CLEAR&&d.globalCompositeOperation!=="source-over"){more??={__proto__:null};more.op=d.globalCompositeOperation}
        if(op===IMAGE&&!d.imageSmoothingEnabled)more.sharp=true;
        if(op===STROKE&&d.dash.length){more??={__proto__:null};more.dash=d.dash;more.lineDashOffset=d.lineDashOffset}
        if(d.filter!=="none"||d.shadowBlur||d.shadowOffsetX||d.shadowOffsetY){
            more??={__proto__:null};
            if(d.filter!=="none")more.filter=d.filter;
            more.sx=d.shadowOffsetX;more.sy=d.shadowOffsetY;more.blur=d.shadowBlur;more.shadow=d.shadowColor;
            more.size??=+(P.regexpExec(/([\d.]+)px/i,d.font)?.[1]??10);
        }
        return paint(s.el,op,path,even,d.clip,style,d.globalAlpha,m[0],m[1],m[2],m[3],m[4],m[5],
            d.lineWidth,d.lineCap==="round"?1:d.lineCap==="square"?2:0,d.lineJoin==="round"?1:d.lineJoin==="bevel"?2:0,
            d.miterLimit,more?stringify(more):undefined,source);
    }
    const scratch={__proto__:null,d:null,path:track()};
    function rectangle(s,op,x,y,w,h){
        x=+x;y=+y;w=+w;h=+h;
        scratch.d=s.d;
        add(scratch,EMPTY);add(scratch,RECT,x,y,w,h);
        if(op!==CLEAR||!s.opaque)return draw(s,op,scratch.path,false);
        const d=s.d,plain=defaults();
        plain.clip=d.clip;plain.matrix=d.matrix;
        s.d=plain;draw(s,FILL,scratch.path,false);s.d=d;
    }
    // Pixels in a unit of `letterSpacing` and `wordSpacing`, for a font of the size `em`.
    function spacing(text,em){
        if(text==="0px")return 0;
        const parts=P.regexpExec(LENGTH,text),n=+parts[1];
        switch(parts[2]){
            case "em":case "ic":return n*em;
            case "ex":case "ch":case "cap":return n*em*(parts[2]==="cap"?.7:.5);
            case "rem":return n*16;
            case "in":return n*96;
            case "cm":return n*96/2.54;
            case "mm":return n*96/25.4;
            case "q":return n*96/101.6;
            case "pt":return n*4/3;
            case "pc":return n*16;
        }
        return n;
    }
    const LENGTH=/^\s*([+-]?(?:\d*\.)?\d+(?:e[+-]?\d+)?)(px|em|ic|ex|ch|cap|rem|in|cm|mm|q|pt|pc)\s*$/;
    function text(s,value,x,y,op,fit){
        const d=s.d,font=d.font,size=+P.regexpExec(/([\d.]+)px /,font)[1];
        value=str(value);
        if(op!==undefined&&!(finite(x)&&finite(y)&&(fit===undefined||fit>0)))return;
        const info={__proto__:null,text:value,font,size,
            letter:spacing(d.letterSpacing,size),word:spacing(d.wordSpacing,size),kerning:d.fontKerning,direction:d.direction,
            stretch:d.fontStretch,caps:d.fontVariantCaps,render:d.textRendering};
        const r=measure(s.el,stringify(info));
        const squeeze=fit<r[0]?fit/r[0]:1,width=squeeze*r[0]+0,ascent=r[1],descent=r[2],align=d.textAlign;
        const dx=align==="center"?width/2:align==="right"||align===(r[7]?"start":"end")?width:0;
        // The em square as the ascent and descent of the font divide it.
        const top=ascent+descent>0?size*ascent/(ascent+descent):size,bottom=size-top;
        const dy=d.textBaseline==="top"?top:d.textBaseline==="hanging"?ascent*.8:d.textBaseline==="middle"?(top-bottom)/2:
            d.textBaseline==="bottom"?-bottom:d.textBaseline==="ideographic"?-descent:0;
        if(op===undefined)return new TextMetrics(key,{__proto__:null,width,actualBoundingBoxLeft:dx-r[3],actualBoundingBoxRight:r[4]-dx,
            actualBoundingBoxAscent:-r[5]-dy,actualBoundingBoxDescent:r[6]+dy,fontBoundingBoxAscent:ascent-dy,
            fontBoundingBoxDescent:descent+dy,emHeightAscent:top-dy,emHeightDescent:bottom+dy,
            hangingBaseline:ascent*.8-dy,alphabeticBaseline:-dy,ideographicBaseline:-descent-dy});
        info.x=x-dx;info.y=y+dy;
        if(squeeze!==1)info.fit=squeeze;
        draw(s,op,undefined,false,info);
    }
    class TextMetrics{
        constructor(k,r){
            if(k!==key)throw new T("Illegal constructor");
            metrics(this,r);
        }
    }
    const metrics=P.fields(TextMetrics.prototype,["width","actualBoundingBoxLeft","actualBoundingBoxRight",
        "actualBoundingBoxAscent","actualBoundingBoxDescent","fontBoundingBoxAscent","fontBoundingBoxDescent",
        "emHeightAscent","emHeightDescent","hangingBaseline","alphabeticBaseline","ideographicBaseline"]);
    function gradientArgs(input,n){
        if(input.length<n)throw new T("Missing gradient coordinate");
        const values=fresh();
        for(let i=0;i<n;i++){
            values[i]=+input[i];
            if(!finite(values[i]))throw new T("Non-finite argument");
        }
        return values;
    }
    // Multiplies the matrix of a context, and leaves it as it is if the result is not finite.
    function change(o,a,b,c,d,e,f){
        const s=state(o),t=s.d.matrix,i=t[0],j=t[1],k=t[2],l=t[3];
        const r=bare([i*a+k*b,j*a+l*b,i*c+k*d,j*c+l*d,i*e+k*f+t[4],j*e+l*f+t[5]]);
        if(allFinite(r))s.d.matrix=r;
    }
    // What `drawImage` and `createPattern` take: the rest is up to the painter.
    function picture(o){
        if(get(backing,o)===null)fail("InvalidStateError");
        const from=source(o);
        if(from===null||typeof from!=="object")throw new T("Expected an image");
        return from;
    }
    // The options of `getContext`, in the order of their names. Another colour space or type than
    // the usual one is not supported, which `getContextAttributes` tells.
    function opaque(options){
        if(options===null||typeof options!=="object"&&typeof options!=="function")return false;
        const alpha=options.alpha,space=options.colorSpace;
        if(space!==undefined&&!oneOf(str(space),["srgb","display-p3","srgb-linear","display-p3-linear"]))throw new T("Invalid color space");
        void options.desynchronized;void options.willReadFrequently;
        return alpha!==undefined&&!alpha;
    }
    class CanvasRenderingContext2D{
        reset(){const s=state(this);resize(s.el,"width",meta(s.el)[0]);state(this)}
        isContextLost(){state(this);return false}
        getContextAttributes(){return {alpha:!state(this).opaque,colorSpace:"srgb",colorType:"unorm8",toneMapping:{mode:"standard"},desynchronized:false,willReadFrequently:false}}
        createConicGradient(angle,x,y){
            state(this);const args=gradientArgs(arguments,3);
            return new CanvasGradient(key,args);
        }
        constructor(){const k=arguments[0],el=arguments[1],opaque=arguments[2];if(k!==key)throw new T("Illegal constructor");set(states,this,{__proto__:null,el,opaque})}
        get canvas(){return state(this).el}
        save(){const s=state(this);if(s.stack.length>=1024)quota();push(s.stack,{__proto__:null,...s.d})}
        restore(){const s=state(this),n=s.stack.length;if(n){s.d=s.stack[n-1];s.stack.length=n-1}}
        beginPath(){add(state(this),EMPTY)}
        moveTo(x,y){if(arguments.length<2)few();add(state(this),0,+x,+y)}
        lineTo(x,y){if(arguments.length<2)few();add(state(this),LINE,+x,+y)}
        quadraticCurveTo(a,b,x,y){
            if(arguments.length<4)throw new T("Expected four coordinates");
            add(state(this),QUAD,+a,+b,+x,+y);
        }
        bezierCurveTo(a,b,c,d,x,y){
            if(arguments.length<6)throw new T("Expected six coordinates");
            add(state(this),CUBIC,+a,+b,+c,+d,+x,+y);
        }
        closePath(){add(state(this),CLOSE)}
        rect(x,y,w,h){if(arguments.length<4)few();add(state(this),RECT,+x,+y,+w,+h)}
        arc(x,y,r,a,b,ccw=false){if(arguments.length<5)few();ellipse(state(this),+x,+y,+r,+r,0,+a,+b,ccw)}
        ellipse(x,y,rx,ry,angle,a,b,ccw=false){if(arguments.length<7)few();ellipse(state(this),+x,+y,+rx,+ry,+angle,+a,+b,ccw)}
        arcTo(x,y,x2,y2,r){
            if(arguments.length<5)few();
            const s=state(this);
            x=+x;y=+y;x2=+x2;y2=+y2;r=+r;
            if(!(finite(x)&&finite(y)&&finite(x2)&&finite(y2)&&finite(r)))return;
            if(r<0)fail("IndexSizeError");
            add(s,ARC_TO,x,y,x2,y2,r);
        }
        roundRect(x,y,w,h,radii=0){
            const s=state(this);
            if(arguments.length<4)throw new T("Missing rectangle dimensions");
            x=+x;y=+y;w=+w;h=+h;
            const r=fresh(),invalid=()=>{throw new P.RangeError("Invalid radius")};
            function radius(v){
                if(r.length===4)invalid();
                let u,t;
                if(v!=null&&(typeof v==="object"||typeof v==="function")){
                    u=+(v.x??0);t=+(v.y??0);
                }else u=t=+v;
                push(r,{__proto__:null,x:u,y:t});
            }
            const method=radii!=null&&(typeof radii==="object"||typeof radii==="function")?radii[P.iterator]:null;
            if(method==null)radius(radii);
            else{
                const values={__proto__:null,[P.iterator](){return P.reflectApply(method,radii,[])}};
                for(const value of values)radius(value);
            }
            const n=r.length;
            if(!n)invalid();
            if(!finite(x)||!finite(y)||!finite(w)||!finite(h))return;
            for(let i=0;i<n;i++){
                if(!finite(r[i].x)||!finite(r[i].y))return;
                if(r[i].x<0||r[i].y<0)invalid();
            }
            const a=r[0],b=n>1?r[1]:a,c=n>2?r[2]:a,d=n>3?r[3]:b;
            let k=1;
            function fit(size,sum){if(sum>0&&size/sum<k)k=size/sum}
            fit(P.abs(w),a.x+b.x);fit(P.abs(w),c.x+d.x);
            fit(P.abs(h),a.y+d.y);fit(P.abs(h),b.y+c.y);
            // Signed radii mirror the corners and preserve the winding direction.
            const sx=w<0?-k:k,sy=h<0?-k:k,q=1-0.5522847498307936;
            const right=x+w,bottom=y+h;
            add(s,0,x+sx*a.x,y);
            add(s,1,right-sx*b.x,y);
            add(s,3,right-q*sx*b.x,y,right,y+q*sy*b.y,right,y+sy*b.y);
            add(s,1,right,bottom-sy*c.y);
            add(s,3,right,bottom-q*sy*c.y,right-q*sx*c.x,bottom,right-sx*c.x,bottom);
            add(s,1,x+sx*d.x,bottom);
            add(s,3,x+q*sx*d.x,bottom,x,bottom-q*sy*d.y,x,bottom-sy*d.y);
            add(s,1,x,y+sy*a.y);
            add(s,3,x,y+q*sy*a.y,x+q*sx*a.x,y,x+sx*a.x,y);
            add(s,4);add(s,0,x,y);
        }
        fill(path,how){const s=state(this),even=rule(get(paths,path)?how:path);draw(s,FILL,geometry(s,path),even)}
        stroke(path){
            const s=state(this);
            if(path!==undefined&&!get(paths,path))throw new T("Expected Path2D");
            draw(s,STROKE,geometry(s,path),false);
        }
        isPointInPath(...args){return hit(state(this),FILL,args)}
        isPointInStroke(...args){return hit(state(this),STROKE,args)}
        createPattern(o,repeat){
            state(this);
            if(arguments.length<2||typeof repeat==="symbol")throw new T("Expected image and repetition");
            repeat=repeat===null?"repeat":str(repeat);
            if(repeat==="")repeat="repeat";
            if(repeat!=="repeat"&&repeat!=="repeat-x"&&repeat!=="repeat-y"&&repeat!=="no-repeat")fail("SyntaxError");
            const copy=bitmap("image",picture(o),null,null,false);
            return copy===null?null:new CanvasPattern(key,copy[0],repeat);
        }
        clip(path,how){
            const s=state(this),even=rule(get(paths,path)?how:path);
            s.d.clip=clip(s.d.clip,geometry(s,path),even);
        }
        fillRect(x,y,w,h){if(arguments.length<4)few();rectangle(state(this),FILL,x,y,w,h)}
        strokeRect(x,y,w,h){if(arguments.length<4)few();rectangle(state(this),STROKE,x,y,w,h)}
        clearRect(x,y,w,h){if(arguments.length<4)few();rectangle(state(this),CLEAR,x,y,w,h)}
        getLineDash(){
            const dash=state(this).d.dash,out=[];
            for(let i=0;i<dash.length;i++)def(out,i,{__proto__:null,value:dash[i],writable:true,enumerable:true,configurable:true});
            return out;
        }
        setLineDash(values){
            state(this);
            if(values===null||typeof values!=="object"&&typeof values!=="function")throw new T("Expected a sequence");
            const dash=fresh();
            let valid=true;
            for(const value of values){
                if(dash.length>=256)quota();
                const n=+value;
                if(n<0||!finite(n))valid=false;
                push(dash,n);
            }
            if(!valid)return;
            const n=dash.length;
            if(n%2)for(let i=0;i<n;i++)push(dash,dash[i]);
            if(dash.length>256)quota();
            state(this).d.dash=dash;
        }
        createLinearGradient(x,y,a,b){
            state(this);const args=gradientArgs(arguments,4);
            return new CanvasGradient(key,args);
        }
        createRadialGradient(x,y,r,a,b,t){
            state(this);const args=gradientArgs(arguments,6);
            if(args[2]<0||args[5]<0)fail("IndexSizeError");
            return new CanvasGradient(key,args);
        }
        transform(a,b,c,d,e,f){if(arguments.length<6)few();change(this,+a,+b,+c,+d,+e,+f)}
        setTransform(a,b,c,d,e,f){
            const n=arguments.length;
            if(n<2&&(a==null||typeof a==="object"||typeof a==="function")){const s=state(this),v=matrix(a,true);if(v)s.d.matrix=v;return}
            if(n<6)few();
            const m=bare([+a,+b,+c,+d,+e,+f]);if(allFinite(m))state(this).d.matrix=m;
        }
        getTransform(){
            const m=state(this).d.matrix;
            // From text, not an array: the array's iterator is one the page can replace.
            return P.matrix().create("matrix("+m[0]+","+m[1]+","+m[2]+","+m[3]+","+m[4]+","+m[5]+")");
        }
        resetTransform(){state(this).d.matrix=IDENTITY}
        translate(x,y){if(arguments.length<2)few();change(this,1,0,0,1,+x,+y)}
        scale(x,y){if(arguments.length<2)few();change(this,+x,0,0,+y,0,0)}
        rotate(t){if(!arguments.length)few();t=+t;const c=P.cos(t),s=P.sin(t);change(this,c,s,-s,c,0,0)}
        fillText(value,x,y,width){if(arguments.length<3)few();text(state(this),value,+x,+y,FILL,width===undefined?width:+width)}
        strokeText(value,x,y,width){if(arguments.length<3)few();text(state(this),value,+x,+y,STROKE,width===undefined?width:+width)}
        measureText(value){if(!arguments.length)few();return text(state(this),value,0,0)}
        drawImage(image,...args){
            const n=args.length,box=fresh();
            if(n!==2&&n!==4&&n!==8)throw new T("Expected 3, 5 or 9 arguments");
            const s=state(this),from=picture(image);
            for(let i=0;i<n;i++)box[i]=+args[i];
            if(allFinite(box))draw(s,IMAGE,undefined,false,{__proto__:null,image:box},from);
        }
        createImageData(w,h){
            state(this);
            if(arguments.length<2){
                const o=image(w);
                return new ImageData(o.width,o.height);
            }
            return new ImageData(P.abs(long(w)),P.abs(long(h)));
        }
        getImageData(x,y,w,h){
            if(arguments.length<4)few();
            x=long(x);y=long(y);w=long(w);h=long(h);
            const s=state(this);
            if(w<0){x+=w;w=-w}if(h<0){y+=h;h=-h}
            dimensions(w,h);
            return new ImageData(pixels(s.el,x,y,w,h),w,h);
        }
        putImageData(data,x,y){
            if(arguments.length<3)few();
            data=image(data);
            if(arguments.length>3&&arguments.length<7)throw new T("Invalid putImageData arguments");
            const el=state(this).el;
            x=long(x);y=long(y);
            const width=data.width,height=data.height;
            if(arguments.length===3)return pixels(el,x,y,width,height,data.data);
            let left=long(arguments[3]),top=long(arguments[4]),w=long(arguments[5]),h=long(arguments[6]);
            if(w<0){left+=w;w=-w}
            if(h<0){top+=h;h=-h}
            const right=left+w>width?width:left+w,bottom=top+h>height?height:top+h;
            if(left<0)left=0;
            if(top<0)top=0;
            if(left>=right||top>=bottom)return;
            pixels(el,x,y,width,height,data.data,left,top,right,bottom);
        }
    }
    const options={__proto__:null,lineCap:["butt","round","square"],lineJoin:["miter","bevel","round"],
        direction:["inherit","ltr","rtl"],fontKerning:["auto","normal","none"],
        fontStretch:["ultra-condensed","extra-condensed","condensed","semi-condensed","normal","semi-expanded","expanded","extra-expanded","ultra-expanded"],
        fontVariantCaps:["normal","small-caps","all-small-caps","petite-caps","all-petite-caps","unicase","titling-caps"],
        textRendering:["auto","optimizeSpeed","optimizeLegibility","geometricPrecision"],
        globalCompositeOperation:["source-over","source-in","source-out","source-atop","destination-over","destination-in","destination-out","destination-atop",
            "lighter","copy","clear","xor","multiply","screen","overlay","darken","lighten","color-dodge","color-burn","hard-light","soft-light","difference","exclusion",
            "hue","saturation","color","luminosity"],imageSmoothingQuality:["low","medium","high"],
        textAlign:["start","end","left","right","center"],
        textBaseline:["top","middle","bottom","alphabetic","hanging","ideographic"]};
    // A colour as the state keeps it: what depends on the element is the colour that it has now.
    function colour(s,value){
        value=str(value);
        const known=valid(value,false,get(owners,s.el)?null:s.el);
        return known===true?value:known===false?undefined:known;
    }
    const plain=["filter","shadowBlur","shadowOffsetX","shadowOffsetY","shadowColor","wordSpacing","letterSpacing","fillStyle","strokeStyle","font","globalAlpha","lineWidth","miterLimit","lineDashOffset","imageSmoothingEnabled"];
    const listed=P.keys(options);
    for(let i=0;i<plain.length+listed.length;i++){
        const name=i<plain.length?plain[i]:listed[i-plain.length];
        def(CanvasRenderingContext2D.prototype,name,{__proto__:null,configurable:true,get(){
            const v=state(this).d[name];
            return typeof v==="string"&&(name==="fillStyle"||name==="strokeStyle"||name==="shadowColor")?valid(v,"text"):v;
        },set(value){
            const s=state(this);
            if(options[name]){value=str(value);if(!oneOf(value,options[name]))return}
            else if(name==="imageSmoothingEnabled")value=!!value;
            else if(name==="filter"){value=str(value);if(!valid(value,true))return}
            else if(name==="shadowColor"){value=colour(s,value);if(value===undefined)return}
            else if(name==="wordSpacing"||name==="letterSpacing"){
                value=P.toLower(str(value));
                const parts=value.length<=32?P.regexpExec(LENGTH,value):null;
                if(!parts)return;
                value=+parts[1]+parts[2];
            }
            else if(name==="shadowOffsetX"||name==="shadowOffsetY"||name==="shadowBlur"){
                value=+value;if(!finite(value)||(name==="shadowBlur"&&value<0))return;
            }
            else if(name==="font"){value=fontOf(str(value),get(owners,s.el)?undefined:s.el);if(value===undefined)return}
            else if(name==="fillStyle"||name==="strokeStyle"){
                if(!get(gradients,value)&&!get(patterns,value)){value=colour(s,value);if(value===undefined)return}
            }
            else {
                value=+value;
                if(!finite(value)||(name==="globalAlpha"?(value<0||value>1):name!=="lineDashOffset"&&value<=0))return;
            }
            s.d[name]=value;
        }});
    }
    class OffscreenCanvasRenderingContext2D{
        constructor(){const k=arguments[0],el=arguments[1],opaque=arguments[2];if(k!==key)throw new T("Illegal constructor");set(states,this,{__proto__:null,el,opaque})}
        get canvas(){return get(owners,state(this).el)}
    }
    P.include(OffscreenCanvasRenderingContext2D.prototype,CanvasRenderingContext2D.prototype);
    // Only a canvas of the document has elements that can have the focus (CanvasUserInterface).
    def(CanvasRenderingContext2D.prototype,"drawFocusIfNeeded",{__proto__:null,writable:true,configurable:true,
        value:function drawFocusIfNeeded(element){
            if(!arguments.length)few();
            const s=state(this),path=arguments.length>1?element:null;
            if(path){
                if(!get(paths,path))throw new T("Expected Path2D");
                element=arguments[1];
            }
            if(!P.matches(element,":focus")||element===s.el||!P.containsNode(s.el,element))return;
            const d=s.d,ring=defaults(),area=geometry(s,path);
            ring.clip=d.clip;ring.strokeStyle="#005fcc";ring.lineWidth=2;
            s.d=ring;draw(s,STROKE,area,false);s.d=d;
        }});
    // The element behind an OffscreenCanvas; `null` once that was transferred.
    function surface(o,gone=false){
        const el=get(backing,o);
        if(el===undefined)throw new T("Illegal invocation");
        if(el===null&&!gone)fail("InvalidStateError");
        return el;
    }
    function resize(el,k,n){
        const w=k==="width"?n:meta(el)[0],h=k==="height"?n:meta(el)[1];
        if(w>16384||h>16384||w*h>33554432)quota();
        P.attribute(el,k,n);
    }
    function offscreenSize(value){
        const n=+value;
        if(!finite(n)||n<=-1||n>=4294967296)throw new T("Invalid canvas dimension");
        return n>>>0;
    }
    class OffscreenCanvas{
        constructor(width,height){
            let el;
            if(width===key)el=height;
            else{
                const w=offscreenSize(width),h=offscreenSize(height);
                if(w>16384||h>16384||w*h>33554432)quota();
                el=P.canvasElement();P.attribute(el,"width",w);P.attribute(el,"height",h);
            }
            set(backing,this,el);set(owners,el,this);
        }
        get width(){const el=surface(this,true);return el?meta(el)[0]:0}
        get height(){const el=surface(this,true);return el?meta(el)[1]:0}
        set width(n){resize(surface(this),"width",offscreenSize(n))}
        set height(n){resize(surface(this),"height",offscreenSize(n))}
        getContext(type,options=undefined){
            if(!arguments.length)few();
            const el=surface(this);
            type=str(type);
            if(!oneOf(type,["2d","bitmaprenderer","webgl","webgl2","webgpu"]))throw new T("Invalid context type");
            if(type!=="2d")return null;
            if(!get(contexts,el)){
                const o=opaque(options);
                if(!get(contexts,el)){set(contexts,el,new OffscreenCanvasRenderingContext2D(key,el,o));state(get(contexts,el))}
            }
            return get(contexts,el);
        }
        transferToImageBitmap(){
            const el=surface(this);
            if(!get(contexts,el))fail("InvalidStateError");
            const s=state(get(contexts,el)),r=bitmap("image",el,null,null,false);
            if(r===null)fail("InvalidStateError");
            const copy=new ImageBitmap(key,r);
            // The canvas gets a new bitmap, but the state of the context stays.
            resize(el,"width",r[1]);s.epoch=epochOf(el);
            if(s.opaque)blacken(s);
            return copy;
        }
        async convertToBlob(){
            const data=pixels(surface(this),true);
            if(!data)fail("IndexSizeError");
            return new BlobCtor([data],{__proto__:null,type:"image/png"});
        }
    }
    expose(CP,"transferControlToOffscreen",{__proto__:null,value:function(){
        meta(this);
        if(get(contexts,this)||get(owners,this))fail("InvalidStateError");
        const o=new OffscreenCanvas(key,this);
        set(placed,this,true);
        return o;
    },writable:true,configurable:true});
    const sizes=["width","height"];
    for(let i=0;i<2;i++){
        const k=sizes[i];
        expose(CP,k,{__proto__:null,configurable:true,get(){return meta(this)[i]},set(n){if(get(owners,this))fail("InvalidStateError");this.setAttribute(k,n>>>0)}});
    }
    expose(CP,"getContext",{__proto__:null,value:function(type,options=undefined){
        if(!arguments.length)few();
        meta(this);
        if(get(owners,this))fail("InvalidStateError");
        if(str(type)!=="2d")return null;
        if(!get(contexts,this)){
            const o=opaque(options);
            if(!get(contexts,this)){set(contexts,this,new CanvasRenderingContext2D(key,this,o));state(get(contexts,this))}
        }
        return get(contexts,this);
    },writable:true,configurable:true});
    expose(CP,"toDataURL",{__proto__:null,value:function(){return pixels(this)},writable:true,configurable:true});
    expose(CP,"toBlob",{__proto__:null,configurable:true,writable:true,value:function(callback){
        if(typeof callback!=="function")throw new T("Missing callback");
        const data=pixels(this,true);
        queue(()=>{let blob=null;if(data)try{blob=new BlobCtor([data],{type:"image/png"})}catch{}callback(blob)});
    }});
    const drawing=["moveTo","lineTo","closePath","quadraticCurveTo","bezierCurveTo","arc","arcTo","ellipse","rect","roundRect"];
    for(let i=0;i<drawing.length;i++)
        def(Path2D.prototype,drawing[i],{__proto__:null,value:CanvasRenderingContext2D.prototype[drawing[i]],writable:true,configurable:true});
    P.clones.ImageData=ImageData;
    P.clones.imageOf=images;
    // What structured clones do with bitmaps and canvases (navigation/clone.js).
    P.clones.canvasOf=(o,moved)=>{
        const b=get(bitmaps,o);
        if(b)return ["ImageBitmap",b[0],b[1],b[2]];
        const el=get(backing,o);
        if(el===undefined)return null;
        if(!el||!moved)throw new E("An OffscreenCanvas can only be transferred","DataCloneError");
        return ["OffscreenCanvas",meta(el)[0],meta(el)[1]];
    };
    P.clones.bitmapFrom=(handle,w,h)=>new ImageBitmap(key,[handle,w,h]);
    P.clones.OffscreenCanvas=OffscreenCanvas;
    // Whether `o` can be transferred; throws if it can no longer be.
    P.clones.movable=o=>{
        const b=get(bitmaps,o),el=get(backing,o);
        if(!b&&el===undefined)return false;
        if(b?!b[1]:!el||get(placed,el))throw new E("The object cannot be transferred","DataCloneError");
        if(el&&get(contexts,el))fail("InvalidStateError");
        return true;
    };
    P.clones.move=o=>{
        const b=get(bitmaps,o);
        if(b){bitmap("close",b[0]);b[1]=b[2]=0}
        else set(backing,o,null);
    };
    const ctors=[OffscreenCanvas,OffscreenCanvasRenderingContext2D,CanvasRenderingContext2D,ImageData,CanvasGradient,Path2D,CanvasPattern,ImageBitmap,createImageBitmap,TextMetrics];
    const names=["OffscreenCanvas","OffscreenCanvasRenderingContext2D","CanvasRenderingContext2D","ImageData","CanvasGradient","Path2D","CanvasPattern","ImageBitmap","createImageBitmap","TextMetrics"];
    for(let i=0;i<ctors.length;i++)
        expose(P.global,names[i],{__proto__:null,value:ctors[i],configurable:true,writable:true});
})
