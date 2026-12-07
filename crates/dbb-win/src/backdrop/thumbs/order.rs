//! The order rules of a rebuild: what [`ThumbSet::apply`](super::ThumbSet::apply) keeps of the registered thumbnails and
//! what it registers again.

/// How many thumbnails at the bottom of `current` (windows, bottom to top) `wanted` keeps: the
/// longest common prefix.
pub(super) fn common_bottom(current: &[isize], wanted: &[isize]) -> usize {
    current
        .iter()
        .zip(wanted)
        .take_while(|(a, b)| a == b)
        .count()
}

/// True when making `current` into `wanted` unregisters the thumbnail of a window `leaving` says is
/// leaving (its exit animation runs): `apply` first unregisters the windows that are not wanted (the
/// others keep their order), then registers every thumbnail above the common bottom of what is left
/// again, and the window of a close may be destroyed by then, so DWM refuses it and the fade is
/// lost.
pub fn drops_leaving(current: &[isize], wanted: &[isize], leaving: impl Fn(isize) -> bool) -> bool {
    let kept: Vec<isize> = current
        .iter()
        .copied()
        .filter(|h| wanted.contains(h))
        .collect();
    current.iter().any(|&h| !wanted.contains(&h) && leaving(h))
        || kept[common_bottom(&kept, wanted)..]
            .iter()
            .any(|&h| leaving(h))
}
