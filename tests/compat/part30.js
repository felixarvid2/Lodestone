// Shared by the Lodestone integration test and the Chromium reference runner.
(async () => {
    const check = (v, name) => { if (!v) throw Error(name); };
    const expect = (fn, name) => {
        try { fn(); } catch (e) { check(e.name === name, e.name); return; }
        throw Error("missing " + name);
    };
    const cases = {
        patterns() {
            const p = new URLPattern({
                hostname: ":tenant.MÜNCHEN.Example", pathname: "/a/../café au lait/:id(\\d+)",
                search: "q=å :word", hash: "å :tag"
            });
            check(p.hostname === ":tenant.xn--mnchen-3ya.example", "IDNA");
            check(p.pathname === "/caf%C3%A9%20au%20lait/:id(\\d+)", "path");
            const hit = p.exec("https://news.münchen.example/café au lait/42?q=å one#å two");
            check(hit && hit.hostname.groups.tenant === "news" && hit.pathname.groups.id === "42"
                && hit.search.groups.word === "one" && hit.hash.groups.tag === "two", "captures");
            check(new URLPattern({hostname: "*.EXAMPLE.org"}).test("https://abc.example.org/"), "wildcard");
            check(new URLPattern({port: "00080"}).port === "80", "port");
            expect(() => new URLPattern({port: "70000"}), "TypeError");
            check(new URLPattern({pathname: "/A/:name"}).test({pathname: "/A/å"}), "dictionary");
            check(!new URLPattern({pathname: "/A/:name"}).test({pathname: "/a/x"}), "case");
        },
        namespaces() {
            const d = new DOMParser().parseFromString(
                '<r xmlns="urn:m" xmlns:t="urn:n"><t:x>text</t:x><y xmlns=""/></r>', "application/xml");
            const x = d.documentElement.firstChild, text = x.firstChild;
            check(d.lookupPrefix("urn:n") === "t" && text.lookupNamespaceURI("t") === "urn:n", "inherit");
            check(text.lookupPrefix("urn:n") === "t" && text.isDefaultNamespace("urn:m"), "text");
            check(d.isDefaultNamespace("urn:m") && d.lookupNamespaceURI("") === "urn:m", "root");
            const aliases = new DOMParser().parseFromString(
                '<r xmlns:p="u" xmlns:q="u"><q:n>data</q:n><c xmlns:p="v"/></r>', "text/xml").documentElement;
            check(aliases.firstChild.firstChild.lookupPrefix("u") === "q", "own prefix");
            check(aliases.lastChild.lookupPrefix("u") === "p", "ancestor alias");
            const y = d.documentElement.lastChild;
            check(y.isDefaultNamespace(null) && y.isDefaultNamespace("") && y.lookupPrefix(null) === null, "unset");
            check(document.createDocumentFragment().lookupNamespaceURI(null) === null, "fragment");
            check(document.lookupNamespaceURI(null) === "http://www.w3.org/1999/xhtml", "html");
            expect(() => Node.prototype.lookupPrefix.call({}, "urn:m"), "TypeError");
            expect(() => x.isDefaultNamespace(), "TypeError");
        },
        async bodies() {
            for (const data of ["a", new ReadableStream({start(c) { c.enqueue(new Uint8Array([97])); c.close(); }})]) {
                const a = new Request("https://a.test/post", {method:"POST", body:data, duplex:"half"});
                const stream = a.body, b = new Request(a);
                check(a.bodyUsed && a.body !== stream && a.body.locked && b.body === stream && !b.bodyUsed, "ownership");
                expect(() => a.body.getReader(), "TypeError");
                expect(() => a.clone(), "TypeError");
                check(await b.text() === "a" && b.bodyUsed, "read");
            }
            const empty = new Request("https://a.test/");
            check(new Request(empty).body === null && !empty.bodyUsed, "null body");
        },
        async iteration() {
            let release, cancelled;
            const source = new ReadableStream({
                start(c) { release = () => c.enqueue(42); },
                cancel(v) { cancelled = v; }
            });
            const iter = source.values(), read = iter.next(), end = iter.return("stop");
            check(source.locked && cancelled === undefined, "pending read");
            release();
            const r = await read, e = await end;
            check(!r.done && r.value === 42 && e.done && e.value === "stop", "order");
            check(cancelled === "stop" && !source.locked && (await iter.next()).done, "released");
        },
        async versions() {
            const done = req => new Promise((ok, fail) => {
                req.onsuccess = () => ok(req.result);
                req.onerror = () => fail(req.error);
            });
            const db = await done(indexedDB.open("compat", 1));
            const second = await done(indexedDB.open("compat"));
            const trace = [];
            db.onversionchange = e => { trace.push("first" + e.oldVersion + e.newVersion); db.close(); };
            second.onversionchange = e => { trace.push("second" + e.oldVersion + e.newVersion); };
            const upgrade = indexedDB.open("compat", 2);
            upgrade.onblocked = e => {
                trace.push("blocked" + e.oldVersion + e.newVersion + upgrade.readyState);
                second.close();
            };
            upgrade.onupgradeneeded = () => trace.push("upgrade");
            const current = await done(upgrade);
            check(trace.join() === "first12,second12,blocked12pending,upgrade", "upgrade order " + trace);
            current.onversionchange = e => { trace.push("delete" + e.oldVersion + e.newVersion); current.close(); };
            const deletion = indexedDB.deleteDatabase("compat");
            deletion.onblocked = () => trace.push("unexpected");
            await done(deletion);
            check(trace.slice(-1)[0] === "delete2null", "delete");
        }
    };
    for (const k of Object.keys(cases)) {
        try { await cases[k](); console.log("pass " + k); }
        catch (e) { console.log("fail " + k + " " + e); }
    }
})()
