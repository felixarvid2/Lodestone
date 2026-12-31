//! Documents of one origin in a page reach each other's objects; those of others never do.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{View, ViewEvent};

use super::iframe_scripts::{HTML, PAGE, big_stack, console, errors, page, run_lines, srcdoc};

/// The console lines of `mock`'s page, `count` of them.
#[track_caller]
fn lines(mock: Arc<MockFetcher>, count: usize) -> (View, Vec<String>) {
    let (v, events) = run_lines(mock, count);
    assert!(errors(&events).is_empty(), "{events:?}");
    (v, console(&events).into_iter().map(str::to_owned).collect())
}

/// What `source` logs in the loaded page.
#[track_caller]
fn eval(v: &mut View, source: &str) -> Vec<String> {
    assert!(v.evaluate_script(source));
    let events: Vec<ViewEvent> = v.drain_events();
    assert!(errors(&events).is_empty(), "{events:?}");
    console(&events).into_iter().map(str::to_owned).collect()
}

fn pump(v: &mut View, times: usize) -> Vec<ViewEvent> {
    let mut events = Vec::new();
    for _ in 0..times {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    events
}

#[test]
fn a_page_and_its_frame_use_each_others_documents() {
    big_stack(|| {
        let mock = page(
            "<title>P</title><p id=outer>page</p>
             <script>var secret = 1; function told(x) { console.log('told', x, this === window) }</script>
             <iframe id=f name=inner src='https://a.test/f' onload='loaded()'></iframe>
             <script>function loaded() {
                 const f = document.getElementById('f'), w = f.contentWindow, d = f.contentDocument;
                 console.log('page', w.mine, d.title, d === w.document, w === frames[0], w === inner,
                     d.getElementById('p').textContent, d.body instanceof w.HTMLElement,
                     d.body instanceof HTMLElement);
                 d.getElementById('p').textContent = 'from the page';
                 w.setTimeout(() => console.log('timer', d.getElementById('p').textContent), 0);
             }</script>",
        );
        mock.respond(
            "https://a.test/f",
            200,
            &[HTML],
            b"<title>F</title><p id=p>frame</p><script>
                var mine = 'frame';
                console.log('frame', parent.secret, parent.document.title, top === parent,
                    frameElement.id, frameElement === parent.document.querySelector('iframe'),
                    parent.frames[0] === window, parent.inner === self);
                parent.told(document.title);
                parent.document.getElementById('outer').textContent = 'from the frame';
            </script>",
        );
        let (mut v, mut lines) = lines(mock, 4);
        // The lines of a frame come after those of the page that its script caused.
        lines.sort();
        assert_eq!(
            lines,
            [
                "frame 1 P true f true true true",
                "page frame F true true true frame true false",
                "timer from the page",
                "told F true",
            ]
        );
        for text in ["from the page", "from the frame"] {
            assert_eq!(v.find(text, Default::default()).matches, 1, "{text}");
        }
    });
}

#[test]
fn location_ancestor_origins_lists_the_frame_tree() {
    big_stack(|| {
        let mock = page(
            "<script>const l = location.ancestorOrigins; \
                console.log('top', l.length, l === location.ancestorOrigins, \
                    l instanceof DOMStringList)</script>\
             <iframe src='https://b.test/mid'></iframe>",
        );
        mock.respond(
            "https://b.test/mid",
            200,
            &[HTML],
            b"<script>const l = location.ancestorOrigins; \
                console.log('mid', [...l].join(), l[0], l.item(1), \
                    l.contains('https://a.test'), l instanceof DOMStringList)</script>\
              <iframe src='https://a.test/in'></iframe>",
        );
        mock.respond(
            "https://a.test/in",
            200,
            &[HTML],
            b"<script>const l = location.ancestorOrigins; \
                console.log('in', [...l].join(), l.length, l === location.ancestorOrigins)</script>",
        );
        let (_, mut lines) = lines(mock, 3);
        lines.sort();
        assert_eq!(
            lines,
            [
                "in https://b.test,https://a.test 2 true",
                "mid https://a.test https://a.test null true true",
                "top 0 true true",
            ]
        );
    });
}

#[test]
fn location_ancestor_origins_mask_the_parent_on_no_referrer() {
    big_stack(|| {
        let mock = page(
            "<iframe referrerpolicy='no-referrer' src='https://a.test/child'></iframe>
             <iframe referrerpolicy='no-referrer' src='https://b.test/cross'></iframe>
             <iframe src='https://a.test/plain'></iframe>",
        );
        let log = b"<script>console.log([...location.ancestorOrigins].join())</script>";
        mock.respond("https://a.test/child", 200, &[HTML], log);
        mock.respond("https://b.test/cross", 200, &[HTML], log);
        mock.respond("https://a.test/plain", 200, &[HTML], log);
        let (_, mut lines) = lines(mock, 3);
        lines.sort();
        // `no-referrer` masks a same- and a cross-origin parent; an absent attribute exposes it.
        assert_eq!(lines, ["https://a.test", "null", "null"]);
    });
}

#[test]
fn location_ancestor_origins_mask_by_same_origin_only_when_cross_origin() {
    big_stack(|| {
        let mock = page(
            "<iframe referrerpolicy='same-origin' src='https://a.test/same'></iframe>
             <iframe referrerpolicy='same-origin' src='https://b.test/cross'></iframe>
             <iframe referrerpolicy='bogus' src='https://a.test/invalid'></iframe>",
        );
        let log = b"<script>console.log([...location.ancestorOrigins].join())</script>";
        mock.respond("https://a.test/same", 200, &[HTML], log);
        mock.respond("https://b.test/cross", 200, &[HTML], log);
        mock.respond("https://a.test/invalid", 200, &[HTML], log);
        let (_, mut lines) = lines(mock, 3);
        lines.sort();
        // `same-origin` masks only a cross-origin parent; an invalid attribute is the default.
        assert_eq!(lines, ["https://a.test", "https://a.test", "null"]);
    });
}

#[test]
fn location_ancestor_origins_masking_follows_the_parents_list() {
    big_stack(|| {
        // page (a.test) > mid (b.test) > child (b.test): `no-referrer` on the child masks its
        // parent but not the cross-origin grandparent.
        // page > mid2 (a.test) > deep (a.test): a same-origin grandparent is masked too.
        // page > no-referrer masked-mid (a.test) > grandchild (b.test): the parent is exposed
        // and the parent's already masked list is copied.
        let mock = page(
            "<iframe src='https://b.test/mid'></iframe>
             <iframe src='https://a.test/mid2'></iframe>
             <iframe referrerpolicy='no-referrer' src='https://a.test/masked-mid'></iframe>",
        );
        let log = |name: &str| {
            format!(
                "<script>console.log('{name}', [...location.ancestorOrigins].join('|'))</script>"
            )
        };
        mock.respond(
            "https://b.test/mid",
            200,
            &[HTML],
            b"<iframe referrerpolicy='no-referrer' src='https://b.test/child'></iframe>",
        );
        let child = log("child");
        mock.respond("https://b.test/child", 200, &[HTML], child.as_bytes());
        mock.respond(
            "https://a.test/mid2",
            200,
            &[HTML],
            b"<iframe referrerpolicy='no-referrer' src='https://a.test/deep'></iframe>",
        );
        let deep = log("deep");
        mock.respond("https://a.test/deep", 200, &[HTML], deep.as_bytes());
        let masked_mid = format!(
            "{}<iframe src='https://b.test/grandchild'></iframe>",
            log("masked-mid")
        );
        mock.respond(
            "https://a.test/masked-mid",
            200,
            &[HTML],
            masked_mid.as_bytes(),
        );
        let grandchild = log("grandchild");
        mock.respond(
            "https://b.test/grandchild",
            200,
            &[HTML],
            grandchild.as_bytes(),
        );
        let (_, mut lines) = lines(mock, 4);
        lines.sort();
        assert_eq!(
            lines,
            [
                "child null|https://a.test",
                "deep null|null",
                "grandchild https://a.test|null",
                "masked-mid null",
            ]
        );
    });
}

#[test]
fn a_page_without_scripts_is_there_for_its_frame() {
    big_stack(|| {
        let frame = "<script>const f = parent.document.getElementById('f');
            f.style.height = '333px';
            console.log(frameElement === f, parent.document.querySelector('p').textContent,
                f.getBoundingClientRect().height, innerHeight)</script>";
        let html = format!(
            "<!doctype html><p>page</p><iframe id=f style='border:0;height:50px' srcdoc=\"{}\"></iframe>",
            srcdoc(frame)
        );
        let (mut v, lines) = lines(page(&html), 1);
        assert_eq!(lines, ["true page 333 50"]);
        pump(&mut v, 3);
        assert_eq!(
            eval(&mut v, "console.log(f.contentWindow.innerHeight)"),
            ["333"]
        );
    });
}

#[test]
fn a_frame_without_scripts_is_there_for_its_page() {
    big_stack(|| {
        let mock = page(
            "<iframe src='https://a.test/f' onload=\"const d = this.contentDocument;
                console.log(d.title, d.readyState, d.querySelectorAll('li').length)\"></iframe>",
        );
        let html = b"<title>plain</title><li>1<li>2";
        mock.respond("https://a.test/f", 200, &[HTML], html);
        assert_eq!(lines(mock, 1).1, ["plain complete 2"]);
    });
}

/// What a script finds of the window `w`, and that it cannot get at more.
const PROBE: &str = "function probe(w) {
    const t = f => { try { return String(f()) } catch (e) { return e.name } };
    return [t(() => w.document), t(() => w.eval), t(() => w.secret), t(() => w.location.href),
        t(() => w.Array), t(() => Object.getPrototypeOf(w)), t(() => w.postMessage.constructor('return typeof secret')()),
        t(() => w.constructor), t(() => w.location.constructor),
        t(() => (w.stolen = 1, w.stolen))].join() }";
const NOTHING: &str = "SecurityError,SecurityError,SecurityError,SecurityError,SecurityError,null,undefined,SecurityError,SecurityError,SecurityError";

#[test]
fn documents_of_other_origins_are_out_of_reach() {
    big_stack(|| {
        // Another host, another port, another scheme (which is blocked here), sandboxed, `data:`.
        let boxed = srcdoc(&format!(
            "<script>var secret = 1; {PROBE}; console.log('boxed', probe(parent), frameElement)</script>"
        ));
        let mock = page(&format!(
            "<iframe src='https://b.test/f'></iframe><iframe src='https://a.test:444/f'></iframe>
             <iframe src='http://a.test/f'></iframe><iframe sandbox=allow-scripts srcdoc=\"{boxed}\"></iframe>
             <iframe src='data:text/html,<script>var secret=1</script>'></iframe>
             <script>{PROBE}
             var secret = 1;
             onload = () => {{ for (const f of document.querySelectorAll('iframe'))
                console.log('page', f.contentDocument, probe(f.contentWindow)) }}</script>"
        ));
        let html = format!(
            "<script>var secret = 1; {PROBE}
             console.log('frame', probe(parent), probe(top), frameElement)</script>"
        );
        for url in ["https://b.test/f", "https://a.test:444/f"] {
            mock.respond(url, 200, &[HTML], html.as_bytes());
        }
        let (_, mut lines) = lines(mock, 8);
        lines.sort();
        // `postMessage.constructor` is the asking document's own `Function`.
        let own = NOTHING.replacen(",null,undefined", ",null,number", 1);
        let mut want = vec![format!("boxed {own} null")];
        want.extend((0..2).map(|_| format!("frame {own} {own} null")));
        want.extend((0..5).map(|_| format!("page null {own}")));
        assert_eq!(lines, want);
    });
}

#[test]
fn an_object_does_not_cross_through_a_third_document() {
    big_stack(|| {
        // a.test > b.test > a.test: the inner one is of the page's origin, its parent is not.
        let mock =
            page("<script>var secret = 'page'</script><iframe src='https://b.test/mid'></iframe>");
        mock.respond(
            "https://b.test/mid",
            200,
            &[HTML],
            b"<script>var secret = 'mid'; onload = () => {
                const w = frames[0], of = f => { try { return f() } catch (e) { return e.name } };
                console.log('mid', of(() => w.document), of(() => w.secret), w.parent === window, w.top === top,
                    of(() => top.document), of(() => top.secret)) }</script><iframe src='https://a.test/in'></iframe>",
        );
        mock.respond(
            "https://a.test/in",
            200,
            &[HTML],
            b"<script>var secret = 'in', of = f => { try { return f() } catch (e) { return e.name } };
                console.log('in', of(() => parent.document), of(() => parent.secret), frameElement, top.secret,
                    top.document.querySelector('iframe').contentDocument, top.frames[0] === parent,
                    of(() => top.frames[0].secret));
            </script>",
        );
        let (_, mut lines) = lines(mock, 2);
        lines.sort();
        assert_eq!(
            lines,
            [
                "in SecurityError SecurityError null page null true SecurityError",
                "mid SecurityError SecurityError true true SecurityError SecurityError",
            ]
        );
    });
}

#[test]
fn a_frame_that_goes_to_another_origin_takes_its_window_along() {
    big_stack(|| {
        let mock = page(
            "<iframe id=f src='https://a.test/one'></iframe><script>
             var w, d, n = 0; const f = document.getElementById('f');
             f.onload = () => {
                if (n++ === 0) { w = f.contentWindow; d = w.document; w.location = 'https://b.test/two'; return }
                const of = f => { try { return f() } catch (e) { return e.name } };
                console.log(f.contentWindow === w, of(() => w.document), of(() => w.secret), f.contentDocument,
                    d.title, d.defaultView === w, d.querySelector('p').textContent,
                    d.querySelector('p').getBoundingClientRect().width);
             }</script>",
        );
        let one = b"<title>one</title><p>old</p><script>var secret = 1</script>";
        let two = b"<title>two</title><script>var secret = 2;
            parent.postMessage('here', '*')</script>";
        mock.respond("https://a.test/one", 200, &[HTML], one);
        mock.respond("https://b.test/two", 200, &[HTML], two);
        let (_, lines) = lines(mock, 1);
        assert_eq!(
            lines,
            ["true SecurityError SecurityError null one true old 0"]
        );
    });
}

#[test]
fn layout_of_the_other_document() {
    big_stack(|| {
        let mock = page(
            "<!doctype html><style>body { margin: 0 }</style><div id=box style='width:120px;height:30px'></div>
             <iframe id=f src='https://a.test/f' style='width:300px;height:100px;border:0'></iframe>
             <script>onload = () => {
                const f = document.getElementById('f'), w = f.contentWindow, d = w.document;
                const p = d.getElementById('p');
                const at = [p.getBoundingClientRect().width, p.offsetHeight, w.innerWidth,
                    w.getComputedStyle(p).color, getComputedStyle(p).height,
                    d.documentElement.scrollHeight];
                p.style.height = '400px'; document.getElementById('box').style.width = '60px';
                at.push(p.offsetHeight, d.documentElement.scrollHeight, box.offsetWidth,
                    d.elementFromPoint(5, 5).id, document.elementFromPoint(5, 5).id);
                w.scrollTo(0, 50);
                at.push(w.scrollY, p.getBoundingClientRect().top, scrollY);
                console.log(at.join());
                w.go();
             }</script>",
        );
        mock.respond(
            "https://a.test/f",
            200,
            &[HTML],
            b"<!doctype html><style>body { margin: 0 }</style>
              <div id=p style='height:20px;color:red'>x</div><script>function go() {
                const box = parent.document.getElementById('box');
                box.style.height = '77px';
                console.log(box.offsetHeight, box.getBoundingClientRect().width,
                    frameElement.getBoundingClientRect().top, document.getElementById('p').offsetHeight);
              }</script>",
        );
        let (_, lines) = lines(mock, 2);
        assert_eq!(
            lines,
            [
                "300,20,300,rgb(255, 0, 0),20px,100,400,400,60,p,box,50,-50,0",
                "77 60 77 400",
            ]
        );
    });
}

#[test]
fn a_frame_run_on_its_own_reaches_the_page_and_its_siblings() {
    big_stack(|| {
        // From a timer, with no script of the page below it.
        let mock = page(
            "<p id=log></p><iframe src='https://a.test/1'></iframe><iframe src='https://a.test/2'></iframe>
             <script>var said = []; document.addEventListener('done', e => {
                 console.log(said.join(), e.detail, document.getElementById('log').offsetHeight > 0) })</script>",
        );
        let first = b"<script>var name1 = 'one'</script><p>1</p>";
        let second = b"<script>setTimeout(function again() {
            const one = parent.frames[0];
            if (!one.name1) return setTimeout(again, 1);
            parent.said.push(one.name1, one.document.querySelector('p').textContent);
            one.document.body.append('+');
            parent.document.getElementById('log').textContent = 'text';
            parent.document.dispatchEvent(new parent.CustomEvent('done', { detail: 'ok' }));
        }, 5)</script>";
        mock.respond("https://a.test/1", 200, &[HTML], first);
        mock.respond("https://a.test/2", 200, &[HTML], second);
        let (mut v, lines) = lines(mock, 1);
        assert_eq!(lines, ["one,1 ok true"]);
        assert_eq!(v.find("text", Default::default()).matches, 1);
        assert_eq!(v.find("+", Default::default()).matches, 1);
    });
}

#[test]
fn a_script_put_in_the_other_document_runs_there() {
    big_stack(|| {
        let mock = page(
            "<iframe id=f src='https://a.test/f'></iframe><script>
             document.getElementById('f').onload = function () {
                const d = this.contentDocument;
                const inline = d.createElement('script');
                inline.text = 'console.log(\"inline\", document.title)';
                d.body.append(inline);
                const file = d.createElement('script');
                file.src = 'https://a.test/s.js';
                d.body.append(file);
             }</script>",
        );
        mock.respond("https://a.test/f", 200, &[HTML], b"<title>F</title><body>");
        let script = b"console.log('file', document.title, document.currentScript.src)";
        mock.respond(
            "https://a.test/s.js",
            200,
            &[("Content-Type", "text/javascript")],
            script,
        );
        assert_eq!(lines(mock, 2).1, ["inline F", "file F https://a.test/s.js"]);
    });
}

#[test]
fn a_removed_frame_leaves_what_the_page_took() {
    big_stack(|| {
        let mock = page("<iframe id=f src='https://a.test/f'></iframe>");
        let html = b"<title>F</title><p id=p>kept</p><script>function add(a, b) { return a + b }
            setInterval(() => console.log('still running'), 1)</script>";
        mock.respond("https://a.test/f", 200, &[HTML], html);
        let (mut v, _) = run_lines(mock, 1);
        v.evaluate_script(
            "var f = document.getElementById('f'), w = f.contentWindow, d = w.document, add = w.add,
                 p = d.getElementById('p'); f.remove();
             console.log(f.contentWindow, f.contentDocument)",
        );
        pump(&mut v, 5);
        v.drain_events();
        assert_eq!(
            eval(
                &mut v,
                "console.log(add(1, 2), d.title, p.textContent, w.closed, w.document,
                    p.getBoundingClientRect().width);
                 document.body.append(p); console.log(p.ownerDocument === document, p.offsetHeight > 0)"
            ),
            ["3 F kept true undefined 0", "true true"]
        );
        let after = pump(&mut v, 10);
        assert!(console(&after).is_empty(), "its timers are gone: {after:?}");
        assert!(errors(&after).is_empty(), "{after:?}");
        assert_eq!(v.find("kept", Default::default()).matches, 1);
    });
}

#[test]
fn a_runaway_frame_does_not_take_the_page_along() {
    big_stack(|| {
        let mock = page(
            "<iframe src='https://a.test/f'></iframe><script>
             onmessage = e => console.log('page', e.data, frames[0].document.title)</script>",
        );
        let html = b"<title>F</title><script>parent.postMessage('hi', '*');
            function deep() { return deep() + 1 } deep()</script>";
        mock.respond("https://a.test/f", 200, &[HTML], html);
        let (mut v, events) = run_lines(mock, 1);
        assert_eq!(console(&events), ["page hi F"]);
        assert_eq!(errors(&events).len(), 1, "{events:?}");
        assert_eq!(eval(&mut v, "console.log(frames[0].document.title)"), ["F"]);
    });
}

#[test]
fn a_document_of_the_page_s_own_making_says_about() {
    big_stack(|| {
        let frame = srcdoc(
            "<a href=next></a><script>console.log('in', location, document.URL, origin,
                document.baseURI, document.querySelector('a').href);
             location.hash = 'x'; setTimeout(() => console.log('in', location.href), 20)</script>",
        );
        let mock = page(&format!(
            "<iframe srcdoc=\"{frame}\"></iframe><iframe></iframe><script>onload = () => {{
                const l = frames[1].location;
                console.log('page', l.href, l.origin, l.protocol, l.pathname, l.search === '',
                    frames[1].origin, frames[1].document.URL, frames[0].location.href.slice(0, 12)) }}</script>"
        ));
        let (_, mut lines) = lines(mock, 3);
        lines.sort();
        assert_eq!(
            lines,
            [
                "in about:srcdoc about:srcdoc https://a.test https://a.test/page https://a.test/next",
                "in about:srcdoc#x",
                "page about:blank null about: blank true https://a.test about:blank about:srcdoc",
            ]
        );
    });
}

#[test]
fn a_frame_a_script_took_out_is_closed_at_once() {
    big_stack(|| {
        let mock = page(
            "<iframe id=f src='https://a.test/f'></iframe><script>onload = () => {
                const f = document.getElementById('f'), w = f.contentWindow, before = w.closed;
                f.remove();
                console.log(before, w.closed, f.contentWindow, f.contentDocument, w.mine);
             }</script>",
        );
        mock.respond(
            "https://a.test/f",
            200,
            &[HTML],
            b"<script>var mine = 1</script>",
        );
        assert_eq!(lines(mock, 1).1, ["false true null null 1"]);
    });
}

#[test]
fn discarded_blank_frames_leave_room_in_the_same_script_but_live_frames_still_count() {
    big_stack(|| {
        // Create the other live documents before the turn under test. Even a
        // debug build then needs to initialize only two new realms in it.
        let mut html = "<body>".to_string();
        for _ in 1..lodestone::MAX_SCRIPTED_FRAMES {
            html.push_str("<iframe srcdoc='<title>kept</title>'></iframe>");
        }
        let (mut v, _) = lines(page(&html), 0);
        let log = eval(
            &mut v,
            r#"
            const kept = document.querySelector("iframe"), w = kept.contentWindow;
            const add = () => document.body.appendChild(document.createElement("iframe"));
            const first = add(), old = first.contentWindow, oldDoc = first.contentDocument;
            oldDoc.title = "gone";
            const next = add();
            // An inert blank document can still exist without a script realm.
            console.log(next.contentWindow.DOMException === undefined);
            first.remove();
            const fresh = next.contentWindow;
            console.log(fresh !== old, old.closed, oldDoc.title, fresh.document.title === "");
            try { fresh.location = "http://[" }
            catch(e) { console.log(e instanceof fresh.DOMException, e.name) }
            console.log(kept.contentWindow === w, w.closed, w.document.title);
        "#,
        );
        assert_eq!(
            log,
            [
                "true",
                "true true gone true",
                "true SyntaxError",
                "true false kept"
            ]
        );
    });
}

#[test]
fn borrowed_parse_from_string_uses_the_parsers_document_url() {
    big_stack(|| {
        let mock = page(
            r#"<iframe src="https://a.test/child"></iframe><script>
        onload=()=>{
            const Child=frames[0].DOMParser;
            const a=new DOMParser(),b=new Child();
            history.replaceState(null,"","/moved");
            console.log(Child.prototype.parseFromString.call(a,"<p>","text/html").URL,
                DOMParser.prototype.parseFromString.call(b,"<r/>","text/xml").baseURI);
        }</script>"#,
        );
        mock.respond("https://a.test/child", 200, &[HTML], b"<body>");
        assert_eq!(
            lines(mock, 1).1,
            ["https://a.test/moved https://a.test/child"]
        );
    });
}

#[test]
fn cloned_document_addresses_are_snapshots_without_a_navigation_host() {
    big_stack(|| {
        let mock = page(
            r#"<iframe></iframe><script>
        onload=()=>{
            const frame=document.querySelector("iframe"), d=frame.contentDocument;
            const base=d.createElement("base");
            base.setAttribute("href","sub/");d.head.appendChild(base);
            const deep=d.cloneNode(true), shallow=d.cloneNode(false);
            base.setAttribute("href","source/");frame.remove();
            console.log(deep.URL,deep.baseURI,shallow.baseURI,shallow.cloneNode(true).baseURI);
            const b=shallow.createElement("base");b.setAttribute("href","new/");
            shallow.appendChild(b);
            deep.querySelector("base").setAttribute("href","data:,ignore");
            console.log(deep.baseURI,shallow.baseURI,deep.location,shallow.defaultView);
            const p=new DOMParser();
            const html=p.parseFromString('<base href="other/"><a href="x">','text/html');
            const xml=p.parseFromString('<root><base href="other/"/></root>','text/xml');
            history.replaceState(null,"","/moved");
            console.log(html.URL,html.documentURI,html.baseURI,html.querySelector("a").href);
            console.log(xml.baseURI,html.cloneNode(false).URL,html.location,xml.defaultView);
        }</script>"#,
        );
        assert_eq!(
            lines(mock, 4).1,
            [
                "about:blank https://a.test/sub/ https://a.test/sub/ https://a.test/sub/",
                "https://a.test/page https://a.test/new/ null null",
                "https://a.test/page https://a.test/page https://a.test/other/ https://a.test/other/x",
                "https://a.test/page https://a.test/page null null",
            ]
        );
    });
}

#[test]
fn a_frame_without_a_source_can_be_filled_at_once() {
    big_stack(|| {
        let mock = page(
            "<title>P</title><body><script>
             const f = document.createElement('iframe');
             f.name = 'made';
             console.log('out', f.contentWindow, f.contentDocument);
             document.body.append(f);
             const w = f.contentWindow, d = f.contentDocument;
             console.log('in', d === w.document, w === frames[0], w === made, w.name, d.URL,
                 d.readyState, d.body.childNodes.length, w.parent === window, w.frameElement === f);
             console.log('realm', w.Array === Array, new w.Array() instanceof w.Array,
                 w.JSON.parse('[1]').length, w.eval('typeof d + globalThis.origin'));
             w.kept = {};
             const kept = w.kept;
             d.body.innerHTML = '<p id=p>filled at once</p>';
             w.setTimeout(() => console.log('timer', w.kept === kept, f.contentDocument === d,
                 f.contentWindow === w, d.getElementById('p').getBoundingClientRect().height > 0), 0);
             f.onload = () => console.log('load', f.contentWindow.kept === kept,
                 f.contentDocument.getElementById('p').textContent);
             </script>",
        );
        let (mut v, lines) = lines(mock, 5);
        assert_eq!(
            lines[..3],
            [
                "out null null",
                "in true true true made about:blank complete 0 true true",
                "realm false true 1 undefinedhttps://a.test",
            ]
        );
        let mut last = lines[3..].to_vec();
        last.sort();
        assert_eq!(
            last,
            ["load true filled at once", "timer true true true true"]
        );
        assert_eq!(v.find("filled at once", Default::default()).matches, 1);
    });
}

#[test]
fn a_frame_filled_later_and_one_in_a_frame() {
    big_stack(|| {
        let mut v = lines(page("<body><script>console.log(1)</script>"), 1).0;
        let made =
            "{ const add = d => d.body.appendChild(d.createElement('iframe')).contentDocument;
            const a = add(document), b = add(a), c = add(b);
            c.body.textContent = 'three deep';
            console.log(c.defaultView.top === window, c.defaultView.parent === b.defaultView,
                b.querySelector('iframe').contentDocument === c); }";
        assert_eq!(eval(&mut v, made), ["true true true"]);
        assert!(errors(&pump(&mut v, 6)).is_empty());
        let after = "{ const d = frames[0].frames[0].frames[0].document;
            console.log(d.body.textContent, d.body.offsetWidth > 0) }";
        assert_eq!(eval(&mut v, after), ["three deep true"]);
    });
}

#[test]
fn a_frame_filled_and_removed_or_sent_elsewhere() {
    big_stack(|| {
        let mock = page("<body><script>console.log(1)</script>");
        mock.respond("https://a.test/f", 200, &[HTML], b"<title>loaded</title>");
        let mut v = lines(mock, 1).0;
        let removed = "{ const f = document.body.appendChild(document.createElement('iframe'));
            const w = f.contentWindow, parse = w.JSON.parse;
            w.x = 1;
            f.remove();
            console.log(f.contentWindow, w.closed, parse('[7]')[0]);
            document.body.append(f);
            console.log(f.contentWindow.x, f.contentWindow === w); window.parse = parse }";
        let lines = eval(&mut v, removed);
        assert_eq!(lines[0], "null true 7");
        assert!(errors(&pump(&mut v, 4)).is_empty());
        assert_eq!(eval(&mut v, "console.log(parse('[8]')[0])"), ["8"]);
        // What the frame loads takes the place of the document that was filled.
        let sent = "{ const f = window.f = document.querySelector('iframe');
            f.contentDocument.title = 'filled'; f.src = 'https://a.test/f' }";
        assert!(eval(&mut v, sent).is_empty());
        assert!(errors(&pump(&mut v, 8)).is_empty());
        assert_eq!(
            eval(&mut v, "console.log(f.contentDocument.title)"),
            ["loaded"]
        );
    });
}

#[test]
fn a_filled_frame_has_the_policy_of_its_page() {
    big_stack(|| {
        let html = "<body><script nonce=n>
             const add = (d, s) => { const f = d.createElement('iframe');
                 if (s != null) f.sandbox = s; return d.body.appendChild(f) };
             const w = add(document).contentWindow, s = w.document.createElement('script');
             s.textContent = 'top.ran = 1';
             w.document.body.append(s);
             let e = 'no';
             try { w.eval('1') } catch (x) { e = x.name + (x instanceof w.EvalError) }
             console.log(typeof ran, e);
             for (const s of ['', 'allow-scripts', 'allow-same-origin']) {
                 const f = add(document, s);
                 console.log(f.contentDocument, f.contentWindow.document);
             }
             console.log(add(document, 'allow-scripts allow-same-origin').contentDocument !== null);
             </script>";
        let mock = page(html);
        let policy = ("Content-Security-Policy", "script-src 'nonce-n'");
        mock.respond(PAGE, 200, &[HTML, policy], html.as_bytes());
        let (_, events) = run_lines(mock, 5);
        assert_eq!(
            console(&events),
            [
                "undefined EvalErrortrue",
                "null undefined",
                "null undefined",
                // It runs no scripts: the page's context has a document for it.
                "[object HTMLDocument] [object HTMLDocument]",
                "true"
            ]
        );
    });
}

#[test]
fn a_document_is_written_in_a_frame() {
    big_stack(|| {
        // As embedded widgets do it: a value for the document, then the document.
        let mock = page(
            "<body><i></i><script>
             const f = document.createElement('iframe');
             f.onload = () => console.log('load', f.contentDocument.title,
                 f.contentDocument.readyState, f.contentWindow.initialize === start);
             document.querySelector('i').replaceWith(f);
             const w = f.contentWindow, start = () => { w.started = 1 };
             w.initialize = start;
             const d = w.document;
             console.log(d.open('text/html', 'replace') === d, d.childNodes.length, d.readyState);
             d.write('<!doctype html><title>W</title><scr', 'ipt>initialize(); var own = 1</scr' +
                 'ipt><body id=b><p id=p>one</p>');
             console.log(d.getElementById('p').textContent, w.own, w.started, d.compatMode, d.readyState,
                 f.contentDocument === d);
             d.write('<script id=s>document.write(\"<b>\" + document.currentScript.id + \"</b>\")</' +
                 'script><u>two</u>');
             d.close();
             console.log(d.body.lastChild.outerHTML, d.querySelector('b').textContent,
                 d.querySelector('b').nextSibling.localName);
             </script>",
        );
        let (mut v, lines) = lines(mock, 4);
        assert_eq!(
            lines,
            [
                "true 0 loading",
                "one 1 1 CSS1Compat loading true",
                "<u>two</u> s u",
                "load W complete true",
            ]
        );
        assert_eq!(v.find("two", Default::default()).matches, 1);
    });
}

#[test]
fn a_written_document_waits_for_its_scripts() {
    big_stack(|| {
        let mock = page(
            "<body><iframe id=f src='https://a.test/f'></iframe><script>
             function told(x) { console.log(x) }
             let loads = 0;
             f.onload = () => {
                 console.log('load', f.contentDocument.title);
                 if (loads++) return;
                 const d = f.contentDocument, w = f.contentWindow;
                 w.addEventListener('load', () => told('gone'));
                 d.write('<title>written</title><script>addEventListener(\"load\", () => ' +
                     'parent.told(\"its load\")); document.addEventListener(\"DOMContentLoaded\", ' +
                     '() => parent.told(\"its content \" + document.readyState))</' + 'script>');
                 d.write('<script src=/one.js></' + 'script><p id=p>after</p><script>parent.told(' +
                     '\"two \" + one + document.getElementById(\"p\").textContent)</' + 'script>');
                 d.close();
                 console.log('waits', d.getElementById('p'), d.readyState);
             };
             </script>",
        );
        mock.respond("https://a.test/f", 200, &[HTML], b"<title>first</title>");
        let js = [("Content-Type", "text/javascript")];
        let one = b"var one = 'one'; document.write('<p>from one</p>'); parent.told('one')";
        mock.respond("https://a.test/one.js", 200, &js, one);
        let (_, lines) = lines(mock, 7);
        assert_eq!(
            lines,
            [
                "load first",
                "waits null loading",
                "one",
                "two oneafter",
                "its content interactive",
                "its load",
                "load written",
            ]
        );
    });
}

#[test]
fn writing_does_not_replace_the_page() {
    big_stack(|| {
        let mut v = lines(page("<p>kept</p><script>console.log(1)</script>"), 1).0;
        assert!(eval(&mut v, "document.write('<p>lost</p>'); document.close()").is_empty());
        pump(&mut v, 3);
        assert_eq!(v.find("kept", Default::default()).matches, 1);
        assert_eq!(v.find("lost", Default::default()).matches, 0);
        // Unless it says so.
        let opened = "document.open(); document.write('<p>new</p><script>console.log(\"ran\")</' +
            'script>'); document.close(); console.log(document.readyState)";
        assert_eq!(eval(&mut v, opened), ["ran", "complete"]);
        pump(&mut v, 3);
        assert_eq!(v.find("kept", Default::default()).matches, 0);
        assert_eq!(v.find("new", Default::default()).matches, 1);
    });
}

#[test]
fn a_frame_with_a_script_url_is_blank() {
    big_stack(|| {
        // An old way to clean built-ins.
        let mock = page(
            "<body><script>const f = document.createElement('iframe');
             f.style.display = 'none';
             document.body.appendChild(f);
             f.src = 'javascript:console.log(2)';
             const d = f.contentWindow.document;
             d.open(); d.write('<script>document.F=Object</' + 'script>'); d.close();
             console.log(typeof d.F, d.F === Object, d.F === f.contentWindow.Object);</script>",
        );
        assert_eq!(lines(mock, 1).1, ["function false true"]);
    });
}

#[test]
fn a_page_submits_a_form_in_its_frame() {
    big_stack(|| {
        let html = "<iframe id=f src='https://a.test/f'></iframe><script>
             let loads = 0;
             f.onload = () => {
                 loads++;
                 if (loads === 1) f.contentDocument.forms[0].submit();
                 else console.log('load', loads, f.contentDocument?.title);
             }</script>";
        let frame = b"<title>F</title><form method=post action=/sent></form>";
        // The element has its `load` event whether the answer is a document or not.
        for (status, line) in [
            (200, "load 2 S"),
            (404, "load 2 S"),
            (500, "load 2 undefined"),
        ] {
            let mock = page(html);
            mock.respond("https://a.test/f", 200, &[HTML], frame);
            let sent: &[u8] = if status == 500 {
                b""
            } else {
                b"<title>S</title>"
            };
            mock.respond("https://a.test/sent", status, &[HTML], sent);
            assert_eq!(lines(mock, 1).1, [line], "{status}");
        }
    });
}

#[test]
fn a_computed_style_is_of_the_window_that_gave_it() {
    big_stack(|| {
        let mock = page(
            "<p id=p>page</p><iframe id=f src='https://a.test/f'></iframe><script>
             f.onload = () => {
                 const w = f.contentWindow, own = getComputedStyle(p);
                 const theirs = w.getComputedStyle(f.contentDocument.body);
                 console.log(own instanceof CSSStyleDeclaration, own instanceof w.CSSStyleDeclaration,
                     theirs instanceof w.CSSStyleDeclaration, theirs instanceof CSSStyleDeclaration,
                     own[0] === theirs[0], theirs[0] === theirs.item(0));
             }</script>",
        );
        mock.respond("https://a.test/f", 200, &[HTML], b"<p>frame</p>");
        assert_eq!(lines(mock, 1).1, ["true false true false true true"]);
    });
}

#[test]
fn location_ancestor_origins_are_fixed_at_document_creation() {
    big_stack(|| {
        // The child document is created with a masked list. Later, after it loaded and before
        // it reads `location.ancestorOrigins`, both iframe elements change their referrer
        // policy and the child's ancestor navigates (a fragment navigation of its parent
        // frame): the child's list is the one taken when its document was created.
        let mock = page(
            "<iframe id=mid referrerpolicy='no-referrer' src='https://a.test/mid'></iframe>
             <script>mid.onload = () => {
                mid.referrerPolicy = 'unsafe-url';
                mid.contentWindow.location.hash = '#moved';
             }</script>",
        );
        mock.respond(
            "https://a.test/mid",
            200,
            &[HTML],
            b"<iframe id=child referrerpolicy='no-referrer' src='https://a.test/child'></iframe>
              <script>child.onload = () => { child.referrerPolicy = 'unsafe-url' }</script>",
        );
        mock.respond(
            "https://a.test/child",
            200,
            &[HTML],
            b"<script>setTimeout(() => console.log('child',
                [...location.ancestorOrigins].join('|')), 150)</script>",
        );
        assert_eq!(lines(mock, 1).1, ["child null|null"]);
    });
}

#[test]
fn location_ancestor_origins_are_kept_when_an_ancestor_navigates() {
    big_stack(|| {
        // An ancestor frame navigating to another URL in the same document (a fragment
        // navigation) keeps the child's list.
        let mock = page("<iframe src='https://a.test/mid'></iframe>");
        mock.respond(
            "https://a.test/mid",
            200,
            &[HTML],
            b"<iframe id=child src='https://a.test/child' referrerpolicy='no-referrer'></iframe>
              <script>child.onload = () => { location.hash = '#moved' }</script>",
        );
        mock.respond(
            "https://a.test/child",
            200,
            &[HTML],
            b"<script>setTimeout(() => console.log('child',
                [...location.ancestorOrigins].join('|')), 100)</script>",
        );
        assert_eq!(lines(mock, 1).1, ["child null|null"]);
    });
}
