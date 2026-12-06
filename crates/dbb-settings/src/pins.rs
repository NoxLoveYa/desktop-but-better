//! Operations on the pinned-apps list (`dock.pinned`) that the Pinned apps page offers: remove, reorder, add a program.

use std::path::Path;

use dbb_config::Pin;

/// The name under which a pin is listed: its own `name`, else the file name of its path without `.exe`, else its AUMID.
pub fn display_name(pin: &Pin) -> String {
    if let Some(n) = pin.name.as_deref().filter(|n| !n.trim().is_empty()) {
        return n.trim().to_string();
    }
    if let Some(stem) = pin.path.as_deref().and_then(|p| Path::new(p).file_stem()) {
        return stem.to_string_lossy().into_owned();
    }
    pin.aumid.clone().unwrap_or_default()
}

/// The second line of a listed pin: where it points.
pub fn detail(pin: &Pin) -> String {
    match (&pin.path, &pin.aumid) {
        (Some(p), _) => p.clone(),
        (None, Some(a)) => a.clone(),
        (None, None) => String::new(),
    }
}

/// A pin for a program the user picked.
pub fn pin_from_path(path: &str) -> Pin {
    let mut pin = Pin {
        path: Some(path.to_string()),
        ..Pin::default()
    };
    pin.name = Some(display_name(&pin));
    pin
}

fn same_target(a: &Pin, b: &Pin) -> bool {
    let path = |p: &Pin| p.path.as_deref().map(str::to_lowercase);
    match (path(a), path(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a.aumid.is_some() && a.aumid == b.aumid,
    }
}

/// Appends `pin` unless the dock already has one with the same target (paths compare without regard to case).
pub fn add(list: &mut Vec<Pin>, pin: Pin) -> bool {
    if list.iter().any(|p| same_target(p, &pin)) {
        return false;
    }
    list.push(pin);
    true
}

pub fn remove(list: &mut Vec<Pin>, i: usize) -> bool {
    if i < list.len() {
        list.remove(i);
        true
    } else {
        false
    }
}

/// Moves item `i` one place towards the start. False at the start or out of range.
pub fn move_up(list: &mut [Pin], i: usize) -> bool {
    if i == 0 || i >= list.len() {
        return false;
    }
    list.swap(i - 1, i);
    true
}

/// Moves item `i` one place towards the end. False at the end or out of range.
pub fn move_down(list: &mut [Pin], i: usize) -> bool {
    if i + 1 >= list.len() {
        return false;
    }
    list.swap(i, i + 1);
    true
}

#[cfg(test)]
mod tests;
