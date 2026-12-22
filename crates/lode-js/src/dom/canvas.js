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
(function(P,expose,meta,valid,paint,pixels,svgPath,bitmap){
    "use strict";
    const def=P.defineProperty, stringify=P.stringify;
    const E=P.DOMException,T=P.TypeError, str=P.String, finite=P.isFinite, pi=P.PI;
    const get=P.weakMapGet,set=P.weakMapSet;
    const contexts=new P.WeakMap(),states=new P.WeakMap(),gradients=new P.WeakMap(),key={};
    const Clamped=P.Uint8ClampedArray, CP=P.HTMLCanvasElementPrototype;
    const paths=new P.WeakMap(),patterns=new P.WeakMap(),bitmaps=new P.WeakMap(),BlobCtor=P.Blob;
    const parse=P.parse,blobBuffer=P.blobArrayBuffer;
    // Call time only: the fallback (a context without an event loop) reads `Promise` then.
    const queue=P.queueMicrotask??(f=>Promise.resolve().then(f));
    const bare=a=>P.setPrototypeOf(a,null), fresh=()=>bare([]), push=(a,v)=>{a[a.length]=v;};
    const allFinite=a=>{for(let i=0;i<a.length;i++)if(!finite(a[i]))return false;return true;};
    const oneOf=(v,a)=>{for(let i=0;i<a.length;i++)if(a[i]===v)return true;return false;};
    const NONE=P.freeze({__proto__:null});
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
    function source(o){return get(bitmaps,o)?.[0]??get(backing,o)??o}
    class ImageBitmap{
        constructor(t,record){if(t!==key)throw new T("Illegal constructor");set(bitmaps,this,record)}
        get width(){return get(bitmaps,this)[1]}
        get height(){return get(bitmaps,this)[2]}
        close(){
            const r=get(bitmaps,this);bitmap("close",r[0]);r[1]=r[2]=0;
        }
    }
    async function createImageBitmap(o,...args){
        if(args.length>5||args.length===2||args.length===3)throw new T("Invalid crop");
        const crop=args.length>=4,options=(args.length>(crop?4:0)?args[crop?4:0]:undefined)??NONE;
        const box=fresh();
        for(let i=0;i<4;i++)box[i]=crop?args[i]|0:0;
        if(typeof options!=="object"&&typeof options!=="function")throw new T("Invalid bitmap options");
        function dimension(value){
            if(value===undefined)return 0;
            const n=+value;
            if(!finite(n)||n<=-1||n>=4294967296)throw new T("Invalid bitmap dimension");
            const size=n>>>0;
            if(!size)throw new P.RangeError("Empty bitmap");
            return size;
        }
        const h=dimension(options.resizeHeight),w=dimension(options.resizeWidth);
        const call=(...head)=>{
            const a=bare(head);
            push(a,crop);
            for(let i=0;i<4;i++)push(a,box[i]);
            push(a,w);push(a,h);
            return P.reflectApply(bitmap,undefined,a);
        };
        let r;
        if(o instanceof ImageData)r=call("pixels",o.data,o.width,o.height);
        else if(o instanceof BlobCtor)r=call("blob",await blobBuffer(o),o.type,null);
        else r=call("image",source(o),null,null);
        return new ImageBitmap(key,r);
    }
    class CanvasPattern{
        constructor(t,src,repeat){
            if(t!==key)throw new T("Illegal constructor");
            set(patterns,this,{__proto__:null,src,repeat,matrix:matrix()});
        }
        setTransform(t){get(patterns,this).matrix=matrix(t)}
    }
    // The commands of `path` with their points transformed by `m`.
    function mapped(path,m){
        const out=fresh();
        for(let i=0;i<path.length;i++){
            const c=path[i],v=fresh();
            push(v,c[0]);
            for(let j=1;j<c.length;j+=2){const q=point(m,c[j],c[j+1]);push(v,q[0]);push(v,q[1]);}
            push(out,v);
        }
        return out;
    }
    function geometry(s,path){
        if(!get(paths,path))return s.path;
        return mapped(get(paths,path).path,s.d.matrix);
    }
    class Path2D{
        constructor(input){
            const s={__proto__:null,path:fresh(),d:defaults()};set(paths,this,s);
            const original=get(paths,input);
            if(original){
                const cmds=original.path;
                for(let i=0;i<cmds.length;i++)addList(s,cmds[i][0],cmds[i],1);
            }else if(input!==undefined){
                if(typeof input==="symbol")throw new T("Invalid path string");
                const value=str(input);
                if(!P.trim(value))return;
                const cmds=parse(svgPath(value));
                for(let i=0;i<cmds.length;i++)addList(s,cmds[i][0],cmds[i],1);
            }
        }
        addPath(p,t){
            const s=get(paths,this),from=get(paths,p);
            if(!from)throw new T("Expected Path2D");
            if(from.path.length+s.path.length>8192)quota();
            const cmds=mapped(from.path,matrix(t));
            for(let i=0;i<cmds.length;i++)addList(s,cmds[i][0],cmds[i],1);
        }
    }
    function hit(s,op,args){
        const skip=args.length&&get(paths,args[0])?1:0, p=skip?args[0]:null;
        const x=+(args.length>skip?args[skip]:undefined),y=+(args.length>skip+1?args[skip+1]:undefined);
        if(!finite(x)||!finite(y))return false;
        // `args` is the caller's rest array: read only its own elements.
        const rule=args.length>skip+2?args[skip+2]:undefined;
        return draw(s,op,geometry(s,p),rule??"nonzero",{__proto__:null,hit:bare([x,y])});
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
            def(this,"colorSpace",{__proto__:null,value:"srgb"});
            def(this,"pixelFormat",{__proto__:null,value:"rgba-unorm8"});
            def(this,"width",{__proto__:null,value:width});def(this,"height",{__proto__:null,value:height});
            def(this,"data",{__proto__:null,value:data??new Clamped(width*height*4)});
        }
    }
    function defaults(){
        return {__proto__:null,fillStyle:"#000000",strokeStyle:"#000000",lineWidth:1,lineCap:"butt",lineJoin:"miter",
            miterLimit:10,lineDashOffset:0,dash:fresh(),globalAlpha:1,globalCompositeOperation:"source-over",
            shadowColor:"rgba(0, 0, 0, 0)",shadowBlur:0,shadowOffsetX:0,shadowOffsetY:0,filter:"none",
            letterSpacing:"0px",wordSpacing:"0px",direction:"inherit",fontKerning:"auto",fontStretch:"normal",fontVariantCaps:"normal",textRendering:"auto",
            font:"10px sans-serif",textAlign:"start",textBaseline:"alphabetic",matrix:bare([1,0,0,1,0,0]),clips:fresh()};
    }
    function state(o){
        if(get(paths,o))return get(paths,o);
        const s=get(states,o);if(!s)throw new T("Illegal invocation");
        const epoch=meta(s.el)[2];
        if(epoch!==s.epoch){s.epoch=epoch;s.d=defaults();s.stack=fresh();s.path=fresh();s.at=s.first=null}
        return s;
    }
    class CanvasGradient{
        constructor(k,args,matrix){
            if(k!==key)throw new T("Illegal constructor");
            set(gradients,this,{__proto__:null,args,matrix,stops:fresh()});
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
    function point(m,x,y){return bare([m[0]*x+m[2]*y+m[4],m[1]*x+m[3]*y+m[5]])}
    function add(s,op,...p){addList(s,op,p,0)}
    // Adds command `op` with the coordinates p[from], p[from + 1], ...
    function addList(s,op,p,from){
        if(s.path.length>=8192)quota();
        for(let i=from;i<p.length;i++)if(!finite(p[i]))return;
        const cmd=fresh();push(cmd,op);
        for(let i=from;i<p.length;i+=2){const q=point(s.d.matrix,p[i],p[i+1]);push(cmd,q[0]);push(cmd,q[1]);}
        push(s.path,cmd);
        if(op===4)s.at=s.first;
        else {s.at=bare([p[p.length-2],p[p.length-1]]);if(!op)s.first=s.at}
    }
    function curve(s,op,coords){
        if(!allFinite(coords))return;
        if(!s.at){
            if(s.path.length>=8191)quota();
            add(s,0,coords[0],coords[1]);
        }
        addList(s,op,coords,0);
    }
    function rect(s,x,y,w,h){
        add(s,0,x,y);add(s,1,x+w,y);add(s,1,x+w,y+h);add(s,1,x,y+h);add(s,4);
    }
    function ellipse(s,x,y,rx,ry,angle,start,end,ccw){
        if(rx<0||ry<0)fail("IndexSizeError");
        if(!(finite(x)&&finite(y)&&finite(rx)&&finite(ry)&&finite(angle)&&finite(start)&&finite(end)))return;
        const tau=2*pi, c=Math.cos(angle),sn=Math.sin(angle);
        let delta=end-start;
        if(ccw)delta=delta<=-tau?-tau:delta>0?(delta%tau-tau)%tau:delta;
        else delta=delta>=tau?tau:delta<0?(delta%tau+tau)%tau:delta;
        const count=Math.min(512,Math.max(1,Math.ceil(Math.abs(delta)*Math.sqrt(Math.max(rx,ry,1)*2))));
        for(let i=0;i<=count;i++){
            const t=start+delta*i/count,a=rx*Math.cos(t),b=ry*Math.sin(t);
            add(s,s.at?1:0,x+c*a-sn*b,y+sn*a+c*b);
        }
    }
    // The payload and everything in it have no prototype: `stringify` reads `toJSON` of each object.
    function draw(s,op,path,rule,more=undefined,source=undefined){
        if(more===undefined)more={__proto__:null};
        const d=s.d,style=op==="stroke"?d.strokeStyle:d.fillStyle;
        const pattern=(op==="fill"||op==="stroke")&&!more.hit?get(patterns,style):null;
        if(pattern){source=pattern.src;more.pattern=pattern.matrix;more.repeat=pattern.repeat}
        return paint(s.el,stringify({__proto__:null,op,path,rule,style:pattern?null:get(gradients,style)??style,matrix:d.matrix,clips:d.clips,
            lineWidth:d.lineWidth,lineDashOffset:d.lineDashOffset,dash:d.dash,lineCap:d.lineCap,lineJoin:d.lineJoin,
            miterLimit:d.miterLimit,alpha:d.globalAlpha,filter:d.filter,sx:d.shadowOffsetX,sy:d.shadowOffsetY,
            blur:d.shadowBlur,shadow:d.shadowColor,size:+(P.regexpExec(/([\d.]+)px/i,d.font)?.[1]??10),...more}),source);
    }
    function rectangle(o,op,x,y,w,h){
        const s=state(o),temp={__proto__:null,d:s.d,path:fresh()};
        rect(temp,+x,+y,+w,+h);draw(s,op,temp.path);
    }
    function unquoted(s){
        let r="";
        for(let i=0;i<s.length;i++)if(s[i]!=="'"&&s[i]!=='"')r+=s[i];
        return r;
    }
    function text(s,value,x,y,op){
        const d=s.d,font=d.font,match=P.regexpExec(/([\d.]+)px\s+(.+)/i,font);
        const info={__proto__:null,text:str(value),size:match?+match[1]:10,family:match?unquoted(match[2]):"sans-serif",
            letter:parseFloat(d.letterSpacing),word:parseFloat(d.wordSpacing),kerning:d.fontKerning,rtl:d.direction==="rtl",
            stretch:d.fontStretch,caps:d.fontVariantCaps,render:d.textRendering,bold:!!P.regexpExec(/bold|[6-9]00/,font),italic:!!P.regexpExec(/italic|oblique/,font)};
        const r=paint(s.el,stringify({__proto__:null,...info,op:"measure"}));
        const width=r[0],ascent=r[1],descent=r[2],align=d.textAlign;
        const dx=align==="center"?width/2:align==="right"||align===(info.rtl?"start":"end")?width:0;
        const dy=d.textBaseline==="top"?ascent:d.textBaseline==="hanging"?ascent*.8:d.textBaseline==="middle"?(ascent-descent)/2:
            d.textBaseline==="bottom"||d.textBaseline==="ideographic"?-descent:0;
        if(op==="measure")return new TextMetrics(key,{__proto__:null,width,actualBoundingBoxLeft:dx-r[3],actualBoundingBoxRight:r[4]-dx,
            actualBoundingBoxAscent:-r[5]-dy,actualBoundingBoxDescent:r[6]+dy,fontBoundingBoxAscent:ascent-dy,
            fontBoundingBoxDescent:descent+dy,emHeightAscent:info.size*.8-dy,emHeightDescent:info.size*.2+dy,
            hangingBaseline:ascent*.8-dy,alphabeticBaseline:-dy,ideographicBaseline:-descent-dy});
        draw(s,op,fresh(),null,{__proto__:null,...info,x:x-dx,y:y+dy});
    }
    class TextMetrics{
        constructor(k,r){
            if(k!==key)throw new T("Illegal constructor");
            const keys=P.keys(r);
            for(let i=0;i<keys.length;i++)def(this,keys[i],{__proto__:null,value:r[keys[i]],enumerable:true});
        }
    }
    function gradientArgs(input,n){
        if(input.length<n)throw new T("Missing gradient coordinate");
        const values=fresh();
        for(let i=0;i<n;i++){
            values[i]=+input[i];
            if(!finite(values[i]))throw new T("Non-finite argument");
        }
        return values;
    }
    class CanvasRenderingContext2D{
        reset(){const s=state(this);resize(s.el,"width",meta(s.el)[0]);state(this)}
        isContextLost(){state(this);return false}
        getContextAttributes(){state(this);return {alpha:true,colorSpace:"srgb",colorType:"unorm8",desynchronized:false,willReadFrequently:false}}
        createConicGradient(angle,x,y){
            const s=state(this),args=gradientArgs(arguments,3);
            return new CanvasGradient(key,args,s.d.matrix);
        }
        constructor(k,el){if(k!==key)throw new T("Illegal constructor");set(states,this,{__proto__:null,el})}
        get canvas(){return state(this).el}
        save(){const s=state(this);if(s.stack.length>=64)quota();push(s.stack,{__proto__:null,...s.d})}
        restore(){const s=state(this),n=s.stack.length;if(n){s.d=s.stack[n-1];s.stack.length=n-1}}
        beginPath(){const s=state(this);s.path=fresh();s.at=s.first=null}
        moveTo(x,y){add(state(this),0,+x,+y)}
        lineTo(x,y){const s=state(this);add(s,s.at?1:0,+x,+y)}
        quadraticCurveTo(a,b,x,y){
            if(arguments.length<4)throw new T("Expected four coordinates");
            curve(state(this),2,bare([+a,+b,+x,+y]));
        }
        bezierCurveTo(a,b,c,d,x,y){
            if(arguments.length<6)throw new T("Expected six coordinates");
            curve(state(this),3,bare([+a,+b,+c,+d,+x,+y]));
        }
        closePath(){const s=state(this);if(s.at)add(s,4)}
        rect(x,y,w,h){rect(state(this),+x,+y,+w,+h)}
        arc(x,y,r,a,b,ccw=false){ellipse(state(this),+x,+y,+r,+r,0,+a,+b,ccw)}
        ellipse(x,y,rx,ry,angle,a,b,ccw=false){ellipse(state(this),+x,+y,+rx,+ry,+angle,+a,+b,ccw)}
        arcTo(x,y,x2,y2,r){
            const s=state(this);
            x=+x;y=+y;r=+r;
            if(r<0)fail("IndexSizeError");
            if(!s.at){add(s,0,x,y);return}
            let a=s.at[0]-x,b=s.at[1]-y,c=x2-x,d=y2-y;
            const p=Math.hypot(a,b),q=Math.hypot(c,d);
            if(!p||!q||!r||Math.abs(a*d-b*c)<1e-8){add(s,1,x,y);return}
            a/=p;b/=p;c/=q;d/=q;
            const half=Math.acos(Math.max(-1,Math.min(1,a*c+b*d)))/2;
            const t=r/Math.tan(half),k=r/Math.sin(half)/Math.hypot(a+c,b+d);
            const u=(a+c)*k,v=(b+d)*k;
            ellipse(s,x+u,y+v,r,r,0,Math.atan2(b*t-v,a*t-u),Math.atan2(d*t-v,c*t-u),a*d-b*c>0);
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
        fill(path,rule="nonzero"){const s=state(this);draw(s,"fill",geometry(s,path),typeof path==="string"?path:rule)}
        stroke(path){const s=state(this);draw(s,"stroke",geometry(s,path))}
        isPointInPath(...args){return hit(state(this),"fill",args)}
        isPointInStroke(...args){return hit(state(this),"stroke",args)}
        createPattern(o,repeat){
            state(this);
            if(arguments.length<2||typeof repeat==="symbol")throw new T("Expected image and repetition");
            repeat=repeat===null?"repeat":str(repeat);
            if(repeat==="")repeat="repeat";
            if(repeat!=="repeat"&&repeat!=="repeat-x"&&repeat!=="repeat-y"&&repeat!=="no-repeat")fail("SyntaxError");
            const copy=bitmap("image",source(o),null,null,false)[0];
            return new CanvasPattern(key,copy,repeat);
        }
        clip(path,rule="nonzero"){
            const s=state(this);
            if(s.d.clips.length>=32)quota();
            // A new list: a saved state keeps the clips it had.
            const old=s.d.clips,clips=fresh(),g=geometry(s,path),copy=fresh();
            for(let i=0;i<old.length;i++)clips[i]=old[i];
            for(let i=0;i<g.length;i++)copy[i]=g[i];
            push(clips,bare([copy,typeof path==="string"?path:rule]));
            s.d.clips=clips;
        }
        fillRect(x,y,w,h){rectangle(this,"fill",x,y,w,h)}
        strokeRect(x,y,w,h){rectangle(this,"stroke",x,y,w,h)}
        clearRect(x,y,w,h){rectangle(this,"clear",x,y,w,h)}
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
            const s=state(this),args=gradientArgs(arguments,4);
            return new CanvasGradient(key,args,s.d.matrix);
        }
        createRadialGradient(x,y,r,a,b,t){
            const s=state(this),args=gradientArgs(arguments,6);
            if(args[2]<0||args[5]<0)fail("IndexSizeError");
            return new CanvasGradient(key,args,s.d.matrix);
        }
        transform(a,b,c,d,e,f){
            const t=state(this).d.matrix,i=t[0],j=t[1],k=t[2],l=t[3],m=t[4],n=t[5];
            this.setTransform(i*a+k*b,j*a+l*b,i*c+k*d,j*c+l*d,i*e+k*f+m,j*e+l*f+n);
        }
        setTransform(a=1,b=0,c=0,d=1,e=0,f=0){
            if(typeof a==="object"&&a!==null){const s=state(this),v=matrix(a,true);if(v)s.d.matrix=v;return}
            const m=bare([+a,+b,+c,+d,+e,+f]);if(allFinite(m))state(this).d.matrix=m;
        }
        getTransform(){
            const m=state(this).d.matrix;
            // From text, not an array: the array's iterator is one the page can replace.
            return P.matrix().create("matrix("+m[0]+","+m[1]+","+m[2]+","+m[3]+","+m[4]+","+m[5]+")");
        }
        resetTransform(){this.setTransform()}
        translate(x,y){this.transform(1,0,0,1,x,y)}
        scale(x,y){this.transform(x,0,0,y,0,0)}
        rotate(t){const c=Math.cos(t),s=Math.sin(t);this.transform(c,s,-s,c,0,0)}
        fillText(value,x,y){text(state(this),value,+x,+y,"fill")}
        strokeText(value,x,y){text(state(this),value,+x,+y,"stroke")}
        measureText(value){return text(state(this),value,0,0,"measure")}
        drawImage(image,...args){
            const n=args.length,box=fresh();
            if(n!==2&&n!==4&&n!==8)throw new T("Expected 3, 5 or 9 arguments");
            for(let i=0;i<n;i++)box[i]=Number(args[i]);
            draw(state(this),"image",fresh(),null,{__proto__:null,image:box},source(image));
        }
        createImageData(w,h){
            state(this);
            if(arguments.length<2){
                if(!(w instanceof ImageData))throw new T("Expected ImageData");
                return new ImageData(w.width,w.height);
            }
            return new ImageData(P.abs(w|0),P.abs(h|0));
        }
        getImageData(x,y,w,h){
            x|=0;y|=0;w|=0;h|=0;
            if(w<0){x+=w;w=-w}if(h<0){y+=h;h=-h}
            dimensions(w,h);
            return new ImageData(pixels(state(this).el,x,y,w,h),w,h);
        }
        putImageData(data,x,y){
            if(!(data instanceof ImageData))throw new T("Expected ImageData");
            if(arguments.length<3||arguments.length>3&&arguments.length<7)throw new T("Invalid putImageData arguments");
            const el=state(this).el;
            x|=0;y|=0;
            const width=data.width,height=data.height;
            if(arguments.length===3)return pixels(el,x,y,width,height,data.data);
            let left=arguments[3]|0,top=arguments[4]|0,w=arguments[5]|0,h=arguments[6]|0;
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
        globalCompositeOperation:["source-over"],textAlign:["start","end","left","right","center"],
        textBaseline:["top","middle","bottom","alphabetic","hanging","ideographic"]};
    const plain=["filter","shadowBlur","shadowOffsetX","shadowOffsetY","shadowColor","wordSpacing","letterSpacing","fillStyle","strokeStyle","font","globalAlpha","lineWidth","miterLimit","lineDashOffset"];
    const listed=P.keys(options);
    for(let i=0;i<plain.length+listed.length;i++){
        const name=i<plain.length?plain[i]:listed[i-plain.length];
        def(CanvasRenderingContext2D.prototype,name,{__proto__:null,configurable:true,get(){return state(this).d[name]},set(value){
            if(options[name]){if(!oneOf(value,options[name]))return}
            else if(name==="filter"){value=str(value);if(!valid(value,true))return}
            else if(name==="shadowColor"){value=str(value);if(!valid(value))return}
            else if(name==="wordSpacing"||name==="letterSpacing"){
                value=str(value);if(value.length>32||!P.regexpExec(/^[+-]?(?:\d*\.)?\d+px$/,value))return;
            }
            else if(name==="shadowOffsetX"||name==="shadowOffsetY"||name==="shadowBlur"){
                value=+value;if(!finite(value)||(name==="shadowBlur"&&value<0))return;
            }
            else if(name==="font"){value=str(value);if(value.length>1024||P.regexpExec(/[\d]px\s+/i,value)===null)return}
            else if(name==="fillStyle"||name==="strokeStyle"){if(!get(gradients,value)&&!get(patterns,value)&&!valid(value))return}
            else {
                value=+value;
                if(!finite(value)||(name==="globalAlpha"?(value<0||value>1):name!=="lineDashOffset"&&value<=0))return;
            }
            state(this).d[name]=value;
        }});
    }
    class OffscreenCanvasRenderingContext2D extends CanvasRenderingContext2D{
        get canvas(){return get(owners,state(this).el)}
    }
    function surface(o){const el=get(backing,o);if(!el)throw new T("Illegal invocation");return el}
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
        get width(){return meta(surface(this))[0]}
        get height(){return meta(surface(this))[1]}
        set width(n){resize(surface(this),"width",offscreenSize(n))}
        set height(n){resize(surface(this),"height",offscreenSize(n))}
        getContext(type){
            const el=surface(this);
            if(type!=="2d")return null;
            if(!get(contexts,el))set(contexts,el,new OffscreenCanvasRenderingContext2D(key,el));
            return get(contexts,el);
        }
        transferToImageBitmap(){
            const el=surface(this);
            if(!get(contexts,el))fail("InvalidStateError");
            const copy=new ImageBitmap(key,bitmap("image",el,null,null,false));
            P.attribute(el,"width",meta(el)[0]);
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
        return new OffscreenCanvas(key,this);
    },writable:true,configurable:true});
    const sizes=["width","height"];
    for(let i=0;i<2;i++){
        const k=sizes[i];
        expose(CP,k,{__proto__:null,configurable:true,get(){return meta(this)[i]},set(n){if(get(owners,this))fail("InvalidStateError");this.setAttribute(k,n>>>0)}});
    }
    expose(CP,"getContext",{__proto__:null,value:function(type){
        if(get(owners,this))fail("InvalidStateError");
        if(type!=="2d")return null;
        if(!get(contexts,this))set(contexts,this,new CanvasRenderingContext2D(key,this));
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
    const ctors=[OffscreenCanvas,OffscreenCanvasRenderingContext2D,CanvasRenderingContext2D,ImageData,CanvasGradient,Path2D,CanvasPattern,ImageBitmap,createImageBitmap,TextMetrics];
    const names=["OffscreenCanvas","OffscreenCanvasRenderingContext2D","CanvasRenderingContext2D","ImageData","CanvasGradient","Path2D","CanvasPattern","ImageBitmap","createImageBitmap","TextMetrics"];
    for(let i=0;i<ctors.length;i++)
        expose(P.global,names[i],{__proto__:null,value:ctors[i],configurable:true,writable:true});
})
