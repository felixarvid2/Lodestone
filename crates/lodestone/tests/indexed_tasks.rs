//! When a transaction of IndexedDB takes requests, and when it ends.

use super::iframe_scripts::{HTML, big_stack, console, errors, page, run_lines};

/// `expected.txt` is what Chromium answers.
#[test]
fn a_transaction_lasts_until_the_microtasks_after_its_events() {
    big_stack(|| {
        let expected = include_str!("indexed_tasks/expected.txt");
        let expected: Vec<_> = expected.lines().collect();
        let probe = include_str!("indexed_tasks/probe.js");
        let mock = page(&format!("<!doctype html><script>{probe}</script>"));
        let (_v, events) = run_lines(mock, expected.len());
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), expected);
    });
}

/// The page and a frame of its origin add one to a number at the same time, in transactions that
/// read it first. A third document goes away with a transaction that does not end.
#[test]
fn a_document_waits_for_the_writes_of_another() {
    big_stack(|| {
        let script = "<script>
            const result = r => new Promise((ok, no) => { r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error) });
            const opened = (async () => {
                const r = indexedDB.open('shared', 1);
                r.onupgradeneeded = () => r.result.createObjectStore('s').put(0, 'n');
                return result(r);
            })();
            async function count(times) {
                const db = await opened;
                for (let i = 0; i < times; i++) {
                    const s = db.transaction('s', 'readwrite').objectStore('s');
                    const n = await result(s.get('n'));
                    await result(s.get('n'));
                    await result(s.put(n + 1, 'n'));
                }
                return result(db.transaction('s').objectStore('s').get('n'));
            }
        </script>";
        let mock = page(&format!(
            "{script}<iframe id=gone src=/holds></iframe><iframe src=/adds></iframe><script>
                let left = 2, ready = 2;
                const end = async () => {{ if (!--left) console.log(await count(0)) }};
                onmessage = async e => {{
                    if (e.data === 'ready') {{
                        if (--ready) return;
                        gone.remove();
                        frames[0].postMessage('go', '*');
                        await count(20);
                    }}
                    end();
                }};
            </script>",
        ));
        let adds = format!(
            "{script}<script>opened.then(() => parent.postMessage('ready', '*')); onmessage = () => count(20).then(() => parent.postMessage('done', '*'))</script>"
        );
        mock.respond("https://a.test/adds", 200, &[HTML], adds.as_bytes());
        let holds = format!(
            "{script}<script>onload = async () => {{
                const s = (await opened).transaction('s', 'readwrite').objectStore('s');
                (function again() {{ s.get('n').onsuccess = again }})();
                setTimeout(() => parent.postMessage('ready', '*'), 50);
            }}</script>"
        );
        mock.respond("https://a.test/holds", 200, &[HTML], holds.as_bytes());
        let (_v, events) = run_lines(mock, 1);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["40"]);
    });
}

/// A page and its worker, which has its own thread, use the same databases.
#[test]
fn a_worker_shares_the_databases_of_its_page() {
    big_stack(|| {
        let shared = "
            const result = r => new Promise((ok, no) => { r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error) });
            const opened = (async () => {
                const r = indexedDB.open('counts', 1);
                r.onupgradeneeded = () => r.result.createObjectStore('s').put(0, 'n');
                return result(r);
            })();
            async function count(times) {
                const db = await opened;
                for (let i = 0; i < times; i++) {
                    const s = db.transaction('s', 'readwrite').objectStore('s');
                    const n = await result(s.get('n'));
                    await result(s.put(n + 1, 'n'));
                }
                return result(db.transaction('s').objectStore('s').get('n'));
            }";
        let mock = page(&format!(
            "<script>{shared}
                let left = 2;
                const end = async () => {{ if (!--left) console.log(await count(0)) }};
                const w = new Worker('/count.js');
                w.onerror = e => console.log(e.message);
                w.onmessage = async e => {{
                    if (e.data !== 'ready') return console.log(e.data), end();
                    w.postMessage('go');
                    await count(40);
                    end();
                }};
            </script>",
        ));
        let worker = format!(
            "{shared}
            opened.then(() => postMessage('ready'));
            onmessage = async () => {{
                await count(40);
                postMessage([typeof localStorage, IDBKeyRange.only(1) instanceof IDBKeyRange,
                    (await indexedDB.databases())[0].name].join());
            }}"
        );
        let js = ("Content-Type", "text/javascript");
        mock.respond("https://a.test/count.js", 200, &[js], worker.as_bytes());
        let (_v, events) = run_lines(mock, 2);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["undefined,true,counts", "80"]);
    });
}

/// A worker that is stopped in the middle of a transaction does not keep the others out.
#[test]
fn a_stopped_worker_lets_go_of_its_transaction() {
    big_stack(|| {
        let mock = page(
            "<script>
                const w = new Worker('/holds.js');
                w.onmessage = () => {
                    const r = indexedDB.open('held', 1);
                    r.onsuccess = () => {
                        const q = r.result.transaction('s', 'readwrite').objectStore('s').get('n');
                        q.onsuccess = () => console.log('got', q.result);
                        w.terminate();
                    };
                };
            </script>",
        );
        let worker = "const r = indexedDB.open('held', 1);
            r.onupgradeneeded = () => r.result.createObjectStore('s').put(7, 'n');
            r.onsuccess = () => {
                const s = r.result.transaction('s', 'readwrite').objectStore('s');
                const again = () => { s.put(8, 'n').onsuccess = again };
                again();
                postMessage(0);
            };";
        let js = ("Content-Type", "text/javascript");
        mock.respond("https://a.test/holds.js", 200, &[js], worker.as_bytes());
        let (_v, events) = run_lines(mock, 1);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["got 7"]);
    });
}
