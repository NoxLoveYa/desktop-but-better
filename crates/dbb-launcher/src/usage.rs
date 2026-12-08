//! Usage history: picks per query and key, decay and caps, JSON round trip (§4.1).
//!
//! File shape: `{"version":1,"items":{"app:<id>":[u,day]},"picks":{"<query>":"app:<id>"}}`. An item is one decayed
//! value `u` (the sum over its picks of 0.5^(age in days / 14)) and the day it was last brought up to date; `picks`
//! lists the queries from the least recent to the most recent. The shell reads and writes the file (§4.1); this type
//! only converts and ranks. The shell refuses a file over 256 KB before it calls `from_json`.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// Items kept in the file.
pub const MAX_ITEMS: usize = 500;
/// Learned queries kept in the file.
pub const MAX_PICKS: usize = 300;
/// A query longer than this (folded characters) is never learned.
pub const MAX_QUERY_CHARS: usize = 12;
/// Days for a pick's weight to halve.
const HALF_LIFE_DAYS: f64 = 14.0;
/// The most a key's frequency and recency bonus may add.
const BONUS_CAP: f64 = 250.0;

/// What was picked and what each query led to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// key → (decayed value at `day`, day).
    items: BTreeMap<String, (f64, u32)>,
    /// (folded query, key), least recent first; one entry per query.
    picks: Vec<(String, String)>,
}

/// One `[u, day]` item of the file; `None` for any other shape, a negative `u` or a day outside `u32`.
fn item_of(v: &Value) -> Option<(f64, u32)> {
    let [u, day] = v.as_array()?.as_slice() else {
        return None;
    };
    let (u, day) = (u.as_f64()?, day.as_f64()?);
    (u >= 0.0 && (0.0..=f64::from(u32::MAX)).contains(&day)).then_some((u, day as u32))
}

fn decayed(u: f64, from_day: u32, to_day: u32) -> f64 {
    u * 0.5f64.powf(f64::from(to_day.saturating_sub(from_day)) / HALF_LIFE_DAYS)
}

impl Usage {
    /// Reads the history file. `None` when the file is damaged: not JSON, not an object, or not our version-1
    /// document. The shell then leaves the file alone instead of overwriting the user's history with an empty one;
    /// it also refuses a file over 256 KB before calling this. In a readable file, entries of the wrong shape are
    /// skipped and the caps are applied. Linear in the size of the file.
    pub fn from_json(s: &str) -> Option<Self> {
        let Value::Object(root) = serde_json::from_str(s).ok()? else {
            return None;
        };
        if root.get("version").and_then(Value::as_f64) != Some(1.0) {
            return None;
        }
        let mut usage = Self::default();
        if let Some(items) = root.get("items").and_then(Value::as_object) {
            usage.items = items
                .iter()
                .filter_map(|(key, v)| Some((key.clone(), item_of(v)?)))
                .collect();
        }
        if let Some(picks) = root.get("picks").and_then(Value::as_object) {
            // A JSON object holds a query once, so the entries are already deduplicated; the last 300 stay.
            let valid = picks
                .iter()
                .filter(|(query, _)| Self::learnable(query))
                .filter_map(|(query, key)| Some((query.clone(), key.as_str()?.to_owned())));
            usage.picks = valid.collect();
        }
        usage.enforce_caps();
        Some(usage)
    }

    /// The history file's text.
    pub fn to_json(&self) -> String {
        let items: Map<String, Value> = self
            .items
            .iter()
            .map(|(key, (u, day))| {
                let u = (u * 1e4).round() / 1e4;
                (
                    key.clone(),
                    Value::from(vec![Value::from(u), Value::from(*day)]),
                )
            })
            .collect();
        let picks: Map<String, Value> = self
            .picks
            .iter()
            .map(|(query, key)| (query.clone(), Value::from(key.as_str())))
            .collect();
        let mut root = Map::new();
        root.insert("version".to_owned(), Value::from(1));
        root.insert("items".to_owned(), Value::Object(items));
        root.insert("picks".to_owned(), Value::Object(picks));
        Value::Object(root).to_string()
    }

    fn learnable(query: &str) -> bool {
        (1..=MAX_QUERY_CHARS).contains(&query.chars().count())
    }

    fn set_pick(&mut self, query: &str, key: &str) {
        self.picks.retain(|(q, _)| q != query);
        self.picks.push((query.to_owned(), key.to_owned()));
    }

    fn enforce_caps(&mut self) {
        if self.picks.len() > MAX_PICKS {
            self.picks.drain(..self.picks.len() - MAX_PICKS);
        }
        let extra = self.items.len().saturating_sub(MAX_ITEMS);
        if extra > 0 {
            // Least recent day goes; the smaller value, then the key (the stable sort keeps key order), settle a tie.
            let mut by_age: Vec<(&String, &(f64, u32))> = self.items.iter().collect();
            by_age.sort_by(|a, b| a.1 .1.cmp(&b.1 .1).then(a.1 .0.total_cmp(&b.1 .0)));
            let dropped: Vec<String> = by_age[..extra].iter().map(|(k, _)| (*k).clone()).collect();
            for key in dropped {
                self.items.remove(&key);
            }
        }
    }

    /// Records a pick of `key` on `day` (days since any fixed origin). `query` is the folded query text: when it has 1
    /// to 12 characters, the next search for exactly that text prefers this key (`learned`). An empty or longer query
    /// still counts the pick for frequency.
    pub fn record(&mut self, query: &str, key: &str, day: u32) {
        let (u, from) = self.items.get(key).copied().unwrap_or((0.0, day));
        self.items
            .insert(key.to_owned(), (decayed(u, from, day) + 1.0, day.max(from)));
        if Self::learnable(query) {
            self.set_pick(query, key);
        }
        self.enforce_caps();
    }

    /// `u` of `key` on `day`: the picks' weights after decay (0 when never picked).
    pub fn weight(&self, key: &str, day: u32) -> f64 {
        self.items
            .get(key)
            .map_or(0.0, |(u, from)| decayed(*u, *from, day))
    }

    /// The frequency and recency bonus: `min(250, 80 × ln(1 + u))`.
    pub fn bonus(&self, key: &str, day: u32) -> i32 {
        (80.0 * self.weight(key, day).ln_1p())
            .min(BONUS_CAP)
            .round() as i32
    }

    /// The key this exact folded query last led to.
    pub fn learned(&self, query: &str) -> Option<&str> {
        self.picks
            .iter()
            .rev()
            .find(|(q, _)| q == query)
            .map(|(_, k)| k.as_str())
    }

    /// Forgets everything (`launcher.history` off).
    pub fn clear(&mut self) {
        self.items.clear();
        self.picks.clear();
    }

    /// Whether nothing is recorded.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.picks.is_empty()
    }
}

#[cfg(test)]
mod tests;
