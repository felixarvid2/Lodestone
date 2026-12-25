// Install only the two prototype interceptors needed for a first access
// through form.name or select[0]. Do not consult a page-visible placeholder.
(function(){
    "use strict";
    const bind=fn=>Function.call.bind(fn), desc=Object.getOwnPropertyDescriptor;
    const read=(p,k)=>bind(desc(p,k).get), write=(p,k)=>bind(desc(p,k).set);
    const sel=HTMLSelectElement.prototype, opt=HTMLOptionElement.prototype;
    const form=HTMLFormElement.prototype,H=HTMLCollection.prototype,L=NodeList.prototype;
    const has=Reflect.has, get=Reflect.get, set=Reflect.set, str=String;
    const numeric=k=>typeof k==="string"&&k!=="4294967295"&&str(k>>>0)===k;
    let ensure;
    function intercept(p,options){
        // Web IDL gives indexed interfaces the realm's Array values function.
        // Iterating the live indices triggers the same lazy lookup as select[0].
        Object.defineProperty(p,Symbol.iterator,{__proto__:null,value:Array.prototype.values,
            writable:true,configurable:true});
        const parent=Object.create(HTMLElement.prototype);
        Object.setPrototypeOf(p,new Proxy(parent,{__proto__:null,
            get(t,k,r){
                if(typeof k!=="string"||has(t,k)||r===p)return get(t,k,r);
                return ensure().lookup(r,k,options);
            },
            set(t,k,v,r){
                return options&&numeric(k)?ensure().setIndex(r,k>>>0,v):set(t,k,v,r);
            }
        }));
    }
    intercept(form,false);
    intercept(sel,true);
    return Object.freeze({__proto__:null,
        connect(run){ensure=run},
        sel,opt,form,H,L,HTMLCollection,NodeList,has,numeric,
        group:HTMLOptGroupElement.prototype,datalist:HTMLDataListElement.prototype,
        time:HTMLTimeElement.prototype,data:HTMLDataElement.prototype,
        meter:HTMLMeterElement.prototype,progress:HTMLProgressElement.prototype,
        toggle:bind(Element.prototype.toggleAttribute),
        lengthOf:read(H,"length"),item:bind(H.item),named:bind(H.namedItem),
        nodeLength:read(L,"length"),nodeItem:bind(L.item),
        selectIndex:read(sel,"selectedIndex"),setIndexValue:write(sel,"selectedIndex"),
        setLength:write(sel,"length"),add:bind(sel.add),removeAt:bind(sel.remove),
        setText:write(opt,"text"),setValue:write(opt,"value"),setSelected:write(opt,"selected")
    });
})()
