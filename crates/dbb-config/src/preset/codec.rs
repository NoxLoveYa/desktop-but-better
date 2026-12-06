//! The clipboard string (`docs/settings-presets.md` 2.4): `dbb-preset-1-` and the lower-case base32 (RFC 4648 alphabet,
//! no padding) of the minified JSON. `encode` and `decode` are the base32; `wrap` and `unwrap` add and find the prefix.
//! Reading is forgiving about what chats do to text (case, wrapped lines, words around it) and strict about the payload.

use std::fmt;

use serde_json::Value;

use super::ImportError;

/// The prefix of a clipboard string: the encoding version is part of it.
pub const PREFIX: &str = "dbb-preset-1-";
/// Longest clipboard text that is read at all.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// Longest base32 payload: 8 KB of JSON.
pub const MAX_PAYLOAD_CHARS: usize = 13_108;
/// How many shorter endings `unwrap` tries when words follow the string.
const MAX_BACKSTEPS: usize = 16;

const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Why `decode` refused a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// A character that is not in `a-z 2-7` (either case).
    BadChar,
    /// A length that no byte string encodes to.
    BadLength,
    /// The last character has bits set that no byte uses.
    StrayBits,
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadChar => "a character that is not base32",
            Self::BadLength => "a length that is not base32",
            Self::StrayBits => "stray bits at the end",
        })
    }
}

impl std::error::Error for CodecError {}

/// Lower-case base32 without padding.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((acc >> bits) & 31) as usize]));
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((acc << (5 - bits)) & 31) as usize]));
    }
    out
}

fn value_of(c: char) -> Option<u32> {
    match c.to_ascii_lowercase() {
        c @ 'a'..='z' => Some(u32::from(c) - u32::from('a')),
        c @ '2'..='7' => Some(u32::from(c) - u32::from('2') + 26),
        _ => None,
    }
}

/// Base32 in either case, no padding, no whitespace. Refuses a bad character, a bad length and stray bits.
pub fn decode(text: &str) -> Result<Vec<u8>, CodecError> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.chars() {
        let v = value_of(c).ok_or(CodecError::BadChar)?;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bits >= 5 {
        return Err(CodecError::BadLength);
    }
    if acc != 0 {
        return Err(CodecError::StrayBits);
    }
    Ok(out)
}

/// The clipboard string of a minified JSON text.
pub fn wrap(json: &str) -> String {
    format!("{PREFIX}{}", encode(json.as_bytes()))
}

/// The JSON text inside clipboard text. Finds the prefix anywhere (any case), drops whitespace in the payload, and ends
/// the payload at the first character that is not base32. Words that follow the string after a space are tried out: the
/// first ending that gives a JSON text wins.
pub fn unwrap(text: &str) -> Result<String, ImportError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let lower = text.to_ascii_lowercase();
    let Some(at) = lower.find(PREFIX) else {
        return Err(if newer_prefix(&lower) {
            ImportError::NewerVersion
        } else {
            ImportError::NoPreset
        });
    };
    let (payload, ends, over) = payload_of(&text[at + PREFIX.len()..]);
    if payload.is_empty() {
        return Err(if over {
            ImportError::TooLarge
        } else {
            ImportError::Damaged
        });
    }
    for &end in ends.iter().rev().take(MAX_BACKSTEPS) {
        if let Some(json) = json_of(&payload[..end]) {
            return Ok(json);
        }
    }
    Err(if over {
        ImportError::TooLarge
    } else {
        ImportError::Damaged
    })
}

/// `dbb-preset-` and a number other than 1, then `-`.
fn newer_prefix(lower: &str) -> bool {
    const HEAD: &str = "dbb-preset-";
    let mut rest = lower;
    while let Some(i) = rest.find(HEAD) {
        rest = &rest[i + HEAD.len()..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with('-') && &rest[..digits] != "1" {
            return true;
        }
    }
    false
}

/// The base32 run after the prefix, whitespace dropped, and the lengths at which a word ended. `over` says that the
/// run was cut at `MAX_PAYLOAD_CHARS`.
fn payload_of(after: &str) -> (String, Vec<usize>, bool) {
    let (mut payload, mut ends, mut over) = (String::new(), Vec::new(), false);
    for word in after.split_whitespace() {
        let run: String = word
            .chars()
            .take_while(|&c| value_of(c).is_some())
            .collect();
        if payload.len() + run.len() > MAX_PAYLOAD_CHARS {
            over = true;
            break;
        }
        payload.push_str(&run);
        if !run.is_empty() {
            ends.push(payload.len());
        }
        if run.len() < word.len() {
            break;
        }
    }
    (payload, ends, over)
}

/// The text of `payload` when it decodes to a JSON text.
fn json_of(payload: &str) -> Option<String> {
    let bytes = decode(payload).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    serde_json::from_str::<Value>(&text).ok()?;
    Some(text)
}

#[cfg(test)]
mod tests;
