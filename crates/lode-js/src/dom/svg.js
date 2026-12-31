// The SVG DOM (SVG 2: basic data types, coordinate systems, document structure), installed lazily
// (see lazy.rs and svg.rs, whose table names every property defined here).
//
// Values reflect the content attribute live: a value object or a list remembers the element and
// the attribute and reads it again when the document has changed, and a change through the object
// writes it back. `animVal` is a second, read-only object over the same attribute (there is no
// SMIL). The members of the element interfaces are already on their prototypes, as native
// functions that call the ones this binding returns.
(function (P, expose, info, bounds, outline, ownerSvg, clientRect, parentOf, hrefOf, byId,
    characters, removeAttribute, revision, animatedValue, pauseAnimations, unpauseAnimations,
    animationsPaused, currentTime, setCurrentTime) {
    "use strict";
    const def = P.defineProperty, proto = P.setPrototypeOf, create = P.create, own = P.getOwnPropertyDescriptor;
    const T = P.TypeError, RangeE = P.RangeError, E = P.DOMException, finite = P.isFinite;
    const fround = P.fround, abs = P.abs, floor = P.mathFloor, sin = P.sin, cos = P.cos, tan = P.tan;
    const atan2 = P.atan2, sqrt = P.sqrt, RAD = P.PI / 180;
    const attr = P.attr, setAttr = P.attribute, exec = P.regexpExec, lower = P.toLower;
    const cut = P.cut, indexOf = P.indexString, precision = P.toPrecision, str = P.String;
    const ownerDocument = P.ownerDocument, page = P.page;
    const computed = P.computedStyle, styleValue = P.computedGet, iterate = P.arrayValues;
    const wm = new P.WeakMap(), states = wm, lists = new P.WeakMap(), caches = new P.WeakMap();
    const get = P.weakMapGet, put = P.weakMapSet;
    // The most items a list holds (SECURITY_MODEL.md) and the deepest chain a matrix walks.
    const MAX_ITEMS = 65536, MAX_DEPTH = 512;
    const key = { __proto__: null };
    const array = () => proto([], null);

    // ---- conversions ----
    function number(v) {
        const n = +v;
        if (!finite(n)) throw new T("The provided value is non-finite");
        return n;
    }
    function single(v) {
        const n = fround(number(v));
        if (!finite(n)) throw new T("The provided float value is non-finite");
        return n;
    }
    function need(count, wanted) {
        if (count < wanted) throw new T("Not enough arguments");
    }
    function fail(name, message) { throw new E(message, name); }
    // Six significant digits, as browsers serialize the values of these attributes.
    function format(n) {
        if (n === 0) return "0";
        const s = precision(n, 6), e = indexOf(s, "e");
        let digits = e < 0 ? s : cut(s, 0, e);
        if (indexOf(digits, ".") >= 0) {
            let end = digits.length;
            while (digits[end - 1] === "0") end--;
            if (digits[end - 1] === ".") end--;
            digits = cut(digits, 0, end);
        }
        return e < 0 ? digits : digits + cut(s, e);
    }
    function join(items, separator, text) {
        let out = "";
        for (let i = 0; i < items.length; i++) {
            if (i) out += separator;
            out += text(items[i]);
        }
        return out;
    }

    // ---- attribute grammars ----
    const NUMBER = /[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?/y;
    const SPACE = /[ \t\n\f\r]*/y, SEPARATOR = /[ \t\n\f\r]*(?:,[ \t\n\f\r]*)?/y;
    const FUNCTION = /(matrix|translate|scale|rotate|skewX|skewY)[ \t\n\f\r]*\(/y;
    const LENGTH = /^[ \t\n\f\r]*([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)(%|[eE][mMxX]|[pP][xXtTcC]|[cCmM][mM]|[iI][nN])?[ \t\n\f\r]*$/;
    const ANGLE = /^[ \t\n\f\r]*([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)(deg|rad|grad)?[ \t\n\f\r]*$/;
    const ASPECT = /^[ \t\n\f\r]*(none|x(?:Min|Mid|Max)Y(?:Min|Mid|Max))(?:[ \t\n\f\r]+(meet|slice))?[ \t\n\f\r]*$/;
    function at(re, s, i) {
        re.lastIndex = i;
        return exec(re, s);
    }
    function skip(re, s, i) {
        const m = at(re, s, i);
        return m === null ? i : i + m[0].length;
    }
    // Numbers from `i` up to `close` (or the end), or null for anything else.
    function scan(s, i, close) {
        const out = array();
        i = skip(SPACE, s, i);
        while (i < s.length && s[i] !== close) {
            if (out.length) i = skip(SEPARATOR, s, i);
            const m = at(NUMBER, s, i);
            if (m === null) return null;
            const n = +m[0];
            if (!finite(n)) return null;
            if (out.length >= 2 * MAX_ITEMS) throw new RangeE("SVG list is too long");
            out[out.length] = n;
            i = skip(SPACE, s, i + m[0].length);
        }
        out.end = i;
        return out;
    }
    function numbers(s) {
        const out = s === null ? array() : scan(s, 0);
        return out === null ? array() : out;
    }
    function oneNumber(s, fallback) {
        const n = s === null ? null : scan(s, 0);
        return n !== null && n.length === 1 ? n[0] : fallback;
    }
    const UNITS = proto(["", "", "%", "em", "ex", "px", "cm", "mm", "in", "pt", "pc"], null);
    function parseLength(s) {
        const m = s === null ? null : exec(LENGTH, s);
        if (m === null) return null;
        const v = fround(+m[1]), suffix = m[2] === undefined ? "" : lower(m[2]);
        if (!finite(v)) return null;
        for (let u = 1; u < UNITS.length; u++) if (UNITS[u] === suffix) return proto([u, v], null);
        return null;
    }
    const ANGLES = proto(["", "", "deg", "rad", "grad"], null);
    function parseAngle(s) {
        const m = s === null ? null : exec(ANGLE, s);
        if (m === null) return null;
        const v = fround(+m[1]);
        if (!finite(v)) return null;
        for (let u = 2; u < ANGLES.length; u++) if (ANGLES[u] === m[2]) return proto([u, v], null);
        return proto([1, v], null);
    }
    const ALIGNS = proto(["", "none", "xMinYMin", "xMidYMin", "xMaxYMin", "xMinYMid", "xMidYMid",
        "xMaxYMid", "xMinYMax", "xMidYMax", "xMaxYMax"], null);
    function parseAspect(s) {
        const m = s === null ? null : exec(ASPECT, s);
        if (m !== null) {
            for (let i = 1; i < ALIGNS.length; i++) {
                if (ALIGNS[i] === m[1]) return proto([i, m[2] === "slice" ? 2 : 1], null);
            }
        }
        return proto([6, 1], null);
    }

    // ---- matrices: [a, b, c, d, e, f] ----
    const matrix = (a, b, c, d, e, f) => proto([a, b, c, d, e, f], null);
    const unit = () => matrix(1, 0, 0, 1, 0, 0);
    const copy6 = m => matrix(m[0], m[1], m[2], m[3], m[4], m[5]);
    const times = (m, n) => matrix(
        m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]);
    const translation = (x, y) => matrix(1, 0, 0, 1, x, y);
    const scaling = (x, y) => matrix(x, 0, 0, y, 0, 0);
    function rotation(angle) {
        const c = cos(angle * RAD), s = sin(angle * RAD);
        return matrix(c, s, -s, c, 0, 0);
    }
    const skewingX = a => matrix(1, 0, tan(a * RAD), 1, 0, 0);
    const skewingY = a => matrix(1, tan(a * RAD), 0, 1, 0, 0);

    // ---- transforms: {type, angle, cx, cy, m} ----
    function transform(type, angle, cx, cy, m) {
        return { __proto__: null, type, angle, cx, cy, m };
    }
    function assign(to, from) {
        for (let i = 0; i < 6; i++) to[i] = from[i];
    }
    function setTranslate(t, x, y) { t.type = 2; t.angle = t.cx = t.cy = 0; assign(t.m, translation(x, y)); }
    function setScale(t, x, y) { t.type = 3; t.angle = t.cx = t.cy = 0; assign(t.m, scaling(x, y)); }
    function setRotate(t, angle, cx, cy) {
        t.type = 4; t.angle = angle; t.cx = cx; t.cy = cy;
        const m = rotation(angle);
        m[4] = cx - m[0] * cx - m[2] * cy;
        m[5] = cy - m[1] * cx - m[3] * cy;
        assign(t.m, m);
    }
    function setSkew(t, type, angle) {
        t.type = type; t.angle = angle; t.cx = t.cy = 0;
        assign(t.m, type === 5 ? skewingX(angle) : skewingY(angle));
    }
    function setMatrixValues(t, m) { t.type = 1; t.angle = t.cx = t.cy = 0; assign(t.m, m); }
    function parseTransforms(s) {
        const out = array();
        if (s === null) return out;
        let i = skip(SPACE, s, 0);
        while (i < s.length) {
            if (out.length) i = skip(SEPARATOR, s, i);
            const f = at(FUNCTION, s, i);
            if (f === null) return array();
            const v = scan(s, i + f[0].length, ")");
            if (v === null || s[v.end] !== ")") return array();
            i = skip(SPACE, s, v.end + 1);
            const n = v.length, name = f[1], t = transform(1, 0, 0, 0, unit());
            if (name === "matrix" && n === 6) assign(t.m, v);
            else if (name === "translate" && (n === 1 || n === 2)) setTranslate(t, v[0], n === 2 ? v[1] : 0);
            else if (name === "scale" && (n === 1 || n === 2)) setScale(t, v[0], n === 2 ? v[1] : v[0]);
            else if (name === "rotate" && (n === 1 || n === 3)) setRotate(t, v[0], n === 3 ? v[1] : 0, n === 3 ? v[2] : 0);
            else if (name === "skewX" && n === 1) setSkew(t, 5, v[0]);
            else if (name === "skewY" && n === 1) setSkew(t, 6, v[0]);
            else return array();
            if (out.length >= MAX_ITEMS) throw new RangeE("SVG list is too long");
            out[out.length] = t;
        }
        return out;
    }
    function transformText(t) {
        const m = t.m;
        switch (t.type) {
        case 2: return "translate(" + format(m[4]) + " " + format(m[5]) + ")";
        case 3: return "scale(" + format(m[0]) + " " + format(m[3]) + ")";
        case 4: return "rotate(" + format(t.angle) +
            (t.cx || t.cy ? " " + format(t.cx) + " " + format(t.cy) : "") + ")";
        case 5: return "skewX(" + format(t.angle) + ")";
        case 6: return "skewY(" + format(t.angle) + ")";
        default: return "matrix(" + join(m, " ", format) + ")";
        }
    }

    // ---- interfaces ----
    // The attributes and operations of WebIDL are enumerable.
    function publish(cls, constants) {
        const p = cls.prototype, names = P.reflectOwnKeys(p);
        for (let i = 0; i < names.length; i++) {
            const k = names[i];
            if (k === "constructor" || typeof k !== "string") continue;
            const d = own(p, k);
            proto(d, null);
            d.enumerable = true;
            def(p, k, d);
        }
        if (constants !== undefined) {
            for (let i = 0; i < constants.length; i++) {
                const d = { __proto__: null, value: i, enumerable: true };
                def(cls, constants[i], d);
                def(p, constants[i], d);
            }
        }
        expose(P.global, cls.name, { __proto__: null, value: cls, writable: true, configurable: true });
    }
    function illegal(k) {
        if (k !== key) throw new T("Illegal constructor");
    }

    // ---- value objects ----
    // The state of a value: its kind, the data, whether it is read-only, and what it belongs to
    // (`o`, with `sync` and `write`; null for a value of its own).
    function state(kind, d, o) {
        return { __proto__: null, kind, d, o, ro: false, obj: undefined, matrix: undefined,
            context: null, direction: 2, text: undefined };
    }
    const classes = { __proto__: null };
    function object(s) {
        if (s.obj === undefined) {
            s.obj = create(classes[s.kind].prototype);
            put(states, s.obj, s);
        }
        return s.obj;
    }
    function raw(o, kind) {
        const s = get(states, o);
        if (s === undefined || s.kind !== kind) throw new T("Illegal invocation");
        return s;
    }
    function read(o, kind) {
        const s = raw(o, kind);
        if (s.o !== null) s.o.sync();
        return s;
    }
    function writable(s) {
        if (s.ro) fail("NoModificationAllowedError", "This object is read-only");
    }
    // For a change: the arguments are converted before the attribute is read.
    function edit(o, kind) {
        const s = read(o, kind);
        writable(s);
        return s;
    }
    function commit(s) {
        s.text = undefined;
        if (s.o !== null) s.o.write();
    }
    // The text of a list item, kept while the item does not change.
    function cached(s, make) {
        if (s.text === undefined) s.text = make(s.d);
        return s.text;
    }
    function fields(cls, kind, names, convert) {
        for (let i = 0; i < names.length; i++) {
            def(cls.prototype, names[i], {
                __proto__: null, configurable: true,
                get() { return read(this, kind).d[i]; },
                set(v) {
                    const value = convert(v), s = edit(this, kind);
                    s.d[i] = value;
                    commit(s);
                },
            });
        }
    }

    class SVGNumber {
        constructor(k) { illegal(k); }
    }
    fields(SVGNumber, "number", proto(["value"], null), single);
    const numberText = d => format(d[0]);

    // Whether `el` is in the document of the page, which alone has styles and boxes.
    const rendered = el => parentOf(el, true) && ownerDocument(el) === page;
    // ---- lengths ----
    function compute(el, property) { return styleValue(computed(el), property); }
    function pixels(s) {
        const n = s.length > 2 && cut(s, -2) === "px" ? +cut(s, 0, -2) : 0;
        return finite(n) ? n : 0;
    }
    // The pixels of one unit, for the element and the axis a length belongs to.
    function factor(s, u) {
        switch (u) {
        case 1: case 5: return 1;
        case 6: return 96 / 2.54;
        case 7: return 96 / 25.4;
        case 8: return 96;
        case 9: return 96 / 72;
        case 10: return 16;
        }
        const el = s.context;
        if (el === null || !rendered(el)) fail("NotSupportedError", "Could not resolve relative length");
        if (u === 3 || u === 4) return pixels(compute(el, "font-size")) / (u === 3 ? 1 : 2);
        const size = viewportOf(el, 0);
        if (s.direction === 0) return size[0] / 100;
        if (s.direction === 1) return size[1] / 100;
        return sqrt((size[0] * size[0] + size[1] * size[1]) / 2) / 100;
    }
    function inPixels(s) {
        const u = s.d[0];
        return fround(s.d[1] * (u === 1 || u === 5 ? 1 : factor(s, u)));
    }
    const lengthText = d => format(d[1]) + UNITS[d[0]];
    function unitType(v, last) {
        const u = +v & 0xffff;
        if (u < 1 || u > last) fail("NotSupportedError", "Unsupported unit type");
        return u;
    }
    class SVGLength {
        constructor(k) { illegal(k); }
        get unitType() { return read(this, "length").d[0]; }
        get value() { return inPixels(read(this, "length")); }
        set value(v) {
            const value = single(v), s = edit(this, "length");
            s.d[1] = fround(value / factor(s, s.d[0]));
            commit(s);
        }
        get valueInSpecifiedUnits() { return read(this, "length").d[1]; }
        set valueInSpecifiedUnits(v) {
            const value = single(v), s = edit(this, "length");
            s.d[1] = value;
            commit(s);
        }
        get valueAsString() { return lengthText(read(this, "length").d); }
        set valueAsString(v) {
            const d = parseLength(`${v}`), s = edit(this, "length");
            if (d === null) fail("SyntaxError", "Invalid length");
            s.d[0] = d[0];
            s.d[1] = d[1];
            commit(s);
        }
        newValueSpecifiedUnits(u, v) {
            need(arguments.length, 2);
            const type = unitType(u, 10), value = single(v), s = edit(this, "length");
            s.d[0] = type;
            s.d[1] = value;
            commit(s);
        }
        convertToSpecifiedUnits(u) {
            need(arguments.length, 1);
            const type = unitType(u, 10), s = edit(this, "length");
            const value = inPixels(s);
            s.d[1] = fround(value / factor(s, type));
            s.d[0] = type;
            commit(s);
        }
    }

    // ---- angles ----
    const DEGREES = proto([1, 1, 1, 180 / P.PI, 0.9], null);
    const angleText = d => format(d[1]) + ANGLES[d[0]];
    const inDegrees = d => fround(d[1] * DEGREES[d[0]]);
    class SVGAngle {
        constructor(k) { illegal(k); }
        get unitType() { return read(this, "angle").d[0]; }
        get value() { return inDegrees(read(this, "angle").d); }
        set value(v) {
            const value = single(v), s = edit(this, "angle");
            s.d[1] = fround(value / DEGREES[s.d[0]]);
            commit(s);
        }
        get valueInSpecifiedUnits() { return read(this, "angle").d[1]; }
        set valueInSpecifiedUnits(v) {
            const value = single(v), s = edit(this, "angle");
            s.d[1] = value;
            commit(s);
        }
        get valueAsString() { return angleText(read(this, "angle").d); }
        set valueAsString(v) {
            const d = parseAngle(`${v}`), s = edit(this, "angle");
            if (d === null) fail("SyntaxError", "Invalid angle");
            s.d[0] = d[0];
            s.d[1] = d[1];
            commit(s);
        }
        newValueSpecifiedUnits(u, v) {
            need(arguments.length, 2);
            const type = unitType(u, 4), value = single(v), s = edit(this, "angle");
            s.d[0] = type;
            s.d[1] = value;
            commit(s);
        }
        convertToSpecifiedUnits(u) {
            need(arguments.length, 1);
            const type = unitType(u, 4), s = edit(this, "angle");
            s.d[1] = fround(inDegrees(s.d) / DEGREES[type]);
            s.d[0] = type;
            commit(s);
        }
    }

    // ---- points, rects, matrices ----
    function newPoint(x, y) { return object(state("point", proto([fround(x), fround(y)], null), null)); }
    function newRect(x, y, w, h) {
        return object(state("rect", proto([fround(x), fround(y), fround(w), fround(h)], null), null));
    }
    function newMatrix(m) { return object(state("matrix", m, null)); }
    class SVGPoint {
        constructor(k) { illegal(k); }
        matrixTransform(o) {
            const p = read(this, "point").d, m = read(o, "matrix").d;
            return newPoint(m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]);
        }
    }
    fields(SVGPoint, "point", proto(["x", "y"], null), single);
    const pointText = d => format(d[0]) + " " + format(d[1]);
    class SVGRect {
        constructor(k) { illegal(k); }
    }
    fields(SVGRect, "rect", proto(["x", "y", "width", "height"], null), single);
    // A new matrix: this one times `n`.
    const after = (o, n) => newMatrix(times(read(o, "matrix").d, n));
    class SVGMatrix {
        constructor(k) { illegal(k); }
        multiply(o) {
            const m = read(this, "matrix").d;
            return newMatrix(times(m, read(o, "matrix").d));
        }
        inverse() {
            const m = read(this, "matrix").d;
            const det = m[0] * m[3] - m[1] * m[2];
            if (!det || !finite(det)) fail("InvalidStateError", "The matrix is not invertible");
            return newMatrix(matrix(m[3] / det, -m[1] / det, -m[2] / det, m[0] / det,
                (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det));
        }
        translate(x, y) { need(arguments.length, 2); return after(this, translation(single(x), single(y))); }
        scale(s) { need(arguments.length, 1); const f = single(s); return after(this, scaling(f, f)); }
        scaleNonUniform(x, y) { need(arguments.length, 2); return after(this, scaling(single(x), single(y))); }
        rotate(a) { need(arguments.length, 1); return after(this, rotation(single(a))); }
        rotateFromVector(x, y) {
            need(arguments.length, 2);
            const u = single(x), v = single(y);
            if (!u || !v) fail("InvalidAccessError", "Arguments cannot be zero");
            return after(this, rotation(atan2(v, u) / RAD));
        }
        flipX() { return after(this, scaling(-1, 1)); }
        flipY() { return after(this, scaling(1, -1)); }
        skewX(a) { need(arguments.length, 1); return after(this, skewingX(single(a))); }
        skewY(a) { need(arguments.length, 1); return after(this, skewingY(single(a))); }
    }
    fields(SVGMatrix, "matrix", proto(["a", "b", "c", "d", "e", "f"], null), number);

    // ---- SVGTransform ----
    // A matrix dictionary (`DOMMatrix2DInit`), which an SVGMatrix is too.
    function matrixInit(o) {
        if (o !== undefined && o !== null && typeof o !== "object" && typeof o !== "function") {
            throw new T("Expected a matrix");
        }
        const s = o === undefined || o === null ? undefined : get(states, o);
        if (s !== undefined && s.kind === "matrix") return copy6(read(o, "matrix").d);
        const a = o?.a, b = o?.b, c = o?.c, d = o?.d, e = o?.e, f = o?.f;
        return matrix(a === undefined ? 1 : number(a), b === undefined ? 0 : number(b),
            c === undefined ? 0 : number(c), d === undefined ? 1 : number(d),
            e === undefined ? 0 : number(e), f === undefined ? 0 : number(f));
    }
    function newTransform(m) { return object(state("transform", transform(1, 0, 0, 0, m), null)); }
    function change(o, apply) {
        const s = edit(o, "transform");
        apply(s.d);
        commit(s);
    }
    class SVGTransform {
        constructor(k) { illegal(k); }
        get type() { return read(this, "transform").d.type; }
        get angle() { return fround(read(this, "transform").d.angle); }
        // The matrix is live: changing it turns the transform into a matrix.
        get matrix() {
            const s = raw(this, "transform");
            if (s.matrix === undefined) {
                const m = state("matrix", s.d.m, { __proto__: null,
                    sync() {
                        if (s.o !== null) s.o.sync();
                        m.ro = s.ro;
                    },
                    write() {
                        setMatrixValues(s.d, copy6(s.d.m));
                        commit(s);
                    },
                });
                m.ro = s.ro;
                s.matrix = m;
            }
            return object(s.matrix);
        }
        setMatrix(o) {
            const m = matrixInit(o);
            change(this, t => setMatrixValues(t, m));
        }
        setTranslate(x, y) {
            need(arguments.length, 2);
            const u = single(x), v = single(y);
            change(this, t => setTranslate(t, u, v));
        }
        setScale(x, y) {
            need(arguments.length, 2);
            const u = single(x), v = single(y);
            change(this, t => setScale(t, u, v));
        }
        setRotate(angle, cx, cy) {
            need(arguments.length, 3);
            const a = single(angle), u = single(cx), v = single(cy);
            change(this, t => setRotate(t, a, u, v));
        }
        setSkewX(angle) {
            need(arguments.length, 1);
            const a = single(angle);
            change(this, t => setSkew(t, 5, a));
        }
        setSkewY(angle) {
            need(arguments.length, 1);
            const a = single(angle);
            change(this, t => setSkew(t, 6, a));
        }
    }

    // ---- SVGPreserveAspectRatio ----
    function choice(v, last) {
        const n = +v & 0xffff;
        if (n < 1 || n > last) fail("NotSupportedError", "Unsupported value");
        return n;
    }
    const aspectText = d => ALIGNS[d[0]] + (d[1] === 2 ? " slice" : " meet");
    class SVGPreserveAspectRatio {
        constructor(k) { illegal(k); }
        get align() { return read(this, "aspect").d[0]; }
        set align(v) {
            const value = choice(v, 10), s = edit(this, "aspect");
            s.d[0] = value;
            commit(s);
        }
        get meetOrSlice() { return read(this, "aspect").d[1]; }
        set meetOrSlice(v) {
            const value = choice(v, 2), s = edit(this, "aspect");
            s.d[1] = value;
            commit(s);
        }
    }

    classes.number = SVGNumber;
    classes.length = SVGLength;
    classes.angle = SVGAngle;
    classes.point = SVGPoint;
    classes.rect = SVGRect;
    classes.matrix = SVGMatrix;
    classes.transform = SVGTransform;
    classes.aspect = SVGPreserveAspectRatio;

    // ---- attribute-backed values ----
    // The text of an attribute for `baseVal` (`ro` false) or `animVal` (true): the animated
    // value from SMIL when one applies, else the content attribute itself.
    const attrFor = (el, name, ro) => {
        if (!ro) return attr(el, name);
        const value = animatedValue(el, name);
        return value === null ? attr(el, name) : value;
    };
    // One value over the attribute `name` of `el`: `parse(text)` gives its data.
    // `computed`: the value without the attribute comes from the layout and is read each time.
    function bound(el, name, kind, parse, text, ro, computed_) {
        let seen = attrFor(el, name, ro);
        const s = state(kind, parse(seen), null);
        s.ro = ro;
        s.context = el;
        s.o = { __proto__: null,
            sync() {
                const now = attrFor(el, name, ro);
                if (now === seen && !(computed_ && now === null)) return;
                seen = now;
                const d = parse(now);
                for (let i = 0; i < d.length; i++) s.d[i] = d[i];
            },
            write() {
                setAttr(el, name, text(s.d));
                seen = attrFor(el, name, ro);
            },
        };
        return s;
    }

    // ---- lists ----
    // Per element type: parse the attribute into item data, write it back, and check an item that
    // the page gives (strings are items as they are).
    function points(s) {
        const n = numbers(s), out = array();
        for (let i = 0; i + 1 < n.length; i += 2) {
            if (out.length >= MAX_ITEMS) throw new RangeE("SVG list is too long");
            out[out.length] = proto([fround(n[i]), fround(n[i + 1])], null);
        }
        return out;
    }
    function boxed(n) {
        if (n.length > MAX_ITEMS) throw new RangeE("SVG list is too long");
        const out = array();
        for (let i = 0; i < n.length; i++) out[i] = proto([fround(n[i])], null);
        return out;
    }
    const WORD = /[^ \t\n\f\r]+/y, TOKEN = /[^,]*/y;
    function words(s, commas) {
        const out = array();
        if (s === null) return out;
        let i = skip(SPACE, s, 0);
        while (i < s.length) {
            if (out.length >= MAX_ITEMS) throw new RangeE("SVG list is too long");
            const word = at(commas ? TOKEN : WORD, s, i)[0];
            out[out.length] = commas ? P.trim(word) : word;
            i = skip(SPACE, s, i + word.length + (commas ? 1 : 0));
        }
        return out;
    }
    const spec = (kind, parse, text, separator) => ({ __proto__: null, kind, parse, text, separator });
    const KINDS = { __proto__: null,
        numbers: spec("number", s => boxed(numbers(s)), numberText, " "),
        lengths: spec("length", s => {
            const out = array();
            if (s === null) return out;
            let i = skip(SPACE, s, 0);
            const ITEM = /[^ \t\n\f\r,]+/y;
            while (i < s.length) {
                if (out.length) i = skip(SEPARATOR, s, i);
                const m = at(ITEM, s, i);
                const d = m === null ? null : parseLength(m[0]);
                if (d === null) return array();
                if (out.length >= MAX_ITEMS) throw new RangeE("SVG list is too long");
                out[out.length] = d;
                i = skip(SPACE, s, i + m[0].length);
            }
            return out;
        }, lengthText, " "),
        points: spec("point", points, pointText, " "),
        transforms: spec("transform", parseTransforms, transformText, " "),
        spaces: spec(null, s => words(s, false), s => s, " "),
        commas: spec(null, s => words(s, true), s => s, ","),
    };
    function list(o, cls) {
        const l = get(lists, o);
        if (l === undefined || l.cls !== cls) throw new T("Illegal invocation");
        l.sync();
        return l;
    }
    function detach(item) {
        item.o = null;
        item.context = null;
    }
    // Takes the state of a value the page gives: a value that already belongs to something is
    // copied.
    function adopt(l, value) {
        const kind = l.type.kind;
        if (kind === null) return `${value}`;
        let item = read(value, kind);
        if (item.o !== null || item.ro) {
            let d = item.d;
            if (kind === "transform") d = transform(d.type, d.angle, d.cx, d.cy, copy6(d.m));
            else {
                d = array();
                for (let i = 0; i < item.d.length; i++) d[i] = item.d[i];
            }
            item = state(kind, d, null);
        }
        return item;
    }
    function attach(l, item) {
        if (l.type.kind === null) return item;
        item.o = l;
        item.ro = l.ro;
        item.context = l.el;
        item.direction = l.direction;
        return item;
    }
    const give = (l, item) => l.type.kind === null ? item : object(item);
    function index(v) { return +v >>> 0; }
    function modify(o, cls) {
        const l = list(o, cls);
        if (l.ro) fail("NoModificationAllowedError", "This list is read-only");
        return l;
    }
    function insert(l, item, i) {
        const items = l.items;
        if (items.length >= MAX_ITEMS) throw new RangeE("SVG list is too long");
        for (let j = items.length; j > i; j--) items[j] = items[j - 1];
        items[i] = attach(l, item);
    }
    function inRange(l, i) {
        if (i >= l.items.length) fail("IndexSizeError", "The index is out of range");
    }
    function replace(l, value, i) {
        inRange(l, i);
        const item = adopt(l, value);
        if (l.type.kind !== null) detach(l.items[i]);
        l.items[i] = attach(l, item);
        l.write();
        return give(l, item);
    }
    const isIndex = k => typeof k === "string" && k !== "4294967295" && str(k >>> 0) === k;
    const reflectGet = P.reflectGet, reflectSet = P.reflectSet;
    const defineKey = P.reflectDefineProperty, removeKey = P.reflectDeleteProperty, ownKeys = P.reflectOwnKeys;
    const handler = { __proto__: null,
        get(t, k, r) {
            if (!isIndex(k)) return reflectGet(t, k, r);
            const l = get(lists, r) ?? get(lists, t);
            l.sync();
            const i = +k;
            return i < l.items.length ? give(l, l.items[i]) : undefined;
        },
        has(t, k) {
            if (!isIndex(k)) return k in t;
            const l = get(lists, t);
            l.sync();
            return +k < l.items.length;
        },
        set(t, k, v, r) {
            if (!isIndex(k)) return reflectSet(t, k, v, r);
            const l = modify(t, get(lists, t).cls);
            replace(l, v, +k);
            return true;
        },
        defineProperty(t, k, d) { proto(d, null); return !isIndex(k) && defineKey(t, k, d); },
        deleteProperty(t, k) { return !isIndex(k) && removeKey(t, k); },
        preventExtensions() { return false; },
        ownKeys(t) {
            const l = get(lists, t), out = array();
            l.sync();
            for (let i = 0; i < l.items.length; i++) out[i] = str(i);
            const rest = ownKeys(t);
            for (let i = 0; i < rest.length; i++) out[out.length] = rest[i];
            return out;
        },
        getOwnPropertyDescriptor(t, k) {
            if (!isIndex(k)) {
                const d = own(t, k);
                if (d !== undefined) proto(d, null);
                return d;
            }
            const l = get(lists, t);
            l.sync();
            if (+k < l.items.length) {
                return { __proto__: null, value: give(l, l.items[+k]), writable: true, enumerable: true, configurable: true };
            }
        },
    };
    function makeList(cls, type, el, name, ro, direction) {
        const target = create(cls.prototype);
        const proxy = new P.Proxy(target, handler);
        let version, text;
        const l = { __proto__: null, cls, type, el, ro, direction, items: array(),
            sync() {
                if (ro) {
                    const now = attrFor(el, name, true);
                    if (now === text && version !== undefined) return;
                    text = now;
                    version = revision(el);
                    const data = type.parse(now), items = array();
                    if (type.kind !== null) for (let i = 0; i < l.items.length; i++) detach(l.items[i]);
                    for (let i = 0; i < data.length; i++) {
                        items[i] = type.kind === null ? data[i] : attach(l, state(type.kind, data[i], null));
                    }
                    l.items = items;
                    return;
                }
                const v = revision(el);
                if (v === version) return;
                version = v;
                const now = attr(el, name);
                if (now === text) return;
                text = now;
                const data = type.parse(now), items = array();
                if (type.kind !== null) for (let i = 0; i < l.items.length; i++) detach(l.items[i]);
                for (let i = 0; i < data.length; i++) {
                    items[i] = type.kind === null ? data[i] : attach(l, state(type.kind, data[i], null));
                }
                l.items = items;
            },
            write() {
                const value = join(l.items, type.separator, type.kind === null ? type.text
                    : item => cached(item, type.text));
                if (l.items.length) setAttr(el, name, value);
                else removeAttribute(el, name);
                text = attr(el, name);
                version = revision(el);
            },
        };
        put(lists, proxy, l);
        put(lists, target, l);
        return proxy;
    }
    function listClass(cls) {
        const methods = {
            __proto__: null,
            clear() {
                const l = modify(this, cls);
                if (l.type.kind !== null) for (let i = 0; i < l.items.length; i++) detach(l.items[i]);
                l.items = array();
                l.write();
            },
            initialize(value) {
                need(arguments.length, 1);
                const l = modify(this, cls), item = adopt(l, value);
                if (l.type.kind !== null) for (let i = 0; i < l.items.length; i++) detach(l.items[i]);
                l.items = array();
                insert(l, item, 0);
                l.write();
                return give(l, item);
            },
            getItem(i) {
                need(arguments.length, 1);
                const n = index(i), l = list(this, cls);
                inRange(l, n);
                return give(l, l.items[n]);
            },
            insertItemBefore(value, i) {
                need(arguments.length, 2);
                let n = index(i);
                const l = modify(this, cls), item = adopt(l, value);
                if (n > l.items.length) n = l.items.length;
                insert(l, item, n);
                l.write();
                return give(l, item);
            },
            replaceItem(value, i) {
                need(arguments.length, 2);
                const n = index(i);
                return replace(modify(this, cls), value, n);
            },
            removeItem(i) {
                need(arguments.length, 1);
                const n = index(i), l = modify(this, cls);
                inRange(l, n);
                const items = l.items, item = items[n];
                for (let j = n; j + 1 < items.length; j++) items[j] = items[j + 1];
                items.length -= 1;
                const out = give(l, item);
                if (l.type.kind !== null) detach(item);
                l.write();
                return out;
            },
            appendItem(value) {
                need(arguments.length, 1);
                const l = modify(this, cls), item = adopt(l, value);
                insert(l, item, l.items.length);
                l.write();
                return give(l, item);
            },
        };
        const names = ownKeys(methods), p = cls.prototype;
        for (let i = 0; i < names.length; i++) {
            def(p, names[i], { __proto__: null, value: methods[names[i]], writable: true, configurable: true });
        }
        const length = { __proto__: null, configurable: true,
            get() { return list(this, cls).items.length; } };
        def(p, "length", length);
        def(p, "numberOfItems", length);
        def(p, P.iterator, { __proto__: null, writable: true, configurable: true,
            value: function values() { list(this, cls); return iterate(this); } });
        publish(cls);
        return cls;
    }
    const SVGNumberList = listClass(class SVGNumberList { constructor(k) { illegal(k); } });
    const SVGLengthList = listClass(class SVGLengthList { constructor(k) { illegal(k); } });
    const SVGPointList = listClass(class SVGPointList { constructor(k) { illegal(k); } });
    const SVGStringList = listClass(class SVGStringList { constructor(k) { illegal(k); } });
    class SVGTransformList {
        constructor(k) { illegal(k); }
        createSVGTransformFromMatrix(o) {
            list(this, SVGTransformList);
            return newTransform(matrixInit(o));
        }
        // One matrix in place of the list. The attribute keeps its text until the list is
        // changed, as in Chromium.
        consolidate() {
            const l = modify(this, SVGTransformList), items = l.items;
            if (!items.length) return null;
            let m = unit();
            for (let i = 0; i < items.length; i++) {
                m = times(m, items[i].d.m);
                detach(items[i]);
            }
            const item = attach(l, state("transform", transform(1, 0, 0, 0, m), null));
            l.items = array();
            l.items[0] = item;
            return object(item);
        }
    }
    listClass(SVGTransformList);

    // ---- SVGAnimated* ----
    // `pair` is `[baseVal, animVal]`, made on first use.
    function animated(o, cls) {
        const s = get(states, o);
        if (s === undefined || s.kind !== cls) throw new T("Illegal invocation");
        return s;
    }
    function animatedClass(cls, set) {
        const base = { __proto__: null, configurable: true,
            get() { return animated(this, cls).read(false); } };
        if (set) {
            base.set = function (v) { animated(this, cls).write(v); };
        }
        def(cls.prototype, "baseVal", base);
        def(cls.prototype, "animVal", { __proto__: null, configurable: true,
            get() { return animated(this, cls).read(true); } });
        publish(cls);
        return cls;
    }
    function wrap(cls, read, write) {
        const o = create(cls.prototype);
        put(states, o, { __proto__: null, kind: cls, read, write });
        return o;
    }
    // An animated property whose values are objects made by `make(readOnly)`.
    function objects(cls, make) {
        let base, anim;
        return wrap(cls, ro => ro ? anim ??= make(true) : base ??= make(false));
    }
    const animatedObject = (cls, el, name, kind, parse, text, direction) => objects(cls, ro => {
        const s = bound(el, name, kind, parse, text, ro);
        s.direction = direction;
        // Each use of the object reads the attribute again.
        return object(s);
    });
    class SVGAnimatedLength { constructor(k) { illegal(k); } }
    class SVGAnimatedAngle { constructor(k) { illegal(k); } }
    class SVGAnimatedRect { constructor(k) { illegal(k); } }
    class SVGAnimatedPreserveAspectRatio { constructor(k) { illegal(k); } }
    class SVGAnimatedLengthList { constructor(k) { illegal(k); } }
    class SVGAnimatedNumberList { constructor(k) { illegal(k); } }
    class SVGAnimatedTransformList { constructor(k) { illegal(k); } }
    class SVGAnimatedNumber { constructor(k) { illegal(k); } }
    class SVGAnimatedInteger { constructor(k) { illegal(k); } }
    class SVGAnimatedEnumeration { constructor(k) { illegal(k); } }
    class SVGAnimatedBoolean { constructor(k) { illegal(k); } }
    class SVGAnimatedString { constructor(k) { illegal(k); } }
    animatedClass(SVGAnimatedLength);
    animatedClass(SVGAnimatedAngle);
    animatedClass(SVGAnimatedRect);
    animatedClass(SVGAnimatedPreserveAspectRatio);
    animatedClass(SVGAnimatedLengthList);
    animatedClass(SVGAnimatedNumberList);
    animatedClass(SVGAnimatedTransformList);
    animatedClass(SVGAnimatedNumber, true);
    animatedClass(SVGAnimatedInteger, true);
    animatedClass(SVGAnimatedEnumeration, true);
    animatedClass(SVGAnimatedBoolean, true);
    animatedClass(SVGAnimatedString, true);

    // ---- element interfaces ----
    function element(o, tags) {
        const tag = info(o);
        if (tag === undefined || tags !== null && !tags[tag]) throw new T("Illegal invocation");
        return tag;
    }
    // One object per element and member.
    function once(el, member, make) {
        let cache = get(caches, el);
        if (cache === undefined) {
            cache = { __proto__: null };
            put(caches, el, cache);
        }
        return cache[member] ??= make();
    }
    const tagSets = { __proto__: null };
    function tags(names) {
        const out = { __proto__: null };
        let i = 0;
        const word = /[^ ]+/y;
        while (i < names.length) {
            const m = at(word, names, i);
            out[m[0]] = true;
            i += m[0].length + 1;
        }
        return out;
    }
    const PRIMITIVES = "feBlend feColorMatrix feComponentTransfer feComposite feConvolveMatrix " +
        "feDiffuseLighting feDisplacementMap feDropShadow feFlood feGaussianBlur feImage feMerge " +
        "feMorphology feOffset feSpecularLighting feTile feTurbulence";
    const FUNCTIONS = "feFuncR feFuncG feFuncB feFuncA";
    const INTERFACES = { __proto__: null,
        SVGElement: null,
        SVGGraphicsElement: "a circle defs ellipse foreignObject g image line path polygon polyline rect svg switch symbol text textPath tspan use",
        SVGGeometryElement: "circle ellipse line path polygon polyline rect",
        SVGTextContentElement: "text textPath tspan",
        SVGTextPositioningElement: "text tspan",
        SVGGradientElement: "linearGradient radialGradient",
        SVGAnimationElement: "animate animateMotion animateTransform set",
        SVGComponentTransferFunctionElement: FUNCTIONS,
        SVGAElement: "a", SVGCircleElement: "circle", SVGClipPathElement: "clipPath",
        SVGEllipseElement: "ellipse", SVGFEBlendElement: "feBlend",
        SVGFEColorMatrixElement: "feColorMatrix", SVGFEComponentTransferElement: "feComponentTransfer",
        SVGFECompositeElement: "feComposite", SVGFEConvolveMatrixElement: "feConvolveMatrix",
        SVGFEDiffuseLightingElement: "feDiffuseLighting",
        SVGFEDisplacementMapElement: "feDisplacementMap", SVGFEDistantLightElement: "feDistantLight",
        SVGFEDropShadowElement: "feDropShadow", SVGFEFloodElement: "feFlood",
        SVGFEGaussianBlurElement: "feGaussianBlur", SVGFEImageElement: "feImage",
        SVGFEMergeElement: "feMerge", SVGFEMergeNodeElement: "feMergeNode",
        SVGFEMorphologyElement: "feMorphology", SVGFEOffsetElement: "feOffset",
        SVGFEPointLightElement: "fePointLight", SVGFESpecularLightingElement: "feSpecularLighting",
        SVGFESpotLightElement: "feSpotLight", SVGFETileElement: "feTile",
        SVGFETurbulenceElement: "feTurbulence", SVGFilterElement: "filter",
        SVGForeignObjectElement: "foreignObject", SVGImageElement: "image", SVGLineElement: "line",
        SVGLinearGradientElement: "linearGradient", SVGMarkerElement: "marker",
        SVGMaskElement: "mask", SVGMPathElement: "mpath", SVGPathElement: "path",
        SVGPatternElement: "pattern", SVGPolygonElement: "polygon",
        SVGPolylineElement: "polyline", SVGRadialGradientElement: "radialGradient",
        SVGRectElement: "rect", SVGScriptElement: "script", SVGStopElement: "stop",
        SVGStyleElement: "style", SVGSVGElement: "svg", SVGSymbolElement: "symbol",
        SVGTextPathElement: "textPath", SVGUseElement: "use", SVGViewElement: "view",
    };
    function tagsOf(name) {
        const names = INTERFACES[name];
        return names === null ? null : tagSets[name] ??= tags(names);
    }
    // What the host calls for each member, by `Interface.member`: a function for an operation,
    // `[get, set]` for an attribute.
    const members = { __proto__: null };
    // A member of the interface `name`: `read(element, tag)`, and `write(element, value)`.
    function member(name, key, read, write) {
        const set = tagsOf(name);
        members[name + "." + key] = proto([
            function () { const tag = element(this, set); return read(this, tag); },
            write === undefined ? undefined
                : function (v) { element(this, set); write(this, v); },
        ], null);
    }
    function operation(name, key, run) {
        const set = tagsOf(name);
        members[name + "." + key] = function (...args) {
            const tag = element(this, set);
            return run(this, args, tag);
        };
    }
    // Members that are the same object on each access.
    function object_(name, key, make) {
        member(name, key, (el, tag) => once(el, key, () => make(el, tag)));
    }
    const PERCENT = proto([2, 100], null);
    // A length attribute; `fallback` is the text of its initial value, `direction` its axis.
    function length(name, key, attribute, direction, fallback) {
        const initial = parseLength(fallback);
        const parse = s => parseLength(s) ?? proto([initial[0], initial[1]], null);
        object_(name, key, el =>
            animatedObject(SVGAnimatedLength, el, attribute, "length", parse, lengthText, direction));
    }
    // `x y width height`, or as many of them as `names` says.
    function geometry(name, names, x, y, width, height) {
        for (let i = 0; i < names.length; i++) {
            const k = names[i];
            const fallback = k === "x" ? x : k === "y" ? y : k === "width" ? width : height;
            length(name, k, k, k === "x" || k === "width" ? 0 : 1, fallback);
        }
    }
    const BOX = proto(["x", "y", "width", "height"], null);
    // A value over one attribute that is set through `baseVal` of the animated object itself.
    function scalar(name, key, cls, read, write) {
        object_(name, key, el => wrap(cls, ro => read(el, ro), v => write(el, v)));
    }
    function num(name, key, attribute, initial) {
        scalar(name, key, SVGAnimatedNumber,
            (el, ro) => fround(oneNumber(attrFor(el, attribute, ro), initial)),
            (el, v) => setAttr(el, attribute, format(single(v))));
    }
    // The first or second number of `number-optional-number`.
    function pair(name, keys, attribute, initial, whole) {
        const both = (el, ro) => {
            const n = numbers(attrFor(el, attribute, ro ?? false));
            if (n.length < 1 || n.length > 2 || whole && (n[0] !== floor(n[0]) || n.length === 2 && n[1] !== floor(n[1]))) {
                return proto([initial, initial], null);
            }
            return proto([n[0], n.length === 2 ? n[1] : n[0]], null);
        };
        for (let i = 0; i < 2; i++) {
            scalar(name, keys[i], whole ? SVGAnimatedInteger : SVGAnimatedNumber,
                (el, ro) => whole ? both(el, ro)[i] : fround(both(el, ro)[i]),
                (el, v) => {
                    const value = whole ? +v >> 0 : single(v), d = both(el);
                    d[i] = value;
                    setAttr(el, attribute, d[0] === d[1] ? format(d[0]) : format(d[0]) + " " + format(d[1]));
                });
        }
    }
    function integer(name, key, attribute, initial) {
        scalar(name, key, SVGAnimatedInteger, (el, ro) => {
            const n = oneNumber(attrFor(el, attribute, ro), initial);
            return n === floor(n) && abs(n) < 2147483648 ? n : initial;
        }, (el, v) => setAttr(el, attribute, str(+v >> 0)));
    }
    // `values[i - 1]` is the keyword of `i`.
    function enumeration(name, key, attribute, values, initial) {
        const keywords = proto(values, null);
        scalar(name, key, SVGAnimatedEnumeration, (el, ro) => {
            const s = attrFor(el, attribute, ro);
            for (let i = 0; i < keywords.length; i++) if (keywords[i] === s) return i + 1;
            return initial;
        }, (el, v) => setAttr(el, attribute, keywords[choice_(v, keywords.length) - 1]));
    }
    function choice_(v, last) {
        const n = +v & 0xffff;
        if (n < 1 || n > last) throw new T("The enumeration value is not valid");
        return n;
    }
    function text(name, key, attribute) {
        scalar(name, key, SVGAnimatedString, (el, ro) => attrFor(el, attribute, ro) ?? "",
            (el, v) => setAttr(el, attribute, v));
    }
    function reference(name) {
        scalar(name, "href", SVGAnimatedString, (el, ro) => {
            const h = hrefOf(el);
            if (!ro) return h[0];
            const value = animatedValue(el, h[1]);
            return value === null ? h[0] : value;
        }, (el, v) => setAttr(el, hrefOf(el)[1], v));
    }
    function reflected(name, key, attribute) {
        member(name, key, el => attr(el, attribute) ?? "", (el, v) => setAttr(el, attribute, v));
    }
    function listOf(name, key, attribute, cls, listType, type, direction) {
        object_(name, key, el => objects(cls, ro => makeList(listType, type, el, attribute, ro, direction)));
    }
    function transforms(name, key, attribute) {
        listOf(name, key, attribute, SVGAnimatedTransformList, SVGTransformList, KINDS.transforms, 2);
    }
    function viewBoxMembers(name) {
        object_(name, "viewBox", el => animatedObject(SVGAnimatedRect, el, "viewBox", "rect", s => {
            const n = numbers(s);
            return n.length === 4 ? proto([fround(n[0]), fround(n[1]), fround(n[2]), fround(n[3])], null)
                : proto([0, 0, 0, 0], null);
        }, d => join(d, " ", format), 2));
        object_(name, "preserveAspectRatio", el => animatedObject(SVGAnimatedPreserveAspectRatio, el,
            "preserveAspectRatio", "aspect", parseAspect, aspectText, 2));
    }

    // ---- coordinate systems ----
    function lengthValue(el, attribute, direction, fallback) {
        const d = parseLength(attr(el, attribute)) ?? parseLength(fallback);
        const u = d[0];
        if (u === 1 || u === 5) return d[1];
        const s = state("length", d, null);
        s.context = el;
        s.direction = direction;
        return d[1] * factor(s, u);
    }
    function viewBoxOf(el) {
        const n = numbers(attr(el, "viewBox"));
        return n.length === 4 && n[2] > 0 && n[3] > 0 ? n : null;
    }
    // The content box of an outermost `<svg>`: its offset in the border box and its size.
    function contentBox(el) {
        const r = clientRect(el), style = computed(el);
        const edge = property => pixels(styleValue(style, property));
        const left = edge("border-left-width") + edge("padding-left");
        const top = edge("border-top-width") + edge("padding-top");
        const right = edge("border-right-width") + edge("padding-right");
        const bottom = edge("border-bottom-width") + edge("padding-bottom");
        return { __proto__: null, r, left, top,
            width: r[2] - left - right, height: r[3] - top - bottom,
            right, bottom };
    }
    // The size of the viewport that percentages of `el` refer to.
    function viewportOf(el, depth) {
        let p = parentOf(el);
        while (p !== null && depth++ < MAX_DEPTH) {
            const tag = info(p);
            if (tag === undefined) break;
            if (tag === "svg" || tag === "symbol") return viewportSize(p, depth);
            p = parentOf(p);
        }
        // An outermost `<svg>` itself: its own box.
        const box = contentBox(el);
        return proto([box.width, box.height], null);
    }
    // The size of the viewport that the `<svg>` or `<symbol>` `el` makes, in its own units.
    function viewportSize(el, depth) {
        const view = viewBoxOf(el);
        if (view !== null) return proto([view[2], view[3]], null);
        return portSize(el, depth);
    }
    function portSize(el, depth) {
        const p = parentOf(el);
        if (p === null || info(p) === undefined || depth >= MAX_DEPTH) {
            const box = contentBox(el);
            return proto([box.width, box.height], null);
        }
        const outer = viewportOf(el, depth + 1);
        const side = (attribute, size) => {
            const d = parseLength(attr(el, attribute)) ?? PERCENT;
            return d[0] === 2 ? d[1] * size / 100 : lengthValue(el, attribute, 2, "100%");
        };
        return proto([side("width", outer[0]), side("height", outer[1])], null);
    }
    // The `viewBox` of `el` in a viewport of `size`.
    function viewMatrix(el, size) {
        const view = viewBoxOf(el);
        if (view === null) return unit();
        const aspect = parseAspect(attr(el, "preserveAspectRatio"));
        let sx = size[0] / view[2], sy = size[1] / view[3], x = 0, y = 0;
        if (aspect[0] !== 1) {
            const s = (aspect[1] === 1) === (sx < sy) ? sx : sy;
            sx = sy = s;
            x = (size[0] - view[2] * s) * ((aspect[0] - 2) % 3) / 2;
            y = (size[1] - view[3] * s) * floor((aspect[0] - 2) / 3) / 2;
        }
        return matrix(sx, 0, 0, sy, x - view[0] * sx, y - view[1] * sy);
    }
    // The computed `transform` of `el`, or null for none.
    function cssTransform(el) {
        const value = compute(el, "transform");
        if (value === "none" || value === "") return null;
        const open = indexOf(value, "(");
        const v = scan(value, open + 1, ")");
        if (v === null) return null;
        if (v.length === 6) return copy6(v);
        return v.length === 16 ? matrix(v[0], v[1], v[4], v[5], v[12], v[13]) : null;
    }
    // The CSS `transform` property wins over the attribute (SVG 2 §8.5).
    function ownTransform(el) {
        const css = cssTransform(el);
        if (css !== null) return css;
        const items = parseTransforms(attr(el, "transform"));
        let m = unit();
        for (let i = 0; i < items.length; i++) m = times(m, items[i].m);
        return m;
    }
    // From the coordinates of `el` to those of its parent; `el` is not an outermost `<svg>`.
    function localMatrix(el, tag) {
        const m = ownTransform(el);
        if (tag !== "svg") return m;
        const at = translation(lengthValue(el, "x", 0, "0"), lengthValue(el, "y", 1, "0"));
        return times(times(m, at), viewMatrix(el, portSize(el, 0)));
    }
    // Where the content box of an outermost `<svg>` is, with the CSS transforms of the element and
    // of its ancestors.
    function outerMatrix(el, box) {
        let linear = unit(), depth = 0, transformed = false;
        for (let n = el; n !== null && depth++ < MAX_DEPTH; n = parentOf(n)) {
            const css = cssTransform(n);
            if (css === null) continue;
            css[4] = css[5] = 0;
            linear = times(css, linear);
            transformed = true;
        }
        const r = box.r;
        if (!transformed) return translation(r[0] + box.left, r[1] + box.top);
        // The rect is the bounds of the transformed border box: find where its corner went.
        const style = computed(el);
        const side = (property, extra) => {
            const value = styleValue(style, property);
            return pixels(value) + (styleValue(style, "box-sizing") === "border-box" ? 0 : extra);
        };
        const w = side("width", box.left + box.right), h = side("height", box.top + box.bottom);
        const x = linear[0] * w, y = linear[1] * w, u = linear[2] * h, v = linear[3] * h;
        linear[4] = r[0] - P.min(0, x, u, x + u);
        linear[5] = r[1] - P.min(0, y, v, y + v);
        return times(linear, translation(box.left, box.top));
    }
    // `getCTM` (to the nearest viewport) or `getScreenCTM` (to the client viewport).
    function ctm(el, screen) {
        if (!rendered(el)) return unit();
        const tag = info(el);
        let m = null, n = el, t = tag, depth = 0, viewport = null;
        for (;;) {
            const p = parentOf(n);
            const pt = p === null ? undefined : info(p);
            if (t === "svg" && pt === undefined) {
                const box = contentBox(n);
                const view = viewMatrix(n, proto([box.width, box.height], null));
                m = m === null ? view : times(view, m);
                if (!screen) return viewport ?? m;
                return times(outerMatrix(n, box), m);
            }
            m = m === null ? localMatrix(n, t) : times(localMatrix(n, t), m);
            if (n !== el && t === "svg") viewport ??= copy6(m);
            if (pt === undefined || depth++ >= MAX_DEPTH) return screen ? m : viewport ?? m;
            n = p;
            t = pt;
        }
    }
    function viewportElement(el, farthest) {
        let found = null, depth = 0;
        for (let p = parentOf(el); p !== null && depth++ < MAX_DEPTH; p = parentOf(p)) {
            const tag = info(p);
            if (tag === undefined) break;
            if (tag === "svg") {
                found = p;
                if (!farthest) break;
            }
        }
        return found;
    }

    // ---- SVGElement ----
    text("SVGElement", "className", "class");
    member("SVGElement", "ownerSVGElement", el => ownerSvg(el));
    operation("SVGGraphicsElement", "getBBox", el => {
        const b = bounds(el);
        return newRect(b[0], b[1], b[2], b[3]);
    });
    // ---- SVGGraphicsElement ----
    transforms("SVGGraphicsElement", "transform", "transform");
    operation("SVGGraphicsElement", "getCTM", el => newMatrix(ctm(el, false)));
    operation("SVGGraphicsElement", "getScreenCTM", el => newMatrix(ctm(el, true)));
    member("SVGGraphicsElement", "nearestViewportElement", el => viewportElement(el, false));
    member("SVGGraphicsElement", "farthestViewportElement", el => viewportElement(el, true));
    const conditional = name => {
        object_(name, "requiredExtensions", el =>
            makeList(SVGStringList, KINDS.spaces, el, "requiredExtensions", false, 2));
        object_(name, "systemLanguage", el =>
            makeList(SVGStringList, KINDS.commas, el, "systemLanguage", false, 2));
    };
    conditional("SVGGraphicsElement");
    conditional("SVGAnimationElement");
    // ---- geometry ----
    num("SVGGeometryElement", "pathLength", "pathLength", 0);
    operation("SVGGeometryElement", "getTotalLength", el => outline(el));
    operation("SVGGeometryElement", "getPointAtLength", (el, args) => {
        need(args.length, 1);
        const distance = number(args[0]);
        const p = outline(el, distance);
        return newPoint(p[0], p[1]);
    });
    geometry("SVGRectElement", BOX, "0", "0", "0", "0");
    length("SVGRectElement", "rx", "rx", 0, "0");
    length("SVGRectElement", "ry", "ry", 1, "0");
    length("SVGCircleElement", "cx", "cx", 0, "0");
    length("SVGCircleElement", "cy", "cy", 1, "0");
    length("SVGCircleElement", "r", "r", 2, "0");
    length("SVGEllipseElement", "cx", "cx", 0, "0");
    length("SVGEllipseElement", "cy", "cy", 1, "0");
    length("SVGEllipseElement", "rx", "rx", 0, "0");
    length("SVGEllipseElement", "ry", "ry", 1, "0");
    length("SVGLineElement", "x1", "x1", 0, "0");
    length("SVGLineElement", "y1", "y1", 1, "0");
    length("SVGLineElement", "x2", "x2", 0, "0");
    length("SVGLineElement", "y2", "y2", 1, "0");
    for (let i = 0; i < 2; i++) {
        const name = i ? "SVGPolygonElement" : "SVGPolylineElement";
        object_(name, "points", el => makeList(SVGPointList, KINDS.points, el, "points", false, 2));
        object_(name, "animatedPoints", el => makeList(SVGPointList, KINDS.points, el, "points", true, 2));
    }
    // ---- SVGSVGElement ----
    geometry("SVGSVGElement", BOX, "0", "0", "100%", "100%");
    viewBoxMembers("SVGSVGElement");
    const zoomAndPan = name => member(name, "zoomAndPan",
        el => attr(el, "zoomAndPan") === "disable" ? 1 : 2,
        (el, v) => {
            const n = +v & 0xffff;
            if (n === 1 || n === 2) setAttr(el, "zoomAndPan", n === 1 ? "disable" : "magnify");
        });
    zoomAndPan("SVGSVGElement");
    zoomAndPan("SVGViewElement");
    // Kept per element; nothing is painted with them.
    const view = el => once(el, "view", () => ({ __proto__: null, scale: 1 }));
    member("SVGSVGElement", "currentScale", el => view(el).scale, (el, v) => { view(el).scale = single(v); });
    member("SVGSVGElement", "currentTranslate", el => once(el, "currentTranslate", () => newPoint(0, 0)));
    operation("SVGSVGElement", "createSVGNumber", () => object(state("number", proto([0], null), null)));
    operation("SVGSVGElement", "createSVGLength", () => object(state("length", proto([1, 0], null), null)));
    operation("SVGSVGElement", "createSVGAngle", () => object(state("angle", proto([1, 0], null), null)));
    operation("SVGSVGElement", "createSVGPoint", () => newPoint(0, 0));
    operation("SVGSVGElement", "createSVGRect", () => newRect(0, 0, 0, 0));
    operation("SVGSVGElement", "createSVGMatrix", () => newMatrix(unit()));
    operation("SVGSVGElement", "createSVGTransform", () => newTransform(unit()));
    operation("SVGSVGElement", "createSVGTransformFromMatrix", (_, args) => newTransform(matrixInit(args[0])));
    operation("SVGSVGElement", "getElementById", (el, args) => {
        need(args.length, 1);
        return byId(el, `${args[0]}`);
    });
    operation("SVGSVGElement", "suspendRedraw", () => 1);
    operation("SVGSVGElement", "unsuspendRedraw", () => undefined);
    operation("SVGSVGElement", "unsuspendRedrawAll", () => undefined);
    operation("SVGSVGElement", "forceRedraw", () => undefined);
    // The SVG animation clock is document-wide. It only moves when script calls
    // `setCurrentTime()`; it does not run on its own, so pausing only records the state.
    operation("SVGSVGElement", "pauseAnimations", el => { pauseAnimations(el); });
    operation("SVGSVGElement", "unpauseAnimations", el => { unpauseAnimations(el); });
    operation("SVGSVGElement", "animationsPaused", el => animationsPaused(el));
    operation("SVGSVGElement", "getCurrentTime", el => currentTime(el));
    operation("SVGSVGElement", "setCurrentTime", (el, args) => {
        need(args.length, 1);
        setCurrentTime(el, P.max(0, single(args[0])));
    });
    // ---- links and references ----
    reference("SVGAElement");
    text("SVGAElement", "target", "target");
    reflected("SVGAElement", "download", "download");
    reflected("SVGAElement", "rel", "rel");
    reflected("SVGAElement", "hreflang", "hreflang");
    reflected("SVGAElement", "type", "type");
    reflected("SVGAElement", "ping", "ping");
    const referrers = proto(["no-referrer", "no-referrer-when-downgrade", "same-origin", "origin",
        "strict-origin", "origin-when-cross-origin", "strict-origin-when-cross-origin", "unsafe-url"], null);
    member("SVGAElement", "referrerPolicy", el => {
        const value = lower(attr(el, "referrerpolicy") ?? "");
        for (let i = 0; i < referrers.length; i++) if (referrers[i] === value) return value;
        return "";
    }, (el, v) => setAttr(el, "referrerpolicy", v));
    reference("SVGUseElement");
    geometry("SVGUseElement", BOX, "0", "0", "0", "0");
    reference("SVGImageElement");
    geometry("SVGImageElement", BOX, "0", "0", "0", "0");
    object_("SVGImageElement", "preserveAspectRatio", el => animatedObject(SVGAnimatedPreserveAspectRatio,
        el, "preserveAspectRatio", "aspect", parseAspect, aspectText, 2));
    member("SVGImageElement", "crossOrigin", el => {
        const value = attr(el, "crossorigin");
        if (value === null) return null;
        return lower(value) === "use-credentials" ? "use-credentials" : "anonymous";
    }, (el, v) => v === null ? removeAttribute(el, "crossorigin") : setAttr(el, "crossorigin", v));
    member("SVGImageElement", "decoding", el => {
        const value = lower(attr(el, "decoding") ?? "");
        return value === "sync" || value === "async" ? value : "auto";
    }, (el, v) => setAttr(el, "decoding", v));
    geometry("SVGForeignObjectElement", BOX, "0", "0", "0", "0");
    reference("SVGMPathElement");
    reference("SVGScriptElement");
    reflected("SVGScriptElement", "type", "type");
    reflected("SVGStyleElement", "type", "type");
    reflected("SVGStyleElement", "media", "media");
    reflected("SVGStyleElement", "title", "title");
    // ---- text ----
    const textLength = el => {
        const b = bounds(el);
        return fround(b[2]);
    };
    object_("SVGTextContentElement", "textLength", el => objects(SVGAnimatedLength, ro => {
        // Without the attribute it is the length the text has.
        const parse = s => parseLength(s) ?? proto([1, textLength(el)], null);
        const s = bound(el, "textLength", "length", parse, lengthText, ro, true);
        s.direction = 0;
        return object(s);
    }));
    enumeration("SVGTextContentElement", "lengthAdjust", "lengthAdjust", ["spacing", "spacingAndGlyphs"], 1);
    operation("SVGTextContentElement", "getNumberOfChars", el => characters(el));
    operation("SVGTextContentElement", "getComputedTextLength", el => textLength(el));
    const COORDINATES = proto(["x", "y", "dx", "dy"], null);
    for (let i = 0; i < 4; i++) {
        const k = COORDINATES[i];
        listOf("SVGTextPositioningElement", k, k, SVGAnimatedLengthList, SVGLengthList, KINDS.lengths, i & 1);
    }
    listOf("SVGTextPositioningElement", "rotate", "rotate", SVGAnimatedNumberList, SVGNumberList, KINDS.numbers, 2);
    reference("SVGTextPathElement");
    length("SVGTextPathElement", "startOffset", "startOffset", 2, "0");
    enumeration("SVGTextPathElement", "method", "method", ["align", "stretch"], 1);
    enumeration("SVGTextPathElement", "spacing", "spacing", ["auto", "exact"], 2);
    // ---- paint servers, clipping, masking, markers ----
    const UNIT_TYPES = ["userSpaceOnUse", "objectBoundingBox"];
    reference("SVGGradientElement");
    enumeration("SVGGradientElement", "gradientUnits", "gradientUnits", UNIT_TYPES, 2);
    transforms("SVGGradientElement", "gradientTransform", "gradientTransform");
    enumeration("SVGGradientElement", "spreadMethod", "spreadMethod", ["pad", "reflect", "repeat"], 1);
    length("SVGLinearGradientElement", "x1", "x1", 0, "0%");
    length("SVGLinearGradientElement", "y1", "y1", 1, "0%");
    length("SVGLinearGradientElement", "x2", "x2", 0, "100%");
    length("SVGLinearGradientElement", "y2", "y2", 1, "0%");
    length("SVGRadialGradientElement", "cx", "cx", 0, "50%");
    length("SVGRadialGradientElement", "cy", "cy", 1, "50%");
    length("SVGRadialGradientElement", "r", "r", 2, "50%");
    length("SVGRadialGradientElement", "fx", "fx", 0, "50%");
    length("SVGRadialGradientElement", "fy", "fy", 1, "50%");
    length("SVGRadialGradientElement", "fr", "fr", 2, "0%");
    scalar("SVGStopElement", "offset", SVGAnimatedNumber, (el, ro) => {
        const s = attrFor(el, "offset", ro), d = parseLength(s);
        return d === null || d[0] > 2 ? 0 : d[0] === 2 ? fround(d[1] / 100) : d[1];
    }, (el, v) => setAttr(el, "offset", format(single(v))));
    reference("SVGPatternElement");
    geometry("SVGPatternElement", BOX, "0", "0", "0", "0");
    viewBoxMembers("SVGPatternElement");
    enumeration("SVGPatternElement", "patternUnits", "patternUnits", UNIT_TYPES, 2);
    enumeration("SVGPatternElement", "patternContentUnits", "patternContentUnits", UNIT_TYPES, 1);
    transforms("SVGPatternElement", "patternTransform", "patternTransform");
    conditional("SVGPatternElement");
    enumeration("SVGClipPathElement", "clipPathUnits", "clipPathUnits", UNIT_TYPES, 1);
    transforms("SVGClipPathElement", "transform", "transform");
    geometry("SVGMaskElement", BOX, "-10%", "-10%", "120%", "120%");
    enumeration("SVGMaskElement", "maskUnits", "maskUnits", UNIT_TYPES, 2);
    enumeration("SVGMaskElement", "maskContentUnits", "maskContentUnits", UNIT_TYPES, 1);
    conditional("SVGMaskElement");
    geometry("SVGFilterElement", BOX, "-10%", "-10%", "120%", "120%");
    reference("SVGFilterElement");
    enumeration("SVGFilterElement", "filterUnits", "filterUnits", UNIT_TYPES, 2);
    enumeration("SVGFilterElement", "primitiveUnits", "primitiveUnits", UNIT_TYPES, 1);
    viewBoxMembers("SVGMarkerElement");
    viewBoxMembers("SVGSymbolElement");
    viewBoxMembers("SVGViewElement");
    length("SVGMarkerElement", "refX", "refX", 0, "0");
    length("SVGMarkerElement", "refY", "refY", 1, "0");
    length("SVGMarkerElement", "markerWidth", "markerWidth", 0, "3");
    length("SVGMarkerElement", "markerHeight", "markerHeight", 1, "3");
    enumeration("SVGMarkerElement", "markerUnits", "markerUnits", ["userSpaceOnUse", "strokeWidth"], 2);
    const automatic = s => s === "auto" || s === "auto-start-reverse";
    object_("SVGMarkerElement", "orientAngle", el => animatedObject(SVGAnimatedAngle, el, "orient", "angle",
        s => parseAngle(s) ?? proto([1, 0], null), angleText, 2));
    scalar("SVGMarkerElement", "orientType", SVGAnimatedEnumeration, (el, ro) => {
        const s = attrFor(el, "orient", ro);
        return s === "auto" ? 1 : s === "auto-start-reverse" ? 0 : 2;
    }, (el, v) => {
        if (choice_(v, 2) === 1) setAttr(el, "orient", "auto");
        else if (automatic(attr(el, "orient"))) setAttr(el, "orient", "0");
    });
    operation("SVGMarkerElement", "setOrientToAuto", el => { setAttr(el, "orient", "auto"); });
    operation("SVGMarkerElement", "setOrientToAngle", (el, args) => {
        need(args.length, 1);
        setAttr(el, "orient", angleText(read(args[0], "angle").d));
    });
    // ---- filter primitives ----
    // Every primitive has a region and a result.
    const primitive = (name, inputs) => {
        geometry(name, BOX, "0%", "0%", "100%", "100%");
        text(name, "result", "result");
        if (inputs > 0) text(name, "in1", "in");
        if (inputs > 1) text(name, "in2", "in2");
    };
    const EDGE_MODES = ["duplicate", "wrap", "none"];
    const CHANNELS = ["R", "G", "B", "A"];
    primitive("SVGFEBlendElement", 2);
    enumeration("SVGFEBlendElement", "mode", "mode", ["normal", "multiply", "screen", "darken",
        "lighten", "overlay", "color-dodge", "color-burn", "hard-light", "soft-light",
        "difference", "exclusion", "hue", "saturation", "color", "luminosity"], 1);
    primitive("SVGFEColorMatrixElement", 1);
    enumeration("SVGFEColorMatrixElement", "type", "type",
        ["matrix", "saturate", "hueRotate", "luminanceToAlpha"], 1);
    listOf("SVGFEColorMatrixElement", "values", "values", SVGAnimatedNumberList, SVGNumberList, KINDS.numbers, 2);
    primitive("SVGFEComponentTransferElement", 1);
    primitive("SVGFECompositeElement", 2);
    enumeration("SVGFECompositeElement", "operator", "operator",
        ["over", "in", "out", "atop", "xor", "arithmetic", "lighter"], 1);
    const K = proto(["k1", "k2", "k3", "k4"], null);
    for (let i = 0; i < 4; i++) num("SVGFECompositeElement", K[i], K[i], 0);
    primitive("SVGFEConvolveMatrixElement", 1);
    pair("SVGFEConvolveMatrixElement", proto(["orderX", "orderY"], null), "order", 3, true);
    listOf("SVGFEConvolveMatrixElement", "kernelMatrix", "kernelMatrix", SVGAnimatedNumberList, SVGNumberList, KINDS.numbers, 2);
    num("SVGFEConvolveMatrixElement", "divisor", "divisor", 1);
    num("SVGFEConvolveMatrixElement", "bias", "bias", 0);
    integer("SVGFEConvolveMatrixElement", "targetX", "targetX", 0);
    integer("SVGFEConvolveMatrixElement", "targetY", "targetY", 0);
    enumeration("SVGFEConvolveMatrixElement", "edgeMode", "edgeMode", EDGE_MODES, 1);
    pair("SVGFEConvolveMatrixElement", proto(["kernelUnitLengthX", "kernelUnitLengthY"], null), "kernelUnitLength", 0);
    scalar("SVGFEConvolveMatrixElement", "preserveAlpha", SVGAnimatedBoolean,
        el => attr(el, "preserveAlpha") === "true",
        (el, v) => setAttr(el, "preserveAlpha", v ? "true" : "false"));
    primitive("SVGFEDiffuseLightingElement", 1);
    num("SVGFEDiffuseLightingElement", "surfaceScale", "surfaceScale", 1);
    num("SVGFEDiffuseLightingElement", "diffuseConstant", "diffuseConstant", 1);
    primitive("SVGFESpecularLightingElement", 1);
    num("SVGFESpecularLightingElement", "surfaceScale", "surfaceScale", 1);
    num("SVGFESpecularLightingElement", "specularConstant", "specularConstant", 1);
    num("SVGFESpecularLightingElement", "specularExponent", "specularExponent", 1);
    primitive("SVGFEDisplacementMapElement", 2);
    num("SVGFEDisplacementMapElement", "scale", "scale", 0);
    enumeration("SVGFEDisplacementMapElement", "xChannelSelector", "xChannelSelector", CHANNELS, 4);
    enumeration("SVGFEDisplacementMapElement", "yChannelSelector", "yChannelSelector", CHANNELS, 4);
    num("SVGFEDistantLightElement", "azimuth", "azimuth", 0);
    num("SVGFEDistantLightElement", "elevation", "elevation", 0);
    const XYZ = proto(["x", "y", "z"], null);
    for (let i = 0; i < 3; i++) {
        num("SVGFEPointLightElement", XYZ[i], XYZ[i], 0);
        num("SVGFESpotLightElement", XYZ[i], XYZ[i], 0);
    }
    const TARGETS = proto(["pointsAtX", "pointsAtY", "pointsAtZ", "limitingConeAngle"], null);
    for (let i = 0; i < 4; i++) num("SVGFESpotLightElement", TARGETS[i], TARGETS[i], 0);
    num("SVGFESpotLightElement", "specularExponent", "specularExponent", 1);
    const deviation = (name, initial) => {
        pair(name, proto(["stdDeviationX", "stdDeviationY"], null), "stdDeviation", initial);
        operation(name, "setStdDeviation", (el, args) => {
            need(args.length, 2);
            const x = format(single(args[0])), y = format(single(args[1]));
            setAttr(el, "stdDeviation", x === y ? x : x + " " + y);
        });
    };
    primitive("SVGFEDropShadowElement", 1);
    num("SVGFEDropShadowElement", "dx", "dx", 2);
    num("SVGFEDropShadowElement", "dy", "dy", 2);
    deviation("SVGFEDropShadowElement", 2);
    primitive("SVGFEGaussianBlurElement", 1);
    deviation("SVGFEGaussianBlurElement", 0);
    enumeration("SVGFEGaussianBlurElement", "edgeMode", "edgeMode", EDGE_MODES, 3);
    primitive("SVGFEFloodElement", 0);
    primitive("SVGFEImageElement", 0);
    reference("SVGFEImageElement");
    object_("SVGFEImageElement", "preserveAspectRatio", el => animatedObject(SVGAnimatedPreserveAspectRatio,
        el, "preserveAspectRatio", "aspect", parseAspect, aspectText, 2));
    primitive("SVGFEMergeElement", 0);
    text("SVGFEMergeNodeElement", "in1", "in");
    primitive("SVGFEMorphologyElement", 1);
    enumeration("SVGFEMorphologyElement", "operator", "operator", ["erode", "dilate"], 1);
    pair("SVGFEMorphologyElement", proto(["radiusX", "radiusY"], null), "radius", 0);
    primitive("SVGFEOffsetElement", 1);
    num("SVGFEOffsetElement", "dx", "dx", 0);
    num("SVGFEOffsetElement", "dy", "dy", 0);
    primitive("SVGFETileElement", 1);
    primitive("SVGFETurbulenceElement", 0);
    pair("SVGFETurbulenceElement", proto(["baseFrequencyX", "baseFrequencyY"], null), "baseFrequency", 0);
    integer("SVGFETurbulenceElement", "numOctaves", "numOctaves", 1);
    num("SVGFETurbulenceElement", "seed", "seed", 0);
    enumeration("SVGFETurbulenceElement", "stitchTiles", "stitchTiles", ["stitch", "noStitch"], 2);
    enumeration("SVGFETurbulenceElement", "type", "type", ["fractalNoise", "turbulence"], 2);
    const FUNCTION_NAME = "SVGComponentTransferFunctionElement";
    enumeration(FUNCTION_NAME, "type", "type", ["identity", "table", "discrete", "linear", "gamma"], 1);
    listOf(FUNCTION_NAME, "tableValues", "tableValues", SVGAnimatedNumberList, SVGNumberList, KINDS.numbers, 2);
    num(FUNCTION_NAME, "slope", "slope", 1);
    num(FUNCTION_NAME, "intercept", "intercept", 0);
    num(FUNCTION_NAME, "amplitude", "amplitude", 1);
    num(FUNCTION_NAME, "exponent", "exponent", 1);
    num(FUNCTION_NAME, "offset", "offset", 0);

    // ---- the value interfaces ----
    publish(SVGNumber);
    const UNIT_NAMES = proto(["UNKNOWN", "NUMBER", "PERCENTAGE", "EMS", "EXS", "PX", "CM", "MM", "IN", "PT", "PC"], null);
    const constants = (prefix, names) => {
        const out = array();
        for (let i = 0; i < names.length; i++) out[i] = prefix + names[i];
        return out;
    };
    publish(SVGLength, constants("SVG_LENGTHTYPE_", UNIT_NAMES));
    publish(SVGAngle, constants("SVG_ANGLETYPE_", proto(["UNKNOWN", "UNSPECIFIED", "DEG", "RAD", "GRAD"], null)));
    publish(SVGPoint);
    publish(SVGRect);
    publish(SVGMatrix);
    publish(SVGTransform, constants("SVG_TRANSFORM_",
        proto(["UNKNOWN", "MATRIX", "TRANSLATE", "SCALE", "ROTATE", "SKEWX", "SKEWY"], null)));
    const aspects = constants("SVG_PRESERVEASPECTRATIO_", proto(["UNKNOWN", "NONE", "XMINYMIN",
        "XMIDYMIN", "XMAXYMIN", "XMINYMID", "XMIDYMID", "XMAXYMID", "XMINYMAX", "XMIDYMAX",
        "XMAXYMAX"], null));
    publish(SVGPreserveAspectRatio, aspects);
    const meet = constants("SVG_MEETORSLICE_", proto(["UNKNOWN", "MEET", "SLICE"], null));
    for (let i = 0; i < meet.length; i++) {
        const d = { __proto__: null, value: i, enumerable: true };
        def(SVGPreserveAspectRatio, meet[i], d);
        def(SVGPreserveAspectRatio.prototype, meet[i], d);
    }
    class SVGUnitTypes { constructor(k) { illegal(k); } }
    publish(SVGUnitTypes, constants("SVG_UNIT_TYPE_",
        proto(["UNKNOWN", "USERSPACEONUSE", "OBJECTBOUNDINGBOX"], null)));
    return members;
})
