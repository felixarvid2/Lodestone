// The record of primordials.js extended with the DOM's values, for the lazy bindings of the DOM
// (see lazy.rs). Evaluated when the document is attached, before any page script, so every value
// read here is the one the bindings would read if they were installed eagerly at that point. The
// first record's values are copied from it, not read again. Frozen, without prototype, and only
// ever passed to trusted code as an argument.
(function (base, matrix, ruleStyle) {
    "use strict";
    const record = { __proto__: null }, names = base.keys(base);
    for (let i = 0; i < names.length; i++) record[names[i]] = base[names[i]];
    // Made by the event loop, when there is one, before the document is attached.
    record.raf = globalThis.requestAnimationFrame;
    record.promiseCtor = Promise;
    record.containsNode = base.uncurry(Node.prototype.contains);
    record.queueMicrotask = globalThis.queueMicrotask;
    record.Blob = Blob;
    record.blobArrayBuffer = base.uncurry(Blob.prototype.arrayBuffer);
    record.Event = Event;
    record.initEvent = base.uncurry(Event.prototype.initEvent);
    record.CloseEvent = CloseEvent;
    record.TrackEvent = TrackEvent;
    record.sendWindow=base.bind(globalThis.dispatchEvent,globalThis);
    record.track=HTMLTrackElement.prototype;
    record.media=HTMLMediaElement.prototype;
    record.decodeURIText=decodeURIComponent;
    record.attr=base.uncurry(Element.prototype.getAttribute);
    record.EventTarget = EventTarget;
    record.dispatchEvent = base.uncurry(EventTarget.prototype.dispatchEvent);
    record.HTMLCanvasElementPrototype = HTMLCanvasElement.prototype;
    record.HTMLStyleElementPrototype = HTMLStyleElement.prototype;
    record.HTMLLinkElementPrototype = HTMLLinkElement.prototype;
    record.DocumentPrototype = Document.prototype;
    record.ElementPrototype = Element.prototype;
    // The interfaces with `style` (ElementCSSInlineStyle).
    record.styled = base.setPrototypeOf([HTMLElement.prototype, SVGElement.prototype, MathMLElement.prototype], null);
    record.HTMLElementPrototype = HTMLElement.prototype;
    record.navigator = navigator;
    record.NavigatorPrototype = Navigator.prototype;
    // An attribute of `navigator`, which is the only object with that interface.
    record.ofNavigator = (name, get) => base.accessor(name, o => {
        if (o !== record.navigator) throw new base.TypeError("Illegal invocation");
        return get();
    });
    record.ShadowRootPrototype = ShadowRoot.prototype;
    record.shadowHost = base.uncurry(base.getOwnPropertyDescriptor(ShadowRoot.prototype, "host").get);
    record.ownerDocument = base.uncurry(base.getOwnPropertyDescriptor(Node.prototype, "ownerDocument").get);
    record.Document = Document;
    record.page = document;
    record.create = Object.create;
    record.upper = base.uncurry(String.prototype.toUpperCase);
    record.lower = base.uncurry(String.prototype.toLowerCase);
    record.trim = base.uncurry(String.prototype.trim);
    record.cut = base.uncurry(String.prototype.slice);
    record.sort = base.uncurry(Array.prototype.sort);
    record.arrayPrototype = Array.prototype;
    // What an interface with indexes and an iterator has for these.
    record.arrayMethods = {__proto__: null, entries: Array.prototype.entries, keys: Array.prototype.keys,
        values: Array.prototype.values, forEach: Array.prototype.forEach};
    record.arrayShift = base.uncurry(Array.prototype.shift);
    record.isInteger = Number.isInteger;
    record.isSafeInteger = Number.isSafeInteger;
    record.mapClear = base.uncurry(Map.prototype.clear);
    record.mapDelete = base.uncurry(Map.prototype.delete);
    record.removeEventListener = base.uncurry(EventTarget.prototype.removeEventListener);
    record.isArray = Array.isArray;
    record.mathFloor = Math.floor;
    record.mathCeil = Math.ceil;
    record.mathRound = Math.round;
    record.mapHas = base.uncurry(Map.prototype.has);
    record.addEventListener = base.uncurry(EventTarget.prototype.addEventListener);
    record.createElement = base.uncurry(Document.prototype.createElement);
    record.canvasElement = base.bind(Document.prototype.createElement, document, "canvas");
    record.attribute = base.uncurry(Element.prototype.setAttribute);
    // A private ensure function. Capturing the public class would install it.
    record.matrix = matrix;
    record.css=CSS;
    record.escapeIdentifier=CSS.escape;
    record.arrayKeys = base.uncurry(Array.prototype.keys);
    record.arrayEntries = base.uncurry(Array.prototype.entries);
    record.computedStyle = getComputedStyle;
    const declaration = CSSStyleDeclaration.prototype;
    record.computedGet = base.uncurry(declaration.getPropertyValue);
    record.computedItem = base.uncurry(declaration.item);
    record.computedSize = base.uncurry(base.getOwnPropertyDescriptor(declaration, "length").get);
    record.ruleStyle = ruleStyle;
    record.styleOf = base.uncurry(base.getOwnPropertyDescriptor(HTMLElement.prototype, "style").get);
    return base.freeze(record);
})
