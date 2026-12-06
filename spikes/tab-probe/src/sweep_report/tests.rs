use super::*;

#[test]
fn windows_are_padded_clamped_and_merged() {
    // 2 s read gaps ending at 3 s and 4 s overlap once padded; a later one stays apart; the last is clamped.
    let w = merged_windows(
        &[(1000.0, 3000.0), (2500.0, 4000.0), (20_000.0, 29_800.0)],
        30_000.0,
    );
    assert_eq!(w, vec![(500.0, 4500.0), (19_500.0, 30_000.0)]);
}

#[test]
fn windows_start_at_zero_and_sort() {
    let w = merged_windows(&[(10_000.0, 12_000.0), (0.0, 200.0)], 60_000.0);
    assert_eq!(w, vec![(0.0, 700.0), (9_500.0, 12_500.0)]);
}

#[test]
fn no_changes_no_windows() {
    assert!(merged_windows(&[], 1000.0).is_empty());
}
