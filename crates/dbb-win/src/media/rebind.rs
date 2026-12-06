//! Which tracked session a session of the manager's new list continues (pure: the COM calls stay in `manager`).
//!
//! The manager may hand out a new object for a session that is still the same, so the list is matched in two passes: by
//! the object's COM identity, then, among what is left, by the AUMID. Sessions of one app share an AUMID (two Edge
//! windows), so they are paired in a stable order: the leftovers of the new list in the manager's order with the
//! leftovers of the tracked ones in the order they were first seen (their ids), the first with the first. Their ids and
//! data then stay with the same place in the manager's list instead of swapping with every refresh.

/// A tracked session, as far as the match needs it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Known<'a> {
    /// Ids come in the order the sessions were first seen.
    pub(super) id: u64,
    pub(super) ident: usize,
    pub(super) aumid: &'a str,
}

/// What a session of the new list continues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Match {
    /// The same object: `old[i]` is kept as it is.
    Same(usize),
    /// Another object for `old[i]`'s session (same AUMID): `old[i]` is bound to it.
    Rebind(usize),
}

/// For each session of the new list, in the manager's order: the tracked session it continues, if any. `idents[i]` is the
/// COM identity of the new list's session `i` (0: unknown, never matched by identity); `aumid_of(i)` its AUMID, asked only
/// for a session the identity did not match. A tracked session is continued by at most one.
pub(super) fn pair(
    old: &[Known<'_>],
    idents: &[usize],
    mut aumid_of: impl FnMut(usize) -> String,
) -> Vec<Option<Match>> {
    let mut taken = vec![false; old.len()];
    let mut out: Vec<Option<Match>> = idents
        .iter()
        .map(|&ident| {
            let at = (ident != 0)
                .then(|| (0..old.len()).find(|&j| !taken[j] && old[j].ident == ident))
                .flatten()?;
            taken[at] = true;
            Some(Match::Same(at))
        })
        .collect();
    for (i, slot) in out.iter_mut().enumerate() {
        if slot.is_some() {
            continue;
        }
        let aumid = aumid_of(i);
        let first_seen = (0..old.len())
            .filter(|&j| !taken[j] && old[j].aumid == aumid)
            .min_by_key(|&j| old[j].id);
        if let Some(j) = first_seen {
            taken[j] = true;
            *slot = Some(Match::Rebind(j));
        }
    }
    out
}

#[cfg(test)]
mod tests;
