(function(){
    const getter=(p,k)=>Function.call.bind(Object.getOwnPropertyDescriptor(p,k).get);
    return Object.freeze({__proto__:null,nav:navigator,URL,
        href:getter(URL.prototype,"href"),base:getter(Document.prototype,"URL"),
        size:getter(Map.prototype,"size"),min:Math.min,max:Math.max,now:Date.now,
        delay:globalThis.setTimeout,clear:globalThis.clearTimeout});
})()
