(function(targets,flags){
    const bind=fn=>Function.call.bind(fn);
    return Object.freeze({__proto__:null,targets:Object.freeze(targets),flags,
        focus:bind(HTMLElement.prototype.focus),request:bind(HTMLFormElement.prototype.requestSubmit),
        toggle:bind(Element.prototype.toggleAttribute)
    });
})
