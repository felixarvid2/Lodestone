// The only host reads are the existing image status and layout lease.
// Delivery still requires a frame checkpoint and the native image gate.
(function(P,share,C,status,gate,htmlName,metrics,fragments){
    "use strict";
    const p=C.image,get=P.attr,set=P.attribute,lower=P.lower;
    const PromiseCtor=C.Promise,Exception=P.DOMException,push=P.arrayPush;
    function check(el){
        if(htmlName(el)!=="img")throw new P.TypeError("Expected an image");
        return el;
    }
    function prop(k,read,write){
        share(p,k,{__proto__:null,configurable:true,enumerable:true,
            get:function(){return read(check(this))},
            set:write?function(v){write(check(this),v)}:undefined
        });
    }
    prop("crossOrigin",el=>{
        const v=get(el,"crossorigin");
        return v===null?null:lower(v)==="use-credentials"?"use-credentials":"anonymous";
    },(el,v)=>{if(v==null)C.remove(el,"crossorigin");else set(el,"crossorigin",v)});
    const keys=["src","alt","srcset","sizes","useMap","referrerPolicy","loading","decoding"];
    for(let i=0;i<keys.length;i++){
        const key=keys[i],name=lower(key);
        prop(key,el=>{
            const own=get(el,name),s=own??"";
            if(key==="loading")return lower(s)==="lazy"?"lazy":"eager";
            if(key==="decoding")return lower(s)==="sync"?"sync":lower(s)==="async"?"async":"auto";
            if(key==="src"&&own!==null)try{return C.href(new C.URL(s,C.base(el)))}catch{}
            return s;
        },(el,v)=>set(el,name,v));
    }
    prop("currentSrc",el=>status(el)?.[0]??"");
    prop("naturalWidth",el=>status(el)?.[1]??0);
    prop("naturalHeight",el=>status(el)?.[2]??0);
    // The size it is shown at; without a box what the attribute or the image says.
    function size(key,i){
        prop(key,el=>{
            if(C.connected(el)&&fragments(el).length)return P.mathRound(metrics(el)[13+i]);
            const value=get(el,key);
            return value===null?status(el)?.[i]??0:C.max(0,C.parseInt(value,10)||0)>>>0;
        },(el,v)=>set(el,key,v>>>0));
    }
    size("width",1);size("height",2);
    prop("fetchPriority",el=>{
        const v=lower(get(el,"fetchpriority")??"");
        return v==="high"||v==="low"?v:"auto";
    },(el,v)=>set(el,"fetchpriority",v));
    function position(el,axis){
        if(!C.connected(el))return 0;
        const r=C.rectData(C.rect(el)),view=metrics(null);
        return P.mathRound((axis?r.top:r.left)+view[4+axis]);
    }
    prop("x",el=>position(el,0));prop("y",el=>position(el,1));
    prop("complete",el=>status(el)?.[3]??(!get(el,"src")&&!get(el,"srcset")));
    function Image(w,h){
        const width=w===undefined?undefined:w>>>0,height=h===undefined?undefined:h>>>0;
        const img=P.createElement(P.page,"img");
        if(width!==undefined)set(img,"width",width);
        if(height!==undefined)set(img,"height",height);
        return img;
    }
    Image.prototype=p;
    share(P.global,"Image",{__proto__:null,value:Image,writable:true,configurable:true});
    const bare=P.setPrototypeOf,empty=()=>bare([],null);
    let queue=empty();
    function settle(r){
        const n=r.node,s=status(n);
        if(get(n,"src")!==r.src||get(n,"srcset")!==r.set||(r.url&&s?.[0]!==r.url)){
            r.reject(new Exception("Image changed","EncodingError"));return;
        }
        if(s&&!s[3]){push(queue,r);gate(true);return}
        if(s&&s[1]&&s[2])r.resolve();
        else r.reject(new Exception("Image unavailable","EncodingError"));
    }
    share(p,"decode",{__proto__:null,configurable:true,writable:true,value:function(){
        const node=check(this);
        return new PromiseCtor((resolve,reject)=>{
            if(queue.length>=4096)throw new Exception("Image decode limit","QuotaExceededError");
            const state=status(node);
            const r={__proto__:null,node,src:get(node,"src"),set:get(node,"srcset"),url:state?.[0],resolve,reject};
            push(queue,r);gate(true);
        });
    }});
    return function(){
        if(!gate())return false;
        const batch=queue;queue=empty();gate(false);
        for(let i=0;i<batch.length;i++)settle(batch[i]);
        return queue.length!==batch.length;
    };
})
