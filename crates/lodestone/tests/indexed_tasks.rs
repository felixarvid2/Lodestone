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
