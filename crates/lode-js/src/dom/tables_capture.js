(function(){
    "use strict";
    const bind=fn=>Function.call.bind(fn),N=Node.prototype,H=HTMLCollection.prototype;
    const field=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    return Object.freeze({__proto__:null,
        table:HTMLTableElement.prototype,section:HTMLTableSectionElement.prototype,
        row:HTMLTableRowElement.prototype,cell:HTMLTableCellElement.prototype,
        first:field(N,"firstChild"),next:field(N,"nextSibling"),parent:field(N,"parentElement"),
        type:field(N,"nodeType"),owner:field(N,"ownerDocument"),
        insert:bind(N.insertBefore),remove:bind(Element.prototype.remove),
        length:field(H,"length"),item:bind(H.item),parseInt,min:Math.min
    });
})()
