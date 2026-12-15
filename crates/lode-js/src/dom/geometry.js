// CSSOM View. The host supplies CSS pixels from the current layout, in
// groups of four (client, scroll, offset and content), then parent and clips.
(function (metrics, fragments, scroll) {
    "use strict";
    const define = Object.defineProperty, round = Math.round, number = Number;
    const proto = Element.prototype;
    const rect = Function.call.bind(proto.getBoundingClientRect);
    const parent = Function.call.bind(Object.getOwnPropertyDescriptor(Node.prototype, "parentElement").get);
    const root = Function.call.bind(Object.getOwnPropertyDescriptor(Document.prototype, "documentElement").get);
    function property(obj, name, get, set) {
        define(obj, name, {__proto__:null,get, set, configurable: true, enumerable: true});
    }
    function method(obj, name, value) {
        define(obj, name, {__proto__:null,value, writable: true, configurable: true, enumerable: true});
    }
    const names = ["clientLeft", "clientTop", "clientWidth", "clientHeight",
        "scrollLeft", "scrollTop", "scrollWidth", "scrollHeight",
        "offsetLeft", "offsetTop", "offsetWidth", "offsetHeight"];
    for (let i = 0; i < names.length; ++i) {
        if (i === 4 || i === 5) {
            property(proto, names[i], function () { return metrics(this)[i]; }, function (value) {
                const n = number(value), g = metrics(this);
                scroll(this, i === 4 ? n : g[4], i === 5 ? n : g[5]);
            });
        } else {
            property(proto, names[i], function () { return round(metrics(this)[i]); });
        }
    }
    property(proto, "offsetParent", function () { return metrics(this)[16]; });
    const computed=getComputedStyle;
    method(proto,"checkVisibility",function(options){
        if(!fragments(this).length)return false;
        const auto=!!options?.contentVisibilityAuto;
        const opacity=!!(options?.opacityProperty||options?.checkOpacity);
        const visibility=!!(options?.visibilityProperty||options?.checkVisibilityCSS);
        if(visibility&&computed(this).visibility!=="visible")return false;
        for(let n=this;n;n=parent(n)){
            const style=computed(n);
            if(style.contentVisibility==="hidden"&&n!==this)return false;
            if(auto&&style.contentVisibility==="auto"&&metrics(n)[19])return false;
            if(opacity&&style.opacity==="0")return false;
        }
        return true;
    });
    for (const [name, i] of [["scrollX", 4], ["scrollY", 5], ["pageXOffset", 4], ["pageYOffset", 5]]) {
        property(window, name, () => metrics(null)[i]);
    }
    class VisualViewport extends EventTarget {
        get width(){return window.innerWidth}
        get height(){return window.innerHeight}
        get offsetLeft(){return 0}
        get offsetTop(){return 0}
        get pageLeft(){return metrics(null)[4]}
        get pageTop(){return metrics(null)[5]}
        get scale(){return 1}
    }
    const visual=new VisualViewport();
    define(window,"VisualViewport",{__proto__:null,value:VisualViewport,writable:true,configurable:true});
    define(window,"visualViewport",{__proto__:null,get:()=>visual,configurable:true});
    for(const type of ["resize","scroll","scrollend"]){
        let handler=null;
        property(VisualViewport.prototype,"on"+type,()=>handler,fn=>{
            if(handler)visual.removeEventListener(type,handler);
            handler=typeof fn==="function"?fn:null;
            if(handler)visual.addEventListener(type,fn);
        });
    }
    method(proto, "getClientRects", function () {
        const list = fragments(this);
        define(list, "item", {__proto__:null,value: i => list[i >>> 0] ?? null});
        return list;
    });
    function move(node, x, y, relative) {
        const behavior=x?.behavior;
        if (x != null && typeof x === "object") {
            y = x.top;
            x = x.left;
        }
        if (x !== undefined) x = number(x);
        if (y !== undefined) y = number(y);
        const g = metrics(node);
        scroll(node, x === undefined ? g[4] : relative ? g[4]+x : x,
                     y === undefined ? g[5] : relative ? g[5]+y : y,behavior);
    }
    for (const obj of [proto, window]) {
        const to = function (x, y) { move(obj === window ? null : this, x, y, false); };
        method(obj, "scroll", to);
        method(obj, "scrollTo", to);
        method(obj, "scrollBy", function (x, y) { move(obj === window ? null : this, x, y, true); });
    }
    function delta(start, size, port, align) {
        const end = start + size - port;
        if (align === "center") return (start + end) / 2;
        if (align === "end") return end;
        if (align === "start") return start;
        if ((start <= 0 && end >= 0) || (start >= 0 && end <= 0)) return 0;
        return Math.abs(start) < Math.abs(end) ? start : end;
    }
    method(proto, "scrollIntoView", function (options) {
        const block = options === false ? "end" : options?.block ?? "start";
        const inline = options?.inline ?? "nearest";
        if (!fragments(this).length) return;
        const html = root(document);
        // Work from the inside out. Each move changes the rect relative to
        // the next scrollport, even when clamping consumed only part of it.
        for (let p = parent(this); p; p = parent(p)) {
            const g = metrics(p);
            if (p !== html && !g[17] && !g[18]) continue;
            const port = p === html ? {x: 0, y: 0} : rect(p);
            const r = rect(this);
            scroll(p, g[4] + delta(r.x-port.x-g[0], r.width, g[2], inline),
                      g[5] + delta(r.y-port.y-g[1], r.height, g[3], block),options?.behavior);
        }
    });
    return visual;
})
