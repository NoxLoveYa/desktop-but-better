//! `accent.color`: the accent colour of the shell as the file and the settings window write it.

/// `"default"` (the dbb blue), `"system"` (the Windows accent) or a fixed colour `"#rrggbb"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccentColor {
    #[default]
    Default,
    System,
    Rgb([u8; 3]),
}

impl AccentColor {
    /// Exactly `default`, `system`, or `#` and six hex digits, in any case. Anything else (spaces included) is `None`.
    pub fn from_text(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("default") {
            return Some(Self::Default);
        }
        if s.eq_ignore_ascii_case("system") {
            return Some(Self::System);
        }
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self::Rgb([byte(0)?, byte(2)?, byte(4)?]))
    }

    /// The file form, in lower case: `from_text(to_text(c)) == Some(c)`.
    pub fn to_text(self) -> String {
        match self {
            Self::Default => "default".into(),
            Self::System => "system".into(),
            Self::Rgb([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        }
    }
}

#[cfg(test)]
mod tests;
