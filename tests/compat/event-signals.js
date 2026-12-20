// The same probe runs in Lodestone and in a new Chromium realm.
(() => {
    const log = [];
    const emit = target => target.dispatchEvent(new Event("x"));
    const t = new EventTarget();
    const c = new AbortController();
    const a = AbortSignal.any([c.signal]);
    t.addEventListener("x", () => log.push("root"), {signal:c.signal});
    t.addEventListener("x", () => log.push("dependent"), {signal:a});
    c.signal.addEventListener("abort", e => {
        log.push("source");
        e.stopImmediatePropagation();
        emit(t);
    });
    a.onabort = () => { log.push("any"); emit(t) };
    emit(t);
    c.abort();
    emit(t);

    const r = new AbortController(), s = new AbortController();
    const object = {handleEvent(){log.push("object")}};
    const opts = {signal:r.signal};
    t.addEventListener("x", object, opts);
    t.addEventListener("x", object, {signal:s.signal});
    s.abort();
    r.signal.dispatchEvent(new Event("abort"));
    emit(t);
    r.abort();
    emit(t);
    t.addEventListener("x", object, opts);
    emit(t);

    const u = new AbortController();
    t.addEventListener("x", () => { log.push("during"); u.abort() }, {once:true});
    t.addEventListener("x", () => log.push("stale"), {signal:u.signal});
    emit(t);
    emit(t);
    for (const signal of [null, {}, Object.create(AbortSignal.prototype), new Proxy(c.signal,{})]) {
        try { t.addEventListener("x", null, {signal}) }
        catch (e) { log.push(e.name) }
    }
    t.addEventListener("x", null, new Proxy({}, {get(_, key){log.push(key)}}));
    return log.join(",");
})()
