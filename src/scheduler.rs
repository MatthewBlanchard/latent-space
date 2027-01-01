//! Benchmark-only alternatives. Production builds use BTreeSet directly.
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap, HashSet},
};

pub type Key = Reverse<(u64, u64, usize)>;
const WIDTH: u64 = 250;
const SLOTS: usize = 256;
#[derive(Clone)]
struct Buckets {
    slots: Vec<BinaryHeap<Key>>,
    head: usize,
    occupied: BTreeSet<(u64, usize)>,
    count: usize,
    cancelled: HashSet<u64>,
}
impl Buckets {
    fn new(n: usize) -> Self {
        Self {
            slots: vec![BinaryHeap::new(); n],
            head: 0,
            occupied: BTreeSet::new(),
            count: 0,
            cancelled: HashSet::new(),
        }
    }
    fn peek(&self) -> Option<&Key> {
        self.slots[self.head].peek()
    }
    fn epoch(&self, slot: usize) -> Option<u64> {
        self.slots[slot]
            .peek()
            .map(|Reverse((at, _, _))| at / WIDTH)
    }
    // Index the earliest revolution in each occupied slot. Work is needed
    // only when a slot becomes active, empties or crosses a revolution.
    fn update(&mut self, slot: usize, old: Option<u64>) {
        let next = self.epoch(slot);
        if old == next {
            return;
        }
        if let Some(epoch) = old {
            self.occupied.remove(&(epoch, slot));
        }
        if let Some(epoch) = next {
            self.occupied.insert((epoch, slot));
        }
        self.head = self.occupied.first().map_or(0, |x| x.1);
    }
    fn insert(&mut self, key: Key) {
        if self.slots.len() == 1 {
            self.slots[0].push(key);
        } else {
            let slot = ((key.0.0 / WIDTH) % SLOTS as u64) as usize;
            let old = self.epoch(slot);
            self.slots[slot].push(key);
            self.update(slot, old);
        }
        self.count += 1;
    }
    fn pop_raw(&mut self) -> Option<Key> {
        let key = self.slots[self.head].pop()?;
        self.count -= 1;
        if self.slots.len() > 1 {
            self.update(self.head, Some(key.0.0 / WIDTH));
        }
        Some(key)
    }
    fn prune(&mut self) {
        while !self.cancelled.is_empty() {
            let seq = self.peek().unwrap().0.1;
            if !self.cancelled.remove(&seq) {
                break;
            }
            self.pop_raw();
        }
    }
    fn cancel(&mut self, key: &Key) {
        // The World passes the unique live key stored on the pilot.
        self.cancelled.insert(key.0.1);
        self.prune();
        if self.cancelled.len() > self.count / 2 {
            for slot in 0..self.slots.len() {
                let old = self.epoch(slot);
                self.slots[slot].retain(|k| !self.cancelled.contains(&k.0.1));
                if self.slots.len() > 1 {
                    self.update(slot, old);
                }
            }
            self.count -= self.cancelled.len();
            self.cancelled.clear();
        }
    }
}
#[derive(Clone)]
enum Backend {
    Worker(usize, WorkerTree),
    Tree(BTreeSet<Key>),
    Buckets(Buckets),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "BTreeSet<Key>", into = "BTreeSet<Key>")]
pub struct Deadlines(Backend);
impl Default for Deadlines {
    fn default() -> Self {
        Self::new(&std::env::var("AGENTIC_SCHEDULER").unwrap_or_else(|_| "tree".into()))
    }
}
// A worker lends its tree to one store at a time. Only the globally
// earliest system can pop, with the system ID breaking cross-system ties.
#[derive(Default, Clone)]
pub struct WorkerTree(BTreeSet<Reverse<(u64, usize, u64, usize)>>);
impl WorkerTree {
    pub fn head(&self) -> Option<(u64, usize)> {
        self.0
            .last()
            .map(|Reverse((at, system, ..))| (*at, *system))
    }
    pub fn with_store<T>(
        &mut self,
        system: usize,
        store: &mut crate::store::Store,
        f: impl FnOnce(&mut crate::store::Store) -> T,
    ) -> T {
        let mut loan = Deadlines(Backend::Worker(system, std::mem::take(self)));
        store.swap_index(&mut loan);
        assert!(loan.last().is_none(), "store must start idle");
        let result = f(store);
        store.swap_index(&mut loan);
        if let Backend::Worker(_, tree) = loan.0 {
            *self = tree;
        } else {
            panic!("benchmark aborted after store rollback")
        }
        result
    }
}
impl Deadlines {
    pub fn new(name: &str) -> Self {
        Self(match name {
            "tree" => Backend::Tree(BTreeSet::new()),
            "heap" => Backend::Buckets(Buckets::new(1)),
            "wheel" => Backend::Buckets(Buckets::new(SLOTS)),
            _ => panic!("expected tree, heap or wheel"),
        })
    }
    pub fn insert(&mut self, key: Key) {
        match &mut self.0 {
            Backend::Worker(i, t) => {
                let Reverse((at, seq, id)) = key;
                t.0.insert(Reverse((at, *i, seq, id)));
            }
            Backend::Tree(t) => {
                t.insert(key);
            }
            Backend::Buckets(b) => b.insert(key),
        }
    }
    pub fn remove(&mut self, key: &Key) {
        match &mut self.0 {
            Backend::Worker(i, t) => {
                let Reverse((at, seq, id)) = *key;
                assert!(t.0.remove(&Reverse((at, *i, seq, id))));
            }
            Backend::Tree(t) => {
                assert!(t.remove(key));
            }
            Backend::Buckets(b) => b.cancel(key),
        }
    }
    pub fn last(&self) -> Option<Key> {
        match &self.0 {
            Backend::Worker(i, t) => t
                .0
                .last()
                .and_then(|&Reverse((at, s, seq, id))| (s == *i).then_some(Reverse((at, seq, id)))),
            Backend::Tree(t) => t.last().copied(),
            Backend::Buckets(b) => b.peek().copied(),
        }
    }
    pub(crate) fn short_tail(&self, now: u64, limit: usize) -> bool {
        // Only the ordinary tree offers ordered lookahead without popping.
        matches!(&self.0, Backend::Tree(t) if t.iter().rev().nth(limit).is_none_or(|Reverse((at, ..))| *at != now))
    }
    pub fn pop_last(&mut self) -> Option<Key> {
        match &mut self.0 {
            Backend::Worker(i, t) => {
                if t.head()?.1 != *i {
                    return None;
                }
                let Reverse((at, _, seq, id)) = t.0.pop_last()?;
                Some(Reverse((at, seq, id)))
            }
            Backend::Tree(t) => t.pop_last(),
            Backend::Buckets(b) => {
                let k = b.pop_raw();
                b.prune();
                k
            }
        }
    }
    pub(crate) fn iter(&self) -> Box<dyn Iterator<Item = &Key> + '_> {
        match &self.0 {
            Backend::Worker(..) => unreachable!("only detached stores support snapshots"),
            Backend::Tree(t) => Box::new(t.iter()),
            Backend::Buckets(b) => Box::new(
                b.slots
                    .iter()
                    .flatten()
                    .filter(|k| !b.cancelled.contains(&k.0.1)),
            ),
        }
    }
}
impl From<BTreeSet<Key>> for Deadlines {
    fn from(set: BTreeSet<Key>) -> Self {
        let mut d = Self::default();
        for k in set {
            d.insert(k)
        }
        d
    }
}
impl From<Deadlines> for BTreeSet<Key> {
    fn from(d: Deadlines) -> Self {
        d.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_across_revolutions_and_restore_in_order() {
        for name in ["tree", "heap", "wheel"] {
            let mut q = Deadlines::new(name);
            let keys = [
                1000u64, 65000, 999, 129000, 1000, 64000, 17000, 65001, 999999,
            ];
            let key = |i: usize| Reverse((keys[i], i as u64, i));
            for i in (0..keys.len()).rev() {
                q.insert(key(i));
            }
            for i in [8, 7, 6, 5, 3] {
                q.remove(&key(i));
            }
            q.remove(&key(2));
            let expected = BTreeSet::from([key(0), key(1), key(4)]);
            assert_eq!(
                serde_json::to_value(&q).unwrap(),
                serde_json::to_value(expected).unwrap()
            );
            for i in [0, 4, 1] {
                assert_eq!(q.last(), Some(key(i)));
                assert_eq!(q.pop_last(), Some(key(i)));
            }
            assert!(q.last().is_none());
        }
    }
}
