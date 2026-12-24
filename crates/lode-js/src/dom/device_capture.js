(function(device){
    const getter=(p,k)=>Function.call.bind(Object.getOwnPropertyDescriptor(p,k).get);
    return Object.freeze({__proto__:null,html:HTMLElement.prototype,MouseEvent,construct:Reflect.construct,
        fileList:files=>device("fileList",files),fileName:getter(File.prototype,"name"),
        size:getter(Blob.prototype,"size"),fileType:getter(Blob.prototype,"type"),
        local:getter(Element.prototype,"localName"),connected:getter(Node.prototype,"isConnected"),
        body:getter(Document.prototype,"body"),contains:Function.call.bind(String.prototype.includes)});
})
