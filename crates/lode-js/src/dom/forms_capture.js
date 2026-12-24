// Saved before eager element helpers and page scripts can change the
// control prototypes. The scroll operation may itself be a stand-in.
(function(){
    "use strict";
    const bind=fn=>Function.call.bind(fn),desc=Object.getOwnPropertyDescriptor;
    const field=(p,k)=>bind(desc(p,k).get);
    const input=HTMLInputElement.prototype,area=HTMLTextAreaElement.prototype;
    const node=Node.prototype,text=desc(node,"textContent");
    const i=desc(input,"value"),t=desc(area,"value");
    return Object.freeze({__proto__:null,input,area,
        select:HTMLSelectElement.prototype,option:HTMLOptionElement.prototype,
        button:HTMLButtonElement.prototype,form:HTMLFormElement.prototype,
        details:HTMLDetailsElement.prototype,output:HTMLOutputElement.prototype,
        html:HTMLElement.prototype,svg:SVGElement.prototype,math:MathMLElement.prototype,event:InputEvent.prototype,parentElement:field(node,"parentElement"),
        data:field(InputEvent.prototype,"data"),active:field(Document.prototype,"activeElement"),FocusEvent,
        owner:field(node,"ownerDocument"),base:field(node,"baseURI"),url:field(Document.prototype,"URL"),
        URL,href:field(URL.prototype,"href"),
        text:bind(text.get),putText:bind(text.set),getInput:bind(i.get),setInput:bind(i.set),
        getArea:bind(t.get),setArea:bind(t.set),toggle:bind(Element.prototype.toggleAttribute),
        reveal:bind(Element.prototype.scrollIntoView),includes:bind(Array.prototype.includes),
        min:Math.min,max:Math.max,code:bind(String.prototype.charCodeAt),forget:bind(WeakMap.prototype.delete)
    });
})()
