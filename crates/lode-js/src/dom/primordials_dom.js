// The record of primordials.js extended with the DOM's values, for the lazy bindings of the DOM
// (see lazy.rs). Evaluated when the document is attached, before any page script, so every value
// read here is the one the bindings would read if they were installed eagerly at that point. The
// first record's values are copied from it, not read again. Frozen, without prototype, and only
// ever passed to trusted code as an argument.
(function (base) {
    "use strict";
    const record = { __proto__: null }, names = base.keys(base);
    for (let i = 0; i < names.length; i++) record[names[i]] = base[names[i]];
    // Made by the event loop, when there is one, before the document is attached.
    record.queueMicrotask = globalThis.queueMicrotask;
    record.Blob = Blob;
    record.blobArrayBuffer = base.uncurry(Blob.prototype.arrayBuffer);
    record.Event = Event;
    record.EventTarget = EventTarget;
    record.dispatchEvent = base.uncurry(EventTarget.prototype.dispatchEvent);
    record.HTMLCanvasElementPrototype = HTMLCanvasElement.prototype;
    record.HTMLStyleElementPrototype = HTMLStyleElement.prototype;
    record.HTMLLinkElementPrototype = HTMLLinkElement.prototype;
    record.DocumentPrototype = Document.prototype;
    record.createElement = base.uncurry(Document.prototype.createElement);
    record.canvasElement = base.bind(Document.prototype.createElement, document, "canvas");
    record.attribute = base.uncurry(Element.prototype.setAttribute);
    // Made by matrix.js, which runs before this.
    record.DOMMatrix = DOMMatrix;
    record.styleOf = base.uncurry(base.getOwnPropertyDescriptor(Element.prototype, "style").get);
    return base.freeze(record);
})
