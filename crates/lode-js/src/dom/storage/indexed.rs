//! The embedding engine hands out a different area for each permitted
//! origin. Only owned clone graphs survive a document, never JS objects.
//! An optimistic revision check prevents stale snapshots overwriting data.
use super::{access, error, events, illegal};
use crate::dom::{
    lazy,
    navigation::{HistoryState, state::MAX_DATA_BYTES},
};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

#[derive(Debug, Clone)]
struct Database {
    revision: u64,
    version: u64,
    schema: HistoryState,
    rows: Vec<HistoryState>,
    bytes: usize,
}

/// The records of all databases of one origin.
const MAX_RECORDS: usize = 4096;

#[derive(Debug)]
pub struct DatabaseArea {
    limit: usize,
    next: Cell<u64>,
    databases: RefCell<BTreeMap<Vec<u16>, Database>>,
}
impl DatabaseArea {
    pub fn usage(&self) -> usize {
        self.databases.borrow().values().map(|d| d.bytes).sum()
    }
    pub fn new(quota: usize) -> Self {
        Self {
            limit: quota,
            next: Cell::new(1),
            databases: RefCell::default(),
        }
    }
}
/// A copy of one record.
fn record(value: &JsValue, s: &crate::dom::Shared, ctx: &mut Context) -> JsResult<HistoryState> {
    HistoryState::bounded_copy(value, &s.protos.dom_exception, ctx, &[], MAX_DATA_BYTES)
}
fn op(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = events::shared_of(ctx)?;
    if a[0].as_string().is_some_and(|c| c == "clone") {
        let value = a.get(1).cloned().unwrap_or_default();
        return record(&value, &s, ctx)?.read(ctx);
    }
    let host = access(&s)?;
    let area = host.databases().map_err(|e| error(&s, e))?;
    let quota = || s.exc("QuotaExceededError", "IndexedDB limit");
    let conflict = || s.exc("AbortError", "Database was modified by another connection");
    let cmd = a[0]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let number = |i: usize| a.get(i).and_then(JsValue::as_number).unwrap_or_default() as u64;
    if cmd == "list" {
        let meta: Vec<_> = area
            .databases
            .borrow()
            .iter()
            .map(|(k, v)| (JsString::from(k.as_slice()), v.version))
            .collect();
        let entries = meta
            .into_iter()
            .map(|(k, v)| JsValue::from(JsArray::from_iter([k.into(), (v as f64).into()], ctx)))
            .collect::<Vec<_>>();
        return Ok(JsArray::from_iter(entries, ctx).into());
    }
    let name = a[1].as_string().ok_or_else(illegal)?;
    if name.len() > 256 {
        return Err(quota());
    }
    let name: Vec<_> = name.iter().collect();
    if cmd == "delete" {
        let old = area.databases.borrow_mut().remove(&name);
        return Ok((old.map_or(0, |x| x.version) as f64).into());
    }
    if cmd == "read" {
        let db = area.databases.borrow().get(&name).cloned();
        let Some(db) = db else {
            return Ok(JsValue::null());
        };
        let schema = db.schema.read(ctx)?;
        let rows = db
            .rows
            .iter()
            .map(|row| row.read(ctx))
            .collect::<JsResult<Vec<_>>>()?;
        let rows = JsArray::from_iter(rows, ctx);
        return Ok(JsArray::from_iter(
            [
                (db.revision as f64).into(),
                (db.version as f64).into(),
                schema,
                rows.into(),
            ],
            ctx,
        )
        .into());
    }
    if cmd != "commit" {
        return Err(illegal());
    }
    let revision = number(2);
    let version = number(3);
    let schema = HistoryState::copy(&a[4], &s.protos.dom_exception, ctx)?;
    let mut bytes = schema.charge() + name.len() * 2;
    let list = JsArray::from_object(a[5].as_object().ok_or_else(illegal)?)?;
    let count = list.length(ctx)?;
    if count > MAX_RECORDS as u64 {
        return Err(quota());
    }
    let mut rows = Vec::new();
    for i in 0..count {
        let v = list.get(i as u32, ctx)?;
        let row = record(&v, &s, ctx)?;
        bytes += row.charge();
        if bytes > area.limit {
            return Err(quota());
        }
        rows.push(row);
    }
    // All JS conversion, including clone hooks, has finished before the
    // borrow. Only a fully validated replacement can change the origin.
    let mut dbs = area.databases.try_borrow_mut().map_err(|_| conflict())?;
    if dbs.get(&name).map_or(0, |d| d.revision) != revision {
        return Err(conflict());
    }
    let mut n = rows.len();
    let mut size = bytes;
    for (k, v) in dbs.iter() {
        if *k != name {
            n += v.rows.len();
            size += v.bytes
        }
    }
    if (revision == 0 && dbs.len() >= 8) || n > MAX_RECORDS || size > area.limit {
        return Err(quota());
    }
    let revision = area.next.get();
    area.next.set(revision.checked_add(1).ok_or_else(quota)?);
    dbs.insert(
        name,
        Database {
            revision,
            version,
            schema,
            rows,
            bytes,
        },
    );
    Ok((revision as f64).into())
}
/// Installed lazily (see `lazy.rs`): nothing else reads these names while it installs, and Rust
/// never calls into the binding (`op` answers synchronously).
pub(in crate::dom) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("indexed.js"),
    hooks: &[op, crate::dom::event_handlers::target_handler],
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
