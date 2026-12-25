const log = (...a) => console.log(a.join(' '));
const result = r => new Promise((ok, no) => { r.onsuccess = () => ok(r.result); r.onerror = e => { e.preventDefault(); no(r.error) } });
const done = t => new Promise((ok, no) => { t.oncomplete = () => ok('complete'); t.onabort = () => ok('abort') });
const tried = f => { try { f(); return 'ok' } catch (e) { return e.name } };
const task = () => new Promise(ok => setTimeout(ok));
async function open(name) {
  const r = indexedDB.open(name, 1);
  r.onupgradeneeded = () => {
    const s = r.result.createObjectStore('s', { keyPath: 'id' });
    Promise.resolve().then(() => 0).then(() => log('upgrade', tried(() => s.createIndex('v', 'v'))));
    r.transaction.addEventListener('complete', () => { log('upgraded'); Promise.resolve().then(() => log('then')) });
  };
  return result(r);
}
async function store(db, mode) { const t = db.transaction('s', mode); await 0; return t.objectStore('s') }
async function add(db, items) {
  const s = await store(db, 'readwrite');
  const n = await result(s.count());
  await Promise.all(items.map(i => result(s.add(i))));
  return n;
}
(async () => {
  const db = await open('tasks' + Math.random());
  for (let i = 0; i < 3; i++) log('add', await add(db, [{ id: i, v: 9 - i }]));
  log('together', await Promise.all([1, 2, 3].map(i => add(db, [{ id: 10 * i, v: i }]))));
  await task();
  log('in a timer', await add(db, [{ id: 40, v: 4 }, { id: 41, v: 5 }]));

  let t = db.transaction('s', 'readwrite'), s = t.objectStore('s');
  for (let i = 0; i < 50; i++) await 0;
  log('after many microtasks', tried(() => s.put({ id: 50 })), tried(() => t.commit()), tried(() => s.put({ id: 51 })), await done(t));
  log('when done', tried(() => s.put({ id: 51 })), tried(() => t.commit()), tried(() => t.abort()), tried(() => t.objectStore('s')));

  t = db.transaction('s', 'readwrite'); s = t.objectStore('s');
  const end = done(t); s.put({ id: 60 });
  await task();
  log('in a later task', tried(() => s.put({ id: 61 })), tried(() => s.get(1)), await end);

  t = db.transaction('s'); let n = 0, cursor = await result(t.objectStore('s').openCursor());
  const first = cursor.request;
  for (; cursor; n++) { const next = result(first); cursor.continue(); cursor = await next }
  log('cursor', n);

  t = db.transaction('s', 'readwrite'); s = t.objectStore('s');
  log('error', await result(s.add({ id: 1 })).catch(e => e.name), tried(() => s.put({ id: 70 })), await done(t));
  t = db.transaction('s', 'readwrite'); s = t.objectStore('s');
  await result(s.put({ id: 80 })); t.abort();
  log('abort', tried(() => s.put({ id: 81 })), await done(t), await result((await store(db)).get(80)));

  // Each event is a task, which other tasks come between.
  const order = []; let more = true; const channel = new MessageChannel();
  channel.port1.onmessage = () => { if (more) channel.port2.postMessage(0) }; channel.port2.postMessage(0);
  t = db.transaction('s', 'readwrite'); s = t.objectStore('s');
  for (let i = 0; i < 3; i++) s.put({ id: 90 + i }).onsuccess = () => { order.push(i); Promise.resolve().then(() => order.push('m' + i)) };
  await done(t); more = false;
  log('order', order);
  log('keys', await result((await store(db)).getAllKeys()));
  log('last');
})().catch(e => log('failed', e.name, e.message));
