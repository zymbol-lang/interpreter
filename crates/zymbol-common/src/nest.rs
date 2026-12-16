//! The contents of a collection, released without recursion (GLB-154).
//!
//! A value that holds a collection holds it behind an `Rc`, and releasing the
//! last owner releases what is inside: the derived release walks a collection
//! of collections depth first, one stack frame a level. `a = [a]` ten million
//! times built a value nothing could release — the VM aborted with a stack
//! overflow when the program ended, the tree-walker at forty million, with no
//! memory pressure at all.
//!
//! [`Items`] (an array's, a tuple's, a closure's captures) and [`Dict`] (a
//! dictionary's) are the collections' contents. Each counts, on its thread, how
//! many releases of collections are under way. Up to [`DEEP`] the release is
//! the derived one: a counter up and down per collection, nothing per element —
//! checking every element cost the VM 2 % of its instructions on
//! `zyquality/bench/`. Past it, the elements that are the last owners of a
//! collection are taken out and released from a list instead: each is emptied
//! first, its own such elements joining the list, so the release that follows
//! finds it empty and never descends. Shared collections are released in place
//! — one owner fewer, no descent.
//!
//! The engines keep their own `Value`; each tells this module, through
//! [`Nest`], which of its values hold a collection and how to empty one.

use std::cell::Cell;
use std::fmt;
use std::ops::{Deref, DerefMut};

use indexmap::IndexMap;

/// A value that may hold a collection.
pub trait Nest: Sized {
    /// Whether this value is the last owner of a collection — the only kind
    /// whose release would descend into it. A shared collection's release is
    /// one count less, and never recurses.
    fn owns_nest(&self) -> bool;
    /// If this value is the last owner of its collection, empty the collection:
    /// its elements that hold collections go to `pending`, the rest are
    /// released now. Otherwise do nothing.
    fn take_nested(&mut self, pending: &mut Vec<Self>);
}

/// How deep releases nest on one thread before they go by list. A level of the
/// derived release takes a few hundred bytes of stack; 256 of them fit in any
/// thread's stack with room to spare.
pub const DEEP: u32 = 256;

thread_local! {
    /// Releases of collections under way on this thread, one inside another.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// One release of a collection under way; the count goes back down when it
/// ends. `.0` is how many were already under way.
struct Level(u32);

impl Level {
    #[inline]
    fn enter() -> Level {
        Level(DEPTH.with(|d| {
            let n = d.get();
            d.set(n + 1);
            n
        }))
    }

    #[inline]
    fn deep(&self) -> bool {
        self.0 >= DEEP
    }
}

impl Drop for Level {
    #[inline]
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(self.0));
    }
}

/// Release `pending`, and everything only it owns, one level at a time.
fn release<V: Nest>(mut pending: Vec<V>) {
    while let Some(mut v) = pending.pop() {
        v.take_nested(&mut pending);
        // `v` is released here; its collection, if it was the last owner, is empty
    }
}

/// The elements of an array, a tuple or a closure's captures.
#[derive(Clone, PartialEq, Default)]
pub struct Items<V: Nest>(Vec<V>);

impl<V: Nest> Items<V> {
    pub fn new() -> Self {
        Items(Vec::new())
    }

    pub fn with_capacity(n: usize) -> Self {
        Items(Vec::with_capacity(n))
    }

    /// The elements, as a `Vec`.
    pub fn into_vec(mut self) -> Vec<V> {
        std::mem::take(&mut self.0)
    }

    /// For [`Nest::take_nested`]: move the elements that own collections to
    /// `pending`, and release the rest.
    pub fn drain_nested_into(&mut self, pending: &mut Vec<V>) {
        for v in self.0.drain(..) {
            if v.owns_nest() {
                pending.push(v);
            }
        }
    }
}

impl<V: Nest> Drop for Items<V> {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        // Taken out, so that it is released while this level is counted.
        let items = std::mem::take(&mut self.0);
        let level = Level::enter();
        if !level.deep() {
            drop(items);
        } else {
            release(items.into_iter().filter(V::owns_nest).collect());
        }
    }
}

impl<V: Nest> Deref for Items<V> {
    type Target = Vec<V>;
    #[inline]
    fn deref(&self) -> &Vec<V> {
        &self.0
    }
}

impl<V: Nest> DerefMut for Items<V> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Vec<V> {
        &mut self.0
    }
}

impl<V: Nest> From<Vec<V>> for Items<V> {
    #[inline]
    fn from(v: Vec<V>) -> Self {
        Items(v)
    }
}

impl<V: Nest> FromIterator<V> for Items<V> {
    fn from_iter<I: IntoIterator<Item = V>>(iter: I) -> Self {
        Items(iter.into_iter().collect())
    }
}

impl<V: Nest> IntoIterator for Items<V> {
    type Item = V;
    type IntoIter = std::vec::IntoIter<V>;
    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

impl<'a, V: Nest> IntoIterator for &'a Items<V> {
    type Item = &'a V;
    type IntoIter = std::slice::Iter<'a, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<V: Nest + fmt::Debug> fmt::Debug for Items<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

type Map<V> = IndexMap<String, V, foldhash::fast::RandomState>;

/// A dictionary's contents: its keys in the order they were added, each found
/// by hash (GLB-132). It was a `Vec<(String, V)>` searched pair by pair, which
/// made adding n keys cost n². The order is what `#(…)` prints, so a key is
/// only ever removed with `shift_remove` — `swap_remove` would move the last
/// key into the hole. Keys are unique (GLB-131).
///
/// Hashed with foldhash, seeded at random per process, rather than the
/// standard library's SipHash (2026-10-18): hashing the key was a quarter of
/// `d["k"]`, and a key of up to 7 bytes lives inside its `ZyStr` with no room to
/// keep its hash, as Python keeps it in the string. foldhash is what hashbrown
/// uses by default: fast, and resistant enough to keys chosen to collide. The
/// order a dictionary prints is the order its keys were added, whatever the
/// hash, so no output depends on the seed.
#[derive(Clone, Default)]
pub struct Dict<V: Nest>(Map<V>);

impl<V: Nest> Dict<V> {
    pub fn new() -> Self {
        Dict(Map::default())
    }

    pub fn with_capacity(n: usize) -> Self {
        Dict(Map::with_capacity_and_hasher(n, Default::default()))
    }

    /// For [`Nest::take_nested`]: move the values that own collections to
    /// `pending`, and release the rest.
    pub fn drain_nested_into(&mut self, pending: &mut Vec<V>) {
        for (_, v) in self.0.drain(..) {
            if v.owns_nest() {
                pending.push(v);
            }
        }
    }
}

impl<V: Nest> Drop for Dict<V> {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        let fields = std::mem::take(&mut self.0);
        let level = Level::enter();
        if !level.deep() {
            drop(fields);
        } else {
            release(fields.into_iter().map(|(_, v)| v).filter(V::owns_nest).collect());
        }
    }
}

impl<V: Nest> Deref for Dict<V> {
    type Target = Map<V>;
    #[inline]
    fn deref(&self) -> &Map<V> {
        &self.0
    }
}

impl<V: Nest> DerefMut for Dict<V> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Map<V> {
        &mut self.0
    }
}

impl<V: Nest> FromIterator<(String, V)> for Dict<V> {
    fn from_iter<I: IntoIterator<Item = (String, V)>>(iter: I) -> Self {
        Dict(iter.into_iter().collect())
    }
}

impl<V: Nest> IntoIterator for Dict<V> {
    type Item = (String, V);
    type IntoIter = indexmap::map::IntoIter<String, V>;
    fn into_iter(mut self) -> Self::IntoIter {
        std::mem::take(&mut self.0).into_iter()
    }
}

impl<'a, V: Nest> IntoIterator for &'a Dict<V> {
    type Item = (&'a String, &'a V);
    type IntoIter = indexmap::map::Iter<'a, String, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<V: Nest + PartialEq> PartialEq for Dict<V> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<V: Nest + fmt::Debug> fmt::Debug for Dict<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    #[derive(Clone, Debug, PartialEq)]
    enum V {
        N(i64),
        A(Rc<Items<V>>),
        D(Rc<Dict<V>>),
    }

    impl Nest for V {
        fn owns_nest(&self) -> bool {
            match self {
                V::A(rc) => Rc::strong_count(rc) == 1 && Rc::weak_count(rc) == 0,
                V::D(rc) => Rc::strong_count(rc) == 1 && Rc::weak_count(rc) == 0,
                V::N(_) => false,
            }
        }
        fn take_nested(&mut self, pending: &mut Vec<V>) {
            match self {
                V::A(rc) => {
                    if let Some(items) = Rc::get_mut(rc) {
                        items.drain_nested_into(pending)
                    }
                }
                V::D(rc) => {
                    if let Some(d) = Rc::get_mut(rc) {
                        d.drain_nested_into(pending)
                    }
                }
                V::N(_) => {}
            }
        }
    }

    /// Build and release on a thread with a small stack: a recursive release
    /// of this depth needs far more than 256 KiB.
    fn on_small_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new().stack_size(256 * 1024).spawn(f).unwrap().join().unwrap();
    }

    #[test]
    fn a_deep_array_is_released_without_recursion() {
        on_small_stack(|| {
            let mut a = V::N(1);
            for _ in 0..1_000_000 {
                a = V::A(Rc::new(Items::from(vec![a, V::N(2)])));
            }
            drop(a);
        });
    }

    #[test]
    fn a_deep_dictionary_is_released_without_recursion() {
        on_small_stack(|| {
            let mut d = V::N(1);
            for _ in 0..1_000_000 {
                d = V::D(Rc::new([("k".to_string(), d)].into_iter().collect()));
            }
            drop(d);
        });
    }

    #[test]
    fn a_shared_collection_survives_its_other_owner() {
        let inner = V::A(Rc::new(Items::from(vec![V::N(7)])));
        let outer = V::A(Rc::new(Items::from(vec![inner.clone()])));
        drop(outer);
        assert_eq!(inner, V::A(Rc::new(Items::from(vec![V::N(7)]))));
    }
}
