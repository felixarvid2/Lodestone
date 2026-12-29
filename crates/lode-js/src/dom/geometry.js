// CSSOM View. The host supplies CSS pixels from the current layout, in
// groups of four (client, scroll, offset and content), then parent and clips.
(function (P, expose, C, metrics, fragments, scroll, size, observe) {
    "use strict";
    const define = P.defineProperty, round = P.mathRound, number = C.Number;
    const proto = P.ElementPrototype, window = P.global;
    const rect = node => C.rectData(C.rect(node)), parent = C.parent, root = C.root, mode = C.mode;
    function property(obj, name, get, set) {
        expose(obj, name, {__proto__:null,get, set, configurable: true, enumerable: true});
    }
    function method(obj, name, value) {
        expose(obj, name, {__proto__:null,value, writable: true, configurable: true, enumerable: true});
    }
    const names = ["clientLeft", "clientTop", "clientWidth", "clientHeight",
        "scrollLeft", "scrollTop", "scrollWidth", "scrollHeight",
        "offsetLeft", "offsetTop", "offsetWidth", "offsetHeight"];
    for (let i = 0; i < names.length; ++i) {
        if (i === 4 || i === 5) {
            property(proto, names[i], function () { return metrics(this, i); }, function (value) {
                const n = number(value), g = metrics(this);
                scroll(this, i === 4 ? n : g[4], i === 5 ? n : g[5]);
            });
        } else {
            property(i < 8 ? proto : P.HTMLElementPrototype, names[i], function () { return round(metrics(this, i)); });
        }
    }
    property(P.HTMLElementPrototype, "offsetParent", function () { return metrics(this)[16]; });
    property(proto, "currentCSSZoom", function () { return metrics(this)[20]; });
    const computed=P.computedStyle, read=P.computedGet;
    method(proto,"checkVisibility",function(options){
        if(!fragments(this).length)return false;
        const auto=!!options?.contentVisibilityAuto;
        const opacity=!!(options?.opacityProperty||options?.checkOpacity);
        const visibility=!!(options?.visibilityProperty||options?.checkVisibilityCSS);
        if(visibility&&read(computed(this),"visibility")!=="visible")return false;
        for(let n=this;n;n=parent(n)){
            const style=computed(n),content=read(style,"content-visibility");
            if(content==="hidden"&&n!==this)return false;
            if(auto&&content==="auto"&&metrics(n)[19])return false;
            if(opacity&&read(style,"opacity")==="0")return false;
        }
        return true;
    });
    const offsets = ["scrollX","scrollY","pageXOffset","pageYOffset"];
    for(let i=0;i<offsets.length;i++)
        property(window,offsets[i],()=>metrics(null,4+(i%2)));

    const token={__proto__:null};
    function check(v){
        if(v!==visual)throw new P.TypeError("Expected VisualViewport");
    }
    class VisualViewport extends P.EventTarget {
        constructor(key){if(key!==token)throw new P.TypeError("Illegal constructor");super()}
        get width(){check(this);return size(0)}
        get height(){check(this);return size(1)}
        get offsetLeft(){check(this);return 0}
        get offsetTop(){check(this);return 0}
        get pageLeft(){check(this);return metrics(null,4)}
        get pageTop(){check(this);return metrics(null,5)}
        get scale(){check(this);return 1}
    }
    const visual=new VisualViewport(token);
    let observed=false;
    expose(window,"VisualViewport",{__proto__:null,value:VisualViewport,writable:true,configurable:true});
    expose(window,"visualViewport",{__proto__:null,get(){
        if(!observed){observe(visual);observed=true}
        return visual;
    },configurable:true});
    const types=["resize","scroll","scrollend"];
    for(let i=0;i<types.length;i++){
        const type=types[i];
        let handler=null;
        define(VisualViewport.prototype,"on"+type,{__proto__:null,
            enumerable:true,configurable:true,
            get(){check(this);return handler},
            set(fn){
                check(this);
                if(handler)P.removeEventListener(visual,type,handler);
                handler=typeof fn==="function"?fn:null;
                if(handler)P.addEventListener(visual,type,handler);
            }
        });
    }
    const rectLists=new P.WeakMap();
    function entries(list){
        const values=P.weakMapGet(rectLists,list);
        if(!values)throw new P.TypeError("Expected DOMRectList");
        return values;
    }
    class DOMRectList {
        constructor(){
            const key=arguments[0],values=arguments[1];
            if(key!==token)throw new P.TypeError("Illegal constructor");
            P.weakMapSet(rectLists,this,values);
            for(let i=0;i<values.length;i++)
                define(this,i,{__proto__:null,value:values[i],enumerable:true});
        }
        get length(){return entries(this).length}
        item(i){
            const values=entries(this);
            if(!arguments.length)throw new P.TypeError("Missing index");
            const index=i>>>0;
            return index<values.length?values[index]:null;
        }
        [P.iterator](){return P.arrayValues(entries(this))}
    }
    const rectList=values=>new DOMRectList(token,values);
    expose(window,"DOMRectList",{__proto__:null,value:DOMRectList,writable:true,configurable:true});
    method(proto, "getClientRects", function () {return rectList(fragments(this))});
    function behaviorOf(value){
        if(value===undefined)return "auto";
        const s=P.String(value);
        if(s!=="auto"&&s!=="smooth"&&s!=="instant")throw new P.TypeError("Invalid scroll behavior");
        return s;
    }
    function align(value,fallback){
        if(value===undefined)return fallback;
        const s=P.String(value);
        if(s!=="start"&&s!=="end"&&s!=="center"&&s!=="nearest")throw new P.TypeError("Invalid scroll alignment");
        return s;
    }
    function move(node, x, y, relative) {
        let behavior;
        if (x != null && typeof x === "object") {
            behavior=behaviorOf(x.behavior);
            const options=x;
            x=options.left;
            y=options.top;
        }
        if (x !== undefined) x = number(x);
        if (y !== undefined) y = number(y);
        const g = metrics(node);
        scroll(node, x === undefined ? g[4] : relative ? g[4]+x : x,
                     y === undefined ? g[5] : relative ? g[5]+y : y,behavior,relative);
    }
    for (let i=0;i<2;i++) {
        const obj=i?window:proto;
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
        return P.abs(start) < P.abs(end) ? start : end;
    }
    method(proto, "scrollIntoView", function (options) {
        // Coerce once, before the first layout read or scroll. A page getter
        // must not change later scrollports halfway through this operation.
        const dict=options!==null&&typeof options==="object"?options:undefined;
        const behavior=behaviorOf(dict?.behavior);
        const block=align(dict?.block,options===false?"end":"start");
        const raw=dict?.container,container=raw===undefined?"all":P.String(raw);
        if(container!=="all"&&container!=="nearest")throw new P.TypeError("Invalid scroll container");
        const inline=align(dict?.inline,"nearest");
        if (!fragments(this).length) return;
        const html = root(P.page);
        // In quirks mode the page's scroll position is not that of the root element.
        const view = mode(P.page) === "BackCompat" ? null : html;
        // Work from the inside out. Each move changes the rect relative to
        // the next scrollport, even when clamping consumed only part of it.
        // What is around a fixed box does not move it.
        let g = metrics(this);
        for (let p = parent(this); p && !g[21]; p = parent(p)) {
            g = metrics(p === html ? view : p);
            if (p !== html && !g[17] && !g[18]) continue;
            const port = p === html ? {__proto__:null,x: 0, y: 0} : rect(p);
            const r = rect(this);
            scroll(p === html ? view : p, g[4] + delta(r.x-port.x-g[0], r.width, g[2], inline),
                      g[5] + delta(r.y-port.y-g[1], r.height, g[3], block),behavior);
            if(container==="nearest")break;
        }
    });
    // Of WebKit, in every browser but one: an element in full view stays where it is, another
    // goes to the middle, or with `false` to the nearest edge.
    method(proto, "scrollIntoViewIfNeeded", function (center = true) {
        const place=center?"center":"nearest";
        if (!fragments(this).length) return;
        const html = root(P.page);
        const view = mode(P.page) === "BackCompat" ? null : html;
        let g = metrics(this);
        for (let p = parent(this); p && !g[21]; p = parent(p)) {
            g = metrics(p === html ? view : p);
            if (p !== html && !g[17] && !g[18]) continue;
            const port = p === html ? {__proto__:null,x: 0, y: 0} : rect(p);
            const r = rect(this), x = r.x-port.x-g[0], y = r.y-port.y-g[1];
            scroll(p === html ? view : p,
                g[4] + (x >= 0 && x+r.width <= g[2] ? 0 : delta(x, r.width, g[2], place)),
                g[5] + (y >= 0 && y+r.height <= g[3] ? 0 : delta(y, r.height, g[3], place)));
        }
    });
    return {__proto__:null,fragments,rectList};
})
