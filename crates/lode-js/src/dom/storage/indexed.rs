//! The embedding engine hands out a different area for each permitted
//! origin. Only owned clone graphs survive a document, never JS objects.
//! A transaction keeps its changes apart from the database until it commits,
//! and an optimistic revision check stops it when another one committed first.
//! The workers of an origin use its area from their own threads. No lock is held while script runs.
mod keys;
mod store;

use super::{MAX_STORAGE_BYTES, access, error, events, illegal};
use crate::dom::{Shared, lazy, navigation::HistoryState};
use crate::event_loop::Alive;
use boa_engine::{
    Context, JsData, JsObject, JsResult, JsString, JsValue, js_string, object::builtins::JsArray,
};
use boa_gc::{Finalize, Trace};
pub(in crate::dom) use keys::Key;
use keys::{Bytes, after};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
};
use store::{Database, Direction, Failure, Hit, Range, Row, Transaction, pair};

/// The most that the databases of one origin hold, unless the host's quota is smaller.
const MAX_DATABASE_BYTES: usize = 64 << 20;
/// The most databases, records and results of one read.
const MAX_DATABASES: usize = 32;
const MAX_RECORDS: usize = 1 << 16;
const MAX_RESULTS: usize = 1 << 16;
/// The most that one record (value and key) may charge.
const MAX_RECORD_BYTES: usize = 16 << 20;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug)]
pub struct DatabaseArea {
    limit: usize,
    /// The next revision, and the next id of an object store or index.
    next: AtomicU64,
    databases: Mutex<BTreeMap<Vec<u16>, Database>>,
    /// The transactions that run, of every document.
    running: Arc<Mutex<Vec<Running>>>,
}

/// A transaction that runs on a database.
#[derive(Debug)]
struct Running {
    id: u64,
    name: Vec<u16>,
    writes: bool,
    document: Option<Alive>,
}

/// Takes a transaction off the list when it ends.
#[derive(Debug)]
struct Turn {
    id: u64,
    running: Arc<Mutex<Vec<Running>>>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        lock(&self.running).retain(|r| r.id != self.id);
    }
}

impl DatabaseArea {
    pub fn usage(&self) -> usize {
        lock(&self.databases).values().map(|d| d.bytes).sum()
    }
    /// An area under the host's web storage `quota`. The full quota of web storage does not
    /// bind databases: they get more. A smaller one does.
    pub fn new(quota: usize) -> Self {
        Self {
            limit: if quota < MAX_STORAGE_BYTES {
                quota
            } else {
                MAX_DATABASE_BYTES
            },
            next: AtomicU64::new(1),
            databases: Mutex::default(),
            running: Arc::default(),
        }
    }
    /// The most bytes that the databases may hold.
    pub fn limit(&self) -> usize {
        self.limit
    }
    fn id(&self) -> Option<u64> {
        self.next
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .ok()
    }
    /// Puts a transaction on the list, unless one that it has to wait for runs and it does not
    /// `force` its way.
    fn turn(
        &self,
        id: u64,
        name: &[u16],
        writes: bool,
        force: bool,
        document: Option<Alive>,
    ) -> Option<Turn> {
        let mut running = lock(&self.running);
        let busy = |r: &Running| {
            r.name == name && (writes || r.writes) && r.document.as_ref().is_none_or(Alive::get)
        };
        if !force && running.iter().any(busy) {
            return None;
        }
        running.push(Running {
            id,
            name: name.to_vec(),
            writes,
            document,
        });
        Some(Turn {
            id,
            running: self.running.clone(),
        })
    }
    /// What the changes of a transaction may reach before it commits: room to delete after
    /// writing, but not memory without end. The commit checks the limit itself.
    fn pending_limit(&self) -> usize {
        self.limit.saturating_mul(2).saturating_add(1 << 16)
    }
}

/// A transaction, emptied when it ends.
#[derive(JsData, Trace, Finalize)]
struct Open(#[unsafe_ignore_trace] RefCell<Option<(Transaction, Turn)>>);

/// A row that a cursor or record holds, for its value.
#[derive(JsData, Trace, Finalize)]
struct Held(#[unsafe_ignore_trace] Arc<Row>);

/// A copy of one record.
fn record(value: &JsValue, limit: usize, s: &Shared, ctx: &mut Context) -> JsResult<HistoryState> {
    HistoryState::bounded_copy(value, &s.protos.dom_exception, ctx, &[], limit)
}

/// A key the binding validated, as a copy and as ordered bytes.
fn key(value: &JsValue, s: &Shared, ctx: &mut Context) -> JsResult<(HistoryState, Bytes)> {
    let copy = record(value, MAX_RECORD_BYTES, s, ctx)?;
    let bytes = copy.to_key().ok_or_else(illegal)?.encode();
    Ok((copy, bytes))
}

fn object(value: &JsValue) -> JsResult<JsObject> {
    value.as_object().ok_or_else(illegal)
}

fn property(of: &JsValue, name: &str, ctx: &mut Context) -> JsResult<JsValue> {
    object(of)?.get(JsString::from(name), ctx)
}

fn elements(value: &JsValue, ctx: &mut Context) -> JsResult<Vec<JsValue>> {
    let list = JsArray::from_object(object(value)?)?;
    let count = list.length(ctx)?;
    (0..count).map(|i| list.get(i as u32, ctx)).collect()
}

fn array(values: impl IntoIterator<Item = JsValue>, ctx: &mut Context) -> JsValue {
    JsArray::from_iter(values, ctx).into()
}

/// The bytes of each of a list of index keys; a null list marks an unreadable row.
fn index_keys(list: &JsValue, s: &Shared, ctx: &mut Context) -> JsResult<Vec<Bytes>> {
    if list.is_null() {
        return Ok(vec![Bytes::default()]);
    }
    let list = elements(list, ctx)?;
    list.iter().map(|k| Ok(key(k, s, ctx)?.1)).collect()
}

/// The pairs that the binding's key range covers; null covers all.
fn range(filter: &JsValue, s: &Shared, ctx: &mut Context) -> JsResult<Range> {
    if filter.is_null() {
        return Ok(Range::all());
    }
    let mut end = |name, open| -> JsResult<Option<(Bytes, bool)>> {
        let value = property(filter, name, ctx)?;
        if value.is_undefined() {
            return Ok(None);
        }
        let open = property(filter, open, ctx)?.to_boolean();
        Ok(Some((key(&value, s, ctx)?.1, open)))
    };
    Ok(Range::between(end("l", "lo")?, end("u", "uo")?))
}

fn direction(value: &JsValue) -> JsResult<Direction> {
    let name = value
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    Ok(Direction {
        reverse: name.starts_with("prev"),
        unique: name.ends_with("unique"),
    })
}

/// Where a scan begins: after the record a cursor is at, and at or after the one it seeks.
fn seek_range(
    a: &[JsValue],
    mut range: Range,
    dir: Direction,
    s: &Shared,
    ctx: &mut Context,
) -> JsResult<Range> {
    let (position, target, primary) = (&a[0], &a[1], &a[2]);
    if !position.is_null() {
        let k = property(position, "key", ctx)?;
        let k = key(&k, s, ctx)?.1;
        let p = property(position, "primaryKey", ctx)?;
        let p = key(&p, s, ctx)?.1;
        match (dir.reverse, dir.unique) {
            (false, false) => range.narrow_from((k, after(&p))),
            (false, true) => range.narrow_from(pair(after(&k), [])),
            (true, false) => range.narrow_to((k, p)),
            (true, true) => range.narrow_to(pair(k, [])),
        }
    }
    if !target.is_undefined() {
        let k = key(target, s, ctx)?.1;
        let p = if primary.is_undefined() {
            None
        } else {
            Some(key(primary, s, ctx)?.1)
        };
        match (dir.reverse, p) {
            (false, p) => range.narrow_from((k, p.unwrap_or_default())),
            (true, Some(p)) => range.narrow_to((k, after(&p))),
            (true, None) => range.narrow_to(pair(after(&k), [])),
        }
    }
    Ok(range)
}

/// A record of a scan, out of the borrow of the databases.
struct Found {
    key: Option<Bytes>,
    row: Arc<Row>,
}

impl Found {
    fn new(hit: Hit<'_>, index: Option<u64>) -> Self {
        Self {
            key: index.map(|_| hit.key.clone()),
            row: hit.row.clone(),
        }
    }
    fn key(&self, ctx: &mut Context) -> JsResult<JsValue> {
        match &self.key {
            Some(bytes) => {
                HistoryState::from_key(Key::decode(bytes).ok_or_else(illegal)?).read(ctx)
            }
            None => self.row.key.read(ctx),
        }
    }
    /// `[key, primaryKey, held row]`.
    fn record(self, ctx: &mut Context) -> JsResult<JsValue> {
        let key = self.key(ctx)?;
        let primary = self.row.key.read(ctx)?;
        let held = JsObject::from_proto_and_data(None, Held(self.row));
        Ok(array([key, primary, held.into()], ctx))
    }
}

/// Run `f` on the transaction `value`, unless another commit got there first.
fn with<T>(
    value: &JsValue,
    area: &DatabaseArea,
    s: &Shared,
    f: impl FnOnce(&mut Transaction, Option<&Database>) -> Result<T, Failure>,
) -> JsResult<T> {
    let object = object(value)?;
    let open = object.downcast_ref::<Open>().ok_or_else(illegal)?;
    let mut open = open.0.borrow_mut();
    let (t, _) = open.as_mut().ok_or_else(illegal)?;
    let databases = lock(&area.databases);
    let shared = databases.get(&t.name);
    let done = if shared.map_or(0, |d| d.revision) == t.revision {
        f(t, shared)
    } else {
        Err(Failure::Conflict)
    };
    done.map_err(|e| failure(s, e))
}

fn failure(s: &Shared, e: Failure) -> boa_engine::JsError {
    match e {
        Failure::Quota => s.exc("QuotaExceededError", "IndexedDB limit"),
        Failure::Conflict => s.exc("AbortError", "Database was modified by another connection"),
    }
}

fn op(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    let cmd = a[0]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let arg = |i: usize| a.get(i).cloned().unwrap_or_default();
    match cmd.as_str() {
        "turn" => return Ok((crate::event_loop::turn(ctx) as f64).into()),
        "clone" => return record(&arg(1), MAX_RECORD_BYTES, &s, ctx)?.read(ctx),
        // These drop or read what the realm already holds.
        "end" => {
            let t = object(&arg(1))?;
            let open = t.downcast_ref::<Open>().ok_or_else(illegal)?;
            open.0.borrow_mut().take();
            return Ok(JsValue::undefined());
        }
        "value" => {
            let held = object(&arg(1))?;
            let row = held.downcast_ref::<Held>().ok_or_else(illegal)?.0.clone();
            return row.value.read(ctx);
        }
        _ => {}
    }
    let host = access(&s)?;
    let area = host.databases().map_err(|e| error(&s, e))?;
    let quota = || failure(&s, Failure::Quota);
    match cmd.as_str() {
        "id" => return Ok((area.id().ok_or_else(quota)? as f64).into()),
        "list" => {
            let meta: Vec<_> = lock(&area.databases)
                .iter()
                .map(|(k, v)| (JsString::from(k.as_slice()), v.version))
                .collect();
            let entries: Vec<_> = meta
                .into_iter()
                .map(|(k, v)| array([k.into(), (v as f64).into()], ctx))
                .collect();
            return Ok(array(entries, ctx));
        }
        "delete" | "meta" | "begin" => return database(&cmd, a, &area, &s, ctx),
        "commit" => return commit(a, &area, &s, ctx),
        _ => {}
    }
    // The rest work on one object store: transaction, store id, then their own arguments.
    let t = arg(1);
    let id = arg(2).as_number().ok_or_else(illegal)? as u64;
    let number = |i: usize| a.get(i).and_then(JsValue::as_number).map(|n| n as u64);
    match cmd.as_str() {
        "has" => {
            let primary = key(&arg(3), &s, ctx)?.1;
            let found = with(&t, &area, &s, |t, db| {
                Ok(t.view(db, id).get(&primary).is_some())
            })?;
            Ok(found.into())
        }
        "conflict" => {
            let index = number(3).ok_or_else(illegal)?;
            let keys = index_keys(&arg(4), &s, ctx)?;
            let primary = key(&arg(5), &s, ctx)?.1;
            let taken = with(&t, &area, &s, |t, db| {
                let view = t.view(db, id);
                Ok(keys.iter().any(|k| view.taken(index, k, &primary)))
            })?;
            Ok(taken.into())
        }
        "put" => {
            let (copy, primary) = key(&arg(3), &s, ctx)?;
            let value = record(&arg(4), MAX_RECORD_BYTES - copy.charge(), &s, ctx)?;
            let mut entries = Vec::new();
            for item in elements(&arg(5), ctx)? {
                let index = property(&item, "0", ctx)?.as_number().ok_or_else(illegal)?;
                let keys = property(&item, "1", ctx)?;
                let keys = index_keys(&keys, &s, ctx)?;
                entries.extend(keys.into_iter().map(|k| (index as u64, k)));
            }
            let row = Row {
                key: copy,
                value,
                entries,
            };
            let limit = area.pending_limit();
            with(&t, &area, &s, |t, db| {
                t.put(db, id, &primary, row, MAX_RECORDS, limit)
            })?;
            Ok(JsValue::undefined())
        }
        "addindex" => {
            let index = number(3).ok_or_else(illegal)?;
            let primary = key(&arg(4), &s, ctx)?.1;
            let keys = index_keys(&arg(5), &s, ctx)?;
            let entries = keys.into_iter().map(|k| (index, k));
            let limit = area.pending_limit();
            with(&t, &area, &s, |t, db| {
                t.index(db, id, &primary, entries, limit)
            })?;
            Ok(JsValue::undefined())
        }
        "dropindex" => {
            let index = number(3).ok_or_else(illegal)?;
            with(&t, &area, &s, |t, db| {
                t.unindex(db, id, index);
                Ok(())
            })?;
            Ok(JsValue::undefined())
        }
        "erase" => {
            let filter = arg(3);
            let range = if filter.is_null() {
                None
            } else {
                Some(range(&filter, &s, ctx)?)
            };
            with(&t, &area, &s, |t, db| {
                t.erase(db, id, range.as_ref());
                Ok(())
            })?;
            Ok(JsValue::undefined())
        }
        // The first row after a primary key, as `[primaryKey, value]`.
        "next" => {
            let from = if arg(3).is_undefined() {
                Bytes::default()
            } else {
                after(&key(&arg(3), &s, ctx)?.1)
            };
            let row = with(&t, &area, &s, |t, db| {
                Ok(t.view(db, id).first(&from).map(|(_, row)| row.clone()))
            })?;
            let Some(row) = row else {
                return Ok(JsValue::null());
            };
            let found = [row.key.read(ctx)?, row.value.read(ctx)?];
            Ok(array(found, ctx))
        }
        // "count", "read" and "seek" take the index, the key range and the direction.
        _ => {
            let index = number(3);
            let range = range(&arg(4), &s, ctx)?;
            let dir = direction(&arg(5))?;
            let range = if cmd == "seek" {
                seek_range(&a[6..9], range, dir, &s, ctx)?
            } else {
                range
            };
            // For "read", the count asked for (0 is all); for "seek", the records to advance.
            let asked = number(if cmd == "seek" { 9 } else { 6 }).unwrap_or_default();
            let asked = usize::try_from(asked).unwrap_or(usize::MAX);
            let found = with(&t, &area, &s, |t, db| {
                let view = t.view(db, id);
                if index.is_some_and(|i| view.unreadable(i)) {
                    return Err(Failure::Quota);
                }
                let mut hits = view.scan(index, &range, dir);
                Ok(match cmd.as_str() {
                    "count" => Err(hits.count()),
                    "seek" => Ok(hits
                        .nth(asked.saturating_sub(1))
                        .map(|hit| Found::new(hit, index))
                        .into_iter()
                        .collect()),
                    _ => {
                        let limit = if asked == 0 { usize::MAX } else { asked };
                        let found: Vec<_> = hits
                            .take(limit.min(MAX_RESULTS + 1))
                            .map(|hit| Found::new(hit, index))
                            .collect();
                        if found.len() > MAX_RESULTS {
                            return Err(Failure::Quota);
                        }
                        Ok(found)
                    }
                })
            })?;
            let found: Vec<Found> = match found {
                Ok(found) => found,
                Err(count) => return Ok((count as f64).into()),
            };
            if cmd == "seek" {
                return match found.into_iter().next() {
                    Some(found) => found.record(ctx),
                    None => Ok(JsValue::null()),
                };
            }
            let field = arg(7)
                .as_string()
                .ok_or_else(illegal)?
                .to_std_string_escaped();
            let mut out = Vec::with_capacity(found.len());
            for found in found {
                out.push(match field.as_str() {
                    "value" => found.row.value.read(ctx)?,
                    "primaryKey" => found.row.key.read(ctx)?,
                    "key" => found.key(ctx)?,
                    _ => found.record(ctx)?,
                });
            }
            Ok(array(out, ctx))
        }
    }
}

/// The operations on a whole database, by name.
fn database(
    cmd: &str,
    a: &[JsValue],
    area: &DatabaseArea,
    s: &Shared,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let name = a[1].as_string().ok_or_else(illegal)?;
    if name.len() > 256 {
        return Err(failure(s, Failure::Quota));
    }
    let name: Vec<_> = name.iter().collect();
    if cmd == "delete" {
        let old = lock(&area.databases).remove(&name);
        return Ok((old.map_or(0, |x| x.version) as f64).into());
    }
    let meta = || {
        lock(&area.databases)
            .get(&name)
            .map(|db| (db.revision, db.version, db.schema.clone()))
    };
    if cmd == "meta" {
        let Some((_, version, schema)) = meta() else {
            return Ok(JsValue::null());
        };
        let schema = schema.read(ctx)?;
        return Ok(array([(version as f64).into(), schema], ctx));
    }
    let flag = |i: usize| a.get(i).is_some_and(JsValue::to_boolean);
    let (upgrade, writes) = (flag(2), flag(3));
    let id = area.id().ok_or_else(|| failure(s, Failure::Quota))?;
    let Some(turn) = area.turn(id, &name, writes, flag(4), Alive::of(ctx)) else {
        return Ok(true.into());
    };
    // Read only now: until its turn another transaction could write.
    let meta = meta();
    if meta.is_none() && !upgrade {
        return Ok(JsValue::null());
    }
    let (revision, version, schema) = match meta {
        Some((revision, version, schema)) => (revision, version, schema.read(ctx)?),
        None => (0, 0, array([], ctx)),
    };
    let private = if upgrade {
        let existing = lock(&area.databases).get(&name).cloned();
        Some(match existing {
            Some(db) => db,
            None => Database {
                revision,
                version,
                schema: record(&schema, MAX_RECORD_BYTES, s, ctx)?,
                stores: BTreeMap::new(),
                bytes: 0,
            },
        })
    } else {
        None
    };
    let open = Open(RefCell::new(Some((
        Transaction::new(name, revision, private),
        turn,
    ))));
    let open = JsObject::from_proto_and_data(None, open);
    Ok(array([open.into(), (version as f64).into(), schema], ctx))
}

/// `commit`: transaction, version and schema.
fn commit(a: &[JsValue], area: &DatabaseArea, s: &Shared, ctx: &mut Context) -> JsResult<JsValue> {
    let quota = || failure(s, Failure::Quota);
    let version = a[2].as_number().ok_or_else(illegal)? as u64;
    let schema = HistoryState::copy(&a[3], &s.protos.dom_exception, ctx)?;
    // The ids of the stores and indexes that the schema keeps.
    let mut live = BTreeMap::new();
    for info in elements(&a[3], ctx)? {
        let id = |of: &JsValue, ctx: &mut Context| -> JsResult<u64> {
            let id = property(of, "id", ctx)?;
            Ok(id.as_number().ok_or_else(illegal)? as u64)
        };
        let store = id(&info, ctx)?;
        let list = info
            .as_object()
            .ok_or_else(illegal)?
            .get(js_string!("indexes"), ctx)?;
        let mut indexes = BTreeSet::new();
        for index in elements(&list, ctx)? {
            indexes.insert(id(&index, ctx)?);
        }
        live.insert(store, indexes);
    }
    // All JS conversion, including clone hooks, has finished before the
    // borrow. Only a fully validated change can reach the origin.
    let object = object(&a[1])?;
    let open = object.downcast_ref::<Open>().ok_or_else(illegal)?;
    let (t, _turn) = open.0.borrow_mut().take().ok_or_else(illegal)?;
    let revision = area.id().ok_or_else(quota)?;
    let mut databases = lock(&area.databases);
    let overhead = schema.charge() + t.name.len() * 2;
    let others = databases.iter().filter(|(name, _)| **name != t.name);
    let (mut count, mut bytes, mut records) = (0, 0, 0);
    for (_, db) in others {
        count += 1;
        bytes += db.bytes;
        records += db.records();
    }
    let new = t.revision == 0;
    let allow = |size: usize, rows: usize| {
        !(new && count >= MAX_DATABASES)
            && records + rows <= MAX_RECORDS
            && bytes + size <= area.limit
    };
    t.commit(
        &mut databases,
        revision,
        version,
        schema,
        overhead,
        &live,
        allow,
    )
    .map_err(|e| failure(s, e))?;
    Ok(JsValue::undefined())
}
/// Installed lazily (see `lazy.rs`): nothing else reads these names while it installs, and Rust
/// never calls into the binding (`op` answers synchronously).
pub(in crate::dom) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("indexed.js"),
    hooks: &[
        op,
        crate::dom::event_handlers::target_handler,
        crate::event_loop::later,
    ],
};

pub(in crate::dom) fn install(ctx: &mut Context, lazy: &lazy::Lazy) -> JsResult<()> {
    let global = ctx.global_object();
    let surface: Vec<_> = [
        "IDBKeyRange",
        "IDBFactory",
        "IDBVersionChangeEvent",
        "IDBDatabase",
        "IDBTransaction",
        "IDBObjectStore",
        "IDBIndex",
        "IDBRequest",
        "IDBOpenDBRequest",
        "IDBCursor",
        "IDBCursorWithValue",
        "IDBRecord",
        "indexedDB",
    ]
    .into_iter()
    .map(|k| {
        let flags = if k == "indexedDB" {
            lazy::READ_ONLY
        } else {
            lazy::HIDDEN
        };
        (&global, k, flags)
    })
    .collect();
    lazy.defer(ctx, &BINDING, &surface)?;
    Ok(())
}
