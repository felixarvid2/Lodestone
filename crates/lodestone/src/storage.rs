//! Origin-keyed web storage. Local storage belongs to an engine, session
//! storage to a view. Only local storage can reach the embedder backend.
//! A script receives a handle for the page's actual origin before parsing.

use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    fmt,
    rc::Rc,
    sync::Arc,
};

use lode_js::dom::{
    storage::{Area, MAX_STORAGE_BYTES, StorageHost, StorageNews},
    windows::WindowId,
};
use lode_net::cookies::DocumentCookies;

use crate::{Engine, Origin, StorageChange, StorageError, Url, windows::Tree};

const MAX_ORIGINS: usize = 64;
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
    indexed: RefCell<HashMap<Origin, Arc<lode_js::dom::storage::DatabaseArea>>>,
    limit: usize,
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
            backend: if config.private { None } else { config.backend },
        }
    }

    pub(crate) fn session(&self) -> Rc<Self> {
        Rc::new(Self {
            origins: RefCell::default(),
            indexed: RefCell::default(),
            limit: self.limit,
            backend: None,
        })
    }

    fn with<T>(
        &self,
        origin: &Origin,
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
            if origins.len() >= MAX_ORIGINS {
                return Err(StorageError::QuotaExceeded);
            }
            let values = match &self.backend {
                Some(backend) => Values::load(backend.load(origin)?, self.limit)?,
                None => Values::default(),
            };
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
    /// The local and session storage of frames that do not share the page's, by their origin. It
    /// ends with the page.
    apart: (Rc<Partition>, Rc<Partition>),
    /// The window of the document, whose changes the other documents hear of.
    window: OnceCell<(Tree, WindowId)>,
}

impl PageStorage {
    pub(crate) fn new(view: &crate::View, origin: Origin) -> Self {
        let cookies = view.net.fetcher.as_ref().and_then(|f| f.document_cookies());
        Self {
            origin,
            cookies,
            local: view.local_storage.clone(),
            session: view.session_storage.clone(),
            apart: (view.local_storage.session(), view.local_storage.session()),
            window: OnceCell::new(),
        }
    }

    /// The storage of a frame document of `origin` whose ancestors, the page first, have the
    /// origins `above`. One that is same-origin with all of them has the page's own. Any other
    /// has storage that ends with this page, for what a site finds again in a frame of another
    /// page lets it follow a reader. Cookies need the same site all the way up. An opaque origin
    /// has nothing.
    pub(crate) fn frame<'a>(
        &self,
        origin: &Origin,
        above: impl Iterator<Item = &'a Origin>,
    ) -> Rc<Self> {
        let site = origin.site();
        let (mut shared, mut near) = (self.origin.same_origin(origin), self.origin.site() == site);
        for above in above {
            shared &= above.same_origin(origin);
            near &= above.site() == site;
        }
        let (local, session) = if shared {
            (&self.local, &self.session)
        } else {
            (&self.apart.0, &self.apart.1)
        };
        Rc::new(Self {
            origin: origin.clone(),
            local: local.clone(),
            session: session.clone(),
            cookies: (self.cookies.clone()).filter(|_| near && !origin.is_opaque()),
            apart: self.apart.clone(),
            window: OnceCell::new(),
        })
    }

    pub(crate) fn shown_in(&self, tree: &Tree, window: WindowId) {
        let _ = self.window.set((tree.clone(), window));
    }

    /// Whether `other` finds the same entries in `area`.
    pub(crate) fn shares(&self, other: &Self, area: Area) -> bool {
        std::ptr::eq(self.partition(area), other.partition(area))
            && self.origin.same_origin(&other.origin)
    }

    /// The change that the others are told of, if it is one, and who they are.
    fn news(&self, area: Area, change: StorageChange<'_>) -> Option<(Vec<WindowId>, StorageNews)> {
        let (tree, own) = self.window.get()?;
        let others = tree.try_borrow().ok()?.sharing(*own, self, area);
        if others.is_empty() {
            return None;
        }
        let (key, new) = match change {
            StorageChange::Set { key, value } => (Some(key), Some(value)),
            StorageChange::Remove { key } => (Some(key), None),
            StorageChange::Clear => (None, None),
        };
        let old = match key {
            Some(key) => self.get(area, key).ok()?,
            None if self.len(area).ok()? == 0 => return None,
            None => None,
        };
        let same = key.is_some() && old.as_deref() == new;
        (!same).then(|| {
            let news = StorageNews {
                area,
                key: key.map(<[u16]>::to_vec),
                old,
                new: new.map(<[u16]>::to_vec),
                url: String::new(),
            };
            (others, news)
        })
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
        let local = self.local.with(&self.origin, |v| Ok(v.units * 2))?;
        let session = self.session.with(&self.origin, |v| Ok(v.units * 2))?;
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
    fn databases(&self) -> Result<Arc<lode_js::dom::storage::DatabaseArea>, StorageError> {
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
        if areas.len() >= MAX_ORIGINS {
            return Err(StorageError::QuotaExceeded);
        }
        let area = Arc::new(lode_js::dom::storage::DatabaseArea::new(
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
            .with(&self.origin, |v| Ok(v.entries.len()))
    }

    fn key(&self, area: Area, index: usize) -> Result<Option<Vec<u16>>, StorageError> {
        self.partition(area).with(&self.origin, |v| {
            Ok(v.entries.get(index).map(|e| e.key.clone()))
        })
    }

    fn get(&self, area: Area, key: &[u16]) -> Result<Option<Vec<u16>>, StorageError> {
        self.partition(area).with(&self.origin, |v| {
            Ok(v.index(key).map(|i| v.entries[i].value.clone()))
        })
    }

    fn change(&self, area: Area, change: StorageChange<'_>) -> Result<(), StorageError> {
        let partition = self.partition(area);
        let news = self.news(area, change);
        partition.with(&self.origin, |values| {
            values.change(change, partition.limit, || {
                if let Some(backend) = &partition.backend {
                    backend.apply(&self.origin, change)?;
                }
                Ok(())
            })
        })?;
        if let (Some((others, news)), Some((tree, own))) = (news, self.window.get()) {
            tree.borrow_mut().storage_changed(*own, others, news);
        }
        Ok(())
    }

    fn cookies_enabled(&self) -> bool {
        self.allowed() && self.cookies.is_some()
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
