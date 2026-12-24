detached=>Object.freeze({__proto__:null,detached,
    p:performance,mark:performance.mark,measure:performance.measure,user:performance.getEntries,
    min:Math.min,max:Math.max,
    each:Function.call.bind(Map.prototype.forEach),
    size:Function.call.bind(Object.getOwnPropertyDescriptor(Map.prototype,"size").get)
})
