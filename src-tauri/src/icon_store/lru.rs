//! A real O(1) LRU: a slab of doubly linked nodes (indices, no pointers) plus a
//! `HashMap` from key to slab index. Get, insert, touch and evict never scan.
//!
//! Capacity is bounded by entry count and by total caller-supplied weight (bytes),
//! whichever trips first.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

const NIL: usize = usize::MAX;

struct Node<K, V> {
    key: K,
    value: V,
    weight: usize,
    prev: usize,
    next: usize,
}

pub(crate) struct Lru<K, V> {
    map: HashMap<K, usize>,
    slab: Vec<Option<Node<K, V>>>,
    free: Vec<usize>,
    /// Most recently used.
    head: usize,
    /// Least recently used (next eviction victim).
    tail: usize,
    weight: usize,
    max_len: usize,
    max_weight: usize,
}

impl<K: Eq + Hash + Clone, V> Lru<K, V> {
    pub(crate) fn new(max_len: usize, max_weight: usize) -> Self {
        Self {
            map: HashMap::new(),
            slab: Vec::new(),
            free: Vec::new(),
            head: NIL,
            tail: NIL,
            weight: 0,
            max_len: max_len.max(1),
            max_weight: max_weight.max(1),
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    #[cfg(test)]
    pub(crate) fn weight(&self) -> usize {
        self.weight
    }

    /// Looks up `key` and marks it most recently used.
    pub(crate) fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let index = *self.map.get(key)?;
        self.detach(index);
        self.attach_front(index);
        self.slab[index].as_ref().map(|node| &node.value)
    }

    /// Looks up `key` without changing recency.
    #[cfg(test)]
    pub(crate) fn peek<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let index = *self.map.get(key)?;
        self.slab[index].as_ref().map(|node| &node.value)
    }

    #[cfg(test)]
    pub(crate) fn contains<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.map.contains_key(key)
    }

    /// Inserts or replaces `key`. Returns `false` when the value alone exceeds the
    /// weight budget (nothing is stored and any previous entry is removed).
    pub(crate) fn insert(&mut self, key: K, value: V, weight: usize) -> bool {
        self.remove(&key);
        if weight > self.max_weight {
            return false;
        }
        let node = Node {
            key: key.clone(),
            value,
            weight,
            prev: NIL,
            next: NIL,
        };
        let index = match self.free.pop() {
            Some(index) => {
                self.slab[index] = Some(node);
                index
            }
            None => {
                self.slab.push(Some(node));
                self.slab.len() - 1
            }
        };
        self.map.insert(key, index);
        self.weight += weight;
        self.attach_front(index);
        while self.map.len() > self.max_len || self.weight > self.max_weight {
            if !self.evict_tail() {
                break;
            }
        }
        true
    }

    pub(crate) fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        let index = self.map.remove(key)?;
        self.detach(index);
        let node = self.slab[index].take()?;
        self.free.push(index);
        self.weight -= node.weight;
        Some(node.value)
    }

    pub(crate) fn clear(&mut self) {
        self.map.clear();
        self.slab.clear();
        self.free.clear();
        self.head = NIL;
        self.tail = NIL;
        self.weight = 0;
    }

    fn evict_tail(&mut self) -> bool {
        if self.tail == NIL {
            return false;
        }
        let index = self.tail;
        self.detach(index);
        if let Some(node) = self.slab[index].take() {
            self.map.remove(&node.key);
            self.weight -= node.weight;
        }
        self.free.push(index);
        true
    }

    fn detach(&mut self, index: usize) {
        let (prev, next) = match self.slab[index].as_ref() {
            Some(node) => (node.prev, node.next),
            None => return,
        };
        if prev != NIL {
            if let Some(node) = self.slab[prev].as_mut() {
                node.next = next;
            }
        } else if self.head == index {
            self.head = next;
        }
        if next != NIL {
            if let Some(node) = self.slab[next].as_mut() {
                node.prev = prev;
            }
        } else if self.tail == index {
            self.tail = prev;
        }
        if let Some(node) = self.slab[index].as_mut() {
            node.prev = NIL;
            node.next = NIL;
        }
    }

    fn attach_front(&mut self, index: usize) {
        let old_head = self.head;
        if let Some(node) = self.slab[index].as_mut() {
            node.prev = NIL;
            node.next = old_head;
        }
        if old_head != NIL {
            if let Some(node) = self.slab[old_head].as_mut() {
                node.prev = index;
            }
        }
        self.head = index;
        if self.tail == NIL {
            self.tail = index;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Lru;

    #[test]
    fn evicts_least_recently_used_by_count() {
        let mut lru = Lru::new(2, usize::MAX);
        lru.insert("a".to_string(), 1, 1);
        lru.insert("b".to_string(), 2, 1);
        assert_eq!(lru.get("a"), Some(&1)); // a is now most recent
        lru.insert("c".to_string(), 3, 1);
        assert!(lru.peek("b").is_none(), "b was the LRU entry");
        assert_eq!(lru.peek("a"), Some(&1));
        assert_eq!(lru.peek("c"), Some(&3));
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn evicts_by_weight_and_tracks_total() {
        let mut lru = Lru::new(100, 10);
        lru.insert(1u32, "x", 4);
        lru.insert(2u32, "y", 4);
        lru.insert(3u32, "z", 4); // 12 > 10: evicts key 1
        assert!(lru.peek(&1).is_none());
        assert_eq!(lru.weight(), 8);
        assert!(
            !lru.insert(4u32, "huge", 11),
            "over-budget value is refused"
        );
        assert_eq!(lru.weight(), 8);
    }

    #[test]
    fn replace_and_remove_keep_links_consistent() {
        let mut lru = Lru::new(3, usize::MAX);
        for key in 0..3u32 {
            lru.insert(key, key, 1);
        }
        lru.insert(1, 10, 1); // replace moves to front
        assert_eq!(lru.remove(&2), Some(2));
        lru.insert(7, 7, 1);
        lru.insert(8, 8, 1); // evicts 0 (oldest)
        assert!(lru.peek(&0).is_none());
        assert_eq!(lru.peek(&1), Some(&10));
        assert_eq!(lru.len(), 3);
        lru.clear();
        assert_eq!(lru.len(), 0);
        lru.insert(1, 1, 1);
        assert_eq!(lru.get(&1), Some(&1));
    }

    #[test]
    fn slab_slots_are_reused_not_grown() {
        let mut lru = Lru::new(4, usize::MAX);
        for key in 0..1000u32 {
            lru.insert(key, key, 1);
        }
        assert_eq!(lru.len(), 4);
        assert!(
            lru.slab.len() <= 5,
            "slab stays at capacity, got {}",
            lru.slab.len()
        );
    }
}
