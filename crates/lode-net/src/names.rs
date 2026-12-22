//! Host names and the addresses they were found at, kept for a short while.
//!
//! ureq looks up the host of every request, also when a connection to it is open. A page of
//! hundreds of small files then makes hundreds of equal DNS queries, and each one that gets no
//! answer holds its fetch up for the seconds the system waits before it asks again. Browsers
//! keep an answer of the system's resolver, which does not say how long it is good for, for a
//! minute. So does this.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ureq::Error;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

use crate::AddressSpace;

/// How long an answer is used.
const KEPT: Duration = Duration::from_secs(60);
/// Names that are kept at a time.
const MAX_NAMES: usize = 256;

/// When a name was looked up, and its addresses.
type Answer = (Instant, Vec<SocketAddr>);

/// The addresses found so far, shared by a fetcher and its resolver.
#[derive(Clone, Debug, Default)]
pub(crate) struct Names(Arc<Mutex<HashMap<String, Answer>>>);

impl Names {
    fn get(&self, key: &str, now: Instant) -> Option<Vec<SocketAddr>> {
        let names = self.0.lock().ok()?;
        let (found, addrs) = names.get(key)?;
        (now.saturating_duration_since(*found) < KEPT).then(|| addrs.clone())
    }

    fn put(&self, key: String, now: Instant, addrs: Vec<SocketAddr>) {
        let Ok(mut names) = self.0.lock() else { return };
        if names.len() >= MAX_NAMES {
            names.retain(|_, (found, _)| now.saturating_duration_since(*found) < KEPT);
        }
        if names.len() >= MAX_NAMES {
            names.clear();
        }
        names.insert(key, (now, addrs));
    }

    /// Looks `url`'s host up again next time: a request to it failed, and the reason can be
    /// that it has moved or that this machine is on another network now.
    pub(crate) fn forget(&self, url: &crate::Url) {
        if let (Some(host), Ok(mut names)) = (url.host_str(), self.0.lock()) {
            names.remove(&key(host, url.port_or_known_default()));
        }
    }
}

fn key(host: &str, port: Option<u16>) -> String {
    format!("{}:{}", host.to_ascii_lowercase(), port.unwrap_or(0))
}

/// A resolver that remembers, and that leaves out the addresses a page may not reach. The
/// connection uses the addresses that passed, so a name that changes in between gains nothing.
/// What is kept is the whole answer: the check is made every time.
#[derive(Debug)]
pub(crate) struct Lookup<R = DefaultResolver> {
    pub(crate) names: Names,
    /// The addresses it answers with, all when `None`.
    pub(crate) space: Option<AddressSpace>,
    pub(crate) inner: R,
}

impl<R: Resolver> Lookup<R> {
    fn addresses(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<Vec<SocketAddr>, Error> {
        let port = uri.port_u16().or(match uri.scheme_str() {
            Some("http") => Some(80),
            Some("https") => Some(443),
            _ => None,
        });
        let key = uri.host().map(|host| key(host, port));
        let now = Instant::now();
        if let Some(known) = key.as_ref().and_then(|key| self.names.get(key, now)) {
            return Ok(known);
        }
        let found = self.inner.resolve(uri, config, timeout)?.to_vec();
        if let Some(key) = key {
            self.names.put(key, now, found.clone());
        }
        Ok(found)
    }
}

impl<R: Resolver> Resolver for Lookup<R> {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let mut kept = self.empty();
        for addr in self.addresses(uri, config, timeout)? {
            if self.space.is_none_or(|space| space.reaches(addr.ip())) {
                kept.push(addr);
            }
        }
        if kept.is_empty() {
            return Err(Error::HostNotFound);
        }
        Ok(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Answers every name with a public and a loopback address, and counts the questions.
    #[derive(Debug, Default)]
    struct Fake(Arc<AtomicUsize>);

    impl Resolver for Fake {
        fn resolve(
            &self,
            uri: &Uri,
            _: &Config,
            _: NextTimeout,
        ) -> Result<ResolvedSocketAddrs, Error> {
            self.0.fetch_add(1, Ordering::Relaxed);
            if uri.host() == Some("gone.test") {
                return Err(Error::HostNotFound);
            }
            let mut found = self.empty();
            found.push("192.0.66.1:443".parse().unwrap());
            found.push("127.0.0.1:443".parse().unwrap());
            Ok(found)
        }
    }

    fn ask<R: Resolver>(lookup: &Lookup<R>, url: &str) -> Option<usize> {
        let timeout = NextTimeout {
            after: ureq::unversioned::transport::time::Duration::NotHappening,
            reason: ureq::Timeout::Global,
            per_read: None,
            per_write: None,
        };
        let config = ureq::Agent::config_builder().build();
        let found = lookup.resolve(&url.parse().unwrap(), &config, timeout);
        found.ok().map(|a| a.len())
    }

    fn lookup(space: Option<AddressSpace>, names: &Names) -> (Lookup<Fake>, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let lookup = Lookup {
            names: names.clone(),
            space,
            inner: Fake(asked.clone()),
        };
        (lookup, asked)
    }

    #[test]
    fn a_name_is_looked_up_once_until_a_request_fails() {
        let names = Names::default();
        let (all, asked) = lookup(None, &names);
        let count = || asked.load(Ordering::Relaxed);
        for path in ["a", "b", "c"] {
            assert_eq!(ask(&all, &format!("https://A.test/{path}")), Some(2));
        }
        assert_eq!(count(), 1);
        // Another port is another entry, the default port is not.
        assert_eq!(ask(&all, "https://a.test:8443/"), Some(2));
        assert_eq!(ask(&all, "https://a.test:443/"), Some(2));
        assert_eq!(count(), 2);
        names.forget(&crate::Url::parse("https://a.test/x").unwrap());
        assert_eq!(ask(&all, "https://a.test/"), Some(2));
        assert_eq!(count(), 3);
        // A name that is not found is asked for every time.
        assert_eq!(ask(&all, "https://gone.test/"), None);
        assert_eq!(ask(&all, "https://gone.test/"), None);
        assert_eq!(count(), 5);
    }

    #[test]
    fn a_kept_answer_is_checked_for_every_request() {
        let names = Names::default();
        let (all, _) = lookup(None, &names);
        assert_eq!(ask(&all, "https://a.test/"), Some(2));
        let (public, asked) = lookup(Some(AddressSpace::Public), &names);
        assert_eq!(ask(&public, "https://a.test/"), Some(1));
        assert_eq!(asked.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn answers_go_stale_and_are_bounded() {
        let names = Names::default();
        let start = Instant::now();
        let addr = || vec!["192.0.66.1:443".parse().unwrap()];
        names.put("old".into(), start, addr());
        assert!(names.get("old", start + KEPT / 2).is_some());
        assert!(names.get("old", start + KEPT).is_none());
        for i in 0..MAX_NAMES * 3 {
            names.put(format!("n{i}"), start + KEPT, addr());
            assert!(names.0.lock().unwrap().len() <= MAX_NAMES);
        }
        assert!(names.get("old", start).is_none());
    }
}
