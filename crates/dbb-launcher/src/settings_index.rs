//! The scanner over the Settings page XML files (§4.3).
//!
//! `%WINDIR%\ImmersiveControlPanel\Settings\AllSystemSettings_*.xml` is undocumented. The shapes seen on Windows 11
//! (build 26300), one `<SearchableContent>` per entry:
//!
//! - **Title and keywords** in `<SettingInformation>`: `<Description>` (the title) and `<HighKeywords>` or
//!   `<Keywords>`, each an indirect string (`@{pkg?ms-resource://…}`, `@shell32.dll,-24410`) that the caller resolves
//!   with `SHLoadIndirectString`. A keywords value may hold several strings run together (`@@a.dll,-1@a.dll,-2`).
//! - **The page** is one of: `<ApplicationInformation><DeepLink>` (a control panel canonical name, a command line or
//!   an app deep link); else the page of every `<Path>` in `<SettingPaths>`, either `<Node Type="Page">` or
//!   `<PageID>`; else a `<PageID>` of `<SettingIdentity>`.
//!
//! The files do not carry `ms-settings:` URIs: `uri` is the page identifier exactly as the file names it, a match key
//! for the built-in table and nothing else. A `uri` that does not start with `ms-settings:` is never passed to
//! `ShellExecuteExW` or any launcher (a `rundll32` command line is never run). The scanner is lenient on purpose: an
//! entry in a shape it does not know is skipped, never an error.

use std::collections::HashMap;

/// One entry of the index: the page, its title and its keywords, all as the file wrote them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawPage {
    /// The page identifier or deep link as the file names it (see the module notes); never opened.
    pub uri: String,
    /// The title; may be an indirect `@…` string.
    pub title: String,
    /// The keywords, one indirect (or plain) string each.
    pub keywords: Vec<String>,
}

/// Every page of one file, in file order, deduplicated by `(uri, title)`: a repeated pair keeps its first place and
/// adds only the keywords it did not have. Entries without a title or a page are skipped.
pub fn parse(xml: &str) -> Vec<RawPage> {
    let mut pages: Vec<RawPage> = Vec::new();
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for entry in elements(xml, "SearchableContent") {
        let Some((title, keywords, uris)) = read_entry(entry.body) else {
            continue;
        };
        for uri in uris {
            match seen.get(&(uri.clone(), title.clone())) {
                Some(&at) => {
                    for k in &keywords {
                        if !pages[at].keywords.contains(k) {
                            pages[at].keywords.push(k.clone());
                        }
                    }
                }
                None => {
                    seen.insert((uri.clone(), title.clone()), pages.len());
                    pages.push(RawPage {
                        uri,
                        title: title.clone(),
                        keywords: keywords.clone(),
                    });
                }
            }
        }
    }
    pages
}

/// Title, keywords and pages of one entry; `None` when the entry has no title or no page.
fn read_entry(body: &str) -> Option<(String, Vec<String>, Vec<String>)> {
    let title = elements(body, "Description")
        .next()
        .map(|e| text(e.body))
        .filter(|t| !t.is_empty())?;
    let keywords = ["HighKeywords", "Keywords"]
        .into_iter()
        .flat_map(|name| elements(body, name))
        .flat_map(|e| split_indirect(&text(e.body)))
        .collect();
    let uris = pages_of(body);
    if uris.is_empty() {
        return None;
    }
    Some((title, keywords, uris))
}

/// The distinct pages an entry names, in order (see the module notes for the shapes).
fn pages_of(body: &str) -> Vec<String> {
    let mut uris: Vec<String> = Vec::new();
    if let Some(link) = elements(body, "DeepLink").next().map(|e| text(e.body)) {
        if !link.eq_ignore_ascii_case("none") {
            push_unique(&mut uris, link);
        }
        if !uris.is_empty() {
            return uris;
        }
    }
    for path in elements(body, "Path") {
        let node = elements(path.body, "Node")
            .find(|n| attr_is(n.attrs, "Type", "Page"))
            .map(|n| text(n.body));
        let page = node.or_else(|| elements(path.body, "PageID").next().map(|e| text(e.body)));
        if let Some(page) = page {
            push_unique(&mut uris, page);
        }
    }
    if uris.is_empty() {
        if let Some(id) = elements(body, "PageID").next() {
            push_unique(&mut uris, text(id.body));
        }
    }
    uris
}

fn push_unique(list: &mut Vec<String>, value: String) {
    if !value.is_empty() && !list.contains(&value) {
        list.push(value);
    }
}

/// Split a keywords value into its strings: each `@{…}` whole, each `@name,-id` up to the next `@`; text that does
/// not start with `@` is one plain string.
fn split_indirect(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = value.trim();
    while !rest.is_empty() {
        let end = if rest.starts_with("@{") {
            rest.find('}').map_or(rest.len(), |i| i + 1)
        } else if let Some(tail) = rest.strip_prefix('@') {
            tail.find('@').map_or(rest.len(), |i| i + 1)
        } else {
            out.push(rest.to_string());
            break;
        };
        let token = rest[..end].trim();
        if token.len() > 1 {
            out.push(token.to_string());
        }
        rest = rest[end..].trim_start();
    }
    out
}

/// True when the attribute text holds the attribute called `key` (the whole name: `SubType` is not `Type`) with the
/// value `value`, in either quote.
fn attr_is(attrs: &str, key: &str, value: &str) -> bool {
    let mut rest = attrs.trim_start();
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|q| matches!(q, '"' | '\'')) else {
            return false;
        };
        let body = &after[1..];
        let Some(end) = body.find(quote) else {
            return false;
        };
        if name == key && &body[..end] == value {
            return true;
        }
        rest = body[end + 1..].trim_start();
    }
    false
}

/// Bytes after an `&` searched for the closing `;`; the longest real entity (`&#x10FFFF;`) needs 9.
const MAX_ENTITY_BYTES: usize = 10;

/// An element's text, trimmed and with the five XML entities and numeric references decoded.
fn text(raw: &str) -> String {
    let raw = raw.trim();
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let window = &rest.as_bytes()[1..rest.len().min(MAX_ENTITY_BYTES + 1)];
        match window
            .iter()
            .position(|&b| b == b';')
            .and_then(|i| entity(&rest[1..=i]).map(|c| (c, i + 1)))
        {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The character an entity name stands for (`amp`, `#38`, `#x26`).
fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let digits = name.strip_prefix('#')?;
            let code = match digits.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => digits.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

/// One element found by [`elements`]: the text of its start tag after the name, and what is between the tags.
struct Element<'a> {
    attrs: &'a str,
    body: &'a str,
}

/// The elements called `name` in `src`, in order, not looking inside a match (the format never nests them). A start
/// tag without its end tag ends the scan.
fn elements<'a>(src: &'a str, name: &'a str) -> impl Iterator<Item = Element<'a>> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut pos = 0;
    std::iter::from_fn(move || loop {
        let start = pos + src[pos..].find(&open)?;
        let after = start + open.len();
        let next = src[after..].chars().next()?;
        if !(next.is_whitespace() || next == '>' || next == '/') {
            pos = after;
            continue;
        }
        let tag_end = after + src[after..].find('>')?;
        let attrs = &src[after..tag_end];
        if let Some(attrs) = attrs.strip_suffix('/') {
            pos = tag_end + 1;
            return Some(Element { attrs, body: "" });
        }
        let body_end = tag_end + 1 + src[tag_end + 1..].find(&close)?;
        pos = body_end + close.len();
        return Some(Element {
            attrs,
            body: &src[tag_end + 1..body_end],
        });
    })
}

#[cfg(test)]
mod tests;
