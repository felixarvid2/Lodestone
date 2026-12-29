// `document.fragmentDirective`: an empty object, by which a page sees that links to text
// (`#:~:text=`) work here.
(function(P,share){
    "use strict";
    const page=P.page;let making=false;
    class FragmentDirective{
        constructor(){if(!making)throw new P.TypeError("Illegal constructor");}
    }
    P.defineProperty(FragmentDirective.prototype,P.toStringTag,{__proto__:null,value:"FragmentDirective",configurable:true});
    making=true;const only=new FragmentDirective();making=false;
    share(P.DocumentPrototype,"fragmentDirective",{__proto__:null,enumerable:true,configurable:true,get(){
        if(this!==page)throw new P.TypeError("Illegal invocation");
        return only;
    }});
    share(P.global,"FragmentDirective",{__proto__:null,value:FragmentDirective,writable:true,configurable:true});
})
