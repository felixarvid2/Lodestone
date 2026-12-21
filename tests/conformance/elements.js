// Test-only element references. Each document owns a bounded table. The
// client sees an opaque name, never a DOM index or an address in the host.
(function (slot, nonce) {
    const key = "element-6066-11e4-a52e-4f735466cecf";
    const failure = code => { throw {driverError: code}; };
    const stale = () => failure("stale element reference");
    function table() {
        if (!Object.hasOwn(document, slot)) {
            Object.defineProperty(document, slot, {
                value: {prefix: nonce, nodes: new Map(), ids: new WeakMap()}
            });
        }
        return document[slot];
    }
    function connected(node) {
        if (node.ownerDocument !== document || !node.isConnected) stale();
        return node;
    }
    function replace(_, node) {
        if (node === null || typeof node !== "object" || !(node instanceof Element))
            return node;
        connected(node);
        const t = table();
        let id = t.ids.get(node);
        if (!id) {
            if (t.nodes.size >= 4096) failure("element limit exceeded");
            id = t.prefix + "-" + t.nodes.size;
            t.ids.set(node, id);
            t.nodes.set(id, node);
        }
        return {[key]: id};
    }
    function lookup(id) {
        if (typeof id !== "string" || !/^[0-9a-f]{32}-[0-9]{1,4}$/.test(id))
            failure("no such element");
        const t = table();
        if (!id.startsWith(t.prefix + "-")) stale();
        const node = t.nodes.get(id);
        if (!node) failure("no such element");
        return connected(node);
    }
    function revive(_, value) {
        if (value && typeof value === "object" && Object.hasOwn(value, key))
            return lookup(value[key]);
        return value;
    }
    function clip(node) {
        let r = node.getBoundingClientRect();
        if (r.bottom <= 0 || r.top >= innerHeight || r.right <= 0 || r.left >= innerWidth) {
            node.scrollIntoView({block:"center", inline:"nearest", behavior:"instant"});
            r = connected(node).getBoundingClientRect();
        }
        const left = Math.max(0, Math.floor(r.left)), top = Math.max(0, Math.floor(r.top));
        const right = Math.min(innerWidth, Math.ceil(r.right));
        const bottom = Math.min(innerHeight, Math.ceil(r.bottom));
        if (!(r.width > 0 && r.height > 0 && right > left && bottom > top))
            failure("element not interactable");
        return [left, top, right - left, bottom - top];
    }
    function run({id, op, name, selector}) {
        if (op === "active") return document.activeElement;
        const el = id === null ? document : lookup(id);
        if (op === "element" || op === "elements") {
            let nodes;
            try {
                if (op === "element") return el.querySelector(selector);
                nodes = el.querySelectorAll(selector);
            } catch (e) {
                if (e.name === "SyntaxError") failure("invalid selector");
                throw e;
            }
            if (nodes.length > 512) failure("element limit exceeded");
            return Array.from(nodes);
        }
        switch (op) {
        case "name": return el.localName;
        case "text": return el.innerText ?? el.textContent;
        case "attribute": {
            const value = el.getAttribute(name);
            if (/^(checked|disabled|hidden|multiple|open|readonly|required|selected|autofocus)$/i.test(name))
                return value === null ? null : "true";
            return value;
        }
        case "property": return el[name];
        case "css": return getComputedStyle(el).getPropertyValue(name);
        case "enabled": return !el.matches(":disabled");
        case "selected": return el.localName === "option" ? !!el.selected :
            el.localName === "input" && /^(checkbox|radio)$/.test(el.type) && !!el.checked;
        case "rect": {
            const r = el.getBoundingClientRect();
            return {x:r.x + scrollX, y:r.y + scrollY, width:r.width, height:r.height};
        }
        case "value":
        case "clear": {
            if (!(el.localName === "textarea" ||
                    (el.localName === "input" && /^(text|password|search|tel|url)$/.test(el.type)))
                    || el.matches(":disabled") || el.hasAttribute("readonly"))
                failure("invalid element state");
            clip(el);
            const fresh = document.activeElement !== el;
            if (fresh) el.focus();
            if (document.activeElement !== connected(el)) failure("element not interactable");
            if (op === "clear") el.select();
            else if (fresh) el.setSelectionRange(el.value.length, el.value.length);
            return el;
        }
        case "screenshot": return clip(el);
        case "click": {
            const [x,y,w,h] = clip(el);
            const px = x + Math.floor(w/2), py = y + Math.floor(h/2);
            const top = document.elementFromPoint(px,py);
            if (!top || !el.contains(top)) failure("element click intercepted");
            return [px,py];
        }
        }
        failure("unknown command");
    }
    return {replace, revive, run};
})
