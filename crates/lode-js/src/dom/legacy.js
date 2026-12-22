// The members of window that say the same for every page: there are no bars to ask about, no
// window to move, and no other window that opened this one. See legacy.rs.
(function(P,share,C,follow){
    "use strict";
    const G=P.global,Invalid=P.TypeError,str=P.String,lower=P.lower,trim=P.trim;
    // Web IDL [Replaceable]: an assignment makes it an ordinary property.
    function replaceable(k,get){
        share(G,k,{__proto__:null,get,set(v){
            P.defineProperty(G,k,{__proto__:null,value:v,writable:true,enumerable:true,configurable:true});
        },enumerable:true,configurable:true});
    }
    function fixed(k,value){
        share(G,k,{__proto__:null,get(){return value},enumerable:true,configurable:true});
    }
    function method(k,value){
        share(G,k,{__proto__:null,value,writable:true,enumerable:true,configurable:true});
    }
    function expose(k,value){
        share(G,k,{__proto__:null,value,writable:true,configurable:true});
    }
    fixed("closed",false);
    fixed("frameElement",null);
    fixed("crossOriginIsolated",false);
    fixed("originAgentCluster",false);
    replaceable("opener",()=>null);
    replaceable("origin",()=>G.location?G.location.origin:"null");
    replaceable("clientInformation",()=>G.navigator);
    replaceable("offscreenBuffering",()=>true);
    for(let i=0,k=["screenX","screenY","screenLeft","screenTop"];i<k.length;i++)replaceable(k[i],()=>0);
    replaceable("outerWidth",()=>G.innerWidth);
    replaceable("outerHeight",()=>G.innerHeight);
    let status="";
    share(G,"status",{__proto__:null,get(){return status},set(v){status=str(v)},enumerable:true,configurable:true});

    let making=false;
    const bars=new P.WeakMap();
    class BarProp{
        constructor(){if(!making)throw new Invalid("Illegal constructor")}
        get visible(){if(!P.weakMapGet(bars,this))throw new Invalid("Illegal invocation");return true}
    }
    class External{
        constructor(){if(!making)throw new Invalid("Illegal constructor")}
        AddSearchProvider(){}
        IsSearchProviderInstalled(){}
    }
    expose("BarProp",BarProp);
    expose("External",External);
    making=true;
    for(let i=0,k=["locationbar","menubar","personalbar","scrollbars","statusbar","toolbar"];i<k.length;i++){
        const bar=new BarProp();
        P.weakMapSet(bars,bar,true);
        replaceable(k[i],()=>bar);
    }
    const external=new External();
    making=false;
    replaceable("external",()=>external);

    // A page cannot move, resize, raise or close a window it did not open.
    for(let i=0,k=["focus","blur","close","stop","moveTo","moveBy","resizeTo","resizeBy","captureEvents","releaseEvents"];i<k.length;i++){
        const name=k[i];
        method(name,{[name](){}}[name]);
    }
    method("find",{find(){return false}}.find);
    method("webkitRequestAnimationFrame",P.raf);
    method("webkitCancelAnimationFrame",C.cancel);
    expose("webkitURL",C.URL);
    expose("WebKitMutationObserver",C.MutationObserver);

    // What window.open() returns for a new view: the page has no way to reach it, so it is a
    // window that is already closed. Null would tell the page that the popup was blocked.
    function opened(){
        const w={__proto__:null,closed:true,opener:null,location:null,name:"",length:0,
            focus(){},blur(){},close(){},postMessage(){}};
        return P.freeze(w);
    }
    method("open",{open(url="",target="_blank",features=""){
        url=str(url);target=str(target);features=lower(str(features));
        const name=lower(trim(target));
        if(url===""||url==="about:blank")return null;
        if(!follow(null,url,name===""?"_blank":target))return null;
        if(name==="_self"||(name==="_top"||name==="_parent")&&G.parent===G)return G;
        return P.indexString(features,"noopener")>=0||P.indexString(features,"noreferrer")>=0?null:opened();
    }}.open);
})
