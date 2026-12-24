// Temporary URLs stay private even if the page redefines every URL accessor.
(function(){
    "use strict";
    const bind=fn=>Function.call.bind(fn),desc=Object.getOwnPropertyDescriptor;
    const a=HTMLAnchorElement.prototype,area=HTMLAreaElement.prototype;
    const text=desc(Node.prototype,"textContent");
    const keys=["origin","protocol","username","password","host","hostname","port","pathname","search","hash"];
    const read=Object.create(null),write=Object.create(null);
    for(let i=0;i<keys.length;i++){
        const key=keys[i],d=desc(URL.prototype,key);
        read[key]=bind(d.get);
        if(d.set)write[key]=bind(d.set);
    }
    return Object.freeze({__proto__:null,URL,keys:Object.freeze(keys),
        read:Object.freeze(read),write:Object.freeze(write),href:bind(desc(URL.prototype,"href").get),
        a,area,anchorUrl:bind(desc(a,"href").get),areaUrl:bind(desc(area,"href").get),
        html:HTMLElement.prototype,svg:SVGElement.prototype,math:MathMLElement.prototype,output:HTMLOutputElement.prototype,
        iframe:HTMLIFrameElement.prototype,script:HTMLScriptElement.prototype,
        form:HTMLFormElement.prototype,svgLink:SVGAElement.prototype,
        getText:bind(text.get),putText:bind(text.set),remove:bind(Element.prototype.removeAttribute),
        has:Reflect.has,descriptor:Reflect.getOwnPropertyDescriptor,ownKeys:Reflect.ownKeys,
        setProto:Reflect.setPrototypeOf
    });
})()
