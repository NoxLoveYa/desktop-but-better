//! The text of `top_bar.microphone_hotkey` (`docs/audio-items.md` 5.5): `[Ctrl+][Alt+][Shift+][Win+]<key>`, case
//! insensitive, the modifiers in any order. Pure: the shell hands `mods` and `vk` to `RegisterHotKey` (adding
//! `MOD_NOREPEAT` itself).

/// `MOD_ALT` of `RegisterHotKey`.
pub const MOD_ALT: u32 = 0x1;
/// `MOD_CONTROL`.
pub const MOD_CONTROL: u32 = 0x2;
/// `MOD_SHIFT`.
pub const MOD_SHIFT: u32 = 0x4;
/// `MOD_WIN`.
pub const MOD_WIN: u32 = 0x8;

/// A parsed shortcut: the `MOD_*` bits and the virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

/// The modifier a word names (`Ctrl`, `Control`, `Alt`, `Shift`, `Win`), as its `MOD_*` bit.
fn modifier(word: &str) -> Option<u32> {
    match word {
        "ctrl" | "control" => Some(MOD_CONTROL),
        "alt" => Some(MOD_ALT),
        "shift" => Some(MOD_SHIFT),
        "win" => Some(MOD_WIN),
        _ => None,
    }
}

/// The virtual-key code of a key word (lower case): `a`-`z`, `0`-`9`, `f1`-`f24` and the named keys. Whether the key
/// may stand alone is [`needs_no_modifier`].
fn key(word: &str) -> Option<u32> {
    let named = match word {
        "pause" => Some(0x13),
        "scrolllock" => Some(0x91),
        "insert" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    let mut chars = word.chars();
    match (chars.next(), chars.next()) {
        // The virtual-key codes of the letters and the digits are their upper-case ASCII codes.
        (Some(c), None) if c.is_ascii_lowercase() => Some(u32::from(c.to_ascii_uppercase())),
        (Some(c), None) if c.is_ascii_digit() => Some(u32::from(c)),
        (Some('f'), Some(_)) => {
            let n: u32 = word[1..].parse().ok().filter(|n| (1..=24).contains(n))?;
            // No leading zero or sign: `f01` and `f+1` are not keys.
            (word[1..] == n.to_string()).then_some(0x70 + n - 1)
        }
        _ => None,
    }
}

/// Whether a key may be registered with no modifier: Pause, ScrollLock and F13-F24 are keys nobody types with. Any
/// other key alone would be taken from every program (`M` could not be typed anywhere).
fn needs_no_modifier(vk: u32) -> bool {
    matches!(vk, 0x13 | 0x91 | 0x7C..=0x87)
}

/// Parses a shortcut. `None` for the empty text (no shortcut) and for anything that is not the grammar: an unknown key
/// or modifier, a repeated modifier, an empty part (`Ctrl++M`, `Ctrl+`), a text with only modifiers, a key without a
/// modifier that is not Pause, ScrollLock or F13-F24.
pub fn parse(text: &str) -> Option<Hotkey> {
    let lower = text.trim().to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let vk = key(parts.pop()?)?;
    let mut mods = 0;
    for word in parts {
        let bit = modifier(word)?;
        if mods & bit != 0 {
            return None;
        }
        mods |= bit;
    }
    (mods != 0 || needs_no_modifier(vk)).then_some(Hotkey { mods, vk })
}

/// Whether `text` is a value of the key: no shortcut (empty) or a shortcut [`parse`] takes.
pub fn is_valid(text: &str) -> bool {
    text.trim().is_empty() || parse(text).is_some()
}

#[cfg(test)]
mod tests;
