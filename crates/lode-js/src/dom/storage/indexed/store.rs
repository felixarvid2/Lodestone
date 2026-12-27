//! Ordered rows of the databases of one origin, and the changes a transaction holds until it
//! commits. Nothing of a database is copied when a transaction begins: reads merge the changes
//! over the base in key order.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    ops::Bound,
    sync::Arc,
};

use super::keys::{Bytes, after};
use crate::dom::navigation::HistoryState;

/// A position among index entries: index key and primary key. In an object store both are the
/// primary key.
pub(super) type Pair = (Bytes, Bytes);
/// The pairs of one index.
type Entries = BTreeMap<Pair, ()>;

pub(super) fn pair(key: impl Into<Bytes>, primary: impl Into<Bytes>) -> Pair {
    (key.into(), primary.into())
}

#[derive(Debug, Clone)]
pub(super) struct Row {
    pub(super) key: HistoryState,
    pub(super) value: HistoryState,
    /// The index keys, by index id. An empty index key marks a row whose keys for that index
    /// are over a limit: the index then fails every read.
    pub(super) entries: Vec<(u64, Bytes)>,
}

impl Row {
    fn charge(&self, primary: &[u8]) -> usize {
        let entries = self.entries.iter();
        self.key.charge()
            + self.value.charge()
            + primary.len()
            + entries
                .map(|(_, k)| k.len() + primary.len() + 8)
                .sum::<usize>()
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Store {
    rows: BTreeMap<Bytes, Arc<Row>>,
    indexes: BTreeMap<u64, Entries>,
    bytes: usize,
}

#[derive(Debug, Clone)]
pub(super) struct Database {
    pub(super) revision: u64,
    pub(super) version: u64,
    pub(super) schema: HistoryState,
    pub(super) stores: BTreeMap<u64, Store>,
    pub(super) bytes: usize,
}

impl Database {
    pub(super) fn records(&self) -> usize {
        self.stores.values().map(|s| s.rows.len()).sum()
    }
}

/// What a transaction changed in one object store.
#[derive(Debug, Default)]
struct Changes {
    rows: BTreeMap<Bytes, Option<Arc<Row>>>,
    indexes: BTreeMap<u64, BTreeMap<Pair, Option<()>>>,
    cleared: bool,
    /// Records and bytes of the store as the transaction sees it.
    count: usize,
    bytes: usize,
}

/// The entries from `from` on and before `to`, in key order or reversed.
fn merge<'a, K: Ord + 'a, V: 'a>(
    base: Option<&'a BTreeMap<K, V>>,
    over: Option<&'a BTreeMap<K, Option<V>>>,
    from: &K,
    to: Option<&K>,
    rev: bool,
) -> impl Iterator<Item = (&'a K, &'a V)> + use<'a, K, V> {
    fn pull<T>(it: &mut impl DoubleEndedIterator<Item = T>, rev: bool) -> Option<T> {
        if rev { it.next_back() } else { it.next() }
    }
    // `range` rejects bounds in the wrong order.
    let some = to.is_none_or(|to| from < to);
    let bounds = (
        Bound::Included(from),
        to.map_or(Bound::Unbounded, Bound::Excluded),
    );
    let mut base = base
        .filter(|_| some)
        .map(|m| m.range(bounds))
        .into_iter()
        .flatten();
    let mut over = over
        .filter(|_| some)
        .map(|m| m.range(bounds))
        .into_iter()
        .flatten();
    let mut b = pull(&mut base, rev);
    let mut o = pull(&mut over, rev);
    std::iter::from_fn(move || {
        loop {
            let first = match (b, o) {
                (None, None) => return None,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some((x, _)), Some((y, _))) if rev => y.cmp(x),
                (Some((x, _)), Some((y, _))) => x.cmp(y),
            };
            match first {
                Ordering::Less => return std::mem::replace(&mut b, pull(&mut base, rev)),
                // The change replaces the base entry.
                Ordering::Equal => b = pull(&mut base, rev),
                Ordering::Greater => {
                    let (key, value) = std::mem::replace(&mut o, pull(&mut over, rev))?;
                    if let Some(value) = value {
                        return Some((key, value));
                    }
                }
            }
        }
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Direction {
    pub(super) reverse: bool,
    pub(super) unique: bool,
}

/// Pairs from `from` on and before `to`.
#[derive(Debug, Clone)]
pub(super) struct Range {
    pub(super) from: Pair,
    pub(super) to: Option<Pair>,
}

impl Range {
    pub(super) fn all() -> Self {
        Self {
            // Every key is greater; the marker of an unreadable row is not.
            from: pair([1], []),
            to: None,
        }
    }

    pub(super) fn narrow_from(&mut self, from: Pair) {
        if from > self.from {
            self.from = from;
        }
    }

    pub(super) fn narrow_to(&mut self, to: Pair) {
        if self.to.as_ref().is_none_or(|old| to < *old) {
            self.to = Some(to);
        }
    }

    /// Keys between `lower` and `upper`, each with whether it is left out.
    pub(super) fn between(lower: Option<(Bytes, bool)>, upper: Option<(Bytes, bool)>) -> Self {
        let mut range = Self::all();
        if let Some((key, open)) = lower {
            range.narrow_from(pair(if open { after(&key) } else { key }, []));
        }
        if let Some((key, open)) = upper {
            range.narrow_to(pair(if open { key } else { after(&key) }, []));
        }
        range
    }
}

/// The primary key that bounds an object store where `p` bounds pairs.
fn primary(p: &Pair) -> Bytes {
    if p.1 > p.0 { after(&p.0) } else { p.0.clone() }
}

/// One result of a scan.
#[derive(Debug, Clone, Copy)]
pub(super) struct Hit<'a> {
    pub(super) key: &'a Bytes,
    pub(super) primary: &'a Bytes,
    pub(super) row: &'a Arc<Row>,
}

/// One object store as a transaction sees it.
#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    base: Option<&'a Store>,
    changes: Option<&'a Changes>,
}

impl<'a> View<'a> {
    pub(super) fn get(self, primary: &[u8]) -> Option<&'a Arc<Row>> {
        match self.changes.and_then(|c| c.rows.get(primary)) {
            Some(changed) => changed.as_ref(),
            None => self.base?.rows.get(primary),
        }
    }

    fn rows(
        self,
        from: &Bytes,
        to: Option<&Bytes>,
        rev: bool,
    ) -> impl Iterator<Item = (&'a Bytes, &'a Arc<Row>)> + use<'a> {
        let base = self.base.map(|s| &s.rows);
        merge(base, self.changes.map(|c| &c.rows), from, to, rev)
    }

    /// The first row whose primary key is `from` or greater.
    pub(super) fn first(self, from: &Bytes) -> Option<(&'a Bytes, &'a Arc<Row>)> {
        self.rows(from, None, false).next()
    }

    fn entries(
        self,
        index: u64,
        from: &Pair,
        to: Option<&Pair>,
        rev: bool,
    ) -> impl Iterator<Item = &'a Pair> + use<'a> {
        let base = self.base.and_then(|s| s.indexes.get(&index));
        let changes = self.changes.and_then(|c| c.indexes.get(&index));
        merge(base, changes, from, to, rev).map(|(pair, ())| pair)
    }

    /// Whether some row has keys over a limit for `index`.
    pub(super) fn unreadable(self, index: u64) -> bool {
        let (from, to) = (pair([], []), pair([1], []));
        self.entries(index, &from, Some(&to), false)
            .next()
            .is_some()
    }

    /// Whether a record other than `own` has `key` in `index`.
    pub(super) fn taken(self, index: u64, key: &[u8], own: &[u8]) -> bool {
        let (from, to) = (pair(key, []), pair(after(key), []));
        self.entries(index, &from, Some(&to), false)
            .any(|p| *p.1 != *own)
    }

    /// The records of `range` through `index`, or of the object store itself.
    pub(super) fn scan(
        self,
        index: Option<u64>,
        range: &Range,
        dir: Direction,
    ) -> Box<dyn Iterator<Item = Hit<'a>> + 'a> {
        let Some(index) = index else {
            let to = range.to.as_ref().map(primary);
            let rows = self.rows(&primary(&range.from), to.as_ref(), dir.reverse);
            return Box::new(rows.map(|(key, row)| Hit {
                key,
                primary: key,
                row,
            }));
        };
        let mut last: Option<&Bytes> = None;
        let entries = self
            .entries(index, &range.from, range.to.as_ref(), dir.reverse)
            .filter(move |p| !dir.unique || last.replace(&p.0) != Some(&p.0));
        Box::new(entries.filter_map(move |p| {
            let mut p = p;
            // Both unique directions take the lowest primary key of each index key.
            if dir.unique && dir.reverse {
                let (from, to) = (pair(p.0.clone(), []), pair(after(&p.0), []));
                p = self.entries(index, &from, Some(&to), false).next()?;
            }
            Some(Hit {
                key: &p.0,
                primary: &p.1,
                row: self.get(&p.1)?,
            })
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    Quota,
    Conflict,
}

/// A transaction: the revision it started from and what it changed since.
#[derive(Debug)]
pub(super) struct Transaction {
    pub(super) name: Vec<u16>,
    pub(super) revision: u64,
    /// An upgrade works on its own clone of the database (rows are shared), so that stores and
    /// indexes can be dropped before the commit swaps it in.
    pub(super) private: Option<Database>,
    changes: BTreeMap<u64, Changes>,
}

impl Transaction {
    pub(super) fn new(name: Vec<u16>, revision: u64, private: Option<Database>) -> Self {
        Self {
            name,
            revision,
            private,
            changes: BTreeMap::new(),
        }
    }

    /// The store `id`. `shared` is the database of the origin.
    pub(super) fn view<'a>(&'a self, shared: Option<&'a Database>, id: u64) -> View<'a> {
        let changes = self.changes.get(&id);
        let base = self.private.as_ref().or(shared);
        View {
            base: base
                .and_then(|db| db.stores.get(&id))
                .filter(|_| !changes.is_some_and(|c| c.cleared)),
            changes,
        }
    }

    fn changed(&mut self, shared: Option<&Database>, id: u64) -> &mut Changes {
        let base = self.private.as_ref().or(shared);
        self.changes.entry(id).or_insert_with(|| {
            let store = base.and_then(|db| db.stores.get(&id));
            Changes {
                count: store.map_or(0, |s| s.rows.len()),
                bytes: store.map_or(0, |s| s.bytes),
                ..Changes::default()
            }
        })
    }

    /// The bytes of the database, its schema aside, with the changes applied.
    fn bytes(&self, shared: Option<&Database>) -> usize {
        let base = self.private.as_ref().or(shared);
        let stores = base.map(|db| &db.stores);
        let kept: usize = stores
            .into_iter()
            .flatten()
            .filter(|(id, _)| !self.changes.contains_key(id))
            .map(|(_, s)| s.bytes)
            .sum();
        kept + self.changes.values().map(|c| c.bytes).sum::<usize>()
    }

    /// Set or delete the row at `primary`, with its index entries.
    fn set(&mut self, shared: Option<&Database>, id: u64, primary: &Bytes, row: Option<Arc<Row>>) {
        let old = self.view(shared, id).get(primary).cloned();
        let changes = self.changed(shared, id);
        if let Some(old) = old {
            changes.count -= 1;
            changes.bytes = changes.bytes.saturating_sub(old.charge(primary));
            for (index, key) in &old.entries {
                let entries = changes.indexes.entry(*index).or_default();
                entries.insert((key.clone(), primary.clone()), None);
            }
        }
        if let Some(row) = &row {
            changes.count += 1;
            changes.bytes += row.charge(primary);
            for (index, key) in &row.entries {
                let entries = changes.indexes.entry(*index).or_default();
                entries.insert((key.clone(), primary.clone()), Some(()));
            }
        }
        changes.rows.insert(primary.clone(), row);
    }

    /// Store `row`. More than `records` rows in a store, or a database over `bytes`, fails.
    pub(super) fn put(
        &mut self,
        shared: Option<&Database>,
        id: u64,
        primary: &Bytes,
        row: Row,
        records: usize,
        bytes: usize,
    ) -> Result<(), Failure> {
        let old = self
            .view(shared, id)
            .get(primary)
            .map(|r| r.charge(primary));
        let count = self.changed(shared, id).count;
        let size = (self.bytes(shared) + row.charge(primary)).saturating_sub(old.unwrap_or(0));
        if old.is_none() && count >= records || size > bytes {
            return Err(Failure::Quota);
        }
        self.set(shared, id, primary, Some(Arc::new(row)));
        Ok(())
    }

    /// Delete the rows of `range`, or all of them.
    pub(super) fn erase(&mut self, shared: Option<&Database>, id: u64, range: Option<&Range>) {
        let Some(range) = range else {
            let changes = self.changed(shared, id);
            *changes = Changes {
                cleared: true,
                ..Changes::default()
            };
            return;
        };
        let dir = Direction {
            reverse: false,
            unique: false,
        };
        let found: Vec<Bytes> = self
            .view(shared, id)
            .scan(None, range, dir)
            .map(|hit| hit.primary.clone())
            .collect();
        for primary in found {
            self.set(shared, id, &primary, None);
        }
    }

    /// Give the row at `primary` its keys in one more index.
    pub(super) fn index(
        &mut self,
        shared: Option<&Database>,
        id: u64,
        primary: &Bytes,
        entries: impl IntoIterator<Item = (u64, Bytes)>,
        bytes: usize,
    ) -> Result<(), Failure> {
        let Some(row) = self.view(shared, id).get(primary) else {
            return Ok(());
        };
        let mut row = Row::clone(row);
        row.entries.extend(entries);
        self.put(shared, id, primary, row, usize::MAX, bytes)
    }

    /// Remove an index and what its rows hold for it.
    pub(super) fn unindex(&mut self, shared: Option<&Database>, id: u64, index: u64) {
        let view = self.view(shared, id);
        let found: BTreeSet<Bytes> = view
            .entries(index, &pair([], []), None, false)
            .map(|p| p.1.clone())
            .collect();
        for primary in found {
            let Some(row) = self.view(shared, id).get(&primary) else {
                continue;
            };
            let mut row = Row::clone(row);
            row.entries.retain(|(i, _)| *i != index);
            self.set(shared, id, &primary, Some(Arc::new(row)));
        }
    }

    fn apply(changes: BTreeMap<u64, Changes>, db: &mut Database) {
        for (id, changes) in changes {
            let store = db.stores.entry(id).or_default();
            if changes.cleared {
                *store = Store::default();
            }
            for (key, row) in changes.rows {
                match row {
                    Some(row) => store.rows.insert(key, row),
                    None => store.rows.remove(&key),
                };
            }
            for (index, entries) in changes.indexes {
                let target = store.indexes.entry(index).or_default();
                for (pair, present) in entries {
                    match present {
                        Some(()) => target.insert(pair, ()),
                        None => target.remove(&pair),
                    };
                }
            }
            store.bytes = changes.bytes;
        }
    }

    /// Make the changes the database of the origin. `overhead` is what the database charges
    /// besides its rows, `live` the object stores of the new schema with their indexes, and
    /// `allow` says whether a database of so many bytes and records fits.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit(
        mut self,
        databases: &mut BTreeMap<Vec<u16>, Database>,
        revision: u64,
        version: u64,
        schema: HistoryState,
        overhead: usize,
        live: &BTreeMap<u64, BTreeSet<u64>>,
        allow: impl FnOnce(usize, usize) -> bool,
    ) -> Result<(), Failure> {
        let shared = databases.get(&self.name);
        if shared.map_or(0, |d| d.revision) != self.revision {
            return Err(Failure::Conflict);
        }
        if self.private.is_none() {
            let bytes = overhead + self.bytes(shared);
            let records = shared.map_or(0, Database::records);
            let records = self.changes.iter().fold(records, |n, (id, c)| {
                let old = shared.and_then(|db| db.stores.get(id));
                n + c.count - old.map_or(0, |s| s.rows.len())
            });
            if !allow(bytes, records) {
                return Err(Failure::Quota);
            }
            let db = databases.get_mut(&self.name).ok_or(Failure::Conflict)?;
            Self::apply(self.changes, db);
            (db.revision, db.version, db.schema, db.bytes) = (revision, version, schema, bytes);
            return Ok(());
        }
        // Drop what deleted indexes left in the rows, then the deleted stores.
        for (&id, indexes) in live {
            let store = self.private.as_ref().and_then(|db| db.stores.get(&id));
            let mut dead: BTreeSet<u64> = store
                .into_iter()
                .flat_map(|s| s.indexes.keys().copied())
                .collect();
            if let Some(changes) = self.changes.get(&id) {
                dead.extend(changes.indexes.keys().copied());
            }
            for &index in dead.difference(indexes) {
                self.unindex(None, id, index);
            }
        }
        let Some(mut db) = self.private.take() else {
            return Err(Failure::Conflict);
        };
        Self::apply(self.changes, &mut db);
        db.stores.retain(|id, _| live.contains_key(id));
        for (id, store) in &mut db.stores {
            store.indexes.retain(|index, _| live[id].contains(index));
        }
        db.bytes = overhead + db.stores.values().map(|s| s.bytes).sum::<usize>();
        if !allow(db.bytes, db.records()) {
            return Err(Failure::Quota);
        }
        (db.revision, db.version, db.schema) = (revision, version, schema);
        databases.insert(self.name, db);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Row {
        let one = HistoryState::from_remote(r#"{"root":1}"#, 0).unwrap();
        Row {
            key: one.clone(),
            value: one,
            entries: vec![],
        }
    }

    fn key(n: u32) -> Bytes {
        super::super::keys::Key::Number(n.into()).encode()
    }

    #[test]
    fn a_store_stops_at_its_record_and_byte_bounds() {
        let mut t = Transaction::new(vec![], 0, None);
        for n in 0..65536 {
            t.put(None, 1, &key(n), row(), 65536, usize::MAX).unwrap();
        }
        let full = t.put(None, 1, &key(65536), row(), 65536, usize::MAX);
        assert_eq!(full, Err(Failure::Quota));
        // Replacing a record does not add one.
        t.put(None, 1, &key(7), row(), 65536, usize::MAX).unwrap();
        let bytes = t.bytes(None);
        let over = t.put(None, 2, &key(0), row(), 65536, bytes);
        assert_eq!(over, Err(Failure::Quota));
        t.erase(None, 1, Some(&Range::all()));
        assert_eq!(t.bytes(None), 0);
    }

    #[test]
    fn a_commit_after_another_one_conflicts() {
        let mut databases = BTreeMap::new();
        let schema =
            HistoryState::from_remote(r#"{"root":["ref",0],"nodes":[{"length":0}]}"#, 0).unwrap();
        let live = [(1, BTreeSet::new())].into();
        let mut commit = |t: Transaction, revision| {
            let schema = schema.clone();
            t.commit(&mut databases, revision, 1, schema, 0, &live, |_, _| true)
        };
        let upgrade = |revision| {
            let db = Database {
                revision: 0,
                version: 0,
                schema: schema.clone(),
                stores: BTreeMap::new(),
                bytes: 0,
            };
            Transaction::new(vec![], revision, Some(db))
        };
        commit(upgrade(0), 1).unwrap();
        commit(Transaction::new(vec![], 1, None), 2).unwrap();
        let stale = commit(Transaction::new(vec![], 1, None), 3);
        assert_eq!(stale, Err(Failure::Conflict));
        assert_eq!(commit(upgrade(0), 4), Err(Failure::Conflict));
    }

    #[test]
    fn changes_merge_over_the_base_in_both_directions() {
        let base: BTreeMap<u32, u32> = [(1, 1), (3, 3), (5, 5), (7, 7)].into();
        let over: BTreeMap<u32, Option<u32>> =
            [(0, Some(0)), (3, None), (5, Some(50)), (9, Some(9))].into();
        let read = |from, to: Option<u32>, rev| {
            merge(Some(&base), Some(&over), &from, to.as_ref(), rev)
                .map(|(_, v)| *v)
                .collect::<Vec<_>>()
        };
        assert_eq!(read(0, None, false), [0, 1, 50, 7, 9]);
        assert_eq!(read(0, None, true), [9, 7, 50, 1, 0]);
        assert_eq!(read(1, Some(7), false), [1, 50]);
        assert_eq!(read(1, Some(7), true), [50, 1]);
        assert!(read(5, Some(5), false).is_empty());
        assert!(read(7, Some(1), true).is_empty());
    }
}
