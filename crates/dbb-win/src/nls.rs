//! Unicode normalisation (`decompose`) for the launcher's search folding (start-launcher.md §4.1).

use windows::Win32::{
    Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER},
    Globalization::{NormalizationD, NormalizeString},
};

/// How many times the output buffer may grow before the text is given up (the first size is the system's estimate, so a
/// second round is already rare).
const MAX_ROUNDS: usize = 4;

/// `s` in Unicode normalization form D (canonical decomposition): `é` becomes `e` and U+0301, so the search can drop the
/// combining marks and match `cafe` with `Café`. On a failure of the system call the text comes back unchanged.
pub fn decompose(s: &str) -> String {
    if s.is_ascii() {
        return s.to_owned();
    }
    let src: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: a size query with no destination buffer; `src` is a valid slice.
    let mut cap = unsafe { NormalizeString(NormalizationD, &src, None) };
    for _ in 0..MAX_ROUNDS {
        if cap <= 0 {
            break;
        }
        let mut dst = vec![0u16; cap as usize];
        // SAFETY: `src` and `dst` are valid slices; the call writes at most `dst.len()` units.
        let n = unsafe { NormalizeString(NormalizationD, &src, Some(&mut dst)) };
        if n > 0 {
            dst.truncate(n as usize);
            return String::from_utf16(&dst).unwrap_or_else(|_| s.to_owned());
        }
        // SAFETY: reads the calling thread's last error, nothing else.
        if n < 0 && unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER {
            // A negative result is the (negated) size that is needed.
            cap = -n;
            continue;
        }
        break;
    }
    log::debug!(
        "NormalizeString failed for {} units; text kept as is",
        src.len()
    );
    s.to_owned()
}

#[cfg(test)]
mod tests;
