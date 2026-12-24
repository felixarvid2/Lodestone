(function(){
    "use strict";
    const desc=Object.getOwnPropertyDescriptor, bind=f=>Function.call.bind(f);
    const getter=(p,k)=>bind(desc(p,k).get);
    const N=Node.prototype, D=Document.prototype, C=CharacterData.prototype, E=Element.prototype;
    const M=Map.prototype, S=Set.prototype, L=NodeList.prototype;
    return Object.freeze({
        __proto__:null,call:bind(Function.prototype.call),name:getter(N,"nodeName"),
        cmp:bind(N.compareDocumentPosition),root:bind(N.getRootNode),
        type:getter(N,"nodeType"),parent:getter(N,"parentNode"),next:getter(N,"nextSibling"),
        previous:getter(N,"previousSibling"),owner:getter(N,"ownerDocument"),
        first:getter(N,"firstChild"),last:getter(N,"lastChild"),parentElement:getter(N,"parentElement"),
        closest:bind(E.closest),insertData:bind(C.insertData),
        textNode:bind(D.createTextNode),codePoint:bind(String.prototype.codePointAt),
        lastIndex:bind(String.prototype.lastIndexOf),
        contains:bind(N.contains),children:getter(N,"childNodes"),count:getter(L,"length"),item:bind(L.item),
        data:getter(C,"data"),setData:bind(desc(C,"data").set),text:getter(N,"textContent"),
        deleteData:bind(C.deleteData),split:bind(Text.prototype.splitText),clone:bind(N.cloneNode),
        fragment:bind(D.createDocumentFragment),append:bind(N.appendChild),insert:bind(N.insertBefore),
        remove:bind(N.removeChild),replace:bind(E.replaceChildren),rects:bind(E.getClientRects),
        Rect:DOMRect,rectData:bind(DOMRectReadOnly.prototype.toJSON),min:Math.min,max:Math.max,
        construct:Reflect.construct,Set,eachMap:bind(M.forEach),eachSet:bind(S.forEach),setHas:bind(S.has),setAdd:bind(S.add),
        setDelete:bind(S.delete),setClear:bind(S.clear),setSize:getter(S,"size"),
        setValues:bind(S.values),setEntries:bind(S.entries),mapSize:getter(M,"size"),
        mapEntries:bind(M.entries),mapValues:bind(M.values),mapKeys:bind(M.keys)
    });
})()
