//! The registration file the elevated setup writes into the install folder (admin-only write): two lines,
//! `client=<full path of dbb-shell.exe>` and `sid=<user SID>`. The helper reads it at start and serves only that program of
//! that user. Pure text in, pure text out; the file itself is read and written in `setup`.

use crate::names::is_sid_text;

/// What setup registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    /// The `dbb-shell.exe` the helper serves.
    pub client_image: String,
    /// The user it serves (a SID string).
    pub sid: String,
}

/// The longest registration file the helper reads, in bytes.
pub const MAX_LEN: usize = 4096;

impl Registration {
    /// The file text. `None` when a field cannot be written back safely (a line break in the path, a bad SID).
    pub fn to_text(&self) -> Option<String> {
        let clean = |s: &str| !s.is_empty() && !s.chars().any(char::is_control);
        (clean(&self.client_image) && is_sid_text(&self.sid))
            .then(|| format!("client={}\nsid={}\n", self.client_image, self.sid))
    }

    /// Reads the file text; `None` for anything but exactly the two keys once each, in any order, with a SID that is one
    /// and a path with no control characters.
    pub fn parse(text: &str) -> Option<Registration> {
        if text.len() > MAX_LEN {
            return None;
        }
        let (mut client, mut sid) = (None, None);
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let (key, value) = line.split_once('=')?;
            let slot = match key {
                "client" => &mut client,
                "sid" => &mut sid,
                _ => return None,
            };
            if slot.replace(value.to_string()).is_some() {
                return None;
            }
        }
        let r = Registration {
            client_image: client?,
            sid: sid?,
        };
        r.to_text().is_some().then_some(r)
    }
}

#[cfg(test)]
mod tests;
