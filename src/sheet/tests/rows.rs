//! Rows a command picks: random ones, repeats, neighbours, failed casts.

use std::collections::BTreeSet;

use proptest::{prop_assert, prop_assert_eq};

use super::*;

fn csv_of(cells: &[u8]) -> String {
    format!("v\n{}", cells.iter().map(|c| format!("{c}\n")).collect::<String>())
}

proptest::proptest! {
    /// A sample has `min(n, rows)` rows of the view, in view order.
    #[test]
    fn random_rows_are_n_of_the_view(
        cells in proptest::collection::vec(0u8..9, 1..40), n in 0usize..50, seed: u64,
    ) {
        let (s, _tmp) = sheet_of(&csv_of(&cells));
        let rids = s.rids_random(n, seed).unwrap();
        prop_assert_eq!(rids.len(), n.min(cells.len()));
        prop_assert!(rids.is_sorted_by(|a, b| a < b));
        prop_assert!(rids.iter().all(|r| *r < cells.len() as u64));
    }

    /// The repeated rows are the ones `dedupe-rows` leaves out.
    #[test]
    fn repeated_rows_are_what_dedupe_drops(cells in proptest::collection::vec(0u8..5, 1..30)) {
        let (s, _tmp) = sheet_of(&csv_of(&cells));
        let repeats = s.rids_duplicate_rows().unwrap().len();
        let kept = Sheet::dedupe_from(&s, 1).unwrap().view_plan().collect().unwrap().height();
        prop_assert_eq!(repeats + kept, cells.len());
    }

    /// Every unselected row near a selected one is there, once.
    #[test]
    fn rows_around_agree_with_a_distance_test(
        rows in 1usize..30,
        picks in proptest::collection::btree_set(0u64..30, 0..5),
        n in proptest::sample::select(&[0usize, 1, 2, 7, usize::MAX][..]),
    ) {
        let (mut s, _tmp) = sheet_of(&csv_of(&vec![1; rows]));
        let picks: BTreeSet<u64> = picks.into_iter().filter(|r| *r < rows as u64).collect();
        s.view.selected = std::sync::Arc::new(picks.iter().copied().collect());
        let near = |r: &u64| picks.iter().any(|p| p.abs_diff(*r) <= n as u64);
        let want: Vec<u64> =
            (0..rows as u64).filter(|r| near(r) && !picks.contains(r)).collect();
        prop_assert_eq!(s.rids_around_selected(n).unwrap(), want);
    }
}

/// Each of 4 rows is in about half of the samples of 2.
#[test]
fn random_rows_favour_no_row() {
    let (s, _tmp) = sheet_of(&csv_of(&[1, 2, 3, 4]));
    let mut hits = [0; 4];
    for seed in 0..1000 {
        s.rids_random(2, seed).unwrap().iter().for_each(|r| hits[*r as usize] += 1);
    }
    assert!(hits.iter().all(|h| (400..600).contains(h)), "{hits:?}");
}
