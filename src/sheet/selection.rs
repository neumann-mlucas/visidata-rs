//! The rows a sheet has selected, by row id (B20).
//!
//! A compressed bitmap (`roaring`): a dense selection takes about 1 bit a
//! row, and a sparse one a few bytes a row. Each undoable `s` copies the
//! selection into the undo tree. A `BTreeSet` made that copy about 100 times
//! bigger and slower.

use roaring::RoaringTreemap;

/// A set of row ids, iterated in ascending order.
#[derive(Clone, Default, PartialEq)]
pub struct Selection(RoaringTreemap);

impl Selection {
    pub fn len(&self) -> usize {
        self.0.len() as usize
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, rid: &u64) -> bool {
        self.0.contains(*rid)
    }

    /// Whether `rid` was not selected before.
    pub fn insert(&mut self, rid: u64) -> bool {
        self.0.insert(rid)
    }

    /// Whether `rid` was selected before.
    pub fn remove(&mut self, rid: &u64) -> bool {
        self.0.remove(*rid)
    }

    /// The row ids, ascending.
    pub fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        self.0.iter()
    }

    /// The row ids in `self` and not in `other`, ascending.
    pub fn difference<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = u64> + 'a {
        self.iter().filter(|r| !other.contains(r))
    }

    /// Select (or unselect) `rids` at once (B21): one bitmap operation, not
    /// an insert per row on the UI thread.
    pub fn apply(&mut self, rids: &[u64], select: bool) {
        match select {
            true => self.0 |= bitmap(rids),
            false => self.0 -= bitmap(rids),
        }
    }

    /// Select the rows of `rids` that aren't, unselect those that are.
    pub fn toggle(&mut self, rids: &[u64]) {
        self.0 ^= bitmap(rids);
    }
}

/// `rids` (any order, repeats allowed) as a bitmap.
fn bitmap(rids: &[u64]) -> RoaringTreemap {
    if rids.is_sorted_by(|a, b| a < b) {
        return RoaringTreemap::from_sorted_iter(rids.iter().copied()).unwrap_or_default();
    }
    let mut sorted = rids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    // sorted and deduplicated: `from_sorted_iter` takes it whole
    RoaringTreemap::from_sorted_iter(sorted).unwrap_or_default()
}

impl FromIterator<u64> for Selection {
    fn from_iter<I: IntoIterator<Item = u64>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl<const N: usize> From<[u64; N]> for Selection {
    fn from(rids: [u64; N]) -> Self {
        rids.into_iter().collect()
    }
}

impl Extend<u64> for Selection {
    fn extend<I: IntoIterator<Item = u64>>(&mut self, iter: I) {
        self.0.extend(iter);
    }
}

impl std::fmt::Debug for Selection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::BTreeSet;

    proptest! {
        /// Every operation agrees with a `BTreeSet`, the type it replaced.
        #[test]
        fn acts_as_a_set(
            start in proptest::collection::vec(0u64..300, 0..60),
            rids in proptest::collection::vec(0u64..300, 0..60),
            op in 0u8..5,
        ) {
            let mut sel: Selection = start.iter().copied().collect();
            let mut model: BTreeSet<u64> = start.iter().copied().collect();
            match op {
                0 => {
                    sel.apply(&rids, true);
                    model.extend(&rids);
                }
                1 => {
                    sel.apply(&rids, false);
                    model.retain(|r| !rids.contains(r));
                }
                2 => {
                    sel.toggle(&rids);
                    let flip: BTreeSet<u64> = rids.iter().copied().collect();
                    model = model.symmetric_difference(&flip).copied().collect();
                }
                3 => {
                    for r in &rids {
                        prop_assert_eq!(sel.insert(*r), model.insert(*r));
                    }
                }
                _ => {
                    for r in &rids {
                        prop_assert_eq!(sel.remove(r), model.remove(r));
                    }
                }
            }
            prop_assert_eq!(sel.iter().collect::<Vec<_>>(), model.iter().copied().collect::<Vec<_>>());
            prop_assert_eq!(sel.len(), model.len());
            let other: Selection = rids.iter().copied().collect();
            let want: Vec<u64> = model.iter().copied().filter(|r| !other.contains(r)).collect();
            prop_assert_eq!(sel.difference(&other).collect::<Vec<_>>(), want);
        }
    }

    /// B20: `gs` is about 1 bit a row (a `BTreeSet` took about 12 bytes), so
    /// the undo tree's copies stay small.
    #[test]
    fn a_dense_selection_takes_a_bit_a_row() {
        let mut sel = Selection::default();
        sel.apply(&(0..200_000).collect::<Vec<u64>>(), true);
        sel.remove(&100_000);
        assert_eq!(sel.len(), 199_999);
        assert!(sel.0.serialized_size() < 40 * 1024, "{} bytes", sel.0.serialized_size());
    }
}
