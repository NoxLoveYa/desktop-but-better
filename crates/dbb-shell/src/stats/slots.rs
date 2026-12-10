//! The popover's time axis (`docs/status-items-extra.md` 6.5): which sample each slot of a graph shows. Pure.

use std::time::{Duration, Instant};

use dbb_win::stats::Sample;

/// How many bar intervals old a sample may be and still stand for a slot that has none of its own (2.5 of them: a sample
/// is late by at most a tick and a half).
const HOLD_INTERVALS: f64 = 2.5;

/// The sample each of `count` slots of `slot` each shows, the oldest slot first and the newest ending at `now`: an index
/// into `history` (newest first), or `None` for a gap.
///
/// A slot takes the newest sample inside it. An empty slot repeats the one before it (the older one's sample) while that
/// sample is at most 2.5 × `interval` old at the slot's newer edge, so the 2 s samples of the bar fill the 1 s slots the
/// popover had not yet sampled; beyond that it is a gap (sampling was off).
pub fn slots(
    history: &[Sample],
    now: Instant,
    count: usize,
    slot: Duration,
    interval: Duration,
) -> Vec<Option<usize>> {
    let mut slots = vec![None; count];
    if slot.is_zero() {
        return slots;
    }
    // `by_age[k]`: the slot of ages `k * slot` up to `(k + 1) * slot`; the newest sample in it comes first in `history`.
    let mut by_age: Vec<Option<usize>> = vec![None; count];
    for (i, sample) in history.iter().enumerate() {
        let k = (now.saturating_duration_since(sample.at).as_nanos() / slot.as_nanos()) as usize;
        if let Some(own) = by_age.get_mut(k).filter(|own| own.is_none()) {
            *own = Some(i);
        }
    }
    let hold = interval.mul_f64(HOLD_INTERVALS);
    let mut carried: Option<usize> = None;
    for k in (0..count).rev() {
        if by_age[k].is_some() {
            carried = by_age[k];
        } else if let Some(i) = carried {
            let age = now.saturating_duration_since(history[i].at);
            // The slot's newer edge is `k * slot` before `now`.
            let stale = age.saturating_sub(slot.saturating_mul(k as u32));
            if stale <= hold {
                by_age[k] = Some(i);
            }
        }
        slots[count - 1 - k] = by_age[k];
    }
    slots
}

/// A value from the newest sample that has it and is at most 2.5 × `interval` old: the current reading, which is `None`
/// (shown as a dash) while the worker has not read since it started again.
pub fn current<T>(
    history: &[Sample],
    now: Instant,
    interval: Duration,
    value: impl Fn(&Sample) -> Option<T>,
) -> Option<T> {
    history
        .iter()
        .take_while(|s| now.saturating_duration_since(s.at) <= interval.mul_f64(HOLD_INTERVALS))
        .find_map(value)
}

#[cfg(test)]
mod tests;
