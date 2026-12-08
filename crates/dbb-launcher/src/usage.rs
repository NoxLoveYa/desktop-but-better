//! Usage history: picks per query and key, decay and caps, JSON round trip (A4.1).
//!
//! File shape: `{"version":1,"items":{"app:<id>":[u,day]},"picks":{"<query>":"app:<id>"}}`. An item is one decayed
//! value `u` (the sum over its picks of 0.5^(age in days / 14)) and the day it was last brought up to date; `picks`
//! lists the queries from the least recent to the most recent. The shell reads and writes the file (A4.1); this type
//! only converts and ranks.

mod json;

use std::collections::BTreeMap;

use json::Value;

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

fn decayed(u: f64, from_day: u32, to_day: u32) -> f64 {
    u * 0.5f64.powf(f64::from(to_day.saturating_sub(from_day)) / HALF_LIFE_DAYS)
}

impl Usage {
    /// Reads the history file. Anything that is not our version-1 document gives an empty history; entries of the
    /// wrong shape are skipped; the caps are applied.
    pub fn from_json(s: &str) -> Self {
        let Some(Value::Obj(root)) = json::parse(s) else {
            return Self::default();
        };
        let field = |name: &str| root.iter().find(|(k, _)| k == name).map(|(_, v)| v);
        if !matches!(field("version"), Some(Value::Num(v)) if *v == 1.0) {
            return Self::default();
        }
        let mut usage = Self::default();
        if let Some(Value::Obj(items)) = field("items") {
            for (key, v) in items {
                if let Value::Arr(pair) = v {
                    if let [Value::Num(u), Value::Num(day)] = pair.as_slice() {
                        if *u >= 0.0 && (0.0..=f64::from(u32::MAX)).contains(day) {
                            usage.items.insert(key.clone(), (*u, *day as u32));
                        }
                    }
                }
            }
        }
        if let Some(Value::Obj(picks)) = field("picks") {
            for (query, v) in picks {
                if let (Value::Str(key), true) = (v, Self::learnable(query)) {
                    usage.set_pick(query, key);
                }
            }
        }
        usage.enforce_caps();
        usage
    }

    /// The history file's text.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"version\":1,\"items\":{");
        for (i, (key, (u, day))) in self.items.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            json::write_string(&mut out, key);
            out.push_str(&format!(":[{u:.4},{day}]"));
        }
        out.push_str("},\"picks\":{");
        for (i, (query, key)) in self.picks.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            json::write_string(&mut out, query);
            out.push(':');
            json::write_string(&mut out, key);
        }
        out.push_str("}}");
        out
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
        while self.items.len() > MAX_ITEMS {
            // Least recent day goes; the smaller value, then the key, settle a tie.
            let oldest = self
                .items
                .iter()
                .min_by(|a, b| a.1 .1.cmp(&b.1 .1).then(a.1 .0.total_cmp(&b.1 .0)))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.items.remove(&k),
                None => break,
            };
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
