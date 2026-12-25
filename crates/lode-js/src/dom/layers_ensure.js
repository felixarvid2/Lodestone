(function(ensure){
    const def=(key,value)=>Object.defineProperty(globalThis,key,{__proto__:null,value});
    def("__lodeDetails",()=>ensure().details());
    def("__lodeSubmitEvent",e=>ensure().submitEvent(e));
    def("__lodeActivate",function(e){return ensure().activation(this,e)});
    def("__lodeLayerDefault",(target,e)=>{
        if(e.type==="click"||e.type==="submit"||(e.type==="keydown"&&e.key==="Escape"))
            return ensure().handle(target,e);
        return true;
    });
})
