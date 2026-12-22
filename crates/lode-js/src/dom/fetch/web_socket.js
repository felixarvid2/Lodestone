// An open socket stays rooted until its last event. The host owns the connection and sends one
// notification per task; script gets no handle to it.
(function (P, expose, ensureMessages, open, send, close, fail, take, handler, blobBytes) {
    "use strict";
    const active = new P.Map(), sockets = new P.WeakMap();
    const define = P.defineProperty, str = P.String, dispatch = P.dispatchEvent;
    const Exception = P.DOMException, Invalid = P.TypeError;
    const CONNECTING = 0, OPEN = 1, CLOSING = 2, CLOSED = 3;
    function state(socket) {
        const s = P.weakMapGet(sockets, socket);
        if (!s) throw new Invalid("Illegal invocation");
        return s;
    }
    function text(value) {
        if (typeof value === "symbol") throw new Invalid("Expected a string");
        return str(value);
    }
    function names(value) {
        const list = [];
        if (value === undefined) return list;
        if (typeof value === "object" && value !== null && value[P.iterator] !== undefined) {
            const items = P.arrayFrom(value);
            for (let i = 0; i < items.length; i++) P.arrayPush(list, text(items[i]));
        } else P.arrayPush(list, text(value));
        return list;
    }
    // Tokens without a comma, so that they can go to the host as one string.
    function joined(list) {
        const seen = new P.Map();
        let all = "";
        for (let i = 0; i < list.length; i++) {
            if (!P.regexpExec(/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/, list[i]) || P.mapHas(seen, list[i]))
                throw new Exception("Invalid sub-protocol", "SyntaxError");
            P.mapSet(seen, list[i], true);
            all += (i ? "," : "") + list[i];
        }
        return all;
    }
    class WebSocket extends P.EventTarget {
        constructor(url, protocols = undefined) {
            super();
            if (!arguments.length) throw new Invalid("Expected a WebSocket URL");
            const raw = P.wellFormed(text(url)), list = names(protocols);
            const opened = open(raw, joined(list));
            const s = {__proto__: null, id: opened[0], url: opened[1], origin: opened[2],
                ready: CONNECTING, protocol: "", binary: "blob", buffered: 0};
            P.weakMapSet(sockets, this, s);
            P.mapSet(active, s.id, this);
        }
        get url() { return state(this).url }
        get readyState() { return state(this).ready }
        get bufferedAmount() { return state(this).buffered }
        get extensions() { state(this); return "" }
        get protocol() { return state(this).protocol }
        get binaryType() { return state(this).binary }
        set binaryType(value) {
            const s = state(this), type = text(value);
            if (type === "blob" || type === "arraybuffer") s.binary = type;
        }
        send(data) {
            const s = state(this);
            if (!arguments.length) throw new Invalid("Expected data");
            // A Blob's bytes are here already; anything that is no buffer is text.
            if (blobBytes(data, "isBlob")) data = blobBytes(data, true)[1];
            else if (!buffer(data)) data = P.wellFormed(text(data));
            if (s.ready === CONNECTING)
                throw new Exception("The WebSocket is not open yet", "InvalidStateError");
            s.buffered += send(s.id, data, s.ready === OPEN);
        }
        close(code = undefined, reason = undefined) {
            const s = state(this);
            if (code !== undefined) {
                // [Clamp] unsigned short.
                code = +code;
                code = code > 0 ? P.mathRound(code < 65535 ? code : 65535) : 0;
            }
            reason = reason === undefined ? undefined : P.wellFormed(text(reason));
            if (code !== undefined && code !== 1000 && !(code >= 3000 && code <= 4999))
                throw new Exception("Invalid close code", "InvalidAccessError");
            if (!close(s.id, reason ? code ?? 1000 : code, reason ?? "", s.ready < CLOSING))
                throw new Exception("The close reason is too long", "SyntaxError");
            if (s.ready < CLOSING) s.ready = CLOSING;
        }
    }
    function buffer(value) {
        if (typeof value !== "object" || value === null) return false;
        const read = [P.byteLength, P.typedBuffer, P.dataViewBuffer];
        for (let i = 0; i < read.length; i++) {
            try {
                read[i](value);
                return true;
            } catch (_) {}
        }
        return false;
    }
    const constants = ["CONNECTING", "OPEN", "CLOSING", "CLOSED"];
    for (let i = 0; i < constants.length; ++i) {
        const d = {__proto__: null, value: i, enumerable: true};
        define(WebSocket, constants[i], d);
        define(WebSocket.prototype, constants[i], d);
    }
    const types = ["open", "error", "close", "message"];
    for (let i = 0; i < types.length; ++i) {
        const type = types[i];
        define(WebSocket.prototype, "on" + type, {__proto__: null,
            enumerable: true, configurable: true,
            get() { state(this); return handler(this, type) },
            set(fn) { state(this); handler(this, type, fn) },
        });
    }
    const members = ["url", "readyState", "bufferedAmount", "extensions", "protocol",
        "binaryType", "send", "close"];
    for (let i = 0; i < members.length; ++i)
        define(WebSocket.prototype, members[i], {__proto__: null, enumerable: true});
    define(WebSocket.prototype, P.toStringTag,
        {__proto__: null, value: "WebSocket", configurable: true});

    function deliver() {
        const task = take();
        if (!task) return;
        const socket = P.mapGet(active, task[0]);
        if (!socket) return;
        const s = state(socket);
        switch (task[1]) {
        case "sent":
            s.buffered -= task[2];
            break;
        case "open":
            // `close()` may have come first.
            if (s.ready !== CONNECTING) return;
            s.ready = OPEN;
            s.protocol = task[2];
            dispatch(socket, new P.Event("open"));
            break;
        case "message": {
            if (s.ready !== OPEN) return;
            let data = task[2];
            if (typeof data !== "string" && s.binary === "blob") {
                try {
                    data = blobBytes(data, "fromBytes", "");
                } catch (_) {
                    // Over the limit of a Blob. A message must not go missing unnoticed.
                    s.ready = CLOSING;
                    fail(s.id);
                    return;
                }
            }
            dispatch(socket, ensureMessages()(data, s.origin));
            break;
        }
        case "closed": {
            s.ready = CLOSED;
            P.mapDelete(active, s.id);
            if (!task[4]) dispatch(socket, new P.Event("error"));
            const event = P.setPrototypeOf(new P.Event("close"), P.closeEvent);
            const fields = {__proto__: null, code: task[2], reason: task[3], wasClean: task[4]};
            const keys = P.keys(fields);
            for (let i = 0; i < keys.length; i++)
                define(event, keys[i], {__proto__: null, value: fields[keys[i]],
                    enumerable: true, configurable: true, writable: true});
            dispatch(socket, event);
        }
        }
    }
    expose(P.global, "WebSocket",
        {__proto__: null, value: WebSocket, configurable: true, writable: true});
    return deliver;
})
