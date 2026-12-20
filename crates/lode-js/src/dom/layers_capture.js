// Capture the original invoker, form, focus and exit operations. The
// exitFullscreen stand-in does not initialize the permissions binding.
(function(){
    "use strict";
    const bind=fn=>Function.call.bind(fn);
    const field=(proto,key)=>bind(Object.getOwnPropertyDescriptor(proto,key).get);
    const H=HTMLElement.prototype,D=HTMLDialogElement.prototype,F=HTMLFormElement.prototype;
    const button=HTMLButtonElement.prototype,input=HTMLInputElement.prototype;
    const node=Node.prototype,element=Element.prototype;
    return Object.freeze({__proto__:null,H,D,F,button,input,MouseEvent,construct:Reflect.construct,
        rect:bind(element.getBoundingClientRect),find:bind(element.querySelector),
        remove:bind(element.removeAttribute),closest:bind(element.closest),
        contains:bind(node.contains),root:bind(node.getRootNode),parent:field(node,"parentElement"),
        nodeType:field(node,"nodeType"),local:field(element,"localName"),
        active:field(Document.prototype,"activeElement"),focus:bind(H.focus),
        ends:bind(String.prototype.endsWith),starts:bind(String.prototype.startsWith),
        checked:field(input,"checked"),setChecked:bind(Object.getOwnPropertyDescriptor(input,"checked").set),
        inputForm:field(input,"form"),buttonForm:field(button,"form"),
        buttonType:field(button,"type"),inputType:field(input,"type"),
        submit:bind(F.submit),request:bind(F.requestSubmit),reset:bind(F.reset),
        exit:document.exitFullscreen.bind(document)
    });
})()
