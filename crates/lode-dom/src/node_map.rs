//! Tables keyed by a [`NodeId`].

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

use crate::NodeId;

/// A multiplicative hash of a [`NodeId`] (the SipHash of `HashMap` costs more than the lookups
/// it serves here). The keys are arena slots the engine hands out, not chosen by a page. The low
/// bits of a product depend only on the low bits of its input, so `finish` folds the high half
/// in: slots a power of two apart, or a slot reused with a new generation, still land in
/// different buckets of the table.
#[derive(Clone, Copy, Debug, Default)]
pub struct NodeHasher(u64);

impl Hasher for NodeHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_isize(&mut self, n: isize) {
        self.write_u64(n as u64);
    }
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

/// What makes a [`NodeHasher`] for a table.
pub type NodeHashing = BuildHasherDefault<NodeHasher>;
/// A map from nodes to `V`.
pub type NodeMap<V> = HashMap<NodeId, V, NodeHashing>;
/// A set of nodes.
pub type NodeSet = HashSet<NodeId, NodeHashing>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::Hash;

    fn bucket(index: u32, generation: u32) -> u64 {
        let mut h = NodeHasher::default();
        NodeId { index, generation }.hash(&mut h);
        // The low bits a table of 16384 buckets uses.
        h.finish() & 0x3fff
    }

    #[test]
    fn strided_slots_spread_over_the_buckets() {
        for stride in [1u32, 512, 4096, 1 << 14] {
            let buckets: HashSet<u64> = (0..8192u32)
                .map(|i| bucket(i.wrapping_mul(stride), 0))
                .collect();
            assert!(
                buckets.len() > 4000,
                "stride {stride}: {} buckets",
                buckets.len()
            );
        }
        let generations: HashSet<u64> = (0..8192u32).map(|g| bucket(7, g << 9)).collect();
        assert!(generations.len() > 4000, "{} buckets", generations.len());
    }
}
