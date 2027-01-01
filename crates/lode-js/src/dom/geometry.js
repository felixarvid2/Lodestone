// CSSOM View. The host supplies CSS pixels from the current layout, in
// groups of four (client, scroll, offset and content), then parent and clips.
(function (P, expose, C, metrics, fragments, scroll, size, observe, nodeTransform, nodeQuads, container, pseudoElement) {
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
    // ---- CSSOM View GeometryUtils (CSSOM View 1 section 11.1) ----
    const Matrix = P.matrix(), identity = [1, 0, 0, 1, 0, 0];
    function multiply(m, n) {
        return [
            m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]
        ];
    }
    function invert(m) {
        const det = m[0] * m[3] - m[1] * m[2];
        if (!det || !P.isFinite(det)) return identity;
        const a = m[3] / det, b = -m[1] / det, c = -m[2] / det, d = m[0] / det;
        const r = [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])];
        for (let i = 0; i < 6; i++) if (!P.isFinite(r[i])) return identity;
        return r;
    }
    function translate(x, y) { return [1, 0, 0, 1, x, y]; }
    function apply(m, x, y) {
        return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
    }
    function checkNode(v) {
        if (v === null || (typeof v !== "object" && typeof v !== "function"))
            throw new P.TypeError("parameter is not of type GeometryNode");
        if (pseudoElement(v) !== null) return v;
        const t = C.type(v);
        if (t !== 1 && t !== 3 && t !== 9)
            throw new P.TypeError("parameter is not of type GeometryNode");
        return v;
    }
    function documentOf(v) {
        const el = pseudoElement(v);
        if (el !== null) return C.owner(el);
        const d = C.owner(v);
        return d === null ? v : d;
    }
    function dictionary(v) {
        if (v === undefined || v === null) return null;
        if (typeof v !== "object" && typeof v !== "function")
            throw new P.TypeError("Expected a dictionary");
        return v;
    }
    function boxType(v) {
        if (v === undefined) return 0;
        const s = P.String(v);
        if (s === "border") return 0;
        if (s === "margin") return 1;
        if (s === "padding") return 2;
        if (s === "content") return 3;
        throw new P.TypeError("Invalid CSSBoxType value: " + s);
    }
    function convertOptions(opts) {
        if (opts === null) return [0, 0];
        const fromBox = boxType(opts.fromBox);
        const toBox = boxType(opts.toBox);
        return [fromBox, toBox];
    }
    function readPoint(v) {
        if (v === undefined || v === null) return [0, 0];
        if (typeof v !== "object" && typeof v !== "function")
            throw new P.TypeError("Expected DOMPointInit");
        const x = v.x, rx = number(x === undefined ? 0 : x);
        const y = v.y, ry = number(y === undefined ? 0 : y);
        const z = v.z; if (z !== undefined) number(z);
        const w = v.w; if (w !== undefined) number(w);
        return [rx, ry];
    }
    function notFound() {
        return new P.DOMException("The node has no layout box", "NotFoundError");
    }
    function geometryInfo(node, kind) {
        const g = nodeTransform(node, kind);
        return {__proto__: null, m: [g[0], g[1], g[2], g[3], g[4], g[5]],
            ox: g[6], oy: g[7], has: !!g[8]};
    }
    function docChain(doc) {
        const docs = [doc], frames = [];
        let current = doc;
        for (let i = 0; i < 64; i++) {
            const c = container(current);
            if (!c) break;
            const parent = c[0];
            let seen = false;
            for (let j = 0; j < docs.length; j++) if (docs[j] === parent) seen = true;
            if (seen) break;
            docs.push(parent);
            frames.push(c[1]);
            current = parent;
        }
        return {__proto__: null, docs, frames};
    }
    function checkDocuments(a, b) {
        const ca = docChain(a), cb = docChain(b);
        let best = null;
        for (let i = 0; i < ca.docs.length; i++)
            for (let j = 0; j < cb.docs.length; j++)
                if (ca.docs[i] === cb.docs[j] && (!best || i + j < best[0] + best[1]))
                    best = [i, j];
        if (!best)
            throw new P.DOMException("The documents are not same origin", "SecurityError");
        return [ca, cb];
    }
    // Where a document's viewport is in the top document's viewport.
    function viewportChain(chain) {
        let m = identity;
        for (let k = chain.docs.length - 2; k >= 0; k--) {
            const g = geometryInfo(chain.frames[k], 3);
            let step = identity;
            if (g.has)
                step = multiply([g.m[0], g.m[1], g.m[2], g.m[3], g.m[4], g.m[5]],
                    translate(g.ox, g.oy));
            m = multiply(m, step);
        }
        return m;
    }
    function conversion(node, from, fromBox, toBox) {
        const nodeDoc = documentOf(node), fromDoc = documentOf(from);
        const [thisChain, fromChain] = checkDocuments(nodeDoc, fromDoc);
        const fromGeo = geometryInfo(from, fromBox);
        const thisGeo = geometryInfo(node, toBox);
        if (!fromGeo.has || !thisGeo.has) throw notFound();
        const thisM = multiply(viewportChain(thisChain), thisGeo.m);
        const fromM = multiply(viewportChain(fromChain), fromGeo.m);
        return {__proto__: null, fromGeo, thisGeo,
            map: multiply(invert(thisM), fromM)};
    }
    function mapPoint(info, x, y) {
        const p = apply(info.map, x + info.fromGeo.ox, y + info.fromGeo.oy);
        return [p[0] - info.thisGeo.ox, p[1] - info.thisGeo.oy];
    }
    function convertQuad(node, points, from, fromBox, toBox) {
        const info = conversion(node, from, fromBox, toBox);
        const a = mapPoint(info, points[0][0], points[0][1]);
        const b = mapPoint(info, points[1][0], points[1][1]);
        const c = mapPoint(info, points[2][0], points[2][1]);
        const d = mapPoint(info, points[3][0], points[3][1]);
        return Matrix.quad(a[0], a[1], b[0], b[1], c[0], c[1], d[0], d[1]);
    }
    function getBoxQuads(node, options) {
        const opts = dictionary(options);
        let box = 0, rel;
        if (opts === null) {
            rel = documentOf(node);
        } else {
            box = boxType(opts.box);
            const raw = opts.relativeTo;
            if (raw === undefined) rel = documentOf(node);
            else if (raw === null) throw new P.TypeError("relativeTo is not of type GeometryNode");
            else rel = checkNode(raw);
        }
        checkNode(node);
        const nodeDoc = documentOf(node), relDoc = documentOf(rel);
        const [nodeChain, relChain] = checkDocuments(nodeDoc, relDoc);
        const relGeo = geometryInfo(rel, 0);
        if (!relGeo.has) throw notFound();
        const relM = multiply(viewportChain(relChain), relGeo.m);
        const m = multiply(invert(relM), viewportChain(nodeChain));
        const flat = nodeQuads(node, box), out = [];
        for (let i = 0; i + 7 < flat.length; i += 8) {
            const a = apply(m, flat[i], flat[i + 1]);
            const b = apply(m, flat[i + 2], flat[i + 3]);
            const c = apply(m, flat[i + 4], flat[i + 5]);
            const d = apply(m, flat[i + 6], flat[i + 7]);
            out.push(Matrix.quad(a[0], a[1], b[0], b[1], c[0], c[1], d[0], d[1]));
        }
        return out;
    }
    function geometryMembers(proto) {
        method(proto, "getBoxQuads", function () {
            return getBoxQuads(this, arguments.length > 0 ? arguments[0] : undefined);
        });
        method(proto, "convertQuadFromNode", function (quad, from) {
            if (arguments.length < 2) throw new P.TypeError("2 arguments required");
            const dict = dictionary(quad);
            const points = [
                readPoint(dict ? dict.p1 : undefined), readPoint(dict ? dict.p2 : undefined),
                readPoint(dict ? dict.p3 : undefined), readPoint(dict ? dict.p4 : undefined)
            ];
            const source = checkNode(from);
            const opts = convertOptions(dictionary(arguments.length > 2 ? arguments[2] : undefined));
            checkNode(this);
            return convertQuad(this, points, source, opts[0], opts[1]);
        });
        method(proto, "convertRectFromNode", function (rect, from) {
            if (arguments.length < 2) throw new P.TypeError("2 arguments required");
            if (rect === null || (typeof rect !== "object" && typeof rect !== "function"))
                throw new P.TypeError("parameter 1 is not of type DOMRectReadOnly");
            const data = C.rectData(rect);
            const x = data.x, y = data.y, w = data.width, h = data.height;
            const source = checkNode(from);
            const opts = convertOptions(dictionary(arguments.length > 2 ? arguments[2] : undefined));
            checkNode(this);
            return convertQuad(this,
                [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
                source, opts[0], opts[1]);
        });
        method(proto, "convertPointFromNode", function (point, from) {
            if (arguments.length < 2) throw new P.TypeError("2 arguments required");
            const p = readPoint(point);
            const source = checkNode(from);
            const opts = convertOptions(dictionary(arguments.length > 2 ? arguments[2] : undefined));
            checkNode(this);
            const info = conversion(this, source, opts[0], opts[1]);
            const out = mapPoint(info, p[0], p[1]);
            return Matrix.point(out[0], out[1]);
        });
    }
    geometryMembers(proto);
    geometryMembers(C.TextProto);
    geometryMembers(C.DocumentProto);
    geometryMembers(C.PseudoProto);
    return {__proto__:null,fragments,rectList};
})
