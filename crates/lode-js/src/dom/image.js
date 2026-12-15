(function(status,gate){
    "use strict";
    const p=HTMLImageElement.prototype,define=Object.defineProperty,bind=fn=>Function.call.bind(fn);
    const get=bind(Element.prototype.getAttribute),set=bind(Element.prototype.setAttribute);
    const create=Document.prototype.createElement.bind(document),PromiseCtor=Promise,Exception=DOMException;
    const push=bind(Array.prototype.push), lower=bind(String.prototype.toLowerCase);
    function prop(k,get,set){define(p,k,{__proto__:null,get,set,enumerable:true,configurable:true})}
    for(const k of ["src","alt","srcset","sizes","useMap","referrerPolicy","loading","decoding"]){
        const name=lower(k);
        prop(k,function(){
            const s=get(this,name)??"";
            if(k==="loading")return lower(s)==="lazy"?"lazy":"eager";
            if(k==="decoding")return lower(s)==="sync"?"sync":lower(s)==="async"?"async":"auto";
            if(k==="src"&&s)try{return new URL(s,document.baseURI).href}catch{}
            return s;
        },function(v){set(this,name,v)});
    }
    for(const [k,i] of [["currentSrc",0],["naturalWidth",1],["naturalHeight",2]])
        prop(k,function(){return status(this)?.[i]??(i===0?"":0)});
    for(const [k,i] of [["width",1],["height",2]])
        prop(k,function(){return get(this,k)===null?status(this)?.[i]??0:Math.max(0,parseInt(get(this,k),10)||0)>>>0},function(v){set(this,k,v>>>0)});
    prop("fetchPriority",function(){const v=lower(get(this,"fetchpriority")??"");return v==="high"||v==="low"?v:"auto"},function(v){set(this,"fetchpriority",v)});
    const rect=bind(Element.prototype.getBoundingClientRect);
    for(const k of ["x","y"])prop(k,function(){
        if(!this.isConnected)return 0;
        const r=rect(this);return Math.round(k==="x"?r.left+window.scrollX:r.top+window.scrollY);
    });
    prop("complete",function(){return status(this)?.[3]??(!get(this,"src")&&!get(this,"srcset"))});
    function Image(w,h){const img=create("img");if(w!==undefined)img.width=w;if(h!==undefined)img.height=h;return img}
    Image.prototype=p;define(window,"Image",{__proto__:null,value:Image,writable:true,configurable:true});
    const bare=Object.setPrototypeOf,empty=()=>bare([],null);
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
    define(p,"decode",{__proto__:null,configurable:true,writable:true,value:function(){
        const node=this;
        return new PromiseCtor((resolve,reject)=>{
            if(queue.length>=128)throw new Exception("Image decode limit","QuotaExceededError");
            const state=status(node);
            const r={__proto__:null,node,src:get(node,"src"),set:get(node,"srcset"),url:state?.[0],resolve,reject};
            push(queue,r);gate(true);
        });
    }});
    define(window,"__lodeImages",{__proto__:null,value:function(){
        if(!gate())return false;
        const batch=queue;queue=empty();gate(false);
        for(let i=0;i<batch.length;i++)settle(batch[i]);
        return queue.length!==batch.length;
    }});
})
