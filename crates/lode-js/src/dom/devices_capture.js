(function(){
    const bind=f=>Function.call.bind(f),desc=Object.getOwnPropertyDescriptor;
    const input=HTMLInputElement.prototype,value=desc(input,"value");
    return Object.freeze({__proto__:null,input,read:bind(value.get),write:bind(value.set),
        name:bind(desc(File.prototype,"name").get),toggle:bind(Element.prototype.toggleAttribute)});
})()
