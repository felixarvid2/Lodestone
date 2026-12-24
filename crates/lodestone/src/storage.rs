//! Origin-keyed web storage. Local storage belongs to an engine, session
//! storage to a view. Only local storage can reach the embedder backend.
//! A script receives a handle for the page's actual origin before parsing.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fmt,
    rc::Rc,
    sync::Arc,
};

use lode_js::dom::storage::{Area, MAX_STORAGE_BYTES, StorageHost};
use lode_net::cookies::DocumentCookies;

use crate::{Engine, Origin, StorageChange, StorageError, Url};

const MAX_ORIGINS: usize = 64;
/// The areas of the frames of other origins in one page, and the UTF-16 code units of each.
const MAX_FRAMED_ORIGINS: usize = 16;
const MAX_FRAMED_UNITS: usize = 1 << 20;
const MAX_ENTRIES: usize = 4096;

/// A key and value in UTF-16 code units. This representation preserves the
/// complete DOMString domain, including unpaired surrogates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageEntry {
    pub key: Vec<u16>,
    pub value: Vec<u16>,
}

/// Optional local storage persistence on the embedding thread. An engine
/// reads each non-empty origin once and applies changes synchronously.
/// Implementations must scope both operations to the entire supplied origin,
/// preserve key order and leave the previous data intact when an update fails.
/// Use one engine per live store. Callbacks must not re-enter the view.
pub trait StorageBackend: fmt::Debug {
    fn load(&self, origin: &Origin) -> Result<Vec<StorageEntry>, StorageError>;
    fn apply(&self, origin: &Origin, change: StorageChange<'_>) -> Result<(), StorageError>;
}

/// Web storage options for an engine. The default keeps everything in memory.
#[derive(Clone, Debug)]
pub struct StorageConfig {
    /// Maximum bytes of UTF-16 keys and values per origin and area. Capped at 10 MiB,
    /// the default: 5,242,880 code units, as in other browsers.
    pub quota_bytes: usize,
    /// When true the backend is never read, written or retained.
    pub private: bool,
    /// Optional persistence for local storage only.
    pub backend: Option<Rc<dyn StorageBackend>>,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            quota_bytes: MAX_STORAGE_BYTES,
            private: false,
            backend: None,
        }
    }
}

impl Engine {
    /// Configure web storage for subsequently created views. A fresh
    /// configuration starts a new set of in-memory partitions.
    pub fn with_web_storage(mut self, config: StorageConfig) -> Self {
        self.storage = Rc::new(Partition::new(config));
        self
    }
}

#[derive(Default)]
struct Values {
    entries: Vec<StorageEntry>,
    units: usize,
}

impl Values {
    fn load(entries: Vec<StorageEntry>, limit: usize) -> Result<Self, StorageError> {
        if entries.len() > MAX_ENTRIES {
            return Err(StorageError::QuotaExceeded);
        }
        let mut keys = HashSet::new();
        let mut units = 0usize;
        for entry in &entries {
            units = units
                .saturating_add(entry.key.len())
                .saturating_add(entry.value.len());
            if units > limit {
                return Err(StorageError::QuotaExceeded);
            }
            if !keys.insert(&entry.key) {
                return Err(StorageError::Unavailable);
            }
        }
        Ok(Self { entries, units })
    }

    fn index(&self, key: &[u16]) -> Option<usize> {
        self.entries.iter().position(|item| item.key == key)
    }

    fn change(
        &mut self,
        change: StorageChange<'_>,
        limit: usize,
        persist: impl FnOnce() -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        match change {
            StorageChange::Set { key, value } => {
                let index = self.index(key);
                let units = if let Some(i) = index {
                    if self.entries[i].value == value {
                        return Ok(());
                    }
                    self.units - self.entries[i].value.len() + value.len()
                } else {
                    if self.entries.len() >= MAX_ENTRIES {
                        return Err(StorageError::QuotaExceeded);
                    }
                    self.units + key.len() + value.len()
                };
                if units > limit {
                    return Err(StorageError::QuotaExceeded);
                }
                persist()?;
                if let Some(i) = index {
                    self.entries[i].value = value.to_vec();
                } else {
                    self.entries.push(StorageEntry {
                        key: key.to_vec(),
                        value: value.to_vec(),
                    });
                }
                self.units = units;
            }
            StorageChange::Remove { key } => {
                if let Some(i) = self.index(key) {
                    persist()?;
                    let old = self.entries.remove(i);
                    self.units -= old.key.len() + old.value.len();
                }
            }
            StorageChange::Clear => {
                if !self.entries.is_empty() {
                    persist()?;
                    *self = Self::default();
                }
            }
        }
        Ok(())
    }
}

pub(crate) struct Partition {
    origins: RefCell<HashMap<Origin, Values>>,
    indexed: RefCell<HashMap<Origin, Rc<lode_js::dom::storage::DatabaseArea>>>,
    limit: usize,
    /// The most origins with data at once.
    areas: usize,
    backend: Option<Rc<dyn StorageBackend>>,
}

impl fmt::Debug for Partition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Partition")
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

impl Partition {
    pub(crate) fn new(config: StorageConfig) -> Self {
        Self {
            origins: RefCell::default(),
            indexed: RefCell::default(),
            limit: config.quota_bytes.min(MAX_STORAGE_BYTES) / 2,
            areas: MAX_ORIGINS,
            backend: if config.private { None } else { config.backend },
        }
    }

    pub(crate) fn session(&self) -> Rc<Self> {
        Rc::new(Self {
            origins: RefCell::default(),
            indexed: RefCell::default(),
            limit: self.limit,
            areas: MAX_ORIGINS,
            backend: None,
        })
    }

    fn framed(&self) -> Rc<Self> {
        Rc::new(Self {
            origins: RefCell::default(),
            indexed: RefCell::default(),
            limit: self.limit.min(MAX_FRAMED_UNITS),
            areas: MAX_FRAMED_ORIGINS,
            backend: None,
        })
    }

    /// Runs `f` on the area of `origin`. When every area is in use, one that has none can still
    /// `read` what it has: nothing.
    fn with<T>(
        &self,
        origin: &Origin,
        read: bool,
        f: impl FnOnce(&mut Values) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        if origin.is_opaque() {
            return Err(StorageError::Unavailable);
        }
        let mut origins = self
            .origins
            .try_borrow_mut()
            .map_err(|_| StorageError::Unavailable)?;
        if !origins.contains_key(origin) {
            let full = origins.len() >= self.areas;
            if full && !read {
                return Err(StorageError::QuotaExceeded);
            }
            let mut values = match &self.backend {
                Some(backend) => Values::load(backend.load(origin)?, self.limit)?,
                None => Values::default(),
            };
            if full {
                return f(&mut values);
            }
            origins.insert(origin.clone(), values);
        }
        let values = origins.get_mut(origin).ok_or(StorageError::Unavailable)?;
        let result = f(values);
        if values.entries.is_empty() {
            origins.remove(origin);
        }
        result
    }
}

/// Only the host knows how to obtain the cookie jar. A page with a disabled
/// jar gets an empty cookie string and writes are ignored.
pub(crate) struct PageStorage {
    origin: Origin,
    local: Rc<Partition>,
    session: Rc<Partition>,
    cookies: Option<Arc<dyn DocumentCookies>>,
}

/// The storage of the frames of other origins in a view's page, for as long as pages of the same
/// origin are at the top. Nothing of it is written out, and the same origin at the top or under
/// another page sees none of it.
struct Framed {
    top: Origin,
    local: Rc<Partition>,
    session: Rc<Partition>,
}

/// What gives the frames of a view their storage.
#[derive(Clone)]
pub(crate) struct FrameStorage {
    local: Rc<Partition>,
    session: Rc<Partition>,
    cookies: Option<Arc<dyn DocumentCookies>>,
    framed: Rc<RefCell<Option<Framed>>>,
}

impl FrameStorage {
    pub(crate) fn new(engine: &Rc<Partition>, session: Rc<Partition>) -> Self {
        Self {
            local: engine.clone(),
            session,
            cookies: None,
            framed: Rc::default(),
        }
    }

    pub(crate) fn with_cookies(&self, cookies: Option<Arc<dyn DocumentCookies>>) -> Self {
        Self {
            cookies,
            ..self.clone()
        }
    }

    /// The storage of a frame document of `origin` under documents of the origins `ancestors`,
    /// the page's first. It is the page's, cookies included, when all are of one origin.
    /// Otherwise the frame gets its part of [`Framed`] and no cookies: those of a third party
    /// are blocked. An opaque origin's asks end in a `SecurityError`.
    pub(crate) fn of(&self, origin: &Origin, ancestors: &[Origin]) -> Option<Rc<PageStorage>> {
        let top = ancestors.first()?;
        if origin.is_opaque() || ancestors.iter().all(|a| a.same_origin(origin)) {
            return Some(Rc::new(PageStorage {
                origin: origin.clone(),
                local: self.local.clone(),
                session: self.session.clone(),
                cookies: self.cookies.clone(),
            }));
        }
        let mut framed = self.framed.borrow_mut();
        if framed.as_ref().is_none_or(|f| !f.top.same_origin(top)) {
            *framed = Some(Framed {
                top: top.clone(),
                local: self.local.framed(),
                session: self.session.framed(),
            });
        }
        framed.as_ref().map(|f| {
            Rc::new(PageStorage {
                origin: origin.clone(),
                local: f.local.clone(),
                session: f.session.clone(),
                cookies: None,
            })
        })
    }
}

impl PageStorage {
    pub(crate) fn new(view: &crate::View, origin: Origin) -> Self {
        let cookies = view.net.fetcher.as_ref().and_then(|f| f.document_cookies());
        Self {
            origin,
            cookies,
            local: view.storage.local.clone(),
            session: view.storage.session.clone(),
        }
    }

    fn partition(&self, area: Area) -> &Partition {
        match area {
            Area::Local => &self.local,
            Area::Session => &self.session,
        }
    }

    fn jar(&self, url: &Url) -> Option<&dyn DocumentCookies> {
        self.cookies
            .as_deref()
            .filter(|_| self.origin.same_origin(&Origin::of(url)))
    }
}

impl StorageHost for PageStorage {
    fn estimate(&self) -> Result<(usize, usize), StorageError> {
        let local = self.local.with(&self.origin, true, |v| Ok(v.units * 2))?;
        let session = self.session.with(&self.origin, true, |v| Ok(v.units * 2))?;
        let indexed = self
            .local
            .indexed
            .try_borrow()
            .map_err(|_| StorageError::Unavailable)?
            .get(&self.origin)
            .map_or(0, |db| db.usage());
        Ok((
            local + session + indexed,
            self.local.limit * 2
                + self.session.limit * 2
                + lode_js::dom::storage::DatabaseArea::new(self.local.limit * 2).limit(),
        ))
    }
    fn databases(&self) -> Result<Rc<lode_js::dom::storage::DatabaseArea>, StorageError> {
        if !self.allowed() {
            return Err(StorageError::Unavailable);
        }
        let mut areas = self
            .local
            .indexed
            .try_borrow_mut()
            .map_err(|_| StorageError::Unavailable)?;
        if let Some(area) = areas.get(&self.origin) {
            return Ok(area.clone());
        }
        if areas.len() >= self.local.areas {
            return Err(StorageError::QuotaExceeded);
        }
        let area = Rc::new(lode_js::dom::storage::DatabaseArea::new(
            self.local.limit * 2,
        ));
        areas.insert(self.origin.clone(), area.clone());
        Ok(area)
    }
    fn allowed(&self) -> bool {
        !self.origin.is_opaque()
    }

    fn len(&self, area: Area) -> Result<usize, StorageError> {
        self.partition(area)
            .with(&self.origin, true, |v| Ok(v.entries.len()))
    }

    fn key(&self, area: Area, index: usize) -> Result<Option<Vec<u16>>, StorageError> {
        self.partition(area).with(&self.origin, true, |v| {
            Ok(v.entries.get(index).map(|e| e.key.clone()))
        })
    }

    fn get(&self, area: Area, key: &[u16]) -> Result<Option<Vec<u16>>, StorageError> {
        self.partition(area).with(&self.origin, true, |v| {
            Ok(v.index(key).map(|i| v.entries[i].value.clone()))
        })
    }

    fn change(&self, area: Area, change: StorageChange<'_>) -> Result<(), StorageError> {
        let partition = self.partition(area);
        partition.with(&self.origin, false, |values| {
            values.change(change, partition.limit, || {
                if let Some(backend) = &partition.backend {
                    backend.apply(&self.origin, change)?;
                }
                Ok(())
            })
        })
    }

    fn cookie(&self, url: &Url) -> String {
        let cookies = self.jar(url).map_or_else(Vec::new, |jar| jar.list(url));
        let pairs: Vec<String> = cookies
            .iter()
            .map(|c| format!("{}={}", c.name, c.value))
            .collect();
        pairs.join("; ")
    }

    fn cookie_details(&self, url: &Url) -> Vec<lode_js::dom::storage::CookieInfo> {
        let Some(jar) = self.jar(url) else {
            return vec![];
        };
        jar.list(url)
            .into_iter()
            .map(|c| lode_js::dom::storage::CookieInfo {
                name: c.name,
                value: c.value,
                domain: (!c.host_only).then_some(c.domain),
                path: c.path,
                secure: c.secure,
                expires: c.expires,
                same_site: match c.same_site {
                    lode_net::SameSite::None => "none",
                    lode_net::SameSite::Lax => "lax",
                    lode_net::SameSite::Strict => "strict",
                },
            })
            .collect()
    }
    fn set_cookie(&self, url: &Url, value: &str) {
        if let Some(jar) = self.jar(url) {
            jar.set(url, value);
        }
    }
}
