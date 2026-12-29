//! A dictionary's contents: its keys in the order they were added, each found
//! by hash (GLB-132), and each forgotten without moving the others (GLB-183).
//!
//! It was a `Vec<(String, V)>` searched pair by pair, which made adding n keys
//! cost n². Then an `IndexMap`, whose only removal that keeps the order moves
//! every key after the one removed: forgetting n keys, oldest first — what a
//! service does with its sessions — cost n² too, 10.9 s for 64,000.
//!
//! So a key that is removed leaves its **slot** empty, as in Python's `dict`,
//! and the slots are closed up once more than half of them are empty: each
//! closing pays for the removals before it, and everything that walks the
//! dictionary meets at most as many empty slots as keys.
//!
//! What makes empty slots safe here is that a dictionary is addressed by key
//! and never by position (COLLECTIONS.md, decision 11): nothing can ask for
//! "the third pair", which would have to count them. The first pair can be
//! asked for, by a walk that stops at once; `head` knows where it is, so
//! that taking the oldest key again and again does not walk over the empty
//! slots of all those that were taken before.
//!
//! Hashed with foldhash, seeded at random per process, rather than the
//! standard library's SipHash (2026-10-18): hashing the key was a quarter of
//! `d["k"]`, and a key of up to 7 bytes lives inside its `ZyStr` with no room to
//! keep its hash, as Python keeps it in the string. foldhash is what hashbrown
//! uses by default: fast, and resistant enough to keys chosen to collide. The
//! order a dictionary prints is the order its keys were added, whatever the
//! hash, so no output depends on the seed.

use std::fmt;
use std::hash::BuildHasher;

use hashbrown::HashTable;

use crate::nest::{release, Level, Nest};

/// A key, its value and its hash, kept so that closing the slots up or growing
/// the table never hashes a key again.
#[derive(Clone)]
struct Pair<V> {
    hash: u64,
    key: String,
    value: V,
}

/// Below this many slots they are not closed up: nothing would be saved.
const FEW: usize = 16;

/// How many keys `missing_key` names.
const KEYS_TOLD: usize = 20;

#[derive(Clone)]
pub struct Dict<V: Nest> {
    /// In the order the keys were added; `None` where one was removed.
    slots: Vec<Option<Pair<V>>>,
    /// The slot of each key, by hash. Holds as many entries as there are keys.
    table: HashTable<usize>,
    /// The slot of the oldest key: every slot before it is empty.
    head: usize,
    state: foldhash::fast::RandomState,
}

impl<V: Nest> Dict<V> {
    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    pub fn with_capacity(n: usize) -> Self {
        Dict {
            slots: Vec::with_capacity(n),
            table: HashTable::with_capacity(n),
            head: 0,
            state: Default::default(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.table.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    /// Where `key` is, for [`Dict::at_mut`] and [`Dict::remove_at`]. It holds
    /// until a key is added or removed, and in a clone too. It is **not** the
    /// key's position: slots before it may be empty.
    #[inline]
    pub fn slot_of(&self, key: &str) -> Option<usize> {
        // One key: comparing it is cheaper than hashing.
        if let [Some(only)] = self.slots.as_slice() {
            return (only.key == key).then_some(0);
        }
        if self.is_empty() {
            return None;
        }
        let hash = self.state.hash_one(key);
        self.table.find(hash, |&i| self.is_at(i, hash, key)).copied()
    }

    #[inline]
    fn is_at(&self, slot: usize, hash: u64, key: &str) -> bool {
        matches!(&self.slots[slot], Some(p) if p.hash == hash && p.key == key)
    }

    #[inline]
    pub fn contains_key(&self, key: &str) -> bool {
        self.slot_of(key).is_some()
    }

    #[inline]
    pub fn get(&self, key: &str) -> Option<&V> {
        let slot = self.slot_of(key)?;
        self.slots[slot].as_ref().map(|p| &p.value)
    }

    #[inline]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        let slot = self.slot_of(key)?;
        Some(self.at_mut(slot))
    }

    /// The oldest pair.
    #[inline]
    pub fn first(&self) -> Option<(&String, &V)> {
        self.iter().next()
    }

    /// The value at a slot [`Dict::slot_of`] gave.
    #[inline]
    pub fn at_mut(&mut self, slot: usize) -> &mut V {
        match &mut self.slots[slot] {
            Some(p) => &mut p.value,
            None => unreachable!("an empty slot of a dictionary was asked for"),
        }
    }

    /// Give `key` this value, in its place if it was there and at the end if not.
    pub fn insert(&mut self, key: String, value: V) {
        if let Some(slot) = self.slot_of(&key) {
            *self.at_mut(slot) = value;
            return;
        }
        let hash = self.state.hash_one(key.as_str());
        let slots = &self.slots;
        self.table.insert_unique(hash, slots.len(), |&i| hash_at(slots, i));
        self.slots.push(Some(Pair { hash, key, value }));
    }

    /// Remove `key`; the others keep their order. `None` if it was not there.
    pub fn remove(&mut self, key: &str) -> Option<V> {
        self.slot_of(key).map(|slot| self.remove_at(slot))
    }

    /// Remove the pair at a slot [`Dict::slot_of`] or [`Dict::slot_where`] gave.
    pub fn remove_at(&mut self, slot: usize) -> V {
        let Some(pair) = self.slots[slot].take() else {
            unreachable!("an empty slot of a dictionary was removed")
        };
        if let Ok(entry) = self.table.find_entry(pair.hash, |&i| i == slot) {
            entry.remove();
        }
        // Empty slots at either end cost nothing to forget, and each is
        // stepped over once.
        while let Some(None) = self.slots.last() {
            self.slots.pop();
        }
        while let Some(None) = self.slots.get(self.head) {
            self.head += 1;
        }
        self.head = self.head.min(self.slots.len());
        if self.slots.len() > FEW && self.slots.len() > 2 * self.len() {
            self.close_up();
        }
        pair.value
    }

    /// The slot of the first pair whose value satisfies `is`.
    pub fn slot_where(&self, mut is: impl FnMut(&V) -> bool) -> Option<usize> {
        let found = self.slots[self.head..].iter().position(|s| matches!(s, Some(p) if is(&p.value)));
        found.map(|i| i + self.head)
    }

    /// Leave no empty slot.
    fn close_up(&mut self) {
        self.slots.retain(Option::is_some);
        self.head = 0;
        self.table.clear();
        let slots = &self.slots;
        for i in 0..slots.len() {
            self.table.insert_unique(hash_at(slots, i), i, |&i| hash_at(slots, i));
        }
    }

    /// The pairs from `slot` on, and where the walk goes next: a loop that
    /// takes one pair a turn starts at 0 and never prepares the others.
    #[inline]
    pub fn next_from(&self, slot: usize) -> Option<(usize, &String, &V)> {
        let mut at = slot.max(self.head);
        loop {
            match self.slots.get(at)? {
                Some(p) => return Some((at + 1, &p.key, &p.value)),
                None => at += 1,
            }
        }
    }

    /// The refusal of an absent key, in one place and one wording: the engines
    /// spelled it four ways, one of them with no list at all. The vocabulary is
    /// the decision too: it is a **dictionary**, not a named tuple — a tuple
    /// is immutable by definition and this is not (decision 7). Every site
    /// raises it with its kind declared, `##Key` (GLB-097): its words carry a
    /// key, and a key called `overflow` made it a `##Range`.
    ///
    /// It names the oldest
    /// keys and counts the rest: it named them all, so each miss of a
    /// dictionary of 64,000 wrote 600 KB that `:! ##Key` threw away (GLB-185).
    pub fn missing_key(&self, key: &str) -> String {
        if self.is_empty() {
            return format!("no key '{}' in dictionary — it is empty", key);
        }
        let told: Vec<&str> = self.keys().take(KEYS_TOLD).map(String::as_str).collect();
        let more = match self.len() - told.len() {
            0 => String::new(),
            n => format!(" and {} more", n),
        };
        format!("no key '{}' in dictionary — available: {}{}", key, told.join(", "), more)
    }

    /// The pairs, in the order their keys were added.
    #[inline]
    pub fn iter(&self) -> Iter<'_, V> {
        Iter { slots: self.slots[self.head..].iter(), left: self.len() }
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }

    /// Empty it, and give its pairs.
    fn take(&mut self) -> IntoIter<V> {
        let left = self.len();
        self.table.clear();
        self.head = 0;
        IntoIter { slots: std::mem::take(&mut self.slots).into_iter(), left }
    }

    /// For [`Nest::take_nested`]: move the values that own collections to
    /// `pending`, and release the rest.
    pub fn drain_nested_into(&mut self, pending: &mut Vec<V>) {
        pending.extend(self.take().map(|(_, v)| v).filter(V::owns_nest));
    }
}

/// The hash of the key at `slot`, which the table asks for when it grows.
#[inline]
fn hash_at<V>(slots: &[Option<Pair<V>>], slot: usize) -> u64 {
    slots[slot].as_ref().map_or(0, |p| p.hash)
}

pub struct Iter<'a, V> {
    slots: std::slice::Iter<'a, Option<Pair<V>>>,
    left: usize,
}

impl<'a, V> Iterator for Iter<'a, V> {
    type Item = (&'a String, &'a V);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let pair = self.slots.by_ref().flatten().next()?;
        self.left -= 1;
        Some((&pair.key, &pair.value))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<V> ExactSizeIterator for Iter<'_, V> {}

pub struct IntoIter<V> {
    slots: std::vec::IntoIter<Option<Pair<V>>>,
    left: usize,
}

impl<V> Iterator for IntoIter<V> {
    type Item = (String, V);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let pair = self.slots.by_ref().flatten().next()?;
        self.left -= 1;
        Some((pair.key, pair.value))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<V> ExactSizeIterator for IntoIter<V> {}

impl<V: Nest> Default for Dict<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Nest> Drop for Dict<V> {
    fn drop(&mut self) {
        if self.is_empty() {
            return;
        }
        // Taken out, so that it is released while this level is counted.
        let pairs = self.take();
        let level = Level::enter();
        if !level.deep() {
            drop(pairs);
        } else {
            release(pairs.map(|(_, v)| v).filter(V::owns_nest).collect());
        }
    }
}

impl<V: Nest> FromIterator<(String, V)> for Dict<V> {
    fn from_iter<I: IntoIterator<Item = (String, V)>>(iter: I) -> Self {
        let iter = iter.into_iter();
        let mut d = Dict::with_capacity(iter.size_hint().0);
        for (k, v) in iter {
            d.insert(k, v);
        }
        d
    }
}

impl<V: Nest> IntoIterator for Dict<V> {
    type Item = (String, V);
    type IntoIter = IntoIter<V>;
    fn into_iter(mut self) -> IntoIter<V> {
        self.take()
    }
}

impl<'a, V: Nest> IntoIterator for &'a Dict<V> {
    type Item = (&'a String, &'a V);
    type IntoIter = Iter<'a, V>;
    fn into_iter(self) -> Iter<'a, V> {
        self.iter()
    }
}

/// The same keys with the same values, in whatever order they were added.
impl<V: Nest + PartialEq> PartialEq for Dict<V> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}

impl<V: Nest + fmt::Debug> fmt::Debug for Dict<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Nest for u32 {
        fn owns_nest(&self) -> bool {
            false
        }
        fn take_nested(&mut self, _: &mut Vec<u32>) {}
    }

    /// Against a list of pairs, which is what a dictionary means: the same
    /// steps, chosen by a fixed sequence of numbers, leave the same pairs in
    /// the same order — and every slot says what it should.
    #[test]
    fn it_is_a_list_of_pairs_whatever_is_done_to_it() {
        for seed in 1..=60u32 {
            let mut x = seed.wrapping_mul(2_654_435_761) | 1;
            let mut next = |n: u32| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x % n
            };
            let keys = [3, 20, 300][(seed % 3) as usize];
            let (mut d, mut model) = (Dict::new(), Vec::<(String, u32)>::new());
            for turn in 0..2_000 {
                let k = next(keys).to_string();
                let found = model.iter().position(|(m, _)| *m == k);
                assert_eq!(d.slot_of(&k).is_some(), found.is_some());
                // Growing and shrinking by turns, so that it closes up often.
                match next(if turn / 250 % 2 == 0 { 4 } else { 12 }) {
                    0 | 1 => {
                        d.insert(k.clone(), turn);
                        match found {
                            Some(i) => model[i].1 = turn,
                            None => model.push((k, turn)),
                        }
                    }
                    2 if !model.is_empty() => {
                        let (oldest, v) = model.remove(0);
                        assert_eq!(d.keys().next(), Some(&oldest));
                        assert_eq!(d.remove(&oldest), Some(v));
                    }
                    3 if !model.is_empty() => {
                        let (_, v) = model.remove(next(model.len() as u32) as usize);
                        let slot = d.slot_where(|&w| w == v).unwrap();
                        assert_eq!(d.remove_at(slot), v);
                    }
                    4 => d = d.clone(),
                    _ => assert_eq!(d.remove(&k), found.map(|i| model.remove(i).1)),
                }
                assert_eq!(d.len(), model.len());
                let empty = d.slots.len() - d.len();
                assert!(empty <= FEW.max(d.len()), "{empty} empty slots, {} keys", d.len());
                assert!(d.iter().map(|(k, v)| (k.clone(), *v)).eq(model.iter().cloned()));
            }
            assert_eq!(d.iter().len(), model.len());
            assert!(d.into_iter().eq(model));
        }
    }

    #[test]
    fn two_are_equal_whatever_order_their_keys_were_added_in() {
        let of = |ks: &[(&str, u32)]| ks.iter().map(|(k, v)| (k.to_string(), *v)).collect::<Dict<u32>>();
        let mut a = of(&[("x", 9), ("a", 1), ("b", 2)]);
        a.remove("x");
        assert!(a == of(&[("b", 2), ("a", 1)]));
        assert!(a != of(&[("a", 1)]));
        assert!(a != of(&[("a", 1), ("b", 3)]));
        assert!(a != of(&[("a", 1), ("c", 2)]));
    }

    /// The oldest key is found at once however many were taken before it.
    #[test]
    fn taking_the_oldest_key_never_walks_over_the_ones_taken_before() {
        let mut d: Dict<u32> = (0..1_000).map(|i| (i.to_string(), i)).collect();
        for i in 0..1_000 {
            assert!(d.slots[d.head].is_some());
            assert_eq!(d.first().unwrap().0, &i.to_string());
            d.remove(&i.to_string());
        }
        assert_eq!((d.slots.len(), d.head), (0, 0));
    }
}
