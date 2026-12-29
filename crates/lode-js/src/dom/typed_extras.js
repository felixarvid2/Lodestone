// Typed OM values that are not numbers: token lists with variable references, images and
// transforms. A page can neither reach the list behind a value nor put anything else in it.
(function(P,share,base,numbers){
    "use strict";
    const {CSSStyleValue,brand,branded,serialize,put,expose,fail,limit}=base;
    const get=P.weakMapGet,set=P.weakMapSet,def=P.defineProperty,str=P.String;
    const lists=new P.WeakMap(),variables=new P.WeakMap(),components=new P.WeakMap();
    const list=v=>get(lists,v)??fail();

    // A legacy platform object with an indexed setter: `accept` converts what is written, and a
    // write goes to an item there is or to the place after the last one.
    const digits=key=>typeof key==="string"&&P.regexpExec(/^(?:0|[1-9]\d{0,8})$/,key)?+key:-1;
    function write(state,key,value){
        const v=state.accept(value),n=state.items.length;
        if(key>n)throw new P.RangeError("The index is past the end of the list");
        if(key===n&&n>=4096)limit();
        put(state.items,key,v);
        put(state.target,key,v);
    }
    const handler={__proto__:null,
        set(target,key,value,receiver){
            const i=digits(key),state=get(lists,target);
            if(i<0||receiver!==state.proxy)return P.reflectSet(target,key,value,receiver);
            write(state,i,value);
            return true;
        },
        defineProperty(target,key,d){
            const i=digits(key);
            if(i<0)return P.reflectDefineProperty(target,key,d);
            if(!P.hasOwn(d,"value"))return false;
            write(get(lists,target),i,d.value);
            return true;
        },
        deleteProperty(target,key){
            const i=digits(key);
            return i<0?P.reflectDeleteProperty(target,key):i>=get(lists,target).items.length;
        },
        preventExtensions(){return false}
    };
    function listed(target,items,accept,text){
        const proxy=new P.Proxy(target,handler);
        const state={__proto__:null,items,accept,target,proxy};
        for(let i=0;i<items.length;i++)put(target,i,items[i]);
        set(lists,target,state);
        set(lists,proxy,state);
        brand(proxy,text);
        return proxy;
    }
    function gather(values,accept){
        if(values===null||typeof values!=="object"&&typeof values!=="function")fail();
        const items=[];
        for(const value of values){
            if(items.length>=4096)limit();
            put(items,items.length,accept(value));
        }
        return items;
    }

    // Two pieces of text that would become one token get an empty comment between them.
    function glue(a,b){
        if(!a||!b)return a+b;
        const x=a[a.length-1],y=b[0];
        const word=P.regexpExec(/[-\w\\#@+.$%\u0080-\uffff]/,x)&&P.regexpExec(/[-\w\\(.%+\u0080-\uffff]/,y);
        return word||x==="/"&&y==="*"?a+"/**/"+b:a+b;
    }
    let depth=0;
    function unparsed(v){
        // A reference can hold the list that it is in.
        if(++depth>32){depth=0;fail()}
        const items=list(v).items;
        let s="";
        for(let i=0;i<items.length;i++){
            const item=items[i],r=typeof item==="string"?undefined:get(variables,item);
            s=glue(s,r?"var("+r.name+(r.fallback?","+unparsed(r.fallback):"")+")":item);
            if(s.length>65536){depth=0;limit()}
        }
        depth--;
        return s;
    }
    const segment=v=>get(variables,v)?v:P.wellFormed(str(v));
    class CSSUnparsedValue extends CSSStyleValue{
        constructor(members){
            super();
            const items=gather(members,segment);
            return listed(this,items,segment,unparsed);
        }
        get length(){return list(this).items.length}
    }
    base.constructs(CSSUnparsedValue);
    base.indexed(CSSUnparsedValue);
    function variable(v){
        v=P.wellFormed(str(v));
        if(v.length<3||v[0]!=="-"||v[1]!=="-")fail();
        if(v.length>4096)limit();
        return v;
    }
    class CSSVariableReferenceValue{
        constructor(name,fallback=null){
            name=variable(name);
            if(fallback!=null&&(!get(lists,fallback)||branded(fallback)!==unparsed))fail();
            set(variables,this,{__proto__:null,name,fallback:fallback??null});
        }
        get variable(){return (get(variables,this)??fail()).name}
        set variable(v){const s=get(variables,this)??fail();s.name=variable(v)}
        get fallback(){return (get(variables,this)??fail()).fallback}
    }
    const tokensOf=items=>listed(P.create(CSSUnparsedValue.prototype),items,segment,unparsed);
    // The text of a token without the comments before it.
    function bare(s){
        while(s[0]==="/"&&s[1]==="*"){
            const end=P.indexString(P.stringSlice(s,2),"*/");
            if(end<0)return "";
            s=P.stringSlice(s,end+4);
        }
        return s;
    }
    // `t` is what `tokens` gives: strings, and an object for each `var()`.
    function reference(t,from,to,level){
        const items=[];
        let text="",comment=false;
        const flush=()=>{if(text)put(items,items.length,text);text="";comment=false};
        for(let i=from;i<to;i+=4){
            if(t[i]==="function"&&t[i+1]==="var"&&level<32){
                let open=1,end=i+4,name=-1,comma=-1;
                for(;end<to&&open;end+=4){
                    const what=t[end];
                    if(what==="function"||what==="("||what==="["||what==="{")open++;
                    else if(what===")"||what==="]"||what==="}")open--;
                    else if(open===1){
                        if(what==="ident"&&name<0)name=end;
                        else if(what===","&&comma<0)comma=end;
                    }
                }
                const last=open?end:end-4;
                if(name>=0&&t[name+3]){
                    flush();
                    const r=P.create(CSSVariableReferenceValue.prototype);
                    const fallback=comma<0?null:tokensOf(reference(t,comma+4,last,level+1));
                    set(variables,r,{__proto__:null,name:bare(t[name+3]),fallback});
                    put(items,items.length,r);
                    i=end-4;
                    continue;
                }
            }
            const own=bare(t[i+3]);
            if(own!==t[i+3])comment=true;
            // A comment between two words is what keeps them apart.
            text=comment?glue(text,own):text+own;
            comment=false;
        }
        flush();
        return items;
    }

    const images=new P.WeakMap();
    class CSSImageValue extends CSSStyleValue{}
    function image(s){
        const value=P.create(CSSImageValue.prototype);
        set(images,value,s);
        brand(value,v=>get(images,v));
        return value;
    }

    const part=(v,shape)=>{const c=get(components,v);return c&&(!shape||c.shape===shape)?c:fail()};
    class CSSTransformComponent{
        constructor(){if(new.target===CSSTransformComponent)fail()}
        get is2D(){return part(this).is2D}
        set is2D(v){const c=part(this);v=!!v;if(!c.fixed)c.is2D=v}
        toMatrix(){return matrix(part(this))}
        toString(){return written(part(this))}
    }
    const component=(target,shape,is2D,fields,fixed)=>{
        fields.shape=shape;
        fields.is2D=is2D;
        fields.fixed=!!fixed;
        set(components,target,fields);
        return target;
    };
    const length=v=>numbers.matches(v,"length")?v:fail();
    const distance=v=>numbers.matches(v,"length",true)?v:fail();
    const angle=v=>numbers.matches(v,"angle")?v:fail();
    const number=v=>{v=numbers.numeric(v);return numbers.matches(v,"number")?v:fail()};
    const px=v=>numbers.make(v,"px"),count=v=>numbers.make(v,"number");
    function reach(v){
        if(numbers.entry(v))return length(v);
        const s=base.keyword(v)??str(v);
        if(P.lower(s)!=="none")fail();
        return base.keyword(v)===undefined?base.named(s):v;
    }
    class CSSTranslate extends CSSTransformComponent{
        constructor(x,y,z=undefined){
            super();
            component(this,"translate",z===undefined,
                {__proto__:null,x:distance(x),y:distance(y),z:z===undefined?px(0):length(z)});
        }
    }
    class CSSRotate extends CSSTransformComponent{
        constructor(x,y=undefined,z=undefined,a=undefined){
            super();
            if(arguments.length===1)
                component(this,"rotate",true,{__proto__:null,angle:angle(x),x:count(0),y:count(0),z:count(1)});
            else{
                if(arguments.length<4)fail();
                component(this,"rotate",false,{__proto__:null,x:number(x),y:number(y),z:number(z),angle:angle(a)});
            }
        }
    }
    class CSSScale extends CSSTransformComponent{
        constructor(x,y,z=undefined){
            super();
            component(this,"scale",z===undefined,
                {__proto__:null,x:number(x),y:number(y),z:z===undefined?count(1):number(z)});
        }
    }
    class CSSSkew extends CSSTransformComponent{constructor(ax,ay){super();component(this,"skew",true,{__proto__:null,ax:angle(ax),ay:angle(ay)},true)}}
    class CSSSkewX extends CSSTransformComponent{constructor(ax){super();component(this,"skewX",true,{__proto__:null,ax:angle(ax)},true)}}
    class CSSSkewY extends CSSTransformComponent{constructor(ay){super();component(this,"skewY",true,{__proto__:null,ay:angle(ay)},true)}}
    class CSSPerspective extends CSSTransformComponent{constructor(length){super();component(this,"perspective",false,{__proto__:null,length:reach(length)},true)}}
    class CSSMatrixComponent extends CSSTransformComponent{
        constructor(matrix,options=undefined){
            super();
            if(!P.matrix().is(matrix))fail();
            if(options!=null&&typeof options!=="object"&&typeof options!=="function")fail();
            const m=P.matrix().from(matrix),flag=options?.is2D;
            component(this,"matrix",flag===undefined?P.matrix().is2D(m):!!flag,{__proto__:null,matrix:m});
        }
    }
    const checks=[
        [CSSTranslate,"translate","x",distance,"y",distance,"z",length],
        [CSSRotate,"rotate","x",number,"y",number,"z",number,"angle",angle],
        [CSSScale,"scale","x",number,"y",number,"z",number],
        [CSSSkew,"skew","ax",angle,"ay",angle],
        [CSSSkewX,"skewX","ax",angle],
        [CSSSkewY,"skewY","ay",angle],
        [CSSPerspective,"perspective","length",reach],
        [CSSMatrixComponent,"matrix","matrix",v=>P.matrix().is(v)?v:fail()]
    ];
    for(let i=0;i<checks.length;i++)for(let j=2;j<checks[i].length;j+=2){
        const key=checks[i][j],check=checks[i][j+1],shape=checks[i][1];
        const d=P.getOwnPropertyDescriptor({
            get [key](){return part(this,shape)[key]},
            set [key](v){part(this,shape)[key]=check(v)}
        },key);
        def(checks[i][0].prototype,key,P.setPrototypeOf(d,null));
    }

    function written(c){
        const s=v=>{const t=serialize(v);return t};
        switch(c.shape){
        case "translate":return c.is2D?"translate("+s(c.x)+", "+s(c.y)+")":"translate3d("+s(c.x)+", "+s(c.y)+", "+s(c.z)+")";
        case "scale":return c.is2D?"scale("+s(c.x)+", "+s(c.y)+")":"scale3d("+s(c.x)+", "+s(c.y)+", "+s(c.z)+")";
        case "rotate":return c.is2D?"rotate("+s(c.angle)+")":"rotate3d("+s(c.x)+", "+s(c.y)+", "+s(c.z)+", "+s(c.angle)+")";
        case "skew":return "skew("+s(c.ax)+(numbers.unit(c.ay)?.value===0?"":", "+s(c.ay))+")";
        case "skewX":return "skewX("+s(c.ax)+")";
        case "skewY":return "skewY("+s(c.ay)+")";
        case "perspective":{
            const e=numbers.unit(c.length);
            return "perspective("+(e&&e.value<0?"calc("+s(c.length)+")":s(c.length))+")";
        }
        }
        return P.matrix().text(matrix(c));
    }
    // Lengths have to be absolute here.
    function matrix(c){
        const M=P.matrix(),n=numbers.value;
        switch(c.shape){
        case "translate":return M.create("translate"+(c.is2D?"(":"3d(")+n(c.x,"px")+"px, "+n(c.y,"px")+"px"+(c.is2D?")":", "+n(c.z,"px")+"px)"));
        case "scale":return M.create("scale"+(c.is2D?"(":"3d(")+n(c.x,"number")+", "+n(c.y,"number")+(c.is2D?")":", "+n(c.z,"number")+")"));
        case "rotate":return M.create(c.is2D?"rotate("+n(c.angle,"deg")+"deg)"
            :"rotate3d("+n(c.x,"number")+", "+n(c.y,"number")+", "+n(c.z,"number")+", "+n(c.angle,"deg")+"deg)");
        case "skew":return M.create("skew("+n(c.ax,"deg")+"deg, "+n(c.ay,"deg")+"deg)");
        case "skewX":return M.create("skewX("+n(c.ax,"deg")+"deg)");
        case "skewY":return M.create("skewY("+n(c.ay,"deg")+"deg)");
        case "perspective":{
            if(!numbers.entry(c.length))return M.create();
            const d=n(c.length,"px");
            return M.create("perspective("+(d>0?d:0)+"px)");
        }
        }
        return c.is2D?M.flat(c.matrix):M.from(c.matrix);
    }

    const transform=v=>get(components,v)?v:fail();
    function joined(v){
        const items=list(v).items;
        let s="";
        for(let i=0;i<items.length;i++){
            s+=(i?" ":"")+written(part(items[i]));
            if(s.length>65536)limit();
        }
        return s;
    }
    class CSSTransformValue extends CSSStyleValue{
        constructor(transforms){
            super();
            const items=gather(transforms,transform);
            if(!items.length)fail();
            return listed(this,items,transform,joined);
        }
        get length(){return list(this).items.length}
        get is2D(){
            const items=list(this).items;
            for(let i=0;i<items.length;i++)if(!part(items[i]).is2D)return false;
            return true;
        }
        toMatrix(){
            const items=list(this).items;
            let m=P.matrix().create();
            for(let i=0;i<items.length;i++)m=P.matrix().multiply(m,matrix(part(items[i])));
            return m;
        }
    }
    base.constructs(CSSTransformValue);
    base.indexed(CSSTransformValue);

    const zero=v=>{const e=numbers.unit(v);return e&&e.value===0&&e.u.type==="number"};
    // The component of one transform function with the arguments `a`; undefined for none.
    function single(name,a,text){
        const n=a.length,made=C=>P.create(C.prototype);
        const far=v=>zero(v)?px(0):distance(v),deep=v=>zero(v)?px(0):length(v);
        const turn=v=>zero(v)?numbers.make(0,"deg"):angle(v);
        const factor=v=>{const e=numbers.unit(v);return e&&e.u.type==="percent"?count(e.value/100):number(v)};
        const move=(x,y,z,flat)=>component(made(CSSTranslate),"translate",flat,{__proto__:null,x,y,z});
        const size=(x,y,z,flat)=>component(made(CSSScale),"scale",flat,{__proto__:null,x,y,z});
        const spin=(x,y,z,a,flat)=>component(made(CSSRotate),"rotate",flat,{__proto__:null,x,y,z,angle:a});
        const lean=(C,shape,fields)=>component(made(C),shape,true,fields,true);
        switch(name){
        case "matrix":case "matrix3d":
            return component(made(CSSMatrixComponent),"matrix",name==="matrix",{__proto__:null,matrix:P.matrix().create(text)});
        case "translate":if(n<1||n>2)return;return move(far(a[0]),n>1?far(a[1]):px(0),px(0),true);
        case "translatex":return n===1?move(far(a[0]),px(0),px(0),true):undefined;
        case "translatey":return n===1?move(px(0),far(a[0]),px(0),true):undefined;
        case "translatez":return n===1?move(px(0),px(0),deep(a[0]),false):undefined;
        case "translate3d":return n===3?move(far(a[0]),far(a[1]),deep(a[2]),false):undefined;
        case "scale":if(n<1||n>2)return;return size(factor(a[0]),factor(a[n-1]),count(1),true);
        case "scalex":return n===1?size(factor(a[0]),count(1),count(1),true):undefined;
        case "scaley":return n===1?size(count(1),factor(a[0]),count(1),true):undefined;
        case "scalez":return n===1?size(count(1),count(1),factor(a[0]),false):undefined;
        case "scale3d":return n===3?size(factor(a[0]),factor(a[1]),factor(a[2]),false):undefined;
        case "rotate":return n===1?spin(count(0),count(0),count(1),turn(a[0]),true):undefined;
        case "rotatex":return n===1?spin(count(1),count(0),count(0),turn(a[0]),false):undefined;
        case "rotatey":return n===1?spin(count(0),count(1),count(0),turn(a[0]),false):undefined;
        case "rotatez":return n===1?spin(count(0),count(0),count(1),turn(a[0]),false):undefined;
        case "rotate3d":return n===4?spin(number(a[0]),number(a[1]),number(a[2]),turn(a[3]),false):undefined;
        case "skew":if(n<1||n>2)return;return lean(CSSSkew,"skew",{__proto__:null,ax:turn(a[0]),ay:n>1?turn(a[1]):numbers.make(0,"deg")});
        case "skewx":return n===1?lean(CSSSkewX,"skewX",{__proto__:null,ax:turn(a[0])}):undefined;
        case "skewy":return n===1?lean(CSSSkewY,"skewY",{__proto__:null,ay:turn(a[0])}):undefined;
        case "perspective":return n===1?component(made(CSSPerspective),"perspective",false,{__proto__:null,length:zero(a[0])?px(0):reach(a[0])},true):undefined;
        }
    }
    // A list of transform functions; undefined when one of them has no component here.
    function transforms(t){
        const items=[];
        for(let i=0;i<t.length;){
            if(t[i]==="space"){i+=4;continue}
            if(t[i]!=="function"||items.length>=256)return;
            const name=t[i+1],args=[];
            let text=t[i+3],open=1,start=i+4,end=start;
            for(;end<t.length&&open;end+=4){
                const what=t[end];
                text+=t[end+3];
                if(what==="function"||what==="(")open++;
                else if(what===")")open--;
                if(open===1&&what===","||!open){
                    let from=start;
                    while(from<end&&t[from]==="space")from+=4;
                    const value=t[from]==="ident"&&t[from+1]==="none"?base.named("none"):numbers.read(t,start,end);
                    if(!value&&P.indexString(name,"matrix")<0)return;
                    put(args,args.length,value);
                    start=end+4;
                }
            }
            if(open)return;
            let c;
            try{c=single(name,args,text)}catch(e){return}
            if(!c)return;
            put(items,items.length,c);
            i=end;
        }
        if(items.length)return listed(P.create(CSSTransformValue.prototype),items,transform,joined);
    }
    const all=[CSSUnparsedValue,CSSVariableReferenceValue,CSSImageValue,CSSTransformValue,CSSTransformComponent,
        CSSMatrixComponent,CSSTranslate,CSSScale,CSSRotate,CSSSkew,CSSSkewX,CSSSkewY,CSSPerspective];
    for(let i=0;i<all.length;i++)expose(all[i]);
    return {__proto__:null,image,transforms,
        isUnparsed:v=>branded(v)===unparsed,
        unparsed:t=>tokensOf(reference(t,0,t.length,0))};
})
