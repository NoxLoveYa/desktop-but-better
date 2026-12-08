//! The Windows Search index SQL builder with its input whitelist (§4.2).
//!
//! The statement is plain text sent to the OLE DB provider, so nothing the user types may reach it except through
//! the whitelist below: a word keeps letters, digits, `.`, `-` and `_`, nothing else. Quotes, `*`, `'`, `;`,
//! parentheses, spaces and `--` runs cannot get through, and every word ends up inside one quoted `CONTAINS` phrase.

/// Most words one query uses; later words are dropped.
const MAX_WORDS: usize = 5;
/// Most characters one word keeps.
const MAX_WORD_CHARS: usize = 64;
/// Largest `TOP n` the builder writes.
const MAX_LIMIT: u32 = 100;

/// The query for the files section, or `None` when `limit` is 0 or no word survives the whitelist.
///
/// `words` are the query's words as the user typed them; each is sanitised on its own. At most [`MAX_WORDS`] words
/// that keep a letter or digit after sanitising are used, each as a prefix match on the file name.
pub fn build(words: &[&str], limit: u32) -> Option<String> {
    if limit == 0 {
        return None;
    }
    let clean: Vec<String> = words
        .iter()
        .map(|w| sanitize(w))
        .filter(|w| !w.is_empty())
        .take(MAX_WORDS)
        .collect();
    if clean.is_empty() {
        return None;
    }
    let mut sql = format!(
        "SELECT TOP {} System.ItemPathDisplay, System.ItemNameDisplay, System.ItemTypeText, System.DateModified, \
         System.Kind FROM SystemIndex WHERE SCOPE='file:'",
        limit.min(MAX_LIMIT)
    );
    for word in &clean {
        sql.push_str(" AND CONTAINS(System.FileName, '\"");
        sql.push_str(word);
        sql.push_str("*\"')");
    }
    sql.push_str(" AND System.ItemType <> '.lnk' ORDER BY System.Search.Rank DESC");
    Some(sql)
}

/// The whitelist: letters, digits, `.`, `-`, `_`; a run of hyphens becomes one, so `--` never appears; at most
/// [`MAX_WORD_CHARS`] characters. Spacing modifier letters (U+02B0 to U+02FF) and the click letters U+01C0 to U+01C3
/// are letters to Unicode but look like quotes or bars, so they are refused. A word with no letter or digit (`-`,
/// `.`, `_`) gives an empty string: it would match nothing useful.
fn sanitize(word: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    for c in word.chars() {
        if count == MAX_WORD_CHARS {
            break;
        }
        if c == '-' && out.ends_with('-') {
            continue;
        }
        if is_kept(c) {
            out.push(c);
            count += 1;
        }
    }
    if out.chars().any(char::is_alphanumeric) {
        out
    } else {
        String::new()
    }
}

fn is_kept(c: char) -> bool {
    if matches!(c, '\u{02B0}'..='\u{02FF}' | '\u{01C0}'..='\u{01C3}') {
        return false;
    }
    c.is_alphanumeric() || matches!(c, '.' | '-' | '_')
}

#[cfg(test)]
mod tests;
