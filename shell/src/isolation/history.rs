//! Only the broker knows about previous processes. A live View handles its
//! own entries (including popstate and scroll restoration). Once it exits,
//! keep only validated top-level URLs that the broker actually observed.
use super::{Source, network};
use lode_net::AddressSpace;
use lodestone::Url;
use std::collections::{BTreeMap, VecDeque};

const LIMIT: usize = 128;

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Source>,
    forward: VecDeque<Source>,
    // Sparse: scripts can make several changes between two updates. Never
    // reserve space or run a loop proportional to a renderer-supplied count.
    live: BTreeMap<u32, Url>,
    /// Where the pages of `live` may be loaded from. They are of one origin and one renderer.
    within: Option<AddressSpace>,
    position: Option<(u32, u32)>,
}

fn push(stack: &mut VecDeque<Source>, source: Source) {
    if stack.len() == LIMIT {
        stack.pop_front();
    }
    stack.push_back(source);
}

impl History {
    pub(super) fn observe(&mut self, position: Option<(u32, u32)>, current: &Source) {
        let Some((index, count)) = position else {
            return;
        };
        if let Some((previous, length)) = self.position {
            if count != length
                || (index > previous
                    && self.live.get(&index).is_some_and(|url| url != &current.url))
            {
                self.forward.clear();
                self.live.retain(|&i, _| i < count);
            }
            if previous == index && self.live.get(&index) == Some(&current.url) {
                self.position = position;
                return;
            }
        }
        self.position = position;
        if current.local.is_none() {
            self.live.insert(index, current.url.clone());
            self.within = current.within;
            if self.live.len() > LIMIT {
                let first = *self.live.first_key_value().unwrap().0;
                let last = *self.live.last_key_value().unwrap().0;
                if index - first > last - index {
                    self.live.pop_first();
                } else {
                    self.live.pop_last();
                }
            }
        }
    }

    pub(super) fn in_view(&self, forward: bool) -> bool {
        self.position.is_some_and(
            |(index, len)| {
                if forward { index < len - 1 } else { index != 0 }
            },
        )
    }

    // Merge the observed part of the current segment into both stacks
    // before tearing down the process. Reload keeps both directions.
    pub(super) fn detach(&mut self) {
        if let Some((index, _)) = self.position.take() {
            let mut earlier = std::mem::take(&mut self.live);
            let mut later = earlier.split_off(&index);
            later.remove(&index);
            for url in earlier.into_values() {
                push(
                    &mut self.back,
                    Source {
                        url,
                        local: None,
                        foreign: false,
                        within: self.within,
                        referrer: None,
                        post: None,
                    },
                );
            }
            for url in later.into_values().rev() {
                push(
                    &mut self.forward,
                    Source {
                        url,
                        local: None,
                        foreign: false,
                        within: self.within,
                        referrer: None,
                        post: None,
                    },
                );
            }
        }
    }

    pub(super) fn visit(&mut self, current: &mut Source, next: Source) {
        self.detach();
        self.forward.clear();
        push(&mut self.back, std::mem::replace(current, next));
    }

    pub(super) fn traverse(&mut self, current: &mut Source, forward: bool, network: bool) -> bool {
        let stack = if forward { &self.forward } else { &self.back };
        let Some(target) = stack.back() else {
            return false;
        };
        // A local entry is the original caller's immutable buffer. No URL
        // offered by a renderer can reopen a path or supply local bytes.
        if target.local.is_none() && !(network && network::can_navigate(&current.url, &target.url))
        {
            return false;
        }
        self.detach();
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let next = from.pop_back().expect("checked non-empty history");
        push(to, std::mem::replace(current, next));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page(i: usize) -> Source {
        Source::remote(
            Url::parse(&format!("https://example.test/{i}")).unwrap(),
            true,
        )
        .unwrap()
    }

    #[test]
    fn bounded_sparse_segments_preserve_order_and_replace_in_place() {
        let mut h = History::default();
        for i in 0..LIMIT * 2 {
            h.observe(Some((i as u32, i as u32 + 1)), &page(i));
        }
        assert_eq!(h.live.len(), LIMIT);
        h.observe(Some((255, 256)), &page(1000));
        h.observe(Some((254, 256)), &page(254));
        h.detach();
        assert_eq!(h.back.len(), 126);
        assert_eq!(h.back.back().unwrap().url, page(253).url);
        assert_eq!(h.forward.back().unwrap().url, page(1000).url);
        h.observe(Some((u32::MAX - 1, u32::MAX)), &page(5));
        assert_eq!(h.live.len(), 1);
        assert!(!h.in_view(true));
    }

    #[test]
    fn fresh_navigation_drops_forward_and_offline_cannot_replay_network() {
        let mut h = History::default();
        let mut current = page(0);
        for n in 1..=200 {
            h.visit(&mut current, page(n))
        }
        assert_eq!(h.back.len(), LIMIT);
        assert!(!h.traverse(&mut current, false, false));
        assert_eq!(current.url, page(200).url);
        assert!(h.traverse(&mut current, false, true));
        assert_eq!(current.url, page(199).url);
        h.observe(Some((0, 1)), &current);
        h.observe(Some((1, 2)), &page(500));
        assert!(h.forward.is_empty());
    }
}
